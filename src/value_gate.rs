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
    PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyFrozenSet, PyList, PyLong, PyMemoryView,
    PyModule, PySet, PyString, PyTuple, PyType,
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
    if !is_exact_int(obj) {
        return None;
    }
    // 精确 int 的 extract::<i64> = PyLong_AsLongLong（C 级，失败即越界）。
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
    // C 级精确类型检查（Py*_CheckExact 只比对 tp_type 指针）：热路径（Enum/Mapping
    // parse 每字段一次）避免 `get_type()` 构造 Bound 与 5 次 `type_object_bound` 查找。
    // bool 是 int 子类但 PyLong_CheckExact 为假，单独列出；None 用指针比较。
    let p = obj.as_ptr();
    unsafe {
        (pyo3::ffi::PyLong_CheckExact(p) != 0)
            || (pyo3::ffi::PyBool_Check(p) != 0)
            || (pyo3::ffi::PyFloat_CheckExact(p) != 0)
            || (pyo3::ffi::PyUnicode_CheckExact(p) != 0)
            || (pyo3::ffi::PyBytes_CheckExact(p) != 0)
            || p == pyo3::ffi::Py_None()
    }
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

/// `type(obj) is int`（任意大小）：`PyLong_CheckExact` 是一次指针比较（C 宏，
/// 不执行任何 Python 代码），比 `get_type().is(type_object)` 少一次 type 对象绑定。
pub fn is_exact_int(obj: &Bound<'_, PyAny>) -> bool {
    // SAFETY: obj.as_ptr() 是有效 PyObject（pyo3 Bound 守护）；PyLong_CheckExact 只读
    // tp 指针并与 PyLong_Type 比较，不修改引用计数、不调用解释器。
    unsafe { pyo3::ffi::PyLong_CheckExact(obj.as_ptr()) != 0 }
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

/// 导入 `neoconstruct._normalize`（cargo 单元测试环境按文件路径加载叶子模块）。导入与
/// 句柄缓存的初始化在同一次 `GILOnceCell::get_or_init` 内完成，避免并发线程缓存 `None`。
fn import_normalize_module(py: Python<'_>) -> Option<Bound<'_, PyModule>> {
    if let Ok(m) = py.import_bound("neoconstruct._normalize") {
        return Some(m);
    }
    // 包不可导入（cargo 单元测试环境：包 __init__ 需要未安装的扩展模块）：
    // `_normalize.py` 是只依赖标准库的叶子模块，直接按文件路径加载，不经过包 __init__。
    #[cfg(test)]
    {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("python");
        if let Ok(d) = std::fs::canonicalize(dir) {
            let path = d.join("neoconstruct").join("_normalize.py");
            let Ok(path_str) = path.into_os_string().into_string() else {
                return None;
            };
            let code = "import importlib.util as _u, sys as _s\n\
                       _spec = _u.spec_from_file_location('neoconstruct._normalize', _path)\n\
                       _m = _u.module_from_spec(_spec)\n\
                       _spec.loader.exec_module(_m)\n\
                       _s.modules['neoconstruct._normalize'] = _m";
            let locals = pyo3::types::PyDict::new_bound(py);
            let _ = locals.set_item("_path", path_str);
            if py.run_bound(code, None, Some(&locals)).is_ok() {
                if let Ok(Some(m)) = locals.get_item("_m") {
                    if let Ok(m) = m.downcast_into::<PyModule>() {
                        return Some(m);
                    }
                }
            }
        }
    }
    None
}

/// `neoconstruct._normalize` 的函数句柄缓存（BL-03a 性能：normalize 门每次只做
/// 一次 `call1`，不再 import + getattr）。
///
/// 一次性初始化（GILOnceCell，持 GIL 写入、读不变）；包不可导入时为 `None`
/// （cargo 单元测试环境：先尝试把工作树 `python/` 加入 `sys.path`，仍不可导入则所有
/// 归一化调用按“无法调用”处理——不会 panic）。
struct NormalizeHandles {
    /// 8 个契约函数（按 [`NormalizeKind`] 索引）。
    fns: [Py<PyAny>; 8],
    /// `Mismatch` 哨兵类。
    mismatch: Py<PyType>,
}

impl NormalizeHandles {
    fn index(kind: NormalizeKind) -> usize {
        match kind {
            NormalizeKind::Int => 0,
            NormalizeKind::Float => 1,
            NormalizeKind::Bytes => 2,
            NormalizeKind::Sequence => 3,
            NormalizeKind::Mapping => 4,
            NormalizeKind::EnumValue => 5,
            NormalizeKind::Bool => 6,
            NormalizeKind::Repr => 7,
        }
    }
}

static NORMALIZE: GILOnceCell<Option<NormalizeHandles>> = GILOnceCell::new();

/// 取句柄缓存（首次调用时导入一次并缓存）。
fn normalize_handles(py: Python<'_>) -> Option<&'static NormalizeHandles> {
    NORMALIZE
        .get_or_init(py, || {
            let module = import_normalize_module(py)?;
            let get = |kind: NormalizeKind| module.getattr(kind.fn_name()).ok().map(|f| f.unbind());
            let fns = [
                get(NormalizeKind::Int)?,
                get(NormalizeKind::Float)?,
                get(NormalizeKind::Bytes)?,
                get(NormalizeKind::Sequence)?,
                get(NormalizeKind::Mapping)?,
                get(NormalizeKind::EnumValue)?,
                get(NormalizeKind::Bool)?,
                get(NormalizeKind::Repr)?,
            ];
            let mismatch = module
                .getattr("Mismatch")
                .ok()?
                .extract::<Py<PyType>>()
                .ok()?;
            Some(NormalizeHandles { fns, mismatch })
        })
        .as_ref()
}

/// 精确内置类型枚举（`type(obj) is X`，一次指针比较；**不含子类**）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExactBuiltin {
    Int,
    Bool,
    Float,
    Str,
    Bytes,
    ByteArray,
    MemoryView,
    NoneType,
    List,
    Tuple,
    Dict,
    Set,
    FrozenSet,
}

/// 识别精确内置类型；子类 / 自定义类返回 `None`（不得在 Rust 侧探测其协议）。
fn exact_builtin(obj: &Bound<'_, PyAny>) -> Option<ExactBuiltin> {
    let py = obj.py();
    let ty = obj.get_type();
    macro_rules! chk {
        ($t:ty, $v:expr) => {
            if ty.is(&<$t as PyTypeInfo>::type_object_bound(py)) {
                return Some($v);
            }
        };
    }
    // bool 必须先于 int 检查（bool 是 int 子类，但 `type(True) is bool`，不是精确 int）。
    chk!(PyBool, ExactBuiltin::Bool);
    chk!(PyLong, ExactBuiltin::Int);
    chk!(PyFloat, ExactBuiltin::Float);
    chk!(PyString, ExactBuiltin::Str);
    chk!(PyBytes, ExactBuiltin::Bytes);
    chk!(PyByteArray, ExactBuiltin::ByteArray);
    chk!(PyMemoryView, ExactBuiltin::MemoryView);
    chk!(PyList, ExactBuiltin::List);
    chk!(PyTuple, ExactBuiltin::Tuple);
    chk!(PyDict, ExactBuiltin::Dict);
    chk!(PySet, ExactBuiltin::Set);
    chk!(PyFrozenSet, ExactBuiltin::FrozenSet);
    if obj.is_none() {
        return Some(ExactBuiltin::NoneType);
    }
    None
}

/// 负向精确内置快路径：按 `_normalize.py` 契约，该 kind 对此精确内置类型**必然**
/// 不支持时直接返回 Mismatch 原因文本（与 Python helper 逐字一致），不调用 helper。
///
/// 只对精确内置类型生效；子类 / 自定义对象一律返回 `None`（交给 Python 执行协议）。
/// 无法静态判定（例如 Bool 对任何对象都可 `bool(v)`）时返回 `None`。
fn exact_builtin_mismatch(kind: NormalizeKind, b: ExactBuiltin) -> Option<&'static str> {
    use ExactBuiltin::*;
    match (kind, b) {
        // Int：精确 int / bool（operator.index(True)=1）可成功；其它精确内置无 __index__。
        (NormalizeKind::Int, Int | Bool) => None,
        (NormalizeKind::Int, _) => Some("type defines no __index__ (use int(x) explicitly)"),
        // Float：精确 float / int（含 bool）可成功；其它精确内置既无 __float__ 也无 __index__。
        (NormalizeKind::Float, Float | Int | Bool) => None,
        (NormalizeKind::Float, _) => Some("type defines neither __float__ nor __index__ (use float(x) explicitly)"),
        // Bytes：精确 bytes/bytearray/memoryview 可成功；其它精确内置无 __bytes__/__buffer__/buffer。
        (NormalizeKind::Bytes, Bytes | ByteArray | MemoryView) => None,
        (NormalizeKind::Bytes, _) => Some("type defines no __bytes__/__buffer__ and exposes no buffer protocol"),
        // Sequence：精确 list/tuple 可成功；str/bytes/bytearray/memoryview/dict 被明确排除；其它无 __iter__。
        (NormalizeKind::Sequence, List | Tuple | Set | FrozenSet) => None,
        (NormalizeKind::Sequence, Str | Bytes | ByteArray | MemoryView | Dict) => {
            Some("str/bytes/dict (or subclasses) are not accepted as a value sequence (pass a list/tuple)")
        }
        (NormalizeKind::Sequence, _) => Some("type defines no __iter__ (pass a list/tuple)"),
        // Mapping：仅精确 dict 直接成功；其它精确内置不是 dict 亦无 keys/__getitem__。
        (NormalizeKind::Mapping, Dict) => None,
        (NormalizeKind::Mapping, _) => Some("type is not a dict and defines no keys/__getitem__ mapping protocol"),
        // EnumValue：精确标量原样返回；容器/集合不是标量也无 __index__。
        (NormalizeKind::EnumValue, Int | Bool | Float | Str | Bytes | NoneType) => None,
        (NormalizeKind::EnumValue, _) => Some("type is neither an exact builtin scalar, an Enum member, nor int-like"),
        // Bool：任何精确内置都可比 bool(v)；不做负向判定。
        (NormalizeKind::Bool, _) => None,
        // Repr：repr 对任何对象都有定义。
        (NormalizeKind::Repr, _) => None,
    }
}

/// L7 ② `normalize` 门：调用 `neoconstruct._normalize.<fn>(obj)`（句柄已缓存）。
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
    // 负向精确内置快路径：契约必然不支持 → 直接 Mismatch（不经 Python helper）。
    if let Some(reason) = exact_builtin(obj).and_then(|b| exact_builtin_mismatch(kind, b)) {
        return Err(NormalizeError::Mismatch(reason.to_string()));
    }
    let Some(handles) = normalize_handles(py) else {
        // 包不可导入：无法归一化。按类型不支持处理（DataMismatch），不 panic。
        return Err(NormalizeError::Mismatch(format!(
            "{} contract unavailable: neoconstruct._normalize not importable",
            kind.contract()
        )));
    };
    let func = handles.fns[NormalizeHandles::index(kind)].bind(py);
    let result = call_user_with(
        py,
        CallSite::ValueNormalize,
        path,
        || func.call1((obj,)).map(|v| v.unbind()),
        |e, p| ConstructError::Generic {
            message: format!("normalizing value to {} failed: {}", kind.contract(), e),
            path: p.to_string(),
        },
    );
    match result {
        Ok(v) => Ok(v),
        Err(ConstructError::User { site, cause, error }) => {
            // 仅在错误分支借用 Mismatch 类（成功路径无 clone_ref）；非 Mismatch 时原样
            // 重组同一 User 错误（message/cause 不变）。
            let mismatch = handles.mismatch.bind(py);
            if !cause.is_instance_bound(py, mismatch) {
                return Err(NormalizeError::Classified(ConstructError::User {
                    site,
                    cause,
                    error,
                }));
            }
            let reason = cause
                .value_bound(py)
                .getattr("reason")
                .ok()
                .and_then(|r| r.extract::<String>().ok())
                .unwrap_or_default();
            Err(NormalizeError::Mismatch(reason))
        }
        Err(e) => Err(NormalizeError::Classified(e)),
    }
}

