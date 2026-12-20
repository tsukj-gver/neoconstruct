//! L7 ② `normalize` 门（BL-03a，设计 `.dsh/notes/bl03-boundary-redesign.md` §1/§3.2）。
//!
//! ## 职责边界
//!
//! Rust（L6）只对**精确内置类型**做 C 级转换/比较/查找；对非精确对象 Rust **不识别、
//! 不执行任何 Python 协议**（`__index__` / `__float__` / `__buffer__` / `__iter__` /
//! `__repr__` …），只做一件事：交给本模块的门，门内调用包内纯 Python 模块
//! `neoconstruct._normalize`（协议语义全部在那十几行 Python 里实现）。
//!
//! ## 两类结果
//!
//! - [`NormalizeError::Mismatch`]：归一化器抛出的 `Mismatch` 哨兵（“类型不支持该契约”），
//!   由节点映射为自身的 DataMismatch 错误（`Select` / `Peek` 可重试）；
//! - [`NormalizeError::Classified`]：用户协议代码抛出的异常，经 L7 `call_user_with`
//!   分类：BaseException → Host 直通、Explicit/Cancel 子类 → Control、其它 → User
//!   （`call_site="value_normalize"`，带 path / `__cause__`）。
//!
//! 本模块与 [`crate::call_user`] 是 `src/` 中仅有的允许出现 `extract` / `getattr` /
//! `call` 的文件（静态门禁 R-a）。

use crate::call_user::{call_user_with, CallSite};
use crate::error::invariant;
use crate::error::ConstructError;
use crate::path::Path;
use pyo3::prelude::*;
use pyo3::sync::GILOnceCell;
use pyo3::types::{
    PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyList, PyLong, PyMemoryView, PyString, PyTuple,
    PyType,
};
use pyo3::PyTypeInfo;
use std::borrow::Cow;

/// 归一化种类（对应 `neoconstruct._normalize` 的函数名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizeKind {
    /// `to_int`：`Int` 契约（精确 `int`，或 `operator.index`）。
    Int,
    /// `to_float`：`Float` 契约。
    Float,
    /// `to_bytes`：`BytesLike` 契约。
    Bytes,
    /// `to_sequence`：`Sequence` 契约（精确 `list` / `tuple`，或 `list(v)`）。
    Sequence,
    /// `to_mapping`：`Mapping` 契约（精确 `dict`）。
    Mapping,
    /// `enum_value`：查找键归一化为精确内置标量。
    EnumValue,
    /// `to_bool`：真值（精确 bool 快路，否则 `bool(v)`）。
    Bool,
    /// `safe_repr`：诊断 `repr`。
    Repr,
}

impl NormalizeKind {
    fn fn_name(self) -> &'static str {
        match self {
            NormalizeKind::Int => "to_int",
            NormalizeKind::Float => "to_float",
            NormalizeKind::Bytes => "to_bytes",
            NormalizeKind::Sequence => "to_sequence",
            NormalizeKind::Mapping => "to_mapping",
            NormalizeKind::EnumValue => "enum_value",
            NormalizeKind::Bool => "to_bool",
            NormalizeKind::Repr => "safe_repr",
        }
    }

    /// 契约名（错误消息用）。
    pub fn contract(self) -> &'static str {
        match self {
            NormalizeKind::Int => "Int",
            NormalizeKind::Float => "Float",
            NormalizeKind::Bytes => "Bytes",
            NormalizeKind::Sequence => "Sequence",
            NormalizeKind::Mapping => "Mapping",
            NormalizeKind::EnumValue => "EnumValue",
            NormalizeKind::Bool => "Bool",
            NormalizeKind::Repr => "Repr",
        }
    }
}

/// `normalize` 门的结果错误。
#[derive(Debug)]
pub enum NormalizeError {
    /// 归一化器抛出 `Mismatch`：类型不支持该契约（未执行用户代码），节点映射为
    /// 自身的 DataMismatch 错误。携带 `Mismatch` 的 `reason` 文本。
    Mismatch(String),
    /// 用户协议代码抛出的异常（已按 Host / Control / User 分类）。
    Classified(ConstructError),
}

impl NormalizeError {
    /// `Mismatch` 映射为调用方的 DataMismatch 错误；分类错误原样返回。
    pub fn or_else(
        self,
        mismatch: impl FnOnce(&NormalizeError) -> ConstructError,
    ) -> ConstructError {
        if self.is_mismatch() {
            return mismatch(&self);
        }
        match self {
            NormalizeError::Classified(e) => e,
            NormalizeError::Mismatch(_) => unreachable!("checked above"),
        }
    }

