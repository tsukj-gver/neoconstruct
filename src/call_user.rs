//! L7 ①：显式回调端口与错误分类学（DEC-06 / DEC-09；FR-OWN-08/09/13）。
//!
//! ## 职责
//!
//! 1. **唯一显式回调边界** [`call_user_with`]：所有**用户或包有意提供的 callable**
//!    （A 类：Adapter `_decode`/`_encode`、`__post_init__`、Checksum hashfunc、
//!    NamedTuple factory、EnumInteger 构造、Hex/HexDump 显示类、Probe print、实例
//!    创建、Struct build 读实例属性）都经此处调用；节点不自行分类异常。
//! 2. **唯一错误分类表** [`ErrorCategory`]（DataMismatch / Program / Control /
//!    Host / User）：[`ConstructError::category`] 是分类的唯一来源；容错节点
//!    （Select / Peek / GreedyRange）只按类别决策——**只重试 DataMismatch**，
//!    Program / Control / Host / User 一律传播。
//! 3. **异常保真**：`ExplicitError` / `CancelParsing` 按 **isinstance/子类**识别
//!    （非精确类指针），原始异常保存在变体中并由 FFI 出口原样重新抛出；非
//!    `Exception` 的 `BaseException`（KeyboardInterrupt / SystemExit 等）原样
//!    直通（Host）；普通 `Exception` 包装为 [`ConstructError::User`]，保留原始
//!    异常为 `__cause__` 并标注 `call_site` / path。**不按消息文本分类。**
//!
//! ## 不在这里做的事（BL-03a 边界收缩）
//!
//! Rust **不识别、不执行任何隐式 Python 协议**（`__index__` / `__float__` /
//! `__buffer__` / `__iter__` / `__hash__` / `__eq__` / `__repr__` …）。L6 节点只对
//! 精确内置对象做 C 级转换/比较；非精确值交给 ② `normalize` 门
//! （[`crate::value_gate`]），门内调用包内纯 Python 模块 `neoconstruct._normalize`。
//! 静态门禁（`scripts/check_boundary.py`）：`src/nodes/**`、`src/compile.rs` 不得出现
//! `extract` / `repr` / `iter` / `contains` / `get_item` / `PyBuffer` / `RichCompare` /
//! `getattr`（`src/value_gate.rs` 与本文件除外）；`From<PyErr> for ConstructError` 不得
//! 存在；不得出现协议名字符串探测。
//!
//! ## 分类表（唯一来源）
//!
//! | ConstructError 变体 | 类别 | Select/Peek/GreedyRange 行为 |
//! |---------------------|------|-------------------------------|
//! | `Host` | Host | 原样传播，不吞不重试 |
//! | `Explicit` / `CancelParsing` | Control | 原样传播（CancelParsing 由 parse 顶层转 None） |
//! | `User` | User | 传播（不重试） |
//! | `Compilation` / `UnresolvedReference` / `Invariant` / `Expr*` / `IndexField` / `Sizeof` | Program | 传播 |
//! | 其余（Stream / FormatField / FieldLength / Const / Check / Checksum / Terminated / Integer / Padding / Range / Repeat / String / Mapping / Validation / Union / Rotation / NamedTuple / Select / BitField / BuildValueMissing / StopField / `Generic`） | DataMismatch | 回滚并重试 / 返回空；记入候选链 |
//!
//! `Generic` 归 DataMismatch（**兼容兜底，暂留**）：主要是节点对用户数据做类型提取
//! 失败的兜底；真正的内部不变量破坏使用 `Expr*` / `Invariant` 等 Program 类变体。

use crate::error::{control_error, control_kind_of, is_host_exception, ConstructError};
use crate::path::Path;
use pyo3::prelude::*;

/// 回调点标识（[`ConstructError::User`] 的 `site`，映射为 Python 侧 `call_site` 属性）。
/// 只影响包装上下文/诊断，**不改变分类语义**。
///
/// 与 `python/neoconstruct/_errors.py` 的 `CALLBACK_CALL_SITES | VALUE_CALL_SITES` 一一对应
/// （taxonomy 测试断言两表相等）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallSite {
    // --- A 类：显式回调 ---
    /// Adapter `_decode(obj, context, path)`（parse 方向）。
    AdapterDecode,
    /// Adapter `_encode(obj, context, path)`（build 方向）。
    AdapterEncode,
    /// StructMixin 子类 `__post_init__()`。
    PostInit,
    /// Checksum 的 Python callable hashfunc。
    Hashfunc,
    /// NamedTuple factory（`factory(**kwargs)` / `factory(*items)`）。
    NamedTupleFactory,
    /// EnumInteger fallback 构造（`EnumInteger(obj)`）。
    EnumInteger,
    /// Hex / HexDump 显示类构造与 `fmtstr` 写入。
    HexDisplay,
    /// Struct build 读取实例属性（用户 property / `__getattribute__`）。
    AttributeRead,
    /// Probe 的 `print` 输出。
    ProbePrint,
    /// Struct parse 创建实例（用户类 `__new__` / `__init_subclass__` 等）。
    InstanceCreate,
    // --- B 类：隐式协议的唯一入口 ---
    /// L7 ② `normalize` 门：调用 `neoconstruct._normalize` 归一化非精确内置值
    /// （协议代码在 Python 内执行）。
    ValueNormalize,
}