/// 诊断 `repr`（经 ② 门，`safe_repr`）：失败即错误（Host / Control / User），不吞。
///
/// 快路径：**精确内置标量**（int/float/bool/str/bytes/bytearray/memoryview/NoneType）的
/// `repr` 是 C 级实现、无用户代码，直接在 L7 内 `repr()`；用户对象与子类仍经 Python
/// `safe_repr` 与分类。两种路径文本逐字一致（都是 `repr(value)`）。
pub fn repr_user(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    path: &Path,
) -> Result<String, ConstructError> {
    let scalar_repr = matches!(
        exact_builtin(obj),
        Some(ExactBuiltin::Int)
            | Some(ExactBuiltin::Bool)
            | Some(ExactBuiltin::Float)
            | Some(ExactBuiltin::Str)
            | Some(ExactBuiltin::Bytes)
            | Some(ExactBuiltin::ByteArray)
            | Some(ExactBuiltin::MemoryView)
            | Some(ExactBuiltin::NoneType)
    );
    if scalar_repr {
        // 精确内置标量：repr 通常为 C 实现且不会抛出；但**并非不可能失败**
        // （如 int 超过 sys.get_int_max_str_digits() 时 repr 合法抛 ValueError）。
        // 快路径失败不得当成 Invariant 吞掉：回退到 normalize(Repr) 的分类路径，
        // 由 Python safe_repr 重新触发同一异常并按 User / Host / Control 分类
        // （保留 path / __cause__ / call_site）。
        if let Ok(r) = obj.repr() {
            if let Ok(s) = r.extract::<String>() {
                return Ok(s);
            }
        }
    }
    // 包不可导入（如未安装包的 cargo 单元测试环境）：Rust 不得自行 repr，退化为类型名。
    if normalize_handles(py).is_none() {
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