    /// 是否为 `Mismatch`（节点用于“类型不匹配 → 自身 DataMismatch 错误”分支）。
    pub fn is_mismatch(&self) -> bool {
        matches!(self, NormalizeError::Mismatch(_))
    }

    /// 取 `Mismatch` 的原因文本（非 Mismatch 时为空串）。
    pub fn mismatch_reason(&self) -> &str {
        match self {
            NormalizeError::Mismatch(r) => r,
            NormalizeError::Classified(_) => "",
        }
    }
}

// ---------------------------------------------------------------------------
// 精确内置类型门（C 级，零协议调用）
// ---------------------------------------------------------------------------

/// `type(obj) is int`（`bool` 不算）且在 i64 范围内 → 精确 int 值。
pub fn exact_int(obj: &Bound<'_, PyAny>) -> Option<i64> {
    if !obj.get_type().is(&PyLong::type_object_bound(obj.py())) {
        return None;
    }
    obj.extract::<i64>().ok()
}

/// `type(obj) is float` → 精确 float 值。
pub fn exact_float(obj: &Bound<'_, PyAny>) -> Option<f64> {
    if !obj.get_type().is(&PyFloat::type_object_bound(obj.py())) {
        return None;
    }
    obj.extract::<f64>().ok()
}

/// 精确 `bytes` / `bytearray` / `memoryview` → 字节内容（bytes 零拷贝，其它一次拷贝）。
pub fn exact_bytes<'a>(obj: &'a Bound<'_, PyAny>) -> Option<Cow<'a, [u8]>> {
    let py = obj.py();
    let ty = obj.get_type();
    if ty.is(&PyBytes::type_object_bound(py)) {
        return obj
            .downcast::<PyBytes>()
            .ok()
            .map(|b| Cow::Borrowed(b.as_bytes()));
    }
    if ty.is(&PyByteArray::type_object_bound(py)) {
        return obj
            .downcast::<PyByteArray>()
            .ok()
            .map(|b| Cow::Owned(b.to_vec()));
    }
    // 精确 memoryview：`bytes(mv)` 是 C 级拷贝（memoryview 为内置类型，无用户代码）。
    if ty.is(&PyMemoryView::type_object_bound(py)) {
        let bytes: Bound<'_, PyBytes> = obj.call_method0("tobytes").ok()?.downcast_into().ok()?;
        return Some(Cow::Owned(bytes.as_bytes().to_vec()));
    }
    None
}

/// 精确 `list` / `tuple` → 元素 Vec（不触发元素上的任何协议）。
pub fn exact_seq(obj: &Bound<'_, PyAny>) -> Option<Vec<Py<PyAny>>> {
    let py = obj.py();
    let ty = obj.get_type();
    if ty.is(&PyList::type_object_bound(py)) {
        return obj
            .downcast::<PyList>()
            .ok()
            .map(|l| l.iter().map(|b| b.unbind()).collect());
    }
    if ty.is(&PyTuple::type_object_bound(py)) {
        return obj
            .downcast::<PyTuple>()
            .ok()
            .map(|t| t.iter().map(|b| b.unbind()).collect());
    }
    None
}

/// 精确 `dict` 的借用（查找表在声明期已是精确 dict/frozenset）。
pub fn exact_dict<'a>(obj: &'a Bound<'a, PyAny>) -> Option<&'a Bound<'a, PyDict>> {
    let py = obj.py();
    if obj.get_type().is(&PyDict::type_object_bound(py)) {
        return obj.downcast::<PyDict>().ok();
    }
    None
}

/// 查找键是否为精确内置标量（int / bool / float / str / bytes / None）：只有这些键
/// 才允许在 C 级做 dict / frozenset 查找（不触发用户 `__hash__` / `__eq__`）。
pub fn is_exact_lookup_key(obj: &Bound<'_, PyAny>) -> bool {
    let py = obj.py();
    let ty = obj.get_type();
    ty.is(&PyLong::type_object_bound(py))
        || ty.is(&PyBool::type_object_bound(py))
        || ty.is(&PyFloat::type_object_bound(py))
        || ty.is(&PyString::type_object_bound(py))
        || ty.is(&PyBytes::type_object_bound(py))
        || obj.is_none()
}

/// 已归一化对象必须是精确 dict（否则为内部不变量破坏）。
pub fn as_exact_dict<'a>(
    obj: &'a Bound<'a, PyAny>,
) -> Result<&'a Bound<'a, PyDict>, ConstructError> {
    exact_dict(obj).ok_or_else(|| {
        invariant(pyo3::exceptions::PyTypeError::new_err(
            "normalized value is not an exact dict",
        ))
    })
}