impl CallSite {
    /// 回调点标识的稳定字符串（Python 侧 `call_site` 属性值）。
    pub fn as_str(&self) -> &'static str {
        match self {
            CallSite::AdapterDecode => "adapter_decode",
            CallSite::AdapterEncode => "adapter_encode",
            CallSite::PostInit => "post_init",
            CallSite::Hashfunc => "hashfunc",
            CallSite::NamedTupleFactory => "namedtuple_factory",
            CallSite::EnumInteger => "enum_integer",
            CallSite::HexDisplay => "hex_display",
            CallSite::AttributeRead => "attribute_read",
            CallSite::ProbePrint => "probe_print",
            CallSite::InstanceCreate => "instance_create",
            CallSite::ValueNormalize => "value_normalize",
        }
    }

    /// 全部回调点（taxonomy 测试与 `_errors.py` 的 `CALL_SITES` 对账）。
    pub fn all() -> &'static [CallSite] {
        &[
            CallSite::AdapterDecode,
            CallSite::AdapterEncode,
            CallSite::PostInit,
            CallSite::Hashfunc,
            CallSite::NamedTupleFactory,
            CallSite::EnumInteger,
            CallSite::HexDisplay,
            CallSite::AttributeRead,
            CallSite::ProbePrint,
            CallSite::InstanceCreate,
            CallSite::ValueNormalize,
        ]
    }
}

impl std::fmt::Display for CallSite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
/// 错误分类学（DEC-09 唯一分类表；见模块级文档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCategory {
    /// 候选输入与候选构造器不匹配的数据校验失败：唯一允许重试/返回空的类别。
    DataMismatch,
    /// 编译、未解析引用、表达式不变量破坏、内部程序错误：不重试、不吞。
    Program,
    /// `ExplicitError` / `CancelParsing` 及用户子类：不重试、不吞，原样传播。
    Control,
    /// `KeyboardInterrupt` / `SystemExit` 等非 `Exception` 的 `BaseException`：
    /// 原样直通，不包装、不吞、不重试。
    Host,
    /// 回调中抛出的普通 `Exception`：包装后不参与候选重试，传播。
    User,
}

impl std::fmt::Display for ErrorCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl ErrorCategory {
    /// 类别的稳定字符串（Python 侧候选链 `category` 属性值）。
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCategory::DataMismatch => "data_mismatch",
            ErrorCategory::Program => "program",
            ErrorCategory::Control => "control",
            ErrorCategory::Host => "host",
            ErrorCategory::User => "user",
        }
    }
}

impl ConstructError {
    /// 错误类别（唯一分类表，DEC-09）。
    ///
    /// 节点（Select / Peek / GreedyRange 等）只能按此类别决策容错策略，
    /// 不得按消息文本或局部异常类型猜测。
    pub fn category(&self) -> ErrorCategory {
        match self {
            ConstructError::Host(_) => ErrorCategory::Host,
            ConstructError::Explicit { .. } | ConstructError::CancelParsing { .. } => {
                ErrorCategory::Control
            }
            ConstructError::User { .. } => ErrorCategory::User,
            ConstructError::Compilation { .. }
            | ConstructError::UnresolvedReference { .. }
            | ConstructError::ExprType { .. }
            | ConstructError::ExprFieldMissing { .. }
            | ConstructError::ExprContext { .. }
            | ConstructError::ExprDivByZero { .. }
            | ConstructError::ExprOverflow { .. }
            | ConstructError::ExprStackUnderflow { .. }
            | ConstructError::IndexField { .. }
            | ConstructError::Sizeof { .. }
            | ConstructError::Invariant { .. } => ErrorCategory::Program,
            ConstructError::Stream { .. }
            | ConstructError::FormatField { .. }
            | ConstructError::FieldLength { .. }
            | ConstructError::Generic { .. }
            | ConstructError::BuildValueMissing { .. }
            | ConstructError::BitField { .. }
            | ConstructError::Integer { .. }
            | ConstructError::Padding { .. }
            | ConstructError::Range { .. }
            | ConstructError::Repeat { .. }
            | ConstructError::StopField { .. }
            | ConstructError::String { .. }
            | ConstructError::Select { .. }
            | ConstructError::Const { .. }
            | ConstructError::Check { .. }
            | ConstructError::Checksum { .. }
            | ConstructError::Terminated { .. }
            | ConstructError::Mapping { .. }
            | ConstructError::Validation { .. }
            | ConstructError::Union { .. }
            | ConstructError::Rotation { .. }
            | ConstructError::NamedTuple { .. } => ErrorCategory::DataMismatch,
        }
    }

