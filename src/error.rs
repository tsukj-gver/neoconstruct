//! 层/职责：共享错误契约 + L7 —— `ConstructError`（各层共享）/ 异常类缓存与 `PyErr` 映射（L7）。
//! neoconstruct 内部统一错误类型，以及向 pyo3 `PyErr` 的转换。
//!
//! ## 错误流转
//!
//! ```text
//! 节点方法签名:  fn parse(...) -> Result<T, ConstructError>     ← Rust 内部用结构化错误
//!                               ↓ impl From<ConstructError> for PyErr
//! FFI 入口签名:  fn _parse_raw(...) -> PyResult<Py<PyAny>>     ← 入口处转为 PyErr
//!                               ↓ pyo3 自动抛出
//! Python 侧:    except StreamError as e: ...                    ← 用户捕获 Python 异常
//! ```
//!
//! ## 异常类映射
//!
//! Python 异常类定义在 `neoconstruct._errors`（纯 Python 单一定义），Rust 侧在模块
//! 初始化时（[`crate::_neoconstruct_core`]）通过 [`init_exception_classes`] 缓存这些
//! 类的引用到全局 [`EXCEPTIONS`]。`From<ConstructError> for PyErr` 根据变体选择
//! 对应的 Python 异常类，确保 `except StreamError` 等能精确捕获。
//!
//! 缓存未初始化时（如单元测试中未走过模块初始化），`From` 回退到 `PyValueError`，
//! 携带 `full_message()` 输出——保证错误信息不丢失，仅类型降级。

// pyo3 0.22 的 #[pymethods] 宏展开返回 PyResult<T> 的包装代码时，会生成
// `PyErr.into()` 形式的冗余转换，触发 clippy::useless_conversion（宏的已知行为，
// 同 schema.rs）；在此模块级别抑制。
#![allow(clippy::useless_conversion)]

use pyo3::exceptions::PyValueError;
use pyo3::ffi;
// SAFETY 用途：c_str! 宏将 &str 字面量编译期转为 &CStr（CPython C API 需要 *const c_char）。
use pyo3::ffi::c_str;
use pyo3::prelude::*;
use pyo3::sync::GILOnceCell;
use pyo3::types::{PyAny, PyModule, PyString, PyTuple, PyType};

// L7 唯一分类学与回调点标识（CallSite / ErrorCategory 定义在 call_user.rs，
// error.rs 与 call_user.rs 互为同 crate 内的循环引用，Rust 允许）。
use crate::call_user::CallSite;