fn not_exact(obj: &Bound<'_, PyAny>, what: &str) -> PyErr {
    pyo3::exceptions::PyTypeError::new_err(format!(
        "{} must be an exact built-in, got instance of {}",
        what,
        obj.get_type()
            .name()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| "?".to_string())
    ))
}

// 编译期参数读取（L5b：只读精确内置；非精确 → TypeError → CompilationError，不执行协议）。

pub fn compile_int(obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    exact_int(obj).ok_or_else(|| not_exact(obj, "int"))
}

pub fn compile_bool(obj: &Bound<'_, PyAny>) -> PyResult<bool> {
    exact_bool(obj).ok_or_else(|| not_exact(obj, "bool"))
}

pub fn compile_str(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    exact_str(obj)
        .map(|s| s.to_string())
        .ok_or_else(|| not_exact(obj, "str"))
}

pub fn compile_bytes(obj: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    exact_bytes(obj)
        .map(|b| b.into_owned())
        .ok_or_else(|| not_exact(obj, "bytes"))
}

pub fn compile_vec<T>(
    obj: &Bound<'_, PyAny>,
    item: fn(&Bound<'_, PyAny>) -> Option<T>,
) -> PyResult<Vec<T>> {
    let items = exact_seq(obj).ok_or_else(|| not_exact(obj, "list/tuple"))?;
    items
        .iter()
        .map(|it| item(it.bind(obj.py())).ok_or_else(|| not_exact(obj, "element")))
        .collect()
}

/// `type(obj) is int`（任意大小）。
pub fn is_exact_int(obj: &Bound<'_, PyAny>) -> bool {
    obj.get_type().is(&PyLong::type_object_bound(obj.py()))
}

/// 精确 int（任意大小）的受检读取：越界返回 `None`（调用方映射为自身的 DataMismatch）。
pub fn exact_int_as_i64(obj: &Bound<'_, PyAny>) -> Option<i64> {
    if !is_exact_int(obj) {
        return None;
    }
    obj.extract::<i64>().ok()
}

pub fn exact_int_as_u64(obj: &Bound<'_, PyAny>) -> Option<u64> {
    if !is_exact_int(obj) {
        return None;
    }
    obj.extract::<u64>().ok()
}

pub fn exact_int_as_i128(obj: &Bound<'_, PyAny>) -> Option<i128> {
    if !is_exact_int(obj) {
        return None;
    }
    obj.extract::<i128>().ok()
}

pub fn exact_int_as_u128(obj: &Bound<'_, PyAny>) -> Option<u128> {
    if !is_exact_int(obj) {
        return None;
    }
    obj.extract::<u128>().ok()
}

/// 沿类 MRO 的 `tp_dict` 查找类属性（**不**触发描述符 / `__getattribute__` / 元类）。
/// 用于编译期契约检查（`__slots__` / `__post_init__` / Adapter `_decode` 是否定义）：
/// 只读类型对象命名空间，零用户代码。
///
/// ABI 依赖：直接读 `PyTypeObject.tp_mro` / `tp_dict`（与 pyo3 自身 `PyType::mro()` 的
/// 非 limited 实现相同；项目非 abi3，同 `schema.rs` 读 `PyBytesObject` 的既有做法）。
pub fn type_dict_lookup<'a>(cls: &'a Bound<'a, PyType>, name: &str) -> Option<Bound<'a, PyAny>> {
    let py = cls.py();
    // SAFETY: cls.as_type_ptr() 是有效 PyTypeObject（pyo3 downcast 保证）；tp_mro 为类型
    // 存活期间有效的借用元组，tp_dict 为借用 dict；本函数内只读、不保存到返回后
    // （返回值对命中项 incref / to_owned）。
    unsafe {
        let tp = cls.as_type_ptr();
        let mro = (*tp).tp_mro;
        if mro.is_null() {
            return None;
        }
        let mro = Bound::from_borrowed_ptr(py, mro)
            .downcast_into::<PyTuple>()
            .ok()?;
        for base in mro.iter() {
            let Ok(base_ty) = base.downcast::<PyType>() else {
                continue;
            };
            let tp_dict = (*base_ty.as_type_ptr()).tp_dict;
            if tp_dict.is_null() {
                continue;
            }
            let dict_bound = Bound::from_borrowed_ptr(py, tp_dict);
            let d = dict_bound.downcast::<PyDict>().ok()?;
            if let Ok(Some(v)) = d.get_item(name) {
                return Some(v);
            }
        }
        None
    }
}

/// 精确 `str` → 借用。
pub fn exact_str<'a>(obj: &'a Bound<'a, PyAny>) -> Option<&'a Bound<'a, PyString>> {
    let py = obj.py();
    if obj.get_type().is(&PyString::type_object_bound(py)) {
        return obj.downcast::<PyString>().ok();
    }
    None
}