    /// 是否为用户控制流取消（`CancelParsing` 及其子类）。仅 parse 顶层使用：
    /// 返回 `None`；build 顶层不转 None（DEC-06 / FR-OWN-09）。
    pub fn is_cancel_parsing(&self) -> bool {
        matches!(self, ConstructError::CancelParsing { .. })
    }
}

/// 经唯一用户回调边界调用一次用户 Python 代码，普通异常由 `wrap` 包装。
///
/// 分类顺序（唯一分类表）：
/// 1. 非 `Exception` 的 `BaseException` → [`ConstructError::Host`]（原样直通）；
/// 2. `isinstance(e, ExplicitError)` / `isinstance(e, CancelParsing)`（含子类）
///    → [`ConstructError::Explicit`] / [`ConstructError::CancelParsing`]（保真）；
/// 3. 其余 `Exception` → [`ConstructError::User { site, cause: e, error: wrap(&e, path) }]`。
///
/// `wrap` 只决定节点结构化包装（Python 类/消息/path），**不能改变类别**——
/// `User` 恒为 [`ErrorCategory::User`]，不参与候选重试。
pub fn call_user_with<T>(
    py: Python<'_>,
    site: CallSite,
    path: &Path,
    f: impl FnOnce() -> PyResult<T>,
    wrap: impl FnOnce(&PyErr, &Path) -> ConstructError,
) -> Result<T, ConstructError> {
    match f() {
        Ok(value) => Ok(value),
        Err(e) => Err(classify_user_exception(e, py, site, path, wrap)),
    }
}

/// 表达式求值错误的 path 重建（Expr* 为 Program 类：保留变体，只插入 path 段）。
///
/// 替代历史上把 `Expr*` 包成 `Generic`（降级为 DataMismatch、被 Select/Peek/
/// GreedyRange 重试或吞掉）的写法。
pub fn expr_err(segment: &'static str) -> impl FnOnce(ConstructError) -> ConstructError {
    move |mut e| {
        e.push_path_segment(segment);
        e
    }
}

/// 节点把 inner 的 DataMismatch 类失败折叠为自身结构化错误时使用：仅 DataMismatch
/// 经 `wrap` 转换，Program / Control / Host / User 原样返回（类别不得被覆盖）。
pub fn preserve_non_mismatch(
    e: ConstructError,
    wrap: impl FnOnce(ConstructError) -> ConstructError,
) -> ConstructError {
    match e.category() {
        ErrorCategory::DataMismatch => wrap(e),
        _ => e,
    }
}

/// 原对象直通（Control / Host）时补齐 `path` 诊断（S2）。
///
/// 直通异常由 FFI 出口原样重新抛出——对象身份、类型与 traceback 不变。若用户异常
/// 实例尚无 `path`（或为 None），把回调点路径写到实例的 `path` 属性，使
/// `except CancelParsing as e: e.path` 可定位；已有显式 path 不覆盖。属性写入失败
/// （如 C 级异常拒绝 setattr）静默忽略——错误路径不得 panic。
fn ensure_path_attr(e: &PyErr, py: Python<'_>, path: &str) {
    let value = e.value_bound(py);
    let existing = value.getattr("path").ok().filter(|p| !p.is_none());
    if existing.is_none() {
        let _ = value.setattr("path", path);
        // 标记为内核自动补齐（私有属性）：上层 lazy path 重建时可随之更新，
        // 用户显式提供的 path 不带此标记、永不覆盖。
        let _ = value.setattr("_neoconstruct_path_auto", true);
    }
}