/// neoconstruct 内部统一错误类型，携带结构化信息。
///
/// 每个变体的字段：
/// - `message`：人类可读的错误描述。
/// - `path`：错误发生的路径（如 `"root.header.flags"`），用于追踪嵌套结构中的出错字段。
///
/// `Compilation` 与 `UnresolvedReference` 不携带 `path`，因为它们发生在编译阶段，
/// 此时执行树尚未进入运行时路径追踪。
#[derive(Debug, thiserror::Error)]
pub enum ConstructError {
    /// 流错误：字节不足、流读/写失败等。
    ///
    /// 对应 Python construct 的 `StreamError`。
    #[error("stream error: {message} at {path}")]
    Stream {
        /// 错误详情（如 "stream read less than specified amount, expected 4, found 2"）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 格式字段错误：整数/浮点解析或构建失败。
    ///
    /// 对应 Python construct 的 `FormatFieldError`。
    #[error("format field error: {message} at {path}")]
    FormatField {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 字段长度错误：`Bytes(n)` 的实际数据长度不匹配等。
    ///
    /// 对应 Python construct 中 `stream_write` 触发的长度不匹配错误。
    #[error("field length error: {message} at {path}")]
    FieldLength {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 大小计算错误：节点无静态尺寸（元素数量运行时未知）或依赖动态值。
    ///
    /// 对应 Python 的 `SizeofError`。
    ///
    /// 触发场景（内核 sizeof 路径）：
    /// - `RepeatUntilNode::sizeof`：元素数量由终止表达式运行时决定，无静态尺寸
    /// - `AlignedNode::sizeof`：modulus 非编译期常量，无法静态计算
    ///
    /// 用户面 sizeof API 尚未提供；当前该变体由内核 sizeof
    /// 失败路径产生，保证错误分类学与 Python 侧 `SizeofError` 类接线一致。
    #[error("sizeof error: {message} at {path}")]
    Sizeof {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 编译错误：schema 编译失败（未知描述符、字段重复等）。
    ///
    /// 对应 Python construct 在类创建阶段触发的错误。
    #[error("compilation error: {message}")]
    Compilation {
        /// 错误详情。
        message: String,
    },

    /// 未解析的类型引用：前向引用未在运行时解析成功。
    ///
    /// 对应 Python construct 中 `_construct_compiled` 为 `None` 的场景。
    #[error("unresolved type reference: {message}")]
    UnresolvedReference {
        /// 错误详情。
        message: String,
    },

    /// 通用错误：其他无法归类的错误。
    #[error("{message} at {path}")]
    Generic {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// build 时字段缺值：Instance 字段的实例值为 None，或实例无该属性
    /// （AttributeError ≡ 缺值，缺值统一语义）。
    ///
    /// 触发场景：构造实例时未提供该字段值（且无框架派生默认值），错误
    /// 时机后移到 build（值使用点）而非实例化——携带字段名与指引。
    #[error("field value missing: no value was provided for field '{field}' when constructing the instance (provide the field value or set an explicit default) at {path}")]
    BuildValueMissing {
        /// 缺值的字段名。
        field: String,
        /// 错误发生的路径。
        path: String,
    },

    // --- 表达式求值错误 ---
    // 所有 Expr* 变体携带 `path` 字段，支持 `push_path_segment`
    // 重建路径，与 Stream/FormatField/Generic 等变体行为一致。
    /// 表达式求值：字段值类型不匹配（期望 i64，实际为 str/bytes 等）。
    ///
    /// 触发场景：[`crate::expr::ExprOp::GetInt`] 从 context 取到的值无法 extract 为 `i64`。
    #[error("expression field {field:?} has wrong type, expected {expected} at {path}")]
    ExprType {
        /// 出错字段名。
        field: String,
        /// 期望的类型描述（如 `"integer (i64)"`）。
        expected: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 表达式求值：引用的字段不存在于 context 中。
    ///
    /// 触发场景：[`crate::expr::ExprOp::GetInt`] 取值时 `PyDict::get_item` 返回 `None`。
    /// 编译期应通过字段存在性检查避免，运行时触发属于内部错误。
    #[error("expression field {field:?} missing in context at {path}")]
    ExprFieldMissing {
        /// 缺失的字段名。
        field: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 表达式求值：context 为 placeholder（无 PyDict），无法求值。
    ///
    /// 触发场景：在 [`crate::context::Context::placeholder`] 上调用表达式求值。
    /// 理论上不会发生——有表达式的 Struct 使用 [`crate::context::Context::new_root`]，
    /// 而非 placeholder。
    #[error("expression context error: {message} at {path}")]
    ExprContext {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 表达式求值：除以零。
    ///
    /// 触发场景：[`crate::expr::ExprOp::FloorDiv`] 或 [`crate::expr::ExprOp::Mod`]
    /// 的除数（栈顶值）为 0。
    #[error("expression error: {message} at {path}")]
    ExprDivByZero {
        /// 错误详情（如 `"expression division by zero"`）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 表达式求值：算术/移位溢出（i64 边界）。
    ///
    /// 触发场景：[`crate::expr::ExprOp`] 的 `Add` / `Sub` / `Mul` / `Neg` /
    /// `FloorDiv`（`i64::MIN / -1`）/ `Shl`（值超界或移位量 ≥ 64）/ `Shr`
    /// （移位量 ≥ 64）数学结果超出 i64 表示范围。
    ///
    /// Python int 是任意精度永不溢出；静默回绕会产生符号翻转错值（协议
    /// 字段缩放/校验和计算最危险的缺陷形态），因此显式报错。消息统一含
    /// "overflow" 语义词。
    #[error("expression error: {message} at {path}")]
    ExprOverflow {
        /// 错误详情（统一含 "overflow" 语义词与操作数）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 表达式求值：栈下溢（指令序列不合法，编译期应保证不发生）。
    ///
    /// 触发场景：[`crate::expr::eval_expr_int`] 内 `pop2` 或 `pop` 时栈为空。
    /// 仅作为防御性错误，正常路径不应触发。
    #[error("expression stack underflow at {path}")]
    ExprStackUnderflow {
        /// 错误发生的路径。
        path: String,
    },

    /// bit 域对齐错误：`BitwiseNode` 结束时 bit 游标未回到入口值
    /// （消耗的 bit 数非 8 倍数），或 `BitwiseNode::sizeof` 的 inner sizeof 非 8 倍数。
    ///
    /// 对应 Python construct 的 `RestreamedBytesIO.close()` 缓冲清空校验
    /// （`lib/bitstream.py` L50-54）：Bitwise 的 Restreamed 用 decoderunit=1 byte /
    /// encoderunit=8 bits（`core.py` L1068），close() 检查 rbuffer/wbuffer 为空
    /// 等价于"消耗 bit 数为 8 倍数"。
    ///
    /// Python 无独立 `BitFieldError`，复用 `StreamError` 映射。
    #[error("bit field error: {message} at {path}")]
    BitField {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// bit 级整数错误：`BitsInteger` 节点的运行时错误（非整数输入、超出范围、
    /// length<=0、swapped+%8!=0 等）。
    ///
    /// 对应 Python construct 的 `IntegerError`（`core.py` L49、L1367/L1374/L1378/L1387）。
    ///
    /// BitsInteger 节点的运行时错误使用此变体，用户可通过 `except IntegerError`
    /// 精确捕获。
    #[error("integer error: {message} at {path}")]
    Integer {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 填充错误：`Padding` 字段的 pattern 非法（bit 域仅接受 `0x00` / `0x01`）等。
    ///
    /// 对应 Python construct 的 `PaddingError`（`core.py` L124、L4146）。
    ///
    /// `BitPaddingNode::new` 在编译期对非法 pattern 返回此错误，
    /// 比 Python 在 `bits2bytes` 阶段延迟 `KeyError` 更早暴露。
    /// 字节级 `PaddingNode` 的负长度等错误也归此类。
    #[error("padding error: {message} at {path}")]
    Padding {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    // --- Array 系列错误 ---
    /// Array count 无效（负数或与给定列表长度不符）。
    ///
    /// 对应 Python construct 的 `RangeError`（`core.py` L2528、L2541、L2543）。
    ///
    /// 触发场景：
    /// - Array count 表达式求值为负数
    /// - Array build 时 `len(obj) != count`
    /// - PrefixedArray countfield 解析得到负数
    #[error("range error: {message} at {path}")]
    Range {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// RepeatUntil build 时无元素满足终止表达式。
    ///
    /// 对应 Python construct 的 `RepeatError`（`core.py` L2700）。
    #[error("repeat error: {message} at {path}")]
    Repeat {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 早停信号（仅 `StopIfNode` 产生，`GreedyRangeNode` / `StructNode` 捕获）。
    ///
    /// 对应 Python construct 的 `StopFieldError`（`core.py` L4106）。
    ///
    /// 作为 `Result` 的哨兵变体而非 panic，保证 `Construct` trait 签名不变。
    /// 正常路径由 `GreedyRangeNode` 等捕获，不应到达 FFI 入口。
    #[error("stop field signal at {path}")]
    StopField {
        /// 错误发生的路径。
        path: String,
    },

    /// Index 节点读取 `_index` 时上下文未提供（理论上不发生——Array 都会设置）。
    ///
    /// 对应 Python construct 的 `IndexFieldError`。
    ///
    /// 当前设计 `IndexNode` 在 `_index` 为 `None` 时返回 `Py_None`（对齐 Python
    /// `context.get("_index", None)`），不主动触发此变体。保留供未来严格模式使用。
    #[error("index field error: {message} at {path}")]
    IndexField {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 字符串错误：编码/解码失败、非 Unicode 输入等。
    ///
    /// 对应 Python construct 的 `StringError`（core.py L54）。
    ///
    /// 使 String 系列构造器的字符串错误可被
    /// `except StringError` 精确捕获，与 Python construct 用户面对齐。
    ///
    /// 触发场景：
    /// - `Encoding::decode`：非法字节序列（如无效 UTF-8 字节）
    /// - `Encoding::encode`：输入非 `str` 类型（如 `bytes`）
    /// - ASCII 编码遇到非 ASCII 字符（>= 128）
    ///
    /// 编码名不合法（`Encoding::from_user_str` 编译期失败）归
    /// [`Compilation`](Self::Compilation)，原因：编码名在 `__init_subclass__`
    /// 时确定，属于配置错误而非数据错误。
    #[error("string error: {message} at {path}")]
    String {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 显式错误：用户主动抛出（对应 Python construct `ExplicitError`，core.py L89）。
    ///
    /// **不被 Select / Peek 吞掉**——直接向上传播。Python 中由 `Error` 构造器
    /// 或用户在 `_emitparse`/Adapter 回调中主动抛出。
    ///
    /// 触发场景：
    /// - Select 遍历 subcons 时，某 subcon 抛 Explicit → Select 直接传播（不尝试后续）
    /// - Peek 预读时，inner 抛 Explicit → Peek 直接传播（不返回 Py_None）
    ///
    /// # 保真（DEC-06）
    ///
    /// 变体由 L7 [`crate::call_user`]（唯一用户回调边界）按 **isinstance/子类** 语义
    /// 识别产生，`original` 保存用户抛出的原始 Python 异常（含 traceback 与用户子类
    /// 类型）。[`From<ConstructError> for PyErr`] 对该变体原样重新抛出 `original`，
    /// 因此 `except MyExplicitError`（用户子类）可精确捕获；`message`/`path` 仅供
    /// Rust 侧诊断。Rust 不主动构造该变体。
    #[error("explicit error: {message} at {path}")]
    Explicit {
        /// 错误详情（用户异常的 `message` 属性，缺失时为 Display 文本）。
        message: String,
        /// 错误发生的路径（用户异常携带的 path，缺失时为回调点 path）。
        path: String,
        /// 用户抛出的原始 Python 异常（原样重新抛出，保真含子类与 traceback）。
        original: PyErr,
    },

    /// Select 错误：所有 subcon 都未成功（对应 Python construct `SelectError`，core.py L109）。
    ///
    /// 触发场景：[`crate::nodes::select::SelectNode`] 的 `parse` / `build` 遍历全部
    /// subcons 后无成功者。
    ///
    /// 只携带 base message（`no subconstruct matched`）与 path，**不保留候选链**：
    /// 候选以 DataMismatch 失败即被丢弃重试；Program/Control/Host/User 类错误不会被
    /// Select 吞掉，直接传播（DEC-09 的分类重试语义不变）。
    #[error("select error: {message} at {path}")]
    Select {
        /// 错误详情（仅 base 消息，不含候选详情）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    // --- 校验类错误（Const / Check / Checksum / Terminated / CancelParsing）---
    /// 常量字段错误：parse 时 subcon 结果与期望值不符，或 build 时 obj 非 None/期望值。
    ///
    /// 对应 Python construct `ConstError`（core.py L74）。
    #[error("const error: {message} at {path}")]
    Const {
        /// 错误详情（含期望值与实际值的 repr）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 断言检查错误：Check 节点的表达式求值为假。
    ///
    /// 对应 Python construct `CheckError`（core.py L84）。
    #[error("check error: {message} at {path}")]
    Check {
        /// 错误详情（如 "check failed during parsing"）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 校验和错误：parse 时 hash 不匹配。
    ///
    /// 对应 Python construct `ChecksumError`（core.py L144）。
    #[error("checksum error: {message} at {path}")]
    Checksum {
        /// 错误详情（含 read / computed 的 hex 编码）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 终止符错误：Terminated 节点 parse 时 stream 未到 EOF。
    ///
    /// 对应 Python construct `TerminatedError`（core.py L129）。
    #[error("terminated error: {message} at {path}")]
    Terminated {
        /// 错误详情（如 "expected end of stream"）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 用户主动取消解析（对应 Python construct `CancelParsing`，core.py L149）。
    ///
    /// **仅由 Python 用户代码触发**——用户从 Adapter `_decode` / 自定义 Python
    /// 代码 `raise CancelParsing()`，跨 FFI 转为 ConstructError::CancelParsing。
    /// schema.rs parse 入口捕获后返回 Py_None（对齐 Python L418 `except: pass`）。
    ///
    /// # 触发场景限制
    ///
    /// neoconstruct 表达式系统不接 lambda，用户无法在 Computed 表达式
    /// 中 raise CancelParsing。**仅 Python 层用户代码可触发**：
    /// - 用户继承 Adapter 写 `_decode` 内 raise CancelParsing
    /// - 用户在 StructMixin 子类的 `__post_init__` 内 raise
    ///
    /// # 与 ExplicitError 的区别
    ///
    /// CancelParsing 被顶层 catch（schema.rs），parse 返回 None；
    /// ExplicitError 不被顶层 catch，正常向上传播为 ConstructError。
    ///
    /// # 保真（DEC-06）
    ///
    /// 由 L7 [`crate::call_user`] 按 isinstance/子类识别产生；`original` 保存用户
    /// 原始异常。build 顶层不转 None——经 [`From<ConstructError> for PyErr`] 原样
    /// 重新抛出（含用户子类类型与 traceback）。
    #[error("cancel parsing at {path}")]
    CancelParsing {
        /// 错误发生的路径（顶层 catch 后丢弃，对齐 Python `pass`）。
        path: String,
        /// 用户抛出的原始 Python 异常（原样重新抛出，保真含子类与 traceback）。
        original: PyErr,
    },

    // --- Mapping / Validation / Union / Rotation / NamedTuple 错误 ---
    /// 映射错误：Enum/FlagsEnum/Mapping 的 label↔value 查找失败。
    ///
    /// 对应 Python construct `MappingError`（core.py L102）。
    ///
    /// 触发场景：
    /// - Enum build 时 label 不在 encmapping（bool 边界由编译期处理）
    /// - FlagsEnum build 时未知 label
    /// - Mapping parse/build 时 key 不在映射（包含 TypeError → MappingError 转换）
    #[error("mapping error: {message} at {path}")]
    Mapping {
        /// 错误详情（含期望与实际值的 repr）。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 校验错误：OneOf/NoneOf 的值集合校验失败。
    ///
    /// 对应 Python construct `ValidationError`（core.py L125）。
    ///
    /// 触发场景：
    /// - OneOf parse/build 时 obj ∉ valids
    /// - NoneOf parse/build 时 obj ∈ invalids
    /// - Validator 子类的 _validate 返回 False
    #[error("validation error: {message} at {path}")]
    Validation {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// Union 错误：Union build 时无 subcon 匹配，或 parsefrom 解析失败。
    ///
    /// 对应 Python construct `UnionError`（core.py L130）。
    #[error("union error: {message} at {path}")]
    Union {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// 旋转错误：ProcessRotateLeft 的 group/amount 参数非法或数据长度不对齐。
    ///
    /// 对应 Python construct `RotationError`（core.py L138）。
    ///
    /// 触发场景：
    /// - group < 1
    /// - data.len() % group != 0
    #[error("rotation error: {message} at {path}")]
    Rotation {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    /// NamedTuple 错误：inner 非 Struct/Sequence/Array/GreedyRange，或字段提取失败。
    ///
    /// 对应 Python construct `NamedTupleError`（core.py L120）。
    #[error("namedtuple error: {message} at {path}")]
    NamedTuple {
        /// 错误详情。
        message: String,
        /// 错误发生的路径。
        path: String,
    },

    // --- L7 用户回调边界（DEC-06/09；见 crate::call_user）---
    /// 宿主异常：用户回调抛出的非 `Exception` 派生 `BaseException`
    /// （`KeyboardInterrupt` / `SystemExit` / `GeneratorExit` 等）。
    ///
    /// **原样直通**：不包装、不吞、不参与候选重试（Select/Peek/GreedyRange 一律
    /// 传播）；[`From<ConstructError> for PyErr`] 直接返回 `original`，保留 traceback。
    /// 该变体不属于 Python 侧任何 `ConstructError` 类别。
    #[error("{0}")]
    Host(
        /// 用户抛出的原始 Python 异常（原样重新抛出）。
        PyErr,
    ),

    /// 内部不变量破坏：节点对**精确内置对象 / 计划自建对象**的 C 级调用失败
    /// （BL-03a：取代 `From<PyErr> for ConstructError` 的隐式折叠）。
    ///
    /// Program 类：不是候选不匹配，`Select` / `Peek` / `GreedyRange` 不得重试/吞掉。
    /// 构造入口只有 [`crate::error::invariant`]；需要用户代码语义的路径必须显式经
    /// L7 ① `call_user_with` 或 ② `normalize` 门。
    #[error("internal invariant violated: {message}")]
    Invariant {
        /// 失败的 C 级调用与原始错误。
        message: String,
    },

    /// 用户回调普通异常：用户回调中抛出的、既非 `BaseException` 直通类、也非
    /// Explicit/Cancel 控制流类的 `Exception`（如 `ValueError`）。
    ///
    /// - `site`：回调点（[`CallSite`]），映射为 Python 侧 `call_site` 属性；
    /// - `cause`：用户原始异常，映射为 Python 侧 `__cause__`（`raise X from cause`）；
    /// - `error`：节点对该异常的结构化包装（决定 Python 异常类、消息与 path）。
    ///
    /// 类别恒为 [`ErrorCategory::User`]：**不参与候选重试**（DEC-09），即使包装
    /// 错误本身是 DataMismatch 类变体（如 ChecksumError/MappingError）。
    #[error("{error}")]
    User {
        /// 回调点。
        site: CallSite,
        /// 用户原始异常（保留为 `__cause__`）。
        cause: PyErr,
        /// 节点结构化包装错误（决定 Python 类/消息/path）。
        error: Box<ConstructError>,
    },
}

/// 在 `root` 之后插入路径文本（见 [`ConstructError::push_path_text`]）。
fn insert_after_root(path: &str, text: &str) -> String {
    if path.is_empty() || path == "root" {
        format!("root{}", text)
    } else if let Some(suffix) = path.strip_prefix("root") {
        // suffix 为 ""（"root"）或 ".x.y" / "[j]" / ".x[j].y" 等。
        format!("root{}{}", text, suffix)
    } else {
        // 非标准根，退化为追加（仅防御性，正常路径不触发）。
        format!("{}{}", path, text)
    }
}

impl ConstructError {
    /// 返回错误的简短消息（不含 path 前缀），若存在。
    ///
    /// 用于构造 Python 异常的 `message` 部分。返回 `Option`：
    /// - `Some(message)`：变体有单一 `message` 字段。
    /// - `None`：结构化变体（`ExprType` / `ExprFieldMissing` / `ExprStackUnderflow`），
    ///   无单一 message 字段，调用方应改用 `Display`（`to_string` / `full_message`）。
    pub fn message(&self) -> Option<&str> {
        match self {
            ConstructError::Stream { message, .. }
            | ConstructError::FormatField { message, .. }
            | ConstructError::FieldLength { message, .. }
            | ConstructError::Sizeof { message, .. }
            | ConstructError::Compilation { message }
            | ConstructError::UnresolvedReference { message }
            | ConstructError::Generic { message, .. }
            | ConstructError::ExprContext { message, .. }
            | ConstructError::ExprDivByZero { message, .. }
            | ConstructError::ExprOverflow { message, .. }
            | ConstructError::BitField { message, .. }
            | ConstructError::Integer { message, .. }
            | ConstructError::Padding { message, .. }
            | ConstructError::Range { message, .. }
            | ConstructError::Repeat { message, .. }
            | ConstructError::IndexField { message, .. }
            | ConstructError::String { message, .. }
            | ConstructError::Explicit { message, .. }
            | ConstructError::Select { message, .. }
            // 校验类（Const / Check / Checksum / Terminated）。
            | ConstructError::Const { message, .. }
            | ConstructError::Check { message, .. }
            | ConstructError::Checksum { message, .. }
            | ConstructError::Terminated { message, .. }
            // Mapping / Validation / Union / Rotation / NamedTuple。
            | ConstructError::Mapping { message, .. }
            | ConstructError::Validation { message, .. }
            | ConstructError::Union { message, .. }
            | ConstructError::Rotation { message, .. }
            | ConstructError::NamedTuple { message, .. } => Some(message),
            // 这些变体没有单一 message 字段，完整错误信息通过 to_string() / full_message() 获取。
            ConstructError::ExprType { .. }
            | ConstructError::ExprFieldMissing { .. }
            | ConstructError::ExprStackUnderflow { .. }
            | ConstructError::StopField { .. }
            | ConstructError::CancelParsing { .. }
            | ConstructError::BuildValueMissing { .. }
            | ConstructError::Host(_) => None,
            ConstructError::Invariant { message } => Some(message),
            // User 变体的消息/路径由节点结构化包装错误决定。
            ConstructError::User { error, .. } => error.message(),
        }
    }

    /// 无单一 `message` 字段的结构化变体的消息体（不含 path 后缀）。
    ///
    /// 供 Python 异常构造时拆分 message / path：`ExprType` 等变体的 `Display` 把
    /// path 嵌在文本里，若直接作为 message 会让 Python 侧 `e.path` 为 None。
    /// 其他变体直接返回 `message()` 的值。
    pub fn message_without_path(&self) -> String {
        match self {
            ConstructError::ExprType {
                field,
                expected,
                path: _,
            } => format!(
                "expression field {:?} has wrong type, expected {}",
                field, expected
            ),
            ConstructError::ExprFieldMissing { field, path: _ } => {
                format!("expression field {:?} missing in context", field)
            }
            ConstructError::ExprStackUnderflow { path: _ } => {
                "expression stack underflow".to_string()
            }
            ConstructError::StopField { path: _ } => "stop field signal".to_string(),
            ConstructError::BuildValueMissing { field, path: _ } => {
                build_value_missing_message(field)
            }
            ConstructError::CancelParsing { .. } => "cancel parsing".to_string(),
            ConstructError::Host(original) => original.to_string(),
            ConstructError::User { error, .. } => error.message_without_path(),
            other => other.message().unwrap_or("").to_string(),
        }
    }

    /// 返回错误的路径（若存在）。
    ///
    /// 编译期错误（`Compilation`、`UnresolvedReference`）没有路径，返回 `None`。
    pub fn path(&self) -> Option<&str> {
        match self {
            ConstructError::Stream { path, .. }
            | ConstructError::FormatField { path, .. }
            | ConstructError::FieldLength { path, .. }
            | ConstructError::Sizeof { path, .. }
            | ConstructError::Generic { path, .. }
            | ConstructError::BuildValueMissing { path, .. }
            | ConstructError::ExprType { path, .. }
            | ConstructError::ExprFieldMissing { path, .. }
            | ConstructError::ExprContext { path, .. }
            | ConstructError::ExprDivByZero { path, .. }
            | ConstructError::ExprOverflow { path, .. }
            | ConstructError::ExprStackUnderflow { path }
            | ConstructError::BitField { path, .. }
            | ConstructError::Integer { path, .. }
            | ConstructError::Padding { path, .. }
            | ConstructError::Range { path, .. }
            | ConstructError::Repeat { path, .. }
            | ConstructError::StopField { path }
            | ConstructError::IndexField { path, .. }
            | ConstructError::String { path, .. }
            | ConstructError::Explicit { path, .. }
            | ConstructError::Select { path, .. }
            // 校验与取消类（Const / Check / Checksum / Terminated / CancelParsing）。
            | ConstructError::Const { path, .. }
            | ConstructError::Check { path, .. }
            | ConstructError::Checksum { path, .. }
            | ConstructError::Terminated { path, .. }
            | ConstructError::CancelParsing { path, .. }
            // Mapping / Validation / Union / Rotation / NamedTuple。
            | ConstructError::Mapping { path, .. }
            | ConstructError::Validation { path, .. }
            | ConstructError::Union { path, .. }
            | ConstructError::Rotation { path, .. }
            | ConstructError::NamedTuple { path, .. } => Some(path),
            ConstructError::User { error, .. } => error.path(),
            ConstructError::Compilation { .. }
            | ConstructError::UnresolvedReference { .. }
            | ConstructError::Host(_)
            | ConstructError::Invariant { .. } => None,
        }
    }

    /// 生成对齐 Python construct 的完整错误消息。
    ///
    /// Python construct 的 `ConstructError.__init__` 在 path 非 None 时构造：
    /// ```text
    /// "Error in path {path}\n{message}"
    /// ```
    /// 若无 path（编译期错误），仅返回 `{message}`。
    ///
    /// 对于无单一 `message` 字段的结构化变体（`ExprType` / `ExprFieldMissing` /
    /// `ExprStackUnderflow` / `BuildValueMissing`），使用 `Display` 实现作为完整消息。
    pub fn full_message(&self) -> String {
        match self {
            // 结构化变体：无单一 message 字段，Display 已包含完整信息（含 path）。
            ConstructError::ExprType { .. }
            | ConstructError::ExprFieldMissing { .. }
            | ConstructError::ExprStackUnderflow { .. }
            | ConstructError::StopField { .. }
            // CancelParsing 也走 Display（无 message 字段，仅 path）。
            | ConstructError::CancelParsing { .. }
            | ConstructError::BuildValueMissing { .. }
            // Host 直通：Display 输出原始 Python 异常的类型与消息。
            | ConstructError::Host(_) => self.to_string(),
            // User 包装：完整消息由节点结构化包装错误给出。
            ConstructError::User { error, .. } => error.full_message(),
            // 其他变体：按 path 拼接。此分支的变体均有 message 字段（message() 返回 Some）。
            _ => match self.path() {
                Some(p) => format!("Error in path {}\n{}", p, self.message().unwrap_or("")),
                None => self.message().unwrap_or("").to_string(),
            },
        }
    }

    /// 错误类别的简短标识，用于调试与日志。
    pub fn kind_str(&self) -> &'static str {
        match self {
            ConstructError::Stream { .. } => "Stream",
            ConstructError::FormatField { .. } => "FormatField",
            ConstructError::FieldLength { .. } => "FieldLength",
            ConstructError::Sizeof { .. } => "Sizeof",
            ConstructError::Compilation { .. } => "Compilation",
            ConstructError::UnresolvedReference { .. } => "UnresolvedReference",
            ConstructError::Generic { .. } => "Generic",
            ConstructError::BuildValueMissing { .. } => "BuildValueMissing",
            ConstructError::ExprType { .. } => "ExprType",
            ConstructError::ExprFieldMissing { .. } => "ExprFieldMissing",
            ConstructError::ExprContext { .. } => "ExprContext",
            ConstructError::ExprDivByZero { .. } => "ExprDivByZero",
            ConstructError::ExprOverflow { .. } => "ExprOverflow",
            ConstructError::ExprStackUnderflow { .. } => "ExprStackUnderflow",
            ConstructError::BitField { .. } => "BitField",
            ConstructError::Integer { .. } => "Integer",
            ConstructError::Padding { .. } => "Padding",
            ConstructError::Range { .. } => "Range",
            ConstructError::Repeat { .. } => "Repeat",
            ConstructError::StopField { .. } => "StopField",
            ConstructError::IndexField { .. } => "IndexField",
            ConstructError::String { .. } => "String",
            ConstructError::Explicit { .. } => "Explicit",
            ConstructError::Select { .. } => "Select",
            // 校验与取消类（Const / Check / Checksum / Terminated / CancelParsing）。
            ConstructError::Const { .. } => "Const",
            ConstructError::Check { .. } => "Check",
            ConstructError::Checksum { .. } => "Checksum",
            ConstructError::Terminated { .. } => "Terminated",
            ConstructError::CancelParsing { .. } => "CancelParsing",
            // Mapping / Validation / Union / Rotation / NamedTuple。
            ConstructError::Mapping { .. } => "Mapping",
            ConstructError::Validation { .. } => "Validation",
            ConstructError::Union { .. } => "Union",
            ConstructError::Rotation { .. } => "Rotation",
            ConstructError::NamedTuple { .. } => "NamedTuple",
            ConstructError::Host(_) => "Host",
            ConstructError::Invariant { .. } => "Invariant",
            ConstructError::User { .. } => "User",
        }
    }

    /// 在错误路径中插入一个字段段（lazy path 模式：错误路径延迟重建）。
    ///
    /// 成功路径不再维护 `Path` 栈（无 `push_field`/`pop`），因此叶节点产生的
    /// 错误路径只含根（`"root"`）。父 `StructNode` 在子节点返回 `Err` 时调用此方法，
    /// 将自己的字段名插入到 `"root"` 之后，重建完整路径。
    ///
    /// # 路径重建规则
    ///
    /// - 错误路径为 `None` / `""` / `"root"`（叶节点基线）→ `"root.{segment}"`。
    /// - 错误路径形如 `"root.x.y"`（内层 StructNode 已重建）→
    ///   `"root.{segment}.x.y"`（segment 插入 root 之后）。
    /// - 编译期错误（无 path）→ 不变。
    ///
    /// 仅在错误路径调用（成功路径零成本），开销可接受。
    pub fn push_path_segment(&mut self, segment: &str) {
        self.push_path_text(format!(".{}", segment));
    }

    /// 在错误路径中插入一个数组索引段（Array 系列 lazy path 模式）。
    ///
    /// 与 [`push_path_segment`](Self::push_path_segment) 平行，但插入 `[i]` 而非 `.field`。
    /// 用于 Array 系列节点（Array / GreedyRange / PrefixedArray / RepeatUntil）在
    /// 子节点返回 `Err` 时重建索引路径段。规则见 [`push_path_text`]。
    pub fn push_path_index(&mut self, i: usize) {
        self.push_path_text(format!("[{}]", i));
    }

    /// 在 `root` 之后插入一段路径文本（`.field` 或 `[i]`），并同步直通异常原对象。
    ///
    /// # 路径重建规则（INSERT-after-root）
    ///
    /// - 错误路径为 `None` / `""` / `"root"`（叶节点基线）→ `"root{text}"`。
    /// - 错误路径形如 `"root.x.y"` → `"root{text}.x.y"`；`"root[j]"` → `"root{text}[j]"`。
    /// - 编译期错误（无 path）→ 不变。
    ///
    /// **直通异常（S2）**：`Host` / `Explicit` / `CancelParsing` 由 FFI 出口原样
    /// 重新抛出，Rust 侧 path 不会出现在 Python 对象上；这里把重建结果同步到原
    /// 异常实例的 `path` 属性（仅内核自动补齐的 path，带 `_neoconstruct_path_auto`
    /// 标记；用户显式 path 不覆盖；对象身份/traceback 不变）。
    fn push_path_text(&mut self, text: String) {
        // 直通异常：以原对象上的（自动补齐的）path 为基准做同样的插入。
        let passthrough = match self {
            ConstructError::Host(original)
            | ConstructError::Explicit { original, .. }
            | ConstructError::CancelParsing { original, .. } => Some(original),
            _ => None,
        };
        if let Some(original) = passthrough {
            crate::call_user::sync_passthrough_path_with(original, |current| {
                insert_after_root(current, &text)
            });
        }
        // 编译期错误（Compilation / UnresolvedReference）无 path 字段，
        // set_path 对其是 no-op。提前返回，跳过无用的 format! 路径计算。
        if self.path().is_none() {
            return;
        }
        let new_path = insert_after_root(self.path().unwrap(), &text);
        self.set_path(new_path);
    }

    /// 设置错误路径（内部辅助，仅供 [`push_path_segment`] 使用）。
    ///
    /// 编译期错误（`Compilation` / `UnresolvedReference`）无 path 字段，此方法对其无操作。
    ///
    /// [`push_path_segment`]: ConstructError::push_path_segment
    fn set_path(&mut self, new_path: String) {
        match self {
            ConstructError::Stream { path, .. }
            | ConstructError::FormatField { path, .. }
            | ConstructError::FieldLength { path, .. }
            | ConstructError::Sizeof { path, .. }
            | ConstructError::Generic { path, .. }
            | ConstructError::BuildValueMissing { path, .. }
            | ConstructError::ExprType { path, .. }
            | ConstructError::ExprFieldMissing { path, .. }
            | ConstructError::ExprContext { path, .. }
            | ConstructError::ExprDivByZero { path, .. }
            | ConstructError::ExprOverflow { path, .. }
            | ConstructError::ExprStackUnderflow { path }
            | ConstructError::BitField { path, .. }
            | ConstructError::Integer { path, .. }
            | ConstructError::Padding { path, .. }
            | ConstructError::Range { path, .. }
            | ConstructError::Repeat { path, .. }
            | ConstructError::StopField { path }
            | ConstructError::IndexField { path, .. }
            | ConstructError::String { path, .. }
            | ConstructError::Explicit { path, .. }
            | ConstructError::Select { path, .. }
            // 校验与取消类（Const / Check / Checksum / Terminated / CancelParsing）。
            | ConstructError::Const { path, .. }
            | ConstructError::Check { path, .. }
            | ConstructError::Checksum { path, .. }
            | ConstructError::Terminated { path, .. }
            | ConstructError::CancelParsing { path, .. }
            // Mapping / Validation / Union / Rotation / NamedTuple。
            | ConstructError::Mapping { path, .. }
            | ConstructError::Validation { path, .. }
            | ConstructError::Union { path, .. }
            | ConstructError::Rotation { path, .. }
            | ConstructError::NamedTuple { path, .. } => *path = new_path,
            // User 包装：路径写入节点结构化包装错误。
            ConstructError::User { error, .. } => error.set_path(new_path),
            // 编译期错误与 Host 直通异常没有可写路径。
            ConstructError::Compilation { .. }
            | ConstructError::UnresolvedReference { .. }
            | ConstructError::Host(_)
            | ConstructError::Invariant { .. } => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Python 异常类缓存
// ---------------------------------------------------------------------------

/// Rust 侧 Python 异常类分类（全部缓存类；不含 Python-only 的 `TimestampError`）。
///
/// 判别值就是 [`ERROR_CLASS_SPECS`] 与 [`ExceptionClasses::classes`] 的下标。
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ErrorClass {
    Stream = 0,
    FormatField,
    FieldLength,
    Sizeof,
    Compilation,
    UnresolvedReference,
    Generic,
    FieldValueMissing,
    ConstructErrorBase,
    Integer,
    Padding,
    Range,
    Repeat,
    StopField,
    IndexField,
    String,
    Explicit,
    Select,
    Const,
    Check,
    Checksum,
    Terminated,
    CancelParsing,
    Mapping,
    Validation,
    Union,
    Rotation,
    NamedTuple,
}

/// `ErrorClass` 到 Python `._errors` 类名的单一映射（下标 = 判别值）。
struct ErrorClassSpec {
    class: ErrorClass,
    python_name: &'static str,
}

/// 缓存异常类数量 = 最后一个枚举判别值 + 1。
const ERROR_CLASS_COUNT: usize = ErrorClass::NamedTuple as usize + 1;

/// 全部 Python 异常类的单一表：顺序必须与 [`ErrorClass`] 判别值一致。
const ERROR_CLASS_SPECS: [ErrorClassSpec; ERROR_CLASS_COUNT] = [
    ErrorClassSpec {
        class: ErrorClass::Stream,
        python_name: "StreamError",
    },
    ErrorClassSpec {
        class: ErrorClass::FormatField,
        python_name: "FormatFieldError",
    },
    ErrorClassSpec {
        class: ErrorClass::FieldLength,
        python_name: "FieldLengthError",
    },
    ErrorClassSpec {
        class: ErrorClass::Sizeof,
        python_name: "SizeofError",
    },
    ErrorClassSpec {
        class: ErrorClass::Compilation,
        python_name: "CompilationError",
    },
    ErrorClassSpec {
        class: ErrorClass::UnresolvedReference,
        python_name: "UnresolvedReferenceError",
    },
    ErrorClassSpec {
        class: ErrorClass::Generic,
        python_name: "GenericConstructError",
    },
    ErrorClassSpec {
        class: ErrorClass::FieldValueMissing,
        python_name: "FieldValueMissingError",
    },
    ErrorClassSpec {
        class: ErrorClass::ConstructErrorBase,
        python_name: "ConstructError",
    },
    ErrorClassSpec {
        class: ErrorClass::Integer,
        python_name: "IntegerError",
    },
    ErrorClassSpec {
        class: ErrorClass::Padding,
        python_name: "PaddingError",
    },
    ErrorClassSpec {
        class: ErrorClass::Range,
        python_name: "RangeError",
    },
    ErrorClassSpec {
        class: ErrorClass::Repeat,
        python_name: "RepeatError",
    },
    ErrorClassSpec {
        class: ErrorClass::StopField,
        python_name: "StopFieldError",
    },
    ErrorClassSpec {
        class: ErrorClass::IndexField,
        python_name: "IndexFieldError",
    },
    ErrorClassSpec {
        class: ErrorClass::String,
        python_name: "StringError",
    },
    ErrorClassSpec {
        class: ErrorClass::Explicit,
        python_name: "ExplicitError",
    },
    ErrorClassSpec {
        class: ErrorClass::Select,
        python_name: "SelectError",
    },
    ErrorClassSpec {
        class: ErrorClass::Const,
        python_name: "ConstError",
    },
    ErrorClassSpec {
        class: ErrorClass::Check,
        python_name: "CheckError",
    },
    ErrorClassSpec {
        class: ErrorClass::Checksum,
        python_name: "ChecksumError",
    },
    ErrorClassSpec {
        class: ErrorClass::Terminated,
        python_name: "TerminatedError",
    },
    ErrorClassSpec {
        class: ErrorClass::CancelParsing,
        python_name: "CancelParsing",
    },
    ErrorClassSpec {
        class: ErrorClass::Mapping,
        python_name: "MappingError",
    },
    ErrorClassSpec {
        class: ErrorClass::Validation,
        python_name: "ValidationError",
    },
    ErrorClassSpec {
        class: ErrorClass::Union,
        python_name: "UnionError",
    },
    ErrorClassSpec {
        class: ErrorClass::Rotation,
        python_name: "RotationError",
    },
    ErrorClassSpec {
        class: ErrorClass::NamedTuple,
        python_name: "NamedTupleError",
    },
];

/// `_errors.__all__` 中仅 Python 宏层使用、没有 Rust `ConstructError` 变体的异常类
/// （测试对账 allowlist；不进入 Rust 缓存/is_builtin_class）。
#[cfg(test)]
const PYTHON_ONLY_EXCEPTION_CLASSES: &[&str] = &["TimestampError"];

/// 全局缓存的 Python 异常类引用。
///
/// 在模块初始化（[`init_exception_classes`]）时一次性填充，之后
/// [`From<ConstructError> for PyErr`] 通过此缓存查找类。
///
/// 缓存未初始化时（如单元测试中），[`From`] 实现回退到 [`PyValueError`]，
/// 错误消息不丢失（仍包含 path）。
#[derive(Debug)]
struct ExceptionClasses {
    /// 下标为 [`ErrorClass`] 的判别值。
    classes: [Py<PyType>; ERROR_CLASS_COUNT],
}

/// 全局 Python 异常类缓存。
///
/// 使用 [`GILOnceCell`] 保证：
/// - 写入需要 GIL（仅在模块初始化时调用 [`init_exception_classes`]）
/// - 读取需要 GIL（pyo3 的 `Python::with_gil` 在 [`From`] 实现中获取）
/// - 一旦写入，永不变更（异常类是模块级单例）
static EXCEPTIONS: GILOnceCell<ExceptionClasses> = GILOnceCell::new();

impl ExceptionClasses {
    /// 按 [`ErrorClass`] 取缓存的 Python 异常类引用（下标访问，不 incref）。
    fn get(&self, class: ErrorClass) -> &Py<PyType> {
        &self.classes[class as usize]
    }

    /// 检查 `cls_ptr` 是否确切等于缓存中某个内置异常类（指针相等比较）。
    ///
    /// 用于 fast-path 前置条件检查：仅当 `cls` 是
    /// 确切内置异常类时，才能安全跳过 Python `__init__` 字节码；用户子类化必须
    /// 走 `call1` 慢路径，否则会绕过用户的 `__init__` 重写。
    ///
    /// 用裸指针相等比较，**而非** `PyType_IsSubtype`：后者检查"A 是否 B 的子类"，
    /// 对任何子类返回 true，不适用于"是否确切等于内置类"判定。指针比较直接判定
    /// 对象身份，仅确切类型（无子类）才返回 true。
    fn is_builtin_class(&self, cls_ptr: *mut ffi::PyObject) -> bool {
        self.classes.iter().any(|class| class.as_ptr() == cls_ptr)
    }
}

/// 在模块初始化时调用，按 [`ERROR_CLASS_SPECS`] 顺序从 `neoconstruct._errors`
/// 缓存 Python 异常类引用。
///
/// 必须在 [`crate::_neoconstruct_core`] 模块初始化函数中调用一次。多次调用幂等
/// （后续调用因已初始化而立即返回 `Ok(())`）。
///
/// 调用时机：`neoconstruct._errors` 已被 Python 侧 `python/neoconstruct/__init__.py` 导入
/// （在 `_neoconstruct_core` 之前），因此可直接 `import`。
///
/// # 错误
///
/// - `neoconstruct._errors` 模块不存在（环境异常，理论上不应发生）。
/// - 模块中缺少预期的异常类或属性不是类型（开发期错误，直接返回 PyErr）。
pub fn init_exception_classes(py: Python<'_>) -> PyResult<()> {
    if EXCEPTIONS.get(py).is_some() {
        return Ok(());
    }

    let errors_module = py.import_bound("neoconstruct._errors")?;
    let classes = load_exception_classes(&errors_module)?;

    // GILOnceCell::set 在已初始化时返回 Err(value)。由于前面已检查，这里应成功；
    // 即使并发竞争（不会发生，因为模块初始化持有 GIL），也安全降级。
    let _ = EXCEPTIONS.set(py, classes);
    Ok(())
}

/// 按 [`ERROR_CLASS_SPECS`] 从模块取全部异常类并组装缓存（不触碰 [`EXCEPTIONS`]）。
fn load_exception_classes(errors_module: &Bound<'_, PyModule>) -> PyResult<ExceptionClasses> {
    let get = |name: &str| -> PyResult<Py<PyType>> {
        errors_module
            .getattr(name)
            .and_then(|attr| attr.extract::<Py<PyType>>())
    };

    let mut slots = Vec::with_capacity(ERROR_CLASS_COUNT);
    for (index, spec) in ERROR_CLASS_SPECS.iter().enumerate() {
        if spec.class as usize != index {
            return Err(PyValueError::new_err(
                "ERROR_CLASS_SPECS order must match ErrorClass discriminants",
            ));
        }
        slots.push(get(spec.python_name)?);
    }
    let classes: [Py<PyType>; ERROR_CLASS_COUNT] = slots
        .try_into()
        .unwrap_or_else(|_| unreachable!("ERROR_CLASS_SPECS length defines the cache array"));
    Ok(ExceptionClasses { classes })
}

/// `ConstructError` 到 [`ErrorClass`] 的唯一穷尽映射。
///
/// - 常规变体 → 同名类；`BitField` → `Stream`；`Expr*`、`Host`、`Invariant` → 基类。
/// - `User { error, .. }` 递归按内层错误分类。
/// - `Explicit` / `CancelParsing` 映射到各自类；但 [`construct_error_to_pyerr`] 对
///   两者的 `original` 直通在调用本映射前完成（保留 traceback 与用户子类）。
///
/// 不设通配分支：新增 `ConstructError` 变体时编译器强制在此给出映射。
fn error_class_for(err: &ConstructError) -> ErrorClass {
    match err {
        ConstructError::Stream { .. } | ConstructError::BitField { .. } => ErrorClass::Stream,
        ConstructError::FormatField { .. } => ErrorClass::FormatField,
        ConstructError::FieldLength { .. } => ErrorClass::FieldLength,
        ConstructError::Sizeof { .. } => ErrorClass::Sizeof,
        ConstructError::Compilation { .. } => ErrorClass::Compilation,
        ConstructError::UnresolvedReference { .. } => ErrorClass::UnresolvedReference,
        ConstructError::Generic { .. } => ErrorClass::Generic,
        ConstructError::BuildValueMissing { .. } => ErrorClass::FieldValueMissing,
        ConstructError::ExprType { .. }
        | ConstructError::ExprFieldMissing { .. }
        | ConstructError::ExprContext { .. }
        | ConstructError::ExprDivByZero { .. }
        | ConstructError::ExprOverflow { .. }
        | ConstructError::ExprStackUnderflow { .. }
        | ConstructError::Host(_)
        | ConstructError::Invariant { .. } => ErrorClass::ConstructErrorBase,
        ConstructError::Integer { .. } => ErrorClass::Integer,
        ConstructError::Padding { .. } => ErrorClass::Padding,
        ConstructError::Range { .. } => ErrorClass::Range,
        ConstructError::Repeat { .. } => ErrorClass::Repeat,
        ConstructError::StopField { .. } => ErrorClass::StopField,
        ConstructError::IndexField { .. } => ErrorClass::IndexField,
        ConstructError::String { .. } => ErrorClass::String,
        ConstructError::Explicit { .. } => ErrorClass::Explicit,
        ConstructError::Select { .. } => ErrorClass::Select,
        ConstructError::Const { .. } => ErrorClass::Const,
        ConstructError::Check { .. } => ErrorClass::Check,
        ConstructError::Checksum { .. } => ErrorClass::Checksum,
        ConstructError::Terminated { .. } => ErrorClass::Terminated,
        ConstructError::CancelParsing { .. } => ErrorClass::CancelParsing,
        ConstructError::Mapping { .. } => ErrorClass::Mapping,
        ConstructError::Validation { .. } => ErrorClass::Validation,
        ConstructError::Union { .. } => ErrorClass::Union,
        ConstructError::Rotation { .. } => ErrorClass::Rotation,
        ConstructError::NamedTuple { .. } => ErrorClass::NamedTuple,
        ConstructError::User { error, .. } => error_class_for(error),
    }
}

/// 根据 [`error_class_for`] 选择对应的 Python 异常类引用。
///
/// # 借用返回（避免 incref 开销）
///
/// 返回 `&Bound<'py, PyType>` 借用引用，**不**调用 `clone()`（避免 `Py_INCREF`/
/// `Py_DECREF` 各一次的 ~20ns incref 开销）。借用周期由 `classes` 参数的生命周期
/// `'py` 保证——`classes` 来自全局 [`EXCEPTIONS`] 的 `GILOnceCell::get`，一旦模块
/// 初始化完成永不变更。
fn select_exception_class<'py>(
    err: &ConstructError,
    classes: &'py ExceptionClasses,
    py: Python<'py>,
) -> &'py Bound<'py, PyType> {
    classes.get(error_class_for(err)).bind(py)
}

/// 构造一个携带 `message` 与可选 `path` 的 Python 异常实例。
///
/// 对齐 `neoconstruct._errors.ConstructError.__init__(message, path=None)` 的签名。
///
/// 返回 `Bound<PyAny>`（pyo3 0.22 API），调用方通过 [`PyErr::from_value_bound`]
/// 转换为 `PyErr`。
fn build_exception_instance<'py>(
    py: Python<'py>,
    cls: &Bound<'py, PyType>,
    message: &str,
    path: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let _ = py;
    match path {
        Some(p) => cls.call1((message, p)),
        None => cls.call1((message,)),
    }
}

/// 异常构造 fast-path：绕过 Python `__init__` 直接构造异常实例。
///
/// 仅对 [`ExceptionClasses`] 按 [`ERROR_CLASS_SPECS`] 缓存的全部内置异常类启用
/// （指针相等比较判定，见 [`ExceptionClasses::is_builtin_class`]）。用户子类化的异常
/// 返回 `None`，由调用方走 [`build_exception_instance`] 慢路径以保证用户的 `__init__` 被调用。
///
/// # fast-path 流程
///
/// 1. `PyType_GenericAlloc(cls, 0)` 分配实例（CPython 固有 ~200ns，不可压缩）。
/// 2. `PyObject_SetAttrString(instance, "message", msg)` 写入 `message` 属性。
/// 3. `PyObject_SetAttrString(instance, "path", path_or_none)` 写入 `path` 属性。
/// 4. `PyObject_SetAttrString(instance, "args", (message,))` 写入 `args` 字段
///    （`BaseException_setattro` 在 CPython 中对 `"args"` 特殊处理，绕过 READONLY
///    member 限制——见 `Objects/exceptions.c` 中 `BaseException_setattro`）。
/// 5. 包装为 `PyErr`（直接构造，避免中间层 incref）。
///
/// 与慢路径 [`build_exception_instance`] 的行为差异：
/// - 慢路径：`args = (full,)`，其中 `full = "Error in path X\nY"` 或 `Y`。
/// - fast-path：`args = (message,)`（不含 path 前缀）。
/// - `str(e)` 行为一致：Python 侧 `__str__` 已重写为基于 `self.path` + `self.message`
///   格式化，不依赖 `args`。
/// - `repr(e)` / `pickle` 行为与慢路径存在已知差异（`args` 不含 path 前缀，属有意设计）。
///
/// # 失败模式（回退到慢路径）
///
/// 任何步骤返回 -1 或 NULL 时：
/// 1. 调用 `ffi::PyErr_Clear()` 清除挂起的 Python 异常（避免污染后续调用）。
/// 2. 释放已分配的部分实例（`ffi::Py_DecRef`），避免内存泄漏。
/// 3. 返回 `None`，调用方走 [`build_exception_instance`] 慢路径。
///
/// # 引用计数
///
/// `PyType_GenericAlloc` 返回 refcount=1 的新实例。在 4 个 SetAttr 调用中：
/// - `message` / `args` 共享同一 `PyString`（refcount=2 from instance attrs）。
/// - `path` 为 PyString（refcount=1 from instance attr）或借用 PyNone（SetAttr
///   内部 incref，无需调用方管理）。
///
/// 最后 `Bound::from_owned_ptr_or_opt` 消费 instance 指针（不 incref），所有权
/// 转移给 `Bound<PyAny>`，再转移给 `PyErr`。
///
/// # 安全性
///
/// 内部 4 个 `unsafe` 块各自标注前置条件，每个块的内联 `SAFETY` 注释列出前置条件
/// + 失败模式 + 慢路径回退。函数本身是 safe（所有 unsafe 操作均被前置条件检查包裹）。
fn try_fast_path_alloc<'py>(
    py: Python<'py>,
    cls: &Bound<'py, PyType>,
    classes: &ExceptionClasses,
    message: &str,
    path: Option<&str>,
) -> Option<PyErr> {
    // 前置条件：确切类型为内置类（指针相等比较，非 PyType_IsSubtype）。
    // 用户子类化（cls != 任何内置类）→ 返回 None，走慢路径。
    if !classes.is_builtin_class(cls.as_ptr()) {
        return None;
    }

    // SAFETY: 以下 unsafe 块逐项满足各自注释标明的前置条件。
    // - GIL 持有：py: Python<'py> token 在作用域内（FFI 入口已持 GIL）。
    // - cls 有效：来自 Bound<PyType>（pyo3 类型保证）。
    // - cls 确切为内置类：上面 is_builtin_class 指针比较已验证。
    unsafe {
        // 步骤 1：分配实例。
        // 前置条件：GIL 持有；cls 是有效 PyTypeObject；cls 是确切内置类。
        // 失败模式：返回 NULL + PyErr_MemoryError（仅 OOM），下面 is_null() 分支处理。
        let instance: *mut ffi::PyObject = ffi::PyType_GenericAlloc(cls.as_type_ptr(), 0);
        if instance.is_null() {
            // 清除挂起的异常，回退到慢路径。
            ffi::PyErr_Clear();
            return None;
        }

        // 构造 message PyString（new_bound 返回 owned Bound，refcount=1）。
        let msg_bound: Bound<'py, PyString> = PyString::new_bound(py, message);

        // 步骤 2：设置 message 属性。
        // 前置条件：instance 是步骤 1 返回的非空对象；msg_bound.as_ptr() 是有效 PyString。
        // 失败模式：返回 -1（极端，如内置类被 monkey patch __setattr__），下面分支处理。
        if ffi::PyObject_SetAttrString(instance, c_str!("message").as_ptr(), msg_bound.as_ptr()) < 0
        {
            // 清除异常 + 释放已分配实例，回退慢路径。
            ffi::PyErr_Clear();
            ffi::Py_DecRef(instance);
            return None;
        }
        // 引用计数：msg_bound 的 PyString 现 refcount=2（msg_bound + instance.message）。

        // 构造 path 值。Some(p) → PyString；None → 借用 Py_None（不 incref，SetAttr 内部 incref）。
        let path_owned: Option<Bound<'py, PyString>> = path.map(|p| PyString::new_bound(py, p));
        let path_ptr: *mut ffi::PyObject = match path_owned.as_ref() {
            Some(b) => b.as_ptr(),
            // SAFETY: 持有 GIL，Py_None() 返回有效 *mut PyObject（CPython 单例）。
            None => ffi::Py_None(),
        };

        // 步骤 3：设置 path 属性。
        // 前置条件：instance 是步骤 1 返回的非空对象；path_ptr 是有效 PyString 或 Py_None。
        // 失败模式：同步骤 2。
        if ffi::PyObject_SetAttrString(instance, c_str!("path").as_ptr(), path_ptr) < 0 {
            ffi::PyErr_Clear();
            ffi::Py_DecRef(instance);
            return None;
        }
        // 引用计数：path_owned 的 PyString 现 refcount=2（path_owned + instance.path）；
        // 若为 Py_None，Py_None 全局 refcount +1（由 instance 持有）。

        // 步骤 4：设置 args = (message,)。
        // BaseException_setattro 在 CPython 中对 "args" 特殊处理（虽 member 标记 READONLY）：
        //   - 检查 name == &_Py_ID(args)，调 Py_XSETREF(self->args, value)。
        //   - 调用方无需操作 C struct 字段。
        // PyTuple::new_bound(py, iter) 创建新元组，increfs 每个 element（msg refcount 现 =3）。
        let args_tuple: Bound<'py, PyTuple> = PyTuple::new_bound(py, [msg_bound.clone()]);
        // msg_bound.clone() 返回 Py<PyString>（refcount +1 =3: msg_bound + instance.message + 临时）。
        // PyTuple::new_bound 消费 iter，构造元组时 incref（+1 =4）。临时 Py<PyString> drop → -1 =3。
        // 最终：instance.message (1) + tuple element (1) + msg_bound (1) = 3。

        if ffi::PyObject_SetAttrString(instance, c_str!("args").as_ptr(), args_tuple.as_ptr()) < 0 {
            ffi::PyErr_Clear();
            ffi::Py_DecRef(instance);
            return None;
        }
        // 引用计数：args_tuple 现 refcount=2（args_tuple + instance.args）。

        // 直接构造 PyErr。Bound::from_owned_ptr_or_opt 消费 instance 指针
        // （不 incref），所有权转移给 Bound<PyAny>。再 PyErr::from_value_bound
        // 包装（不 incref，转移所有权）。
        let bound_any: Bound<'py, PyAny> = Bound::from_owned_ptr_or_opt(py, instance)?.into_any();
        Some(PyErr::from_value_bound(bound_any))
    }
}

/// 将 `ConstructError` 转换为 pyo3 的 `PyErr`。
///
/// ## 映射规则
///
/// - 若 [`EXCEPTIONS`] 已通过 [`init_exception_classes`] 初始化：按变体映射到
///   对应的 Python 异常类（`Stream` → `StreamError`，依此类推）。
/// - 否则（如单元测试）：回退到 [`PyValueError`]，错误消息为 [`ConstructError::full_message`]。
///
/// 无论映射到哪个 Python 异常类，错误消息的格式都与 `neoconstruct._errors.ConstructError`
/// 一致：path 非 None 时为 `"Error in path {path}\n{message}"`，否则为 `{message}`。
///
/// ## 错误路径性能优化
///
/// 优化路径：
///
/// | 优化项 | 实现 |
/// |--------|------|
/// | lazy 字符串 | 借用 `&err` 进入 with_gil 闭包，避免 `to_string()` 预格式化 |
/// | 避免 incref | `select_exception_class` 返回 `&Bound<'py, PyType>`，不 `clone()` |
/// | 绕过 __init__ | `try_fast_path_alloc` 用 raw CPython C API 直接构造 |
/// | PyErr 直接构造 | `PyErr::from_value_bound` 一步构造，无中间层 |
///
/// 慢路径（[`build_exception_instance`]）保留作为：
/// - 用户子类化异常的兼容路径
/// - fast-path 失败的回退路径
///
/// ## GIL 获取
///
/// `From` trait 不持有 GIL，因此内部通过 [`Python::with_gil`] 获取。仅在错误路径
/// 触发（成功路径零成本），开销可接受（~微秒级）。
impl From<ConstructError> for PyErr {
    fn from(err: ConstructError) -> Self {
        // 借用 err，避免在 with_gil 闭包外预格式化 message/path。
        // 闭包捕获 &err，借用其 message()/path() 返回的 &str（零拷贝）。
        Python::with_gil(|py| construct_error_to_pyerr(&err, py))
    }
}

/// [`ConstructError`] → [`PyErr`] 的唯一映射（L7 错误层出口）。
///
/// 1. **直通**：`Host` 与控制流变体（`Explicit` / `CancelParsing`）原样重新抛出
///    用户原始异常（保留 traceback 与用户子类类型，DEC-06）。
/// 2. **构造**：其余变体按 [`select_exception_class`] 映射到 Python 异常类
///    （fast-path / 慢路径见上）。
/// 3. **诊断**：[`attach_diagnostics`] 为 `User` 附加 `__cause__`/`call_site`。
pub(crate) fn construct_error_to_pyerr(err: &ConstructError, py: Python<'_>) -> PyErr {
    match err {
        ConstructError::Host(original) => return original.clone_ref(py),
        ConstructError::Explicit { original, .. }
        | ConstructError::CancelParsing { original, .. } => return original.clone_ref(py),
        _ => {}
    }
    let pyerr = match EXCEPTIONS.get(py) {
        Some(classes) => {
            // 直接借用 err.message() / err.path()，不调 to_string()。
            // 对于无单一 message 字段的结构化变体（ExprType/ExprFieldMissing/
            // ExprStackUnderflow/StopField），使用 Display（to_string）作为
            // 完整消息，path=None（避免重复，path 已嵌入 Display 输出）。
            // 此分支罕见（仅在表达式错误时），分配 String 可接受。
            //
            // 例外：BuildValueMissing 虽无单一 message 字段，但 path 是
            // 结构化 API 承诺（错误携带 path 字段）——拆分出消息体与
            // path 分别传入，保证 Python 侧 `e.path == "root.y"` 可用
            // （与其他运行期变体的 path 契约一致）。
            let formatted_str: String;
            let bvm_str: String;
            let (message, path): (&str, Option<&str>) = match err {
                ConstructError::BuildValueMissing { field, path } => {
                    bvm_str = build_value_missing_message(field);
                    (bvm_str.as_str(), Some(path.as_str()))
                }
                other => match other.message() {
                    Some(m) => (m, other.path()),
                    None => {
                        // 无单一 message 字段的结构化变体：拆出不含 path 的消息体，
                        // path 单独传入，保证 Python 侧 `e.path` 可用（Program 类
                        // 错误在 Select 内传播时必须能定位）。
                        formatted_str = other.message_without_path();
                        (formatted_str.as_str(), other.path())
                    }
                },
            };

            // 借用类引用，无 incref。
            let cls: &Bound<'_, PyType> = select_exception_class(err, classes, py);

            // 尝试 fast-path。仅内置类生效；用户子类化 / fast-path 失败
            // 时返回 None，落到下面的慢路径。
            if let Some(pyerr) = try_fast_path_alloc(py, cls, classes, message, path) {
                pyerr
            } else {
                // 慢路径（用户子类化 / fast-path 失败）：call1 实现。
                match build_exception_instance(py, cls, message, path) {
                    Ok(instance) => PyErr::from_value_bound(instance),
                    // fallback：异常实例构造失败，回退到 PyValueError + full_message。
                    Err(_) => PyValueError::new_err(err.full_message()),
                }
            }
        }
        None => PyValueError::new_err(err.full_message()),
    };

    attach_diagnostics(err, py, &pyerr);
    pyerr
}

/// 为已构造的 Python 异常实例附加 L7 诊断信息（仅在错误路径触发）。
///
/// `User`：`__cause__` = 用户原始异常（等价 `raise X from cause`，保留 traceback），
/// `call_site` = 回调点标识。属性写入失败时静默忽略，不影响异常本身传播——错误路径
/// 不得 panic。
fn attach_diagnostics(err: &ConstructError, py: Python<'_>, pyerr: &PyErr) {
    if let ConstructError::User { site, cause, .. } = err {
        pyerr.set_cause(py, Some(cause.clone_ref(py)));
        let value = pyerr.value_bound(py);
        let _ = value.setattr("call_site", site.as_str());
    }
}

/// 构造 `BuildValueMissing` 的 Python 侧消息体（不含 path 后缀）。
///
/// 与 [`ConstructError::BuildValueMissing`] 的 Display 输出同文（去掉
/// " at {path}" 尾部），使 Python 侧 `str(e)` 呈现为标准的
/// "Error in path {path}\n{message}" 形态且 `.path` 属性可用。
fn build_value_missing_message(field: &str) -> String {
    format!(
        "field value missing: no value was provided for field '{}' when \
         constructing the instance (provide the field value or set an explicit default)",
        field
    )
}

/// 用户控制流异常类别（`ExplicitError` / `CancelParsing`，含用户子类）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// `ExplicitError`（含用户子类）：显式终止信号，容错节点不得吞掉。
    Explicit,
    /// `CancelParsing`（含用户子类）：parse 顶层转 `None`，build 传播。
    CancelParsing,
}

impl std::fmt::Display for ControlKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ControlKind::Explicit => "explicit error",
            ControlKind::CancelParsing => "cancel parsing",
        })
    }
}

/// 按 **isinstance/子类** 语义识别用户控制流异常（唯一实现）。
///
/// 与历史实现的区别（DEC-06）：不再按精确类对象指针比较——用户子类
/// `class MyExpl(ExplicitError)` 同样被识别为控制流并保真。返回 `None` 表示
/// 不是控制流异常（或异常类缓存尚未初始化，如未安装包的单元测试环境）。
///
/// 供 [`crate::call_user`]（唯一用户回调边界）与 [`From<PyErr> for ConstructError`]
/// 共用——两处的用户异常分类必须一致，否则嵌入回调链中的语义异常会被吞掉。
pub(crate) fn control_kind_of(e: &PyErr, py: Python<'_>) -> Option<ControlKind> {
    let classes = EXCEPTIONS.get(py)?;
    // PyErr_GivenExceptionMatches(err_type, cls) 在 err_type 为类时按 issubclass 判定，
    // 等价于 Python `isinstance(exc, cls)`（含用户子类）。
    if e.is_instance_bound(py, classes.get(ErrorClass::Explicit).bind(py)) {
        return Some(ControlKind::Explicit);
    }
    if e.is_instance_bound(py, classes.get(ErrorClass::CancelParsing).bind(py)) {
        return Some(ControlKind::CancelParsing);
    }
    None
}

/// 判断是否为非 `Exception` 派生的 `BaseException`（`KeyboardInterrupt` /
/// `SystemExit` / `GeneratorExit` / 用户自定义 `BaseException` 子类）。
///
/// 这类异常属于 **Host** 类别：原样直通，不包装、不吞、不参与候选重试。
pub(crate) fn is_host_exception(e: &PyErr, py: Python<'_>) -> bool {
    // 判据：不是 Exception 的实例（KeyboardInterrupt / SystemExit / GeneratorExit /
    // 用户 BaseException 子类）。Exception 类对象来自 CPython 静态 PyExc_Exception
    // （单例，借用不 incref；项目非 abi3，CPython 内部符号可用，同 error.rs 既有用法）。
    let exception_type = unsafe { Bound::from_borrowed_ptr(py, ffi::PyExc_Exception) };
    !e.is_instance_bound(py, &exception_type)
}

/// 从用户原始异常构造控制流错误变体（保留 `original` 以便原样重新抛出）。
///
/// - `Explicit`：`message` 取用户异常的 `message` 属性（缺失则为空），
///   `path` 优先取用户异常携带的 `path`，否则用回调点路径 `fallback_path`。
/// - `CancelParsing`：`path` 为回调点路径（顶层 catch 后丢弃）。
pub(crate) fn control_error(
    kind: ControlKind,
    e: PyErr,
    fallback_path: &str,
    py: Python<'_>,
) -> ConstructError {
    let value = e.value_bound(py);
    // 提取异常实例的 message/path 属性（失败时回退空值——异常构造不走
    // fast-path 时属性仍由 __init__ 设置，正常路径均有）。
    let extract_str = |name: &str| -> String {
        value
            .getattr(name)
            .ok()
            .and_then(|p| p.extract::<String>().ok())
            .unwrap_or_default()
    };
    match kind {
        ControlKind::Explicit => ConstructError::Explicit {
            message: extract_str("message"),
            path: {
                let p = extract_str("path");
                if p.is_empty() {
                    fallback_path.to_string()
                } else {
                    p
                }
            },
            original: e,
        },
        ControlKind::CancelParsing => ConstructError::CancelParsing {
            path: fallback_path.to_string(),
            original: e,
        },
    }
}

/// 内部不变量破坏 → Program 类错误（BL-03a：`From<PyErr> for ConstructError` 的
/// 显式替代）。仅用于节点对**精确内置 / 计划自建对象**的 C 级调用失败；若该调用
/// 可能执行用户代码，必须改走 L7 ① `call_user_with` 或 ② `normalize` 门。
pub fn invariant(e: PyErr) -> ConstructError {
    ConstructError::Invariant {
        message: e.to_string(),
    }
}

// 防止未来重构时引入 fmt 误用。

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    use pyo3::types::PyDict;

    #[test]
    fn stream_display_includes_message_and_path() {
        let err = ConstructError::Stream {
            message: "stream read less than specified amount, expected 4, found 2".to_string(),
            path: "root.header".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "stream error: stream read less than specified amount, expected 4, found 2 \
             at root.header"
        );
    }

    #[test]
    fn format_field_display_includes_message_and_path() {
        let err = ConstructError::FormatField {
            message: "struct '>I' error during parsing".to_string(),
            path: "root.value".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "format field error: struct '>I' error during parsing at root.value"
        );
    }

    #[test]
    fn field_length_display_includes_message_and_path() {
        let err = ConstructError::FieldLength {
            message: "bytes object of wrong length, expected 4, found 2".to_string(),
            path: "root.payload".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "field length error: bytes object of wrong length, expected 4, found 2 at root.payload"
        );
    }

    #[test]
    fn compilation_display_includes_message_only() {
        let err = ConstructError::Compilation {
            message: "unknown descriptor type at field 'foo'".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "compilation error: unknown descriptor type at field 'foo'"
        );
    }

    #[test]
    fn unresolved_reference_display_includes_message_only() {
        let err = ConstructError::UnresolvedReference {
            message: "class 'NodeB' is still a lazy stub".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "unresolved type reference: class 'NodeB' is still a lazy stub"
        );
    }

    #[test]
    fn generic_display_includes_message_and_path() {
        let err = ConstructError::Generic {
            message: "unexpected value type".to_string(),
            path: "root".to_string(),
        };
        assert_eq!(err.to_string(), "unexpected value type at root");
    }

    #[test]
    fn full_message_with_path_aligns_python_construct() {
        let err = ConstructError::Stream {
            message: "expected 4, found 2".to_string(),
            path: "root.header.flags".to_string(),
        };
        // Python construct: "Error in path {}\n".format(path) + message
        assert_eq!(
            err.full_message(),
            "Error in path root.header.flags\nexpected 4, found 2"
        );
    }

    #[test]
    fn full_message_without_path_returns_message_only() {
        let err = ConstructError::Compilation {
            message: "schema is malformed".to_string(),
        };
        assert_eq!(err.full_message(), "schema is malformed");
    }

    #[test]
    fn path_returns_some_for_runtime_errors() {
        let stream_err = ConstructError::Stream {
            message: "x".to_string(),
            path: "root".to_string(),
        };
        assert_eq!(stream_err.path(), Some("root"));

        let generic_err = ConstructError::Generic {
            message: "x".to_string(),
            path: "root.a".to_string(),
        };
        assert_eq!(generic_err.path(), Some("root.a"));
    }

    #[test]
    fn path_returns_none_for_compile_time_errors() {
        let compilation_err = ConstructError::Compilation {
            message: "x".to_string(),
        };
        assert_eq!(compilation_err.path(), None);

        let unresolved_err = ConstructError::UnresolvedReference {
            message: "x".to_string(),
        };
        assert_eq!(unresolved_err.path(), None);
    }

    #[test]
    fn kind_str_returns_correct_identifier() {
        assert_eq!(
            ConstructError::Stream {
                message: "x".to_string(),
                path: "p".to_string()
            }
            .kind_str(),
            "Stream"
        );
        assert_eq!(
            ConstructError::FormatField {
                message: "x".to_string(),
                path: "p".to_string()
            }
            .kind_str(),
            "FormatField"
        );
        assert_eq!(
            ConstructError::FieldLength {
                message: "x".to_string(),
                path: "p".to_string()
            }
            .kind_str(),
            "FieldLength"
        );
        assert_eq!(
            ConstructError::Compilation {
                message: "x".to_string()
            }
            .kind_str(),
            "Compilation"
        );
        assert_eq!(
            ConstructError::UnresolvedReference {
                message: "x".to_string()
            }
            .kind_str(),
            "UnresolvedReference"
        );
        assert_eq!(
            ConstructError::Generic {
                message: "x".to_string(),
                path: "p".to_string()
            }
            .kind_str(),
            "Generic"
        );
    }

    /// 初始化 Python 解释器（幂等），供需要 C API 的测试使用。
    fn ensure_python() {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(pyo3::prepare_freethreaded_python);
    }

    #[test]
    fn from_construct_error_falls_back_to_value_error_when_uninitialized() {
        // 不调用 init_exception_classes，EXCEPTIONS 应未初始化（除非其他测试已污染，
        // GILOnceCell 一旦设置不可重置，因此本测试仅在 EXCEPTIONS 未设置时严格）。
        ensure_python();

        let err = ConstructError::Stream {
            message: "expected 4, found 2".to_string(),
            path: "root.header".to_string(),
        };
        let pyerr: PyErr = err.into();

        Python::with_gil(|py| {
            // 若 EXCEPTIONS 已被其他测试初始化，则不再是 PyValueError。
            // 此测试仅在 EXCEPTIONS 未初始化时严格断言 PyValueError；
            // 否则跳过类型断言（但仍验证消息）。
            if EXCEPTIONS.get(py).is_none() {
                assert!(
                    pyerr.is_instance_of::<PyValueError>(py),
                    "fallback should be PyValueError"
                );
            }
        });

        let s = format!("{}", pyerr);
        assert!(s.contains("Error in path root.header"), "got: {}", s);
        assert!(s.contains("expected 4, found 2"), "got: {}", s);
    }

    #[test]
    fn from_compilation_error_to_pyerr_has_no_path_prefix() {
        ensure_python();

        let err = ConstructError::Compilation {
            message: "unknown descriptor 'Foo'".to_string(),
        };
        let pyerr: PyErr = err.into();
        let s = format!("{}", pyerr);
        assert!(!s.contains("Error in path"), "got: {}", s);
        assert!(s.contains("unknown descriptor 'Foo'"), "got: {}", s);
    }

    /// 测试用异常类组装：按 `ERROR_CLASS_SPECS` 顺序从 Python 取类（不手写第二张表）。
    fn exception_classes_from_getter(get: impl Fn(&str) -> Py<PyType>) -> ExceptionClasses {
        let classes: [Py<PyType>; ERROR_CLASS_COUNT] = ERROR_CLASS_SPECS
            .iter()
            .map(|spec| get(spec.python_name))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or_else(|_| unreachable!("ERROR_CLASS_SPECS length defines the cache array"));
        ExceptionClasses { classes }
    }

    /// 辅助：在测试中按 spec 表生成最小异常层次并组装 `ExceptionClasses`
    /// （不依赖 neoconstruct 包安装）。
    fn build_test_classes(py: Python<'_>) -> ExceptionClasses {
        let base = ERROR_CLASS_SPECS[ErrorClass::ConstructErrorBase as usize].python_name;
        let mut code = concat!(
            "class __BASE__(Exception):\n",
            "    def __init__(self, message='', path=None):\n",
            "        self.message = message\n",
            "        self.path = path\n",
            "        super().__init__(message)\n",
        )
        .replace("__BASE__", base);
        for spec in &ERROR_CLASS_SPECS {
            if spec.class != ErrorClass::ConstructErrorBase {
                code.push_str(&format!("class {}({}): pass\n", spec.python_name, base));
            }
        }
        py.run_bound(&code, None, None)
            .expect("run test classes definition");

        let get = |name: &str| -> Py<PyType> {
            py.eval_bound(name, None, None)
                .unwrap_or_else(|e| panic!("get {}: {}", name, e))
                .extract::<Py<PyType>>()
                .expect("extract PyType")
        };
        exception_classes_from_getter(get)
    }

    #[test]
    fn select_exception_class_returns_stream_error_for_stream_variant() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes(py);
            let err = ConstructError::Stream {
                message: "x".to_string(),
                path: "p".to_string(),
            };
            let cls = select_exception_class(&err, &classes, py);
            assert!(cls.is(classes.get(ErrorClass::Stream)));
        });
    }

    #[test]
    fn select_exception_class_returns_compilation_for_compilation_variant() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes(py);
            let err = ConstructError::Compilation {
                message: "x".to_string(),
            };
            let cls = select_exception_class(&err, &classes, py);
            assert!(cls.is(classes.get(ErrorClass::Compilation)));
        });
    }

    #[test]
    fn build_exception_instance_passes_message_and_path() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes(py);
            let cls = classes.get(ErrorClass::Stream).bind(py).clone();
            let instance =
                build_exception_instance(py, &cls, "msg", Some("root.x")).expect("build instance");

            // 验证属性被设置（与 _errors.py 行为一致）。
            let message_attr: String = instance
                .getattr("message")
                .expect("get message")
                .extract()
                .expect("extract message");
            let path_attr: String = instance
                .getattr("path")
                .expect("get path")
                .extract()
                .expect("extract path");
            assert_eq!(message_attr, "msg");
            assert_eq!(path_attr, "root.x");
        });
    }

    #[test]
    fn build_exception_instance_accepts_no_path() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes(py);
            let cls = classes.get(ErrorClass::Compilation).bind(py).clone();
            let instance =
                build_exception_instance(py, &cls, "compilation failed", None).expect("build");

            let path_attr = instance.getattr("path").expect("get path");
            assert!(path_attr.is_none(), "path should default to None");
        });
    }

    #[test]
    fn pyerr_from_construct_error_uses_test_classes_when_set() {
        ensure_python();
        Python::with_gil(|py| {
            // 直接测试 select + build 路径（不污染全局 EXCEPTIONS）。
            let classes = build_test_classes(py);
            let err = ConstructError::Stream {
                message: "boom".to_string(),
                path: "root.x".to_string(),
            };
            let cls = select_exception_class(&err, &classes, py);
            let instance =
                build_exception_instance(py, cls, "boom", Some("root.x")).expect("build");
            let pyerr = PyErr::from_value_bound(instance);

            assert!(
                pyerr.is_instance_bound(py, classes.get(ErrorClass::Stream).bind(py)),
                "should be StreamError"
            );
            assert!(
                !pyerr.is_instance_bound(py, classes.get(ErrorClass::FormatField).bind(py)),
                "should not be FormatFieldError"
            );
        });
    }

    // ======================================================================
    // push_path_segment（错误路径延迟重建）
    // ======================================================================

    #[test]
    fn push_path_segment_on_root_base() {
        // 叶节点错误路径为 "root"，父 StructNode 插入字段名。
        let mut err = ConstructError::Stream {
            message: "expected 4".to_string(),
            path: "root".to_string(),
        };
        err.push_path_segment("b");
        assert_eq!(err.path(), Some("root.b"));
    }

    #[test]
    fn push_path_segment_on_empty_base() {
        // 占位路径（set_item 的 From<PyErr> 路径为空）。
        let mut err = ConstructError::Generic {
            message: "x".to_string(),
            path: String::new(),
        };
        err.push_path_segment("b");
        assert_eq!(err.path(), Some("root.b"));
    }

    #[test]
    fn push_path_segment_nested_rebuilds_correct_order() {
        // 内层 StructNode 已重建 "root.c"，外层插入 "inner" → "root.inner.c"。
        let mut err = ConstructError::Stream {
            message: "expected 4".to_string(),
            path: "root.c".to_string(),
        };
        err.push_path_segment("inner");
        assert_eq!(err.path(), Some("root.inner.c"));
    }

    #[test]
    fn push_path_segment_deeply_nested() {
        // 模拟三层嵌套：root → outer → inner → leaf
        let mut err = ConstructError::Stream {
            message: "x".to_string(),
            path: "root".to_string(),
        };
        err.push_path_segment("leaf"); // 最内层 StructNode
        assert_eq!(err.path(), Some("root.leaf"));
        err.push_path_segment("inner"); // 中间 StructNode
        assert_eq!(err.path(), Some("root.inner.leaf"));
        err.push_path_segment("outer"); // 最外层 StructNode
        assert_eq!(err.path(), Some("root.outer.inner.leaf"));
    }

    #[test]
    fn push_path_segment_preserves_message() {
        let mut err = ConstructError::FormatField {
            message: "struct '>I' error".to_string(),
            path: "root".to_string(),
        };
        err.push_path_segment("value");
        assert_eq!(err.message(), Some("struct '>I' error"));
        assert_eq!(err.path(), Some("root.value"));
    }

    #[test]
    fn push_path_segment_on_compilation_error_is_noop() {
        // 编译期错误无 path，push_path_segment 仍写入 root.segment（不丢失信息）。
        let mut err = ConstructError::Compilation {
            message: "bad schema".to_string(),
        };
        err.push_path_segment("field");
        // 编译期错误 path() 返回 None，set_path 对其无操作。
        assert_eq!(err.path(), None);
    }

    #[test]
    fn push_path_segment_on_expr_errors_sets_path() {
        // Expr* 变体携带 path 字段，push_path_segment 能正确写入。
        let mut err = ConstructError::ExprFieldMissing {
            field: "count".to_string(),
            path: String::new(),
        };
        err.push_path_segment("data");
        assert_eq!(err.path(), Some("root.data"));

        let mut err2 = ConstructError::ExprDivByZero {
            message: "division by zero".to_string(),
            path: String::new(),
        };
        err2.push_path_segment("ratio");
        assert_eq!(err2.path(), Some("root.ratio"));

        let mut err3 = ConstructError::ExprStackUnderflow {
            path: String::new(),
        };
        err3.push_path_segment("computed");
        assert_eq!(err3.path(), Some("root.computed"));
    }

    // ======================================================================
    // push_path_index（Array 系列 lazy path 模式）
    // ======================================================================

    #[test]
    fn push_path_index_on_root_base() {
        // 叶节点错误路径为 "root"，父 ArrayNode 插入数组索引。
        let mut err = ConstructError::Stream {
            message: "expected 1".to_string(),
            path: "root".to_string(),
        };
        err.push_path_index(2);
        assert_eq!(err.path(), Some("root[2]"));
    }

    #[test]
    fn push_path_index_on_empty_base() {
        // 占位路径（From<PyErr> 路径为空）。
        let mut err = ConstructError::Generic {
            message: "x".to_string(),
            path: String::new(),
        };
        err.push_path_index(0);
        assert_eq!(err.path(), Some("root[0]"));
    }

    #[test]
    fn push_path_index_nested_arrays() {
        // 嵌套 Array：外层 push_index(1) 后内层 push_index(2)
        // 模拟 Array[2] Array[1] Byte：内层先重建 → "root[2]"，外层再重建 → "root[1][2]"
        let mut err = ConstructError::Stream {
            message: "expected 1".to_string(),
            path: "root".to_string(),
        };
        err.push_path_index(2); // 内层 Array（i=2）
        assert_eq!(err.path(), Some("root[2]"));
        err.push_path_index(1); // 外层 Array（i=1）
        assert_eq!(err.path(), Some("root[1][2]"));
    }

    #[test]
    fn push_path_index_then_segment() {
        // Array 在外层，Struct 在内层：先 push_index(1) 后 push_segment("x")
        // 模拟 Array[1] Struct{x: Byte}：内层 Struct 先重建 → "root.x"，外层 Array 再重建 → "root[1].x"
        let mut err = ConstructError::Stream {
            message: "x".to_string(),
            path: "root".to_string(),
        };
        err.push_path_segment("x"); // 内层 Struct（字段 x）
        assert_eq!(err.path(), Some("root.x"));
        err.push_path_index(1); // 外层 Array（i=1）
        assert_eq!(err.path(), Some("root[1].x"));
    }

    #[test]
    fn push_path_segment_then_index() {
        // Struct 在外层，Array 在内层：先 push_segment("x") 后 push_index(1)
        // 模拟 Struct{x: Array[1] Byte}：内层 Array 先重建 → "root[1]"，外层 Struct 再重建 → "root.x[1]"
        let mut err = ConstructError::Stream {
            message: "x".to_string(),
            path: "root".to_string(),
        };
        err.push_path_index(1); // 内层 Array（i=1）
        assert_eq!(err.path(), Some("root[1]"));
        err.push_path_segment("x"); // 外层 Struct（字段 x）
        assert_eq!(err.path(), Some("root.x[1]"));
    }

    #[test]
    fn push_path_index_deeply_nested() {
        // 模拟 Array[1] Struct{x: Array[2] Byte}：叶错误路径重建为 "root[1].x[2]"
        // 重建顺序（从叶到根）：
        //   1. innermost Array(2) push_index(2): "root" → "root[2]"
        //   2. Struct push_segment("x"): "root[2]" → "root.x[2]"
        //   3. outer Array(1) push_index(1): "root.x[2]" → "root[1].x[2]"
        let mut err = ConstructError::Stream {
            message: "expected 1".to_string(),
            path: "root".to_string(),
        };
        err.push_path_index(2);
        assert_eq!(err.path(), Some("root[2]"));
        err.push_path_segment("x");
        assert_eq!(err.path(), Some("root.x[2]"));
        err.push_path_index(1);
        assert_eq!(err.path(), Some("root[1].x[2]"));
    }

    #[test]
    fn push_path_index_preserves_message() {
        // 验证 message 字段不被 push_path_index 修改。
        let mut err = ConstructError::FormatField {
            message: "struct '>I' error".to_string(),
            path: "root".to_string(),
        };
        err.push_path_index(3);
        assert_eq!(err.message(), Some("struct '>I' error"));
        assert_eq!(err.path(), Some("root[3]"));
    }

    #[test]
    fn push_path_index_on_compilation_error_is_noop() {
        // 编译期错误无 path，push_path_index 不操作。
        let mut err = ConstructError::Compilation {
            message: "bad schema".to_string(),
        };
        err.push_path_index(5);
        assert_eq!(err.path(), None);
    }

    #[test]
    fn push_path_index_works_on_all_runtime_variants() {
        // 验证 push_path_index 对所有运行时变体（携带 path 字段）都生效。
        let mut range_err = ConstructError::Range {
            message: "x".to_string(),
            path: "root".to_string(),
        };
        range_err.push_path_index(0);
        assert_eq!(range_err.path(), Some("root[0]"));

        let mut repeat_err = ConstructError::Repeat {
            message: "x".to_string(),
            path: "root".to_string(),
        };
        repeat_err.push_path_index(1);
        assert_eq!(repeat_err.path(), Some("root[1]"));

        let mut stopfield_err = ConstructError::StopField {
            path: "root".to_string(),
        };
        stopfield_err.push_path_index(2);
        assert_eq!(stopfield_err.path(), Some("root[2]"));
    }

    // ======================================================================
    // From<PyErr> for ConstructError（set_item 裸 ? 直接传播）
    // ======================================================================

    // ======================================================================
    // 错误路径 fast-path 测试
    // ======================================================================

    /// 辅助：按 spec 表生成对齐生产 `_errors.py` 行为的异常层次（带
    /// `__init__`/`__str__`；用于 fast-path 绕过 `__init__` 后的行为验证）。
    fn build_test_classes_aligned(py: Python<'_>) -> ExceptionClasses {
        let base = ERROR_CLASS_SPECS[ErrorClass::ConstructErrorBase as usize].python_name;
        let mut code = concat!(
            "class __BASE__(Exception):\n",
            "    def __init__(self, message='', path=None):\n",
            "        self.message = message\n",
            "        self.path = path\n",
            "        if path is not None:\n",
            "            full = \"Error in path {}\\n{}\".format(path, message)\n",
            "        else:\n",
            "            full = message\n",
            "        super().__init__(full)\n",
            "    def __str__(self):\n",
            "        if self.path is not None:\n",
            "            return \"Error in path {}\\n{}\".format(self.path, self.message)\n",
            "        return self.message\n",
        )
        .replace("__BASE__", base);
        for spec in &ERROR_CLASS_SPECS {
            if spec.class != ErrorClass::ConstructErrorBase {
                code.push_str(&format!("class {}({}): pass\n", spec.python_name, base));
            }
        }
        py.run_bound(&code, None, None)
            .expect("run aligned test classes definition");

        let get = |name: &str| -> Py<PyType> {
            py.eval_bound(name, None, None)
                .unwrap_or_else(|e| panic!("get {}: {}", name, e))
                .extract::<Py<PyType>>()
                .expect("extract PyType")
        };
        exception_classes_from_getter(get)
    }

    /// `is_builtin_class` 指针比较仅匹配确切内置类（不匹配用户子类）。
    #[test]
    fn is_builtin_class_matches_cached_ptrs_only() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes(py);

            // 内置类的指针应被识别。
            assert!(
                classes.is_builtin_class(classes.get(ErrorClass::Stream).as_ptr()),
                "StreamError 应被识别为内置类"
            );
            assert!(
                classes.is_builtin_class(classes.get(ErrorClass::StopField).as_ptr()),
                "StopFieldError 应被识别为内置类"
            );

            // 用户子类（在 Python 中实时定义）应被识别为非内置类。
            let user_cls: Py<PyType> = py
                .eval_bound("type('MyError', (StreamError,), {})", None, None)
                .unwrap()
                .extract()
                .unwrap();
            assert!(
                !classes.is_builtin_class(user_cls.as_ptr()),
                "用户子类 MyError 不应被识别为内置类"
            );
        });
    }

    /// fast-path：内置 StreamError + path → 返回 Some(PyErr)，
    /// 实例的 message/path/args 属性正确设置。
    #[test]
    fn try_fast_path_alloc_builtin_stream_with_path() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes_aligned(py);
            let cls = classes.get(ErrorClass::Stream).bind(py);

            let pyerr = try_fast_path_alloc(py, cls, &classes, "boom", Some("root.x"));
            let pyerr = pyerr.expect("fast-path 应返回 Some(PyErr) for 内置类");

            // 验证 PyErr 实例的 message / path / args 属性。
            let value = pyerr.value_bound(py);
            let message: String = value
                .getattr("message")
                .expect("get message")
                .extract()
                .expect("extract message");
            assert_eq!(message, "boom");

            let path: String = value
                .getattr("path")
                .expect("get path")
                .extract()
                .expect("extract path");
            assert_eq!(path, "root.x");

            // args = (message,) 而非 (full,)（有意设计，str(e) 不依赖 args）。
            let args_repr: String = value
                .getattr("args")
                .expect("get args")
                .repr()
                .expect("repr args")
                .to_string();
            assert_eq!(args_repr, "('boom',)");

            // 验证类型名（fast-path 不应改变类型）。
            let type_name: String = value.get_type().name().expect("type name").to_string();
            assert_eq!(type_name, "StreamError");
        });
    }

    /// fast-path：内置 CompilationError + path=None → 实例 path 属性为 None。
    #[test]
    fn try_fast_path_alloc_builtin_compilation_with_none_path() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes_aligned(py);
            let cls = classes.get(ErrorClass::Compilation).bind(py);

            let pyerr = try_fast_path_alloc(py, cls, &classes, "bad schema", None);
            let pyerr = pyerr.expect("fast-path 应返回 Some(PyErr) for 内置 CompilationError");

            let value = pyerr.value_bound(py);

            // path 属性应为 None（path=None → SetAttr Py_None）。
            let path_obj = value.getattr("path").expect("get path");
            assert!(path_obj.is_none(), "path 应为 None");

            // args = (message,)。
            let args_repr: String = value
                .getattr("args")
                .expect("get args")
                .repr()
                .expect("repr args")
                .to_string();
            assert_eq!(args_repr, "('bad schema',)");
        });
    }

    /// fast-path：全部缓存的内置异常类都被识别（覆盖测试，避免遗漏某个类）。
    #[test]
    fn try_fast_path_alloc_all_builtin_classes_recognized() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes_aligned(py);

            for spec in &ERROR_CLASS_SPECS {
                let cls = classes.get(spec.class).bind(py);
                let pyerr = try_fast_path_alloc(py, cls, &classes, "msg", Some("p"));
                assert!(
                    pyerr.is_some(),
                    "fast-path 应识别内置类 {} (ptr={:p})",
                    spec.python_name,
                    cls.as_ptr()
                );
            }
        });
    }

    /// 用户子类化的异常返回 None，
    /// 信号调用方走慢路径（call1）以调用用户的 __init__。
    #[test]
    fn try_fast_path_alloc_user_subclass_returns_none() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes_aligned(py);

            // 在 Python 中定义 StreamError 的子类（含自定义 __init__）。
            let code = concat!(
                "class MyStreamError(StreamError):\n",
                "    def __init__(self, message='', path=None):\n",
                "        super().__init__(message, path)\n",
                "        self.extra = 'custom_marker'\n",
            );
            py.run_bound(code, None, None)
                .expect("define MyStreamError");

            let user_cls: Bound<'_, PyType> = py
                .eval_bound("MyStreamError", None, None)
                .unwrap()
                .extract::<Bound<'_, PyType>>()
                .unwrap();

            // fast-path 应返回 None（信号慢路径）—— 否则会绕过 MyStreamError.__init__，
            // 丢失 self.extra 标记（破坏用户代码）。
            let result = try_fast_path_alloc(py, &user_cls, &classes, "msg", Some("p"));
            assert!(
                result.is_none(),
                "fast-path 必须对用户子类返回 None，否则 __init__ 不被调用（破坏行为兼容）"
            );
        });
    }

    /// 用户子类化时，慢路径 [`build_exception_instance`]
    /// 调用用户的 __init__（self.extra 被正确设置）。
    ///
    /// 这是行为兼容性验证：子类化异常的用户自定义行为不被破坏。
    #[test]
    fn slow_path_invokes_user_subclass_init() {
        ensure_python();
        Python::with_gil(|py| {
            // build_test_classes_aligned 用于在 Python 解释器中定义 StreamError 等基类，
            // 返回的 ExceptionClasses 本身不直接使用（MyStreamError 通过继承 StreamError
            // 间接受益）。
            let _classes = build_test_classes_aligned(py);

            let code = concat!(
                "class MyStreamError(StreamError):\n",
                "    def __init__(self, message='', path=None):\n",
                "        super().__init__(message, path)\n",
                "        self.extra = 'custom_marker'\n",
            );
            py.run_bound(code, None, None)
                .expect("define MyStreamError");

            let user_cls: Bound<'_, PyType> = py
                .eval_bound("MyStreamError", None, None)
                .unwrap()
                .extract::<Bound<'_, PyType>>()
                .unwrap();

            // 慢路径 call1：应调用 MyStreamError.__init__。
            let instance =
                build_exception_instance(py, &user_cls, "boom", Some("root.x")).expect("slow path");

            // extra 属性应被设置（__init__ 被调用的直接证据）。
            let extra: String = instance
                .getattr("extra")
                .expect("get extra")
                .extract()
                .expect("extract extra");
            assert_eq!(extra, "custom_marker", "用户子类 __init__ 必须被调用");

            // message/path 也应正确设置（通过 super().__init__ 链）。
            let message: String = instance.getattr("message").unwrap().extract().unwrap();
            let path: String = instance.getattr("path").unwrap().extract().unwrap();
            assert_eq!(message, "boom");
            assert_eq!(path, "root.x");
        });
    }

    /// 行为对齐：fast-path 实例的 `str(e)` 与慢路径一致（依赖 __str__ 重写，
    /// 不依赖 args）。
    #[test]
    fn fast_path_str_matches_slow_path_when_path_set() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes_aligned(py);
            let cls = classes.get(ErrorClass::Stream).bind(py);

            // fast-path 实例
            let fast_pyerr =
                try_fast_path_alloc(py, cls, &classes, "boom", Some("root.x")).expect("fast-path");
            let fast_str: String = fast_pyerr.value_bound(py).str().expect("str").to_string();

            // 慢路径实例
            let slow_instance =
                build_exception_instance(py, cls, "boom", Some("root.x")).expect("slow");
            let slow_str: String = slow_instance.str().expect("str").to_string();

            // 两者 str(e) 一致（__str__ 基于 self.path + self.message，与 args 无关）。
            assert_eq!(
                fast_str, slow_str,
                "fast-path str(e) 应与慢路径一致（生产 __str__ 重写）"
            );
            assert!(
                fast_str.contains("Error in path root.x"),
                "str(e) 应包含 path：{}",
                fast_str
            );
            assert!(
                fast_str.contains("boom"),
                "str(e) 应包含 message：{}",
                fast_str
            );
        });
    }

    /// 行为差异（有意设计）：fast-path 的 args=(message,)
    /// 而慢路径的 args=(full,)。repr 因此不同，str(e) 保持一致。
    #[test]
    fn fast_path_args_differs_from_slow_path_by_design() {
        ensure_python();
        Python::with_gil(|py| {
            let classes = build_test_classes_aligned(py);
            let cls = classes.get(ErrorClass::Stream).bind(py);

            // fast-path: args = (message,) = ('boom',)
            let fast_pyerr =
                try_fast_path_alloc(py, cls, &classes, "boom", Some("root.x")).expect("fast-path");
            let fast_args: String = fast_pyerr
                .value_bound(py)
                .getattr("args")
                .unwrap()
                .repr()
                .unwrap()
                .to_string();

            // 慢路径: args = (full,) = ('Error in path root.x\nboom',)
            let slow_instance =
                build_exception_instance(py, cls, "boom", Some("root.x")).expect("slow");
            let slow_args: String = slow_instance
                .getattr("args")
                .unwrap()
                .repr()
                .unwrap()
                .to_string();

            // 两者应不同（args 内容不同）。
            assert_ne!(
                fast_args, slow_args,
                "fast-path args 应与慢路径不同（有意设计）"
            );
            assert_eq!(fast_args, "('boom',)");
            assert!(slow_args.contains("Error in path root.x"));
        });
    }

    fn test_errors_module<'py>(
        py: Python<'py>,
        missing: Option<&str>,
    ) -> Bound<'py, pyo3::types::PyModule> {
        let types = py.import_bound("types").expect("types");
        let module_type = types.getattr("ModuleType").expect("ModuleType");
        let module = module_type
            .call1(("neoconstruct._errors",))
            .expect("errors module")
            .downcast_into::<pyo3::types::PyModule>()
            .expect("module");
        for spec in &ERROR_CLASS_SPECS {
            if Some(spec.python_name) == missing {
                continue;
            }
            let cls = py
                .eval_bound(spec.python_name, None, None)
                .unwrap_or_else(|e| panic!("get class {}: {}", spec.python_name, e));
            module.setattr(spec.python_name, cls).expect("set class");
        }
        let timestamp = py
            .eval_bound("type('TimestampError', (Exception,), {})", None, None)
            .expect("TimestampError");
        module
            .setattr(PYTHON_ONLY_EXCEPTION_CLASSES[0], timestamp)
            .expect("set TimestampError");
        module
    }

    #[test]
    fn exception_class_table_is_complete_and_matches_errors_all() {
        assert_eq!(ERROR_CLASS_COUNT, 28);
        assert_eq!(ERROR_CLASS_SPECS.len(), ERROR_CLASS_COUNT);
        let mut classes = HashSet::new();
        let mut names = HashSet::new();
        for (index, spec) in ERROR_CLASS_SPECS.iter().enumerate() {
            assert_eq!(spec.class as usize, index, "{}", spec.python_name);
            assert!(
                classes.insert(spec.class),
                "duplicate class {:?}",
                spec.class
            );
            assert!(
                names.insert(spec.python_name),
                "duplicate name {}",
                spec.python_name
            );
        }
        assert_eq!(classes.len(), ERROR_CLASS_COUNT);
        assert_eq!(names.len(), ERROR_CLASS_COUNT);
        assert_eq!(PYTHON_ONLY_EXCEPTION_CLASSES, &["TimestampError"]);
        assert!(PYTHON_ONLY_EXCEPTION_CLASSES
            .iter()
            .all(|name| !names.contains(name)));

        // 对账实际 `_errors.__all__`（含 ConstructError 基类；TimestampError 为 Python-only）。
        let source = include_str!("../python/neoconstruct/_errors.py");
        let start = source.find("__all__ = [").expect("__all__ start");
        let rest = &source[start..];
        let end = rest.find(']').expect("__all__ end");
        let actual: Vec<String> = rest[..end]
            .split('"')
            .skip(1)
            .step_by(2)
            .map(|s| s.to_string())
            .collect();
        let mut expected: Vec<String> = ERROR_CLASS_SPECS
            .iter()
            .map(|spec| spec.python_name.to_string())
            .collect();
        expected.extend(
            PYTHON_ONLY_EXCEPTION_CLASSES
                .iter()
                .map(|name| (*name).to_string()),
        );
        let mut actual_sorted = actual.clone();
        actual_sorted.sort();
        let mut expected_sorted = expected.clone();
        expected_sorted.sort();
        assert_eq!(actual_sorted, expected_sorted);
        assert_eq!(actual.len(), expected.len());
        assert_eq!(
            actual_sorted.len(),
            actual_sorted.iter().collect::<HashSet<_>>().len()
        );
    }

    #[test]
    fn load_exception_classes_checks_identity_and_missing_class() {
        ensure_python();
        Python::with_gil(|py| {
            let _ = build_test_classes_aligned(py);
            let full = test_errors_module(py, None);
            let classes = load_exception_classes(&full).expect("load full table");
            for spec in &ERROR_CLASS_SPECS {
                let expected = full.getattr(spec.python_name).expect("class attr");
                assert_eq!(
                    classes.get(spec.class).as_ptr(),
                    expected.as_ptr(),
                    "{}",
                    spec.python_name
                );
                assert!(
                    classes.is_builtin_class(expected.as_ptr()),
                    "{} should be builtin",
                    spec.python_name
                );
            }
            let timestamp = full.getattr("TimestampError").expect("TimestampError");
            assert!(!classes.is_builtin_class(timestamp.as_ptr()));
            assert!(!ERROR_CLASS_SPECS
                .iter()
                .any(|spec| spec.python_name == "TimestampError"));
            let subclass = py
                .eval_bound("type('MyStreamForCache', (StreamError,), {})", None, None)
                .expect("subclass");
            assert!(!classes.is_builtin_class(subclass.as_ptr()));

            let missing = test_errors_module(py, Some("NamedTupleError"));
            let err = load_exception_classes(&missing).expect_err("missing class must fail");
            assert!(
                format!("{}", err).contains("NamedTupleError"),
                "err: {}",
                err
            );
        });
    }

    fn ensure_test_exception_cache(py: Python<'_>) {
        if EXCEPTIONS.get(py).is_some() {
            return;
        }
        let _ = build_test_classes_aligned(py);
        let full = test_errors_module(py, None);
        let types = py.import_bound("types").expect("types");
        let module_type = types.getattr("ModuleType").expect("ModuleType");
        let sys = py.import_bound("sys").expect("sys");
        let modules = sys
            .getattr("modules")
            .expect("modules")
            .downcast_into::<PyDict>()
            .expect("modules dict");
        let package = match modules.get_item("neoconstruct").expect("get package") {
            Some(pkg) => pkg,
            None => module_type.call1(("neoconstruct",)).expect("package"),
        };
        package
            .setattr("_errors", full.clone())
            .expect("set _errors");
        modules
            .set_item("neoconstruct", package)
            .expect("set package");
        modules
            .set_item("neoconstruct._errors", full)
            .expect("set errors");
        init_exception_classes(py).expect("init test exception cache");
    }

    fn sample_errors(py: Python<'_>) -> Vec<(ConstructError, ErrorClass)> {
        let m = || "message".to_string();
        let p = || "root.value".to_string();
        let original = || {
            let cls = py
                .eval_bound("type('OriginalError', (Exception,), {})", None, None)
                .expect("OriginalError");
            let inst = cls.call1(("original",)).expect("original instance");
            PyErr::from_value_bound(inst)
        };
        let user = |error: ConstructError| ConstructError::User {
            site: CallSite::AdapterDecode,
            cause: pyo3::exceptions::PyValueError::new_err("cause"),
            error: Box::new(error),
        };
        vec![
            (
                ConstructError::Stream {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Stream,
            ),
            (
                ConstructError::FormatField {
                    message: m(),
                    path: p(),
                },
                ErrorClass::FormatField,
            ),
            (
                ConstructError::FieldLength {
                    message: m(),
                    path: p(),
                },
                ErrorClass::FieldLength,
            ),
            (
                ConstructError::Sizeof {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Sizeof,
            ),
            (
                ConstructError::Compilation { message: m() },
                ErrorClass::Compilation,
            ),
            (
                ConstructError::UnresolvedReference { message: m() },
                ErrorClass::UnresolvedReference,
            ),
            (
                ConstructError::Generic {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Generic,
            ),
            (
                ConstructError::BuildValueMissing {
                    field: "x".into(),
                    path: p(),
                },
                ErrorClass::FieldValueMissing,
            ),
            (
                ConstructError::ExprType {
                    field: "x".into(),
                    expected: "int".into(),
                    path: p(),
                },
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::ExprFieldMissing {
                    field: "x".into(),
                    path: p(),
                },
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::ExprContext {
                    message: m(),
                    path: p(),
                },
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::ExprDivByZero {
                    message: m(),
                    path: p(),
                },
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::ExprOverflow {
                    message: m(),
                    path: p(),
                },
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::ExprStackUnderflow { path: p() },
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::BitField {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Stream,
            ),
            (
                ConstructError::Integer {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Integer,
            ),
            (
                ConstructError::Padding {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Padding,
            ),
            (
                ConstructError::Range {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Range,
            ),
            (
                ConstructError::Repeat {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Repeat,
            ),
            (
                ConstructError::StopField { path: p() },
                ErrorClass::StopField,
            ),
            (
                ConstructError::IndexField {
                    message: m(),
                    path: p(),
                },
                ErrorClass::IndexField,
            ),
            (
                ConstructError::String {
                    message: m(),
                    path: p(),
                },
                ErrorClass::String,
            ),
            (
                ConstructError::Explicit {
                    message: m(),
                    path: p(),
                    original: original(),
                },
                ErrorClass::Explicit,
            ),
            (
                ConstructError::Select {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Select,
            ),
            (
                ConstructError::Const {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Const,
            ),
            (
                ConstructError::Check {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Check,
            ),
            (
                ConstructError::Checksum {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Checksum,
            ),
            (
                ConstructError::Terminated {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Terminated,
            ),
            (
                ConstructError::CancelParsing {
                    path: p(),
                    original: original(),
                },
                ErrorClass::CancelParsing,
            ),
            (
                ConstructError::Mapping {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Mapping,
            ),
            (
                ConstructError::Validation {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Validation,
            ),
            (
                ConstructError::Union {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Union,
            ),
            (
                ConstructError::Rotation {
                    message: m(),
                    path: p(),
                },
                ErrorClass::Rotation,
            ),
            (
                ConstructError::NamedTuple {
                    message: m(),
                    path: p(),
                },
                ErrorClass::NamedTuple,
            ),
            (
                ConstructError::Host(pyo3::exceptions::PyValueError::new_err("host")),
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::Invariant { message: m() },
                ErrorClass::ConstructErrorBase,
            ),
            (
                user(ConstructError::Stream {
                    message: m(),
                    path: p(),
                }),
                ErrorClass::Stream,
            ),
            (
                user(ConstructError::BitField {
                    message: m(),
                    path: p(),
                }),
                ErrorClass::Stream,
            ),
            (
                user(ConstructError::ExprType {
                    field: "x".into(),
                    expected: "int".into(),
                    path: p(),
                }),
                ErrorClass::ConstructErrorBase,
            ),
            (
                ConstructError::User {
                    site: CallSite::AdapterDecode,
                    cause: pyo3::exceptions::PyValueError::new_err("outer"),
                    error: Box::new(ConstructError::User {
                        site: CallSite::AdapterDecode,
                        cause: pyo3::exceptions::PyValueError::new_err("inner"),
                        error: Box::new(ConstructError::Stream {
                            message: m(),
                            path: p(),
                        }),
                    }),
                },
                ErrorClass::Stream,
            ),
        ]
    }

    #[test]
    fn exception_classes_and_all_variant_mapping() {
        ensure_python();
        Python::with_gil(|py| {
            ensure_test_exception_cache(py);
            let classes = EXCEPTIONS.get(py).expect("cache initialized");
            let samples = sample_errors(py);
            assert_eq!(samples.len(), 40);
            for (err, expected) in &samples {
                assert_eq!(error_class_for(err), *expected, "{:?}", err);
                let selected = select_exception_class(err, classes, py);
                assert_eq!(selected.as_ptr(), classes.get(*expected).as_ptr());
                if matches!(
                    err,
                    ConstructError::Host(_)
                        | ConstructError::Explicit { .. }
                        | ConstructError::CancelParsing { .. }
                ) {
                    continue;
                }
                let pyerr = construct_error_to_pyerr(err, py);
                assert!(
                    pyerr.is_instance_bound(py, classes.get(*expected).bind(py)),
                    "{:?} should become {:?}",
                    err,
                    expected
                );
                if matches!(err, ConstructError::User { .. }) {
                    let value = pyerr.value_bound(py);
                    assert_eq!(
                        value
                            .getattr("call_site")
                            .unwrap()
                            .extract::<String>()
                            .unwrap(),
                        "adapter_decode"
                    );
                    assert!(value
                        .getattr("__cause__")
                        .unwrap()
                        .is_instance_of::<PyValueError>());
                }
            }
        });
    }

    #[test]
    fn explicit_cancel_and_host_keep_original_exception() {
        ensure_python();
        Python::with_gil(|py| {
            ensure_test_exception_cache(py);
            let original_cls = py
                .eval_bound("type('OriginalError', (Exception,), {})", None, None)
                .expect("OriginalError");
            for expected in [ErrorClass::Explicit, ErrorClass::CancelParsing] {
                let inst = original_cls.call1(("original",)).expect("instance");
                let original_ptr = inst.as_ptr();
                let original = PyErr::from_value_bound(inst);
                let err = if expected == ErrorClass::Explicit {
                    ConstructError::Explicit {
                        message: "m".into(),
                        path: "p".into(),
                        original,
                    }
                } else {
                    ConstructError::CancelParsing {
                        path: "p".into(),
                        original,
                    }
                };
                assert_eq!(error_class_for(&err), expected);
                let pyerr = construct_error_to_pyerr(&err, py);
                assert_eq!(pyerr.value_bound(py).as_ptr(), original_ptr);
                assert!(pyerr.is_instance_bound(py, &original_cls));
            }

            let original = pyo3::exceptions::PyValueError::new_err("host");
            let original_ptr = original.value_bound(py).as_ptr();
            let err = ConstructError::Host(original);
            assert_eq!(error_class_for(&err), ErrorClass::ConstructErrorBase);
            let pyerr = construct_error_to_pyerr(&err, py);
            assert_eq!(pyerr.value_bound(py).as_ptr(), original_ptr);
            assert!(pyerr.is_instance_of::<PyValueError>(py));
        });
    }
}