/// 精确 `bool`。
pub fn exact_bool(obj: &Bound<'_, PyAny>) -> Option<bool> {
    let py = obj.py();
    if !obj.get_type().is(&PyBool::type_object_bound(py)) {
        return None;
    }
    Some(obj.is_truthy().unwrap_or(false))
}

/// 精确 int 直接返回；否则 `normalize(Int)`（结果为精确 int）。
pub fn normalize_int_obj(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<Py<PyAny>, NormalizeError> {
    if exact_int(obj).is_some() {
        return Ok(obj.clone().unbind());
    }
    normalize(py, NormalizeKind::Int, obj, path)
}

/// `normalize_int_obj` 的 Option 形式：Mismatch（无 `__index__` / 结果非精确 int 或越界）
/// → `Ok(None)`；用户协议异常 → `Err`（已分类，不吞）。
pub fn normalize_int_or_none(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<Option<Py<PyAny>>, ConstructError> {
    match normalize_int_obj(py, obj, path) {
        Ok(v) => {
            if exact_int(v.bind(py)).is_some() {
                Ok(Some(v))
            } else {
                Ok(None)
            }
        }
        Err(NormalizeError::Mismatch(_)) => Ok(None),
        Err(NormalizeError::Classified(e)) => Err(e),
    }
}

/// `lookup_key` 的 Option 形式：Mismatch → `Ok(None)`；用户协议异常 → `Err`（已分类）。
pub fn lookup_key_or_none(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<Option<Py<PyAny>>, ConstructError> {
    match lookup_key(py, obj, path) {
        Ok(k) => Ok(Some(k)),
        Err(NormalizeError::Mismatch(_)) => Ok(None),
        Err(NormalizeError::Classified(e)) => Err(e),
    }
}

/// 查找键归一化：精确内置标量直接用；否则 `normalize(EnumValue)`（Enum 成员 /
/// int 子类 → 精确内置值）。Rust 不对非精确键调用 `__hash__` / `__eq__`。
pub fn lookup_key(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<Py<PyAny>, NormalizeError> {
    if is_exact_lookup_key(obj) {
        return Ok(obj.clone().unbind());
    }
    normalize(py, NormalizeKind::EnumValue, obj, path)
}

/// 精确内置 `dict` 的 C 级查找（键与表都已是精确内置；失败只能是内部不变量）。
pub fn dict_lookup(
    py: Python<'_>,
    table: &Py<PyDict>,
    key: &Bound<'_, PyAny>,
) -> Result<Option<Py<PyAny>>, ConstructError> {
    table
        .bind(py)
        .get_item(key)
        .map(|v| v.map(|b| b.unbind()))
        .map_err(invariant)
}

/// 两侧都是精确内置标量时的 C 级 `==`（不派发用户 `__eq__`）；否则 `None`。
pub fn exact_eq(py: Python<'_>, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> Option<bool> {
    if !is_exact_lookup_key(a) || !is_exact_lookup_key(b) {
        return None;
    }
    let _ = py;
    a.eq(b).ok()
}

/// 精确内置 `frozenset` / `set` 的成员校验（键已精确）。
pub fn collection_contains(
    _py: Python<'_>,
    set: &Bound<'_, PyAny>,
    key: &Bound<'_, PyAny>,
) -> Result<bool, ConstructError> {
    set.contains(key).map_err(invariant)
}

/// 真值：精确内置标量走 C 级 `__bool__`（int/str/bytes/None 等内置实现）；非精确值
/// 经 `normalize(Bool)`（`to_bool`：Python 内 `bool(v)`，用户 `__bool__` / `__len__`
/// 异常原样传播；类型不支持 → Mismatch）。
pub fn exact_truthy(
    py: Python<'_>,
    v: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<bool, NormalizeError> {
    if is_exact_lookup_key(v) {
        return v
            .is_truthy()
            .map_err(|e| NormalizeError::Classified(invariant(e)));
    }
    let n = normalize(py, NormalizeKind::Bool, v, path)?;
    n.bind(py)
        .is_truthy()
        .map_err(|e| NormalizeError::Classified(invariant(e)))
}

// ---------------------------------------------------------------------------
// normalize 门
// ---------------------------------------------------------------------------

/// cargo 单元测试环境未安装包：把工作树 `python/` 加入 `sys.path`，使
/// `neoconstruct._normalize` 可导入（仅测试构建；发布扩展随包安装，不需要）。
#[cfg(test)]
fn ensure_package_importable(py: Python<'_>) {
    static ONCE: GILOnceCell<()> = GILOnceCell::new();
    ONCE.get_or_init(py, || {
        if py.import_bound("neoconstruct._normalize").is_err() {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("python");
            let _ = py.run_bound(
                "import sys; sys.path.insert(0, __dir__)",
                None,
                Some(&pyo3::types::PyDict::new_bound(py)),
            );
            let _ = std::fs::canonicalize(dir).map(|d| {
                let _ = py.run_bound(
                    &format!("import sys; sys.path.insert(0, {:?})", d),
                    None,
                    None,
                );
            });
        }
    });
}

#[cfg(not(test))]
fn ensure_package_importable(_py: Python<'_>) {}

static MISMATCH_CLASS: GILOnceCell<Option<Py<PyType>>> = GILOnceCell::new();

/// `neoconstruct._normalize.Mismatch` 类（不可导入时为 `None`：此时无法区分哨兵，
/// 归一化器的异常一律按已分类错误传播——绝不 panic）。
fn mismatch_class(py: Python<'_>) -> Option<Py<PyType>> {
    MISMATCH_CLASS
        .get_or_init(py, || {
            py.import_bound("neoconstruct._normalize")
                .ok()
                .and_then(|m| m.getattr("Mismatch").ok())
                .and_then(|c| c.extract::<Py<PyType>>().ok())
        })
        .as_ref()
        .map(|c| c.clone_ref(py))
}

/// L7 ② `normalize` 门：调用 `neoconstruct._normalize.<fn>(obj)`。
///
/// 调用经 `call_user_with(CallSite::ValueNormalize)`：归一化器抛出的一切异常先按
/// Host / Control / User 分类；若为 `User` 且原因是 `Mismatch` 哨兵，则改报
/// [`NormalizeError::Mismatch`]（类型不支持，不是用户错误）。
pub fn normalize(
    py: Python<'_>,
    kind: NormalizeKind,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<Py<PyAny>, NormalizeError> {
    ensure_package_importable(py);
    let result = call_user_with(
        py,
        CallSite::ValueNormalize,
        path,
        || {
            py.import_bound("neoconstruct._normalize")?
                .getattr(kind.fn_name())?
                .call1((obj,))
                .map(|v| v.unbind())
        },
        |e, p| ConstructError::Generic {
            message: format!("normalizing value to {} failed: {}", kind.contract(), e),
            path: p.to_string(),
        },
    );
    match result {
        Ok(v) => Ok(v),
        Err(ConstructError::User { cause, .. }) if mismatch_reason(&cause, py).is_some() => Err(
            NormalizeError::Mismatch(mismatch_reason(&cause, py).unwrap_or_default()),
        ),
        Err(e) => Err(NormalizeError::Classified(e)),
    }
}

/// 若 `cause` 是归一化器的 `Mismatch` 哨兵，返回其 `reason` 文本。
fn mismatch_reason(cause: &PyErr, py: Python<'_>) -> Option<String> {
    let mismatch_cls = mismatch_class(py)?;
    if !cause.is_instance_bound(py, mismatch_cls.bind(py)) {
        return None;
    }
    Some(
        cause
            .value_bound(py)
            .getattr("reason")
            .ok()
            .and_then(|r| r.extract::<String>().ok())
            .unwrap_or_default(),
    )
}

/// 诊断 `repr`（经 ② 门，`safe_repr`）：失败即错误（Host / Control / User），不吞。
pub fn repr_user(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<String, ConstructError> {
    // 包不可导入（如未安装包的 cargo 单元测试环境）：Rust 不得自行 repr，退化为类型名。
    ensure_package_importable(py);
    if py.import_bound("neoconstruct._normalize").is_err() {
        return Ok(obj
            .get_type()
            .name()
            .map(|n| format!("<{n}>"))
            .unwrap_or_else(|_| "<unknown>".to_string()));
    }
    match normalize(py, NormalizeKind::Repr, obj, path) {
        Ok(v) => v
            .bind(py)
            .extract::<String>()
            .map_err(|_| ConstructError::Generic {
                message: "safe_repr returned a non-str".to_string(),
                path: path.to_string(),
            }),
        Err(NormalizeError::Mismatch(_)) => Err(ConstructError::Generic {
            message: "safe_repr raised Mismatch".to_string(),
            path: path.to_string(),
        }),
        Err(NormalizeError::Classified(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_int_detects_builtin_int() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let obj = py.eval_bound("-1", None, None).unwrap();
            assert!(obj.get_type().is(&PyLong::type_object_bound(py)));
            assert_eq!(exact_int(&obj), Some(-1));
        });
    }
}