/// 直通异常随上层 lazy path 重建而更新 `path`（S2）。
///
/// 仅当 `path` 是内核自动补齐的（带 `_neoconstruct_path_auto` 标记）才改写为
/// `new_path`；对象身份、类型与 traceback 不变。
pub(crate) fn sync_passthrough_path_with(original: &PyErr, rebuild: impl Fn(&str) -> String) {
    Python::with_gil(|py| {
        let value = original.value_bound(py);
        let is_auto = value
            .getattr("_neoconstruct_path_auto")
            .map(|m| m.is_truthy().unwrap_or(false))
            .unwrap_or(false);
        if !is_auto {
            return;
        }
        let current = value
            .getattr("path")
            .ok()
            .and_then(|p| p.extract::<String>().ok())
            .unwrap_or_default();
        let _ = value.setattr("path", rebuild(&current));
    });
}

/// 用户回调异常的唯一分类实现（见 [`call_user_with`]）。
fn classify_user_exception(
    e: PyErr,
    py: Python<'_>,
    site: CallSite,
    path: &Path,
    wrap: impl FnOnce(&PyErr, &Path) -> ConstructError,
) -> ConstructError {
    if is_host_exception(&e, py) {
        ensure_path_attr(&e, py, &path.to_string());
        return ConstructError::Host(e);
    }
    if let Some(kind) = control_kind_of(&e, py) {
        ensure_path_attr(&e, py, &path.to_string());
        return control_error(kind, e, &path.to_string(), py);
    }
    let error = wrap(&e, path);
    ConstructError::User {
        site,
        cause: e,
        error: Box::new(error),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// 分类表：Program 类变体。
    #[test]
    fn category_program_variants() {
        assert_eq!(
            ConstructError::Compilation {
                message: "x".into()
            }
            .category(),
            ErrorCategory::Program
        );
        assert_eq!(
            ConstructError::UnresolvedReference {
                message: "x".into()
            }
            .category(),
            ErrorCategory::Program
        );
        assert_eq!(
            ConstructError::ExprFieldMissing {
                field: "n".into(),
                path: String::new()
            }
            .category(),
            ErrorCategory::Program
        );
        assert_eq!(
            ConstructError::IndexField {
                message: "x".into(),
                path: String::new()
            }
            .category(),
            ErrorCategory::Program
        );
    }

    /// 分类表：DataMismatch 类变体（候选不匹配）。
    #[test]
    fn category_data_mismatch_variants() {
        let dm = |e: ConstructError| assert_eq!(e.category(), ErrorCategory::DataMismatch);
        dm(ConstructError::Stream {
            message: "x".into(),
            path: String::new(),
        });
        dm(ConstructError::FormatField {
            message: "x".into(),
            path: String::new(),
        });
        dm(ConstructError::Const {
            message: "x".into(),
            path: String::new(),
        });
        dm(ConstructError::Checksum {
            message: "x".into(),
            path: String::new(),
        });
        dm(ConstructError::Mapping {
            message: "x".into(),
            path: String::new(),
        });
        dm(ConstructError::Select {
            message: "x".into(),
            path: String::new(),
            candidates: Vec::new(),
        });
        dm(ConstructError::Generic {
            message: "x".into(),
            path: String::new(),
        });
        dm(ConstructError::BuildValueMissing {
            field: "f".into(),
            path: String::new(),
        });
        dm(ConstructError::StopField {
            path: String::new(),
        });
    }

    /// 分类表：User 包装恒为 User（即使包装错误本身是 DataMismatch 类变体）。
    #[test]
    fn category_user_wrapper_is_user() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let cause = pyo3::exceptions::PyValueError::new_err("boom");
            let inner = ConstructError::Checksum {
                message: "Python hashfunc raised: boom".into(),
                path: "root.crc".into(),
            };
            let err = ConstructError::User {
                site: CallSite::Hashfunc,
                cause,
                error: Box::new(inner),
            };
            assert_eq!(err.category(), ErrorCategory::User);
            // 消息/path 透传自节点结构化包装错误。
            assert_eq!(err.message(), Some("Python hashfunc raised: boom"));
            assert_eq!(err.path(), Some("root.crc"));
            assert_eq!(err.kind_str(), "User");
            // path 重建写入包装错误（segment 插入 root 之后）。
            let mut err = err;
            err.push_path_segment("outer");
            assert_eq!(err.path(), Some("root.outer.crc"));
            // call_site 字符串稳定。
            assert_eq!(CallSite::Hashfunc.as_str(), "hashfunc");
            let _ = py;
        });
    }

    /// Host 直通：类别 Host，无 path，push_path 为 no-op。
    #[test]
    fn category_host_variant() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let cause = pyo3::exceptions::PyKeyboardInterrupt::new_err(());
            let mut err = ConstructError::Host(cause);
            assert_eq!(err.category(), ErrorCategory::Host);
            assert_eq!(err.path(), None);
            err.push_path_segment("x");
            assert_eq!(err.path(), None);
            let _ = py;
        });
    }
}
