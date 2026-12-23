//! 层/职责：L5b Schema 编译（同文件含 L5a 的 `compile_schema` 入口与类声明校验）—— 描述符 → Node 执行树。
//! 单元测试位于同目录 `tests.rs`（`#[cfg(test)] mod tests;`）。
//!
//! ## 一次 FFI 穿越
//!
//! `compile_schema` 是 Python→Rust 的编译期 FFI 入口，在 `__init_subclass__`
//! 中调用一次。Rust 内部遍历描述符列表，识别描述符种类并读取参数，构建对应的
//! 执行树节点（[`crate::nodes::Node`]），最终组装为
//! [`crate::schema::CompiledSchema`] 返回。编译期参数只接受精确内置对象
//! （经 [`crate::value_gate`] 的 `compile_*` 读取；非精确对象是 `CompilationError`）。
//!
//! ## 描述符类型识别策略
//!
//! 见 `build_node_from_descriptor`。按优先级：
//! 1. Rust pyclass 描述符（pyo3 `extract` 向下转型）：`FormatFieldDescriptor`、
//!    `BytesDescriptor`、`GreedyBytesDescriptor`、`BytesIntegerDescriptor`
//! 2. StructMixin 子类（类型上有 `_construct_compiled`）→ [`Node::StructRef`]
//! 3. 其余纯 Python 描述符：按 `type(desc).__name__` 分派到对应 `build_*_node`
//!    （定义在 `_descriptors.py` / `_conditional.py` / `_mixin.py`）
//! 4. 类名未命中时的兜底：Adapter 形态（类型命名空间同时定义可调用
//!    `_decode`/`_encode`）→ [`Node::AdapterCallback`]
//! 5. 全部失败 → `ConstructError::Compilation`
//!
//! ## 前向引用处理
//!
//! 当描述符是 StructMixin 子类但尚未完成编译（延迟桩），编译器仍构建
//! [`Node::StructRef`](crate::nodes::struct_ref::StructRefNode)（存类引用）。
//! 运行时通过 `cls._construct_compiled` 动态解析。
// pyo3 0.22 的 #[pyfunction] 宏在展开返回 PyResult<T> 的包装代码时，
// 会生成 `PyErr.into()` 形式的冗余转换，触发 clippy::useless_conversion。
// 这是宏的已知行为（不是用户代码问题），在此模块级别抑制该 lint。
// 后续升级 pyo3 版本后若修复，可移除此属性。
#![allow(clippy::useless_conversion)]
// clippy 对带文档注释的 thread_local! 宏误报 missing_const_for_thread_local（初始化器已是 const）。
#![allow(clippy::missing_const_for_thread_local)]

use crate::call_user::{call_user_with, CallSite};
use crate::descriptors::{
    BytesDescriptor, BytesIntegerDescriptor, FormatFieldDescriptor, GreedyBytesDescriptor,
};
use crate::error::ConstructError;
use crate::expr::{ExprOp, ExprProgram};
use crate::nodes::adapter_callback::AdapterCallbackNode;
use crate::nodes::aligned::AlignedNode;
use crate::nodes::array::{ArrayNode, CountSource};
use crate::nodes::bit_padding::BitPaddingNode;
use crate::nodes::bits_integer::{BitsIntegerNode, MAX_BITS_INTEGER};
use crate::nodes::bitwise::BitwiseNode;
use crate::nodes::bytes::{BytesLength, BytesNode};
use crate::nodes::bytes_integer::BytesIntegerNode;
use crate::nodes::bytewise::BytewiseNode;
use crate::nodes::check_node::CheckNode;
use crate::nodes::checksum::{BuiltinHash, BytesSource, ChecksumNode, HashFunc};
use crate::nodes::computed::ComputedNode;
use crate::nodes::const_node::ConstNode;
use crate::nodes::default_node::DefaultNode;
use crate::nodes::element::ElementNode;
use crate::nodes::enum_node::EnumNode;
use crate::nodes::flags_enum::FlagsEnumNode;
use crate::nodes::focused_seq::{FocusedSeqField, FocusedSeqNode};
use crate::nodes::format_field::FormatFieldNode;
use crate::nodes::greedy_bytes::GreedyBytesNode;
use crate::nodes::greedy_range::GreedyRangeNode;
use crate::nodes::hex::{load_hex_display_classes, load_hexdump_display_classes, HexNode};
use crate::nodes::hex_dump::HexDumpNode;
use crate::nodes::if_then_else::IfThenElseNode;
use crate::nodes::index::IndexNode;
use crate::nodes::mapping::MappingNode;
use crate::nodes::named_tuple::{NamedTupleMode, NamedTupleNode};
use crate::nodes::one_of::{NoneOfNode, OneOfNode};
use crate::nodes::padding::PaddingNode;
use crate::nodes::pass::PassNode;
use crate::nodes::peek::PeekNode;
use crate::nodes::pointer::{PointerNode, PointerOffset};
use crate::nodes::prefixed::PrefixedNode;
use crate::nodes::prefixed_array::PrefixedArrayNode;
use crate::nodes::probe::ProbeNode;
use crate::nodes::process_rotate_left::ProcessRotateLeftNode;
use crate::nodes::process_xor::{ProcessXorNode, XorPad};
use crate::nodes::raw_copy::RawCopyNode;
use crate::nodes::rebuild::RebuildNode;
use crate::nodes::repeat_until::RepeatUntilNode;
use crate::nodes::seek::{SeekNode, SeekOffset};
use crate::nodes::select::SelectNode;
use crate::nodes::sequence::{SequenceField, SequenceNode};
use crate::nodes::stop_if::{StopIfCondition, StopIfNode};
use crate::nodes::strings::encoding::Encoding;
use crate::nodes::strings::{
    CStringNode, GreedyStringNode, NullStrippedNode, NullTerminatedNode, PaddedStringNode,
    PascalStringNode,
};
use crate::nodes::struct_node::{
    FieldMode, FieldName, InitDefault, StructField, StructNode, ValueKind,
};
use crate::nodes::struct_ref::StructRefNode;
use crate::nodes::subconstruct::SubconstructNode;
use crate::nodes::switch::{SwitchCase, SwitchKey, SwitchNode};
use crate::nodes::tell::TellNode;
use crate::nodes::terminated::TerminatedNode;
use crate::nodes::transform::{ByteTransform, TransformNode};
use crate::nodes::union::{ParseFrom, UnionNode, UnionSubcon};
use crate::nodes::varint::VarIntNode;
use crate::nodes::zigzag::ZigZagNode;
use crate::nodes::{Construct, Node};
use crate::schema::CompiledSchema;
use crate::stream::Whence;
use crate::value_gate::{
    compile_bool, compile_bytes, compile_int, compile_str, compile_vec, exact_int, exact_str,
    repr_user, type_dict_lookup,
};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyFrozenSet, PyInt, PyList, PyString, PyTuple, PyType};

/// StructMixin 子类通过此属性标识自身（由纯 Python 的 StructMixin 设置）。
const STRUCTMIXIN_COMPILED_ATTR: &str = "_construct_compiled";

/// 编译 Schema 为执行树（一次 FFI 穿越）。
///
/// Python 可见签名（向后兼容）：
///
/// ```python
/// compile_schema(
///     cls: type,
///     field_names: list[str],
///     descriptors: list,
///     modes: list[str] | None = None,             # ["rw", "ro", "wo", ...]
///     expr_programs: list[dict | None] | None = None,  # 每字段的表达式程序
///     bitwise: bool = False,                       # BitStructMixin 传 True
/// ) -> CompiledSchema
/// ```
///
/// # 参数
///
/// - `cls`：用户类对象（StructMixin 子类）。用于关联编译产物与错误信息中报类名。
/// - `field_names`：字段名列表，按字段声明顺序排列。
/// - `descriptors`：字段描述符列表，与 `field_names` 按位置对应。
/// - `modes`：可选的字段模式列表（`"rw"` / `"ro"` / `"wo"`）。`None` 时所有字段
///   默认为 `"rw"`。
/// - `expr_programs`：可选的每字段表达式程序列表。长度与 `field_names` 一致，
///   每个元素为 `None`（该字段无表达式）或 Python dict（`{param_name: [expr_ops]}`）。
/// - `bitwise`：`true` 时根 `StructNode` 被包入 `BitwiseNode`
///   （对应 Python `BitStructMixin`，等价于 `Bitwise(Struct(...))`）。
///   字段树在 `bitwise=true` 上下文下编译（影响 `Padding` 描述符的选择，
///   详见 [`build_node_from_descriptor`]）。
///
/// # 返回
///
/// 编译产物 [`CompiledSchema`]（不可变的执行树，关联到 `cls`）。
///
/// # 错误
///
/// - [`ConstructError::Compilation`]：`field_names` 与 `descriptors` 长度不一致、
///   未知 mode 字符串、描述符类型未知、`cls` 不是类型、或类定义了 `__slots__`。
#[pyfunction]
#[pyo3(signature = (cls, field_names, descriptors, modes=None, expr_programs=None, bitwise=false))]
pub fn compile_schema(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    expr_programs: Option<Vec<Option<Py<PyAny>>>>,
    bitwise: bool,
) -> PyResult<CompiledSchema> {
    // 1. 校验 field_names 与 descriptors 长度一致
    if field_names.len() != descriptors.len() {
        return Err(ConstructError::Compilation {
            message: format!(
                "field_names ({}) 与 descriptors ({}) 长度不一致",
                field_names.len(),
                descriptors.len()
            ),
        }
        .into());
    }

    // 1b. 解析 modes：None → 全 Rw；Some → 逐字段解析为 FieldMode。
    //     长度必须与 field_names 一致。
    let modes_resolved: Vec<FieldMode> = match &modes {
        None => vec![FieldMode::Rw; field_names.len()],
        Some(m) => {
            if m.len() != field_names.len() {
                return Err(ConstructError::Compilation {
                    message: format!(
                        "modes ({}) 与 field_names ({}) 长度不一致",
                        m.len(),
                        field_names.len()
                    ),
                }
                .into());
            }
            m.iter()
                .map(|s| match s.as_str() {
                    "rw" => Ok(FieldMode::Rw),
                    "ro" => Ok(FieldMode::Ro),
                    "wo" => Ok(FieldMode::Wo),
                    other => Err(ConstructError::Compilation {
                        message: format!("unknown field mode: {}", other),
                    }),
                })
                .collect::<Result<_, _>>()?
        }
    };

    // 1c. 计算 has_expressions：expr_programs 中任一字段为 Some → true。
    //     RepeatUntil 终止表达式引用 Element/Index 字段，需要外层 Struct
    //     init_expr_values，此处先按 expr_programs 初步判断，节点树构建后再次提升
    //     （详见步骤 4 之后的二次扫描）。
    let has_expressions_from_programs = expr_programs
        .as_ref()
        .map(|progs| progs.iter().any(|p| p.is_some()))
        .unwrap_or(false);

    // 2. 检测 __slots__
    //    手写 __slots__ 在 __init_subclass__ 时已可见，编译期报错（fail fast）。
    //    @dataclass(slots=True) 会通过元类重建类并再次触发 __init_subclass__
    //    （新类带 __slots__），同样在类定义时被这里拒绝。
    if check_has_slots(cls)? {
        let cls_name = cls
            .name()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| "<unknown>".to_string());
        return Err(ConstructError::Compilation {
            message: format!(
                "类 {} 使用了 __slots__（含 @dataclass(slots=True)），不支持：\
                 StructMixin 的 parse 需要实例 __dict__ 注入字段。\
                 请移除 __slots__ 或使用普通 @dataclass（不要传 slots=True）。",
                cls_name
            ),
        }
        .into());
    }

    // 3. 编译期检测 __post_init__
    let has_post_init = check_has_post_init(cls);

    // 4. 逐字段构建节点（FieldName 含 interned PyString）
    let expr_programs_slice: &[Option<Py<PyAny>>] = expr_programs.as_deref().unwrap_or(&[]);
    // BL-04c：宿主字段表 guard（RAII：成功 / `?` 早退 / panic 均弹出）。
    let _host_guard = HostGuard::push(&field_names, &modes_resolved);
    let field_names_slice: &[String] = field_names.as_slice();
    let mut fields: Vec<StructField> = Vec::with_capacity(field_names.len());
    for (i, (name, desc)) in field_names.iter().zip(descriptors.iter()).enumerate() {
        let desc_bound = desc.bind(py);
        let node = build_node_from_descriptor(
            py,
            desc_bound,
            i,
            expr_programs_slice,
            field_names_slice,
            bitwise,
        )
        .map_err(|e| with_field_context(e, name))?;
        // 值来源分类：按根节点单点判定；expr_derived = 该字段的表达式
        // 程序非空（subcon 树内含表达式消费者）→ Instance 实例化降为 Optional。
        let expr_derived = expr_programs_slice.get(i).is_some_and(|p| p.is_some());
        let kind = ValueKind::classify(py, &node, expr_derived);
        // FieldName::new 创建 interned PyString 缓存。
        // mode 从解析后的 modes_resolved 取。
        let field = StructField {
            name: crate::nodes::struct_node::FieldName::new(py, name.clone()),
            node,
            mode: modes_resolved[i],
            kind,
        };
        fields.push(field);
    }

    // 4b. 实例化默认值派生（I 点，单一事实源＝ValueKind 分类；冷路径一次）。
    let init_defaults: Vec<InitDefault> = fields.iter().map(|f| f.kind.init_default(py)).collect();

    // 5. 组装根 Struct 节点（含 cls + has_post_init + has_expressions）。
    //    has_expressions 由两部分组合——
    //    (1) Python 侧 expr_programs 检测（字段表达式：Bytes(m)、Computed(...) 等）
    //    (2) Rust 侧节点树扫描（RepeatUntil 终止表达式引用 Element/Index 字段
    //        需要外层 Struct init_expr_values，否则 expr_values_buf 未初始化）。
    //    两者任一为 true → Struct 走 has_expressions=true 路径，确保 ctx.fields()
    //    注入实例 dict。
    let has_expressions_from_tree = fields.iter().any(|f| f.node.has_expressions());
    let has_expressions = has_expressions_from_programs || has_expressions_from_tree;

    let struct_root = Node::Struct(StructNode::new(
        py,
        fields,
        cls.clone().unbind(),
        has_post_init,
        has_expressions,
    ));

    // 6. bitwise=true 时，根 StructNode 被包入 BitwiseNode
    //    （对应 Python BitStructMixin → Bitwise(Struct(...))）。
    let root = if bitwise {
        Node::Bitwise(BitwiseNode::new(struct_root))
    } else {
        struct_root
    };

    // 7. 包装为 CompiledSchema（init_defaults 与根 StructNode 字段一一对应；
    //    bitwise 包裹不改变字段布局）。
    Ok(CompiledSchema::new(
        root,
        cls.clone().unbind(),
        py,
        init_defaults,
    ))
}

/// 检查类是否定义了 `__slots__`（含 MRO 查找）。
///
/// 编译期检测，命中返回 true。
///
/// # 错误
///
/// `hasattr` 内部抛出异常时返回 [`ConstructError::Generic`]。
fn check_has_slots(cls: &Bound<'_, PyType>) -> Result<bool, ConstructError> {
    // BL-03a：沿 MRO 的 tp_dict 查找，不对用户类做 getattr（可能触发 __getattribute__）。
    Ok(type_dict_lookup(cls, "__slots__").is_some_and(|v| !v.is_none()))
}

/// 检查类是否定义了 `__post_init__`（含 MRO 查找）。
///
/// 编译期检测，决定 StructNode.parse 是否在构造实例后调用
/// `instance.__post_init__()`。
fn check_has_post_init(cls: &Bound<'_, PyType>) -> bool {
    // BL-03a：只读类型命名空间（不派发描述符 / 不触发 __getattribute__）。
    type_dict_lookup(cls, "__post_init__").is_some()
}

// ---------------------------------------------------------------------------
// BL-04c：按名消费者的编译期解析（设计 §4.1）
// ---------------------------------------------------------------------------

thread_local! {
    /// 编译期包装器局部名作用域栈（Sequence/Union/FocusedSeq 进入时 push，退出 pop）。
    /// 编译在 GIL 下单线程执行；用 thread_local 避免给 ~40 个 build_* 透传新参数。
    static LOCALS_STACK: std::cell::RefCell<Vec<Vec<String>>> = const { std::cell::RefCell::new(Vec::new()) };
    /// 宿主字段名 → (idx, is_wo)，`compile_schema` 入口设置。
    /// 宿主字段表栈（每层 compile 一个条目；RAII `HostGuard` push/pop，成功/Err/panic 均恢复）。
    static HOST_STACK: std::cell::RefCell<Vec<Vec<(String, bool)>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 单次编译的宿主字段表 guard：push 当前 `(name, is_wo)`，Drop 弹出——`compile_schema`
/// 任意 `?` 早退或 panic（pyo3 边界转 PanicException，栈展开）都恢复外层状态；可重入
/// 编译（内层 compile）只看到内层表，退出后外层表原样。locals 栈由 `LocalsGuard` 独立
/// 管理，二者互不清理。
struct HostGuard;

impl HostGuard {
    fn push(field_names: &[String], modes: &[FieldMode]) -> Self {
        let table: Vec<(String, bool)> = field_names
            .iter()
            .zip(modes.iter())
            .map(|(n, m)| (n.clone(), matches!(m, FieldMode::Wo)))
            .collect();
        HOST_STACK.with(|s| s.borrow_mut().push(table));
        HostGuard
    }
}

impl Drop for HostGuard {
    fn drop(&mut self) {
        HOST_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// 当前编译层的宿主字段表（无编译进行中为 None）。
fn current_host_fields() -> Option<Vec<(String, bool)>> {
    HOST_STACK.with(|s| s.borrow().last().cloned())
}

/// 进入包装器局部作用域（RAII guard，Drop pop）。
struct LocalsGuard;

impl LocalsGuard {
    fn push(names: Vec<String>) -> Self {
        LOCALS_STACK.with(|s| s.borrow_mut().push(names));
        LocalsGuard
    }
}

impl Drop for LocalsGuard {
    fn drop(&mut self) {
        LOCALS_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// 编译期解析按名引用：先同时收集 host + locals 命中，再判定（§4.1）。
fn resolve_context_name(
    py: Python<'_>,
    name: &str,
    consumer_index: usize,
) -> Result<crate::expr::ResolvedRef, ConstructError> {
    let compile_err = |msg: String| ConstructError::Compilation { message: msg };
    let host = current_host_fields().and_then(|fields| {
        fields
            .iter()
            .enumerate()
            .find(|(_, (n, _))| n == name)
            .map(|(idx, (_, wo))| (idx, *wo))
    });
    let local_hits: Vec<usize> = LOCALS_STACK.with(|s| {
        s.borrow()
            .iter()
            .enumerate()
            .filter(|(_, names)| names.iter().any(|n| n == name))
            .map(|(level, _)| level)
            .collect()
    });
    if host.is_some() && !local_hits.is_empty() {
        return Err(compile_err(format!(
            "ambiguous context reference '{}': struct field and wrapper-local name",
            name
        )));
    }
    if local_hits.len() >= 2 {
        return Err(compile_err(format!(
            "ambiguous context reference '{}': multiple wrapper-local names",
            name
        )));
    }
    if let Some((idx, wo)) = host {
        if wo {
            return Err(compile_err(format!(
                "context reference '{}' refers to a WO (write-only) field",
                name
            )));
        }
        if idx >= consumer_index {
            return Err(compile_err(format!(
                "forward context reference '{}' (field index {} declared after the consumer at index {})",
                name, idx, consumer_index
            )));
        }
        return Ok(crate::expr::ResolvedRef::Frame(idx));
    }
    if !local_hits.is_empty() {
        return Ok(crate::expr::ResolvedRef::Local(
            pyo3::types::PyString::new_bound(py, name).unbind(),
        ));
    }
    Err(compile_err(format!(
        "unresolved context reference '{}': not a struct field or wrapper-local name \
         (nested Struct classes are isolated; Probe/Checksum/bytesfunc cannot reference outer fields)",
        name
    )))
}

/// 预扫描 subcons 中命名成员的局部名（push 到作用域后再递归编译）。
///
/// 只对**内部描述符**做属性访问：类型为 `Renamed`，或类型所属模块以 `neoconstruct.` 开头
/// 且持有精确 `str` 的 `name`（与 FocusedSeq 编译既有判定同源）。用户自定义对象不做
/// `hasattr/getattr`（不触发用户 `__getattr__`）；类型名/模块读取是类型对象自身属性。
fn collect_local_names(subcons: &Bound<'_, pyo3::types::PyList>) -> Vec<String> {
    let mut names = Vec::new();
    for sub in subcons.iter() {
        let ty = sub.get_type();
        let type_name = ty.name().map(|n| n.to_string()).unwrap_or_default();
        // `__module__` 经 tp_dict 直读（BL-03a `type_dict_lookup`，不派发用户 __getattribute__）。
        let mut internal = false;
        if let Some(module) = crate::value_gate::type_dict_lookup(&ty, "__module__") {
            if let Ok(s) = module.downcast::<pyo3::types::PyString>() {
                internal = s
                    .to_cow()
                    .map(|c| c.starts_with("neoconstruct."))
                    .unwrap_or(false);
            }
        }
        if type_name != "Renamed" && !internal {
            continue;
        }
        if let Ok(name_obj) = sub.getattr("name") {
            // 只接受精确 str（C 级 to_cow，不触发用户 __str__ 协议）。
            if let Ok(s) = name_obj.downcast::<pyo3::types::PyString>() {
                names.push(s.to_cow().map(|c| c.to_string()).unwrap_or_default());
            }
        }
    }
    names
}

// ---------------------------------------------------------------------------
// 描述符 → 节点
// ---------------------------------------------------------------------------

/// 将单个描述符转换为执行树节点。
///
/// 按优先级尝试 `extract` 为具体描述符类型。详见模块级文档。
///
/// # 参数
///
/// - `py`：GIL token
/// - `desc`：描述符的 Python 引用
/// - `field_index`：当前字段在 fields 列表中的索引（用于从 `expr_programs` 取表达式）
/// - `expr_programs`：每字段的表达式程序切片（与字段数等长，None 表示无表达式）
/// - `bitwise`：当前编译上下文是否在 bit 域内（递归 `bitwise` 上下文传播）。
///
///   `BitwiseDescriptor` 内部递归传 `true`；`PaddingDescriptor` 分支使用此参数
///   选择 `BitPaddingNode`（bit 域）或 `PaddingNode`（字节域）。
fn build_node_from_descriptor(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
    bitwise: bool,
) -> Result<Node, ConstructError> {
    // 1. FormatFieldDescriptor → Node::FormatField
    if let Ok(fmt) = desc.extract::<Py<FormatFieldDescriptor>>() {
        let fmt_ref = fmt.bind(py).get();
        return Ok(Node::FormatField(FormatFieldNode::new(fmt_ref.format)));
    }

    // 2. BytesDescriptor → Node::Bytes
    if let Ok(b) = desc.extract::<Py<BytesDescriptor>>() {
        let b_ref = b.bind(py).get();
        let length_obj = b_ref.length.bind(py);

        // 尝试 extract 为 usize（常量长度）
        if let Some(n) = compile_int(length_obj)
            .ok()
            .filter(|v| *v >= 0)
            .map(|v| v as usize)
        {
            return Ok(Node::Bytes(BytesNode::new_const(n)));
        }

        // 编译期整型常量取不出 usize（负数或超出 usize 上界）。Python 侧对
        // int 常量不再生成 ExprProgram（DEC-13 静态参数），因此下面没有
        // program 可走表达式路径——但不能把这种 int 误报成 "non-constant"。
        // - 负数且可放入 i64：走既有 ExprProgram(Const(n)) 求值路径，保留
        //   parse/build 时 FieldLengthError("...negative...") 的旧行为；
        // - 其余越界值：编译期给出准确的 CompilationError。
        if length_obj.is_instance_of::<PyInt>() {
            if let Ok(n) = compile_int(length_obj) {
                if n < 0 {
                    let program = ExprProgram::new(vec![ExprOp::Const(n)]);
                    return Ok(Node::Bytes(BytesNode::new_expr(program)));
                }
            }
            return Err(ConstructError::Compilation {
                message: format!(
                    "Bytes length {} is out of range: constant length must be a \
                     non-negative integer that fits in usize (0..={}) (field index {})",
                    length_obj,
                    usize::MAX,
                    field_index
                ),
            });
        }

        // 表达式长度：从 expr_programs 取该字段的 "length" 参数
        let field_exprs = expr_programs.get(field_index).and_then(Option::as_ref).ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "Bytes field has non-constant length but no expression program was provided (field index {})",
                    field_index
                ),
            })?;

        // field_exprs 是一个 dict {param_name: [op_tuples]}
        let field_exprs_dict =
            field_exprs
                .bind(py)
                .downcast::<PyDict>()
                .map_err(|_| ConstructError::Compilation {
                    message: "expression program must be a dict".to_string(),
                })?;
        let ops_list_opt =
            field_exprs_dict
                .get_item("length")
                .map_err(|e| ConstructError::Compilation {
                    message: format!("failed to get 'length' from expression programs: {}", e),
                })?;
        let ops_list = ops_list_opt.ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "Bytes field has non-constant length but 'length' key missing in expression program (field index {})",
                    field_index
                ),
            })?;

        let ops = parse_expr_ops_from_py(&ops_list)?;
        let program = ExprProgram::new(ops);
        return Ok(Node::Bytes(BytesNode::new_expr(program)));
    }

    // 3. GreedyBytesDescriptor → Node::GreedyBytes
    if desc.extract::<Py<GreedyBytesDescriptor>>().is_ok() {
        return Ok(Node::GreedyBytes(GreedyBytesNode::new()));
    }

    // 3.5. BytesIntegerDescriptor → Node::BytesInteger
    if let Ok(b) = desc.extract::<Py<BytesIntegerDescriptor>>() {
        let b_ref = b.bind(py).get();
        return Ok(Node::BytesInteger(BytesIntegerNode::new(
            b_ref.length,
            b_ref.signed,
            b_ref.swapped,
        )));
    }

    // 4. StructMixin 子类引用 → Node::StructRef
    //    识别条件：desc 是类型（PyType）且拥有 `_construct_compiled` 属性。
    //    对方可能尚未编译（延迟桩），此时仍构建 StructRef（存类引用），
    //    运行时通过 resolve_schema 动态解析。
    if let Ok(cls_type) = desc.downcast::<PyType>() {
        if is_structmixin_subclass(cls_type)? {
            let cls: Py<PyType> = cls_type.clone().unbind();
            return Ok(Node::StructRef(StructRefNode::new(cls)));
        }
    }

    // 5. 纯 Python 描述符（按类型名识别）。
    //    这些描述符定义在 Python 侧（_descriptors.py / _conditional.py / _mixin.py），
    //    不需要 Rust pyclass，通过 duck typing（type name）识别。
    let type_name = desc
        .get_type()
        .name()
        .map_err(|e| ConstructError::Compilation {
            message: format!("failed to get descriptor type name: {}", e),
        })?;
    // 直接 match to_str() 返回的 &str，避免一次性 String 分配。
    // type_name（Bound<PyString>）在 match 期间保持存活，供 &str 借用。
    match type_name
        .to_str()
        .map_err(|e| ConstructError::Compilation {
            message: format!("descriptor type name is not valid UTF-8: {}", e),
        })? {
        // TellDescriptor（无参数）→ TellNode。
        // TellDescriptor._expr_params 返回 {}（无表达式参数），expr_programs 对应位置为 None。
        "TellDescriptor" => return Ok(Node::Tell(TellNode::new())),
        // ComputedDescriptor（带表达式）→ ComputedNode { expr: program }。
        // ComputedDescriptor._expr_params 返回 {"func": <expr>}，编译期生成 "func" 键的 ExprOp 列表。
        "ComputedDescriptor" => {
            // 从 expr_programs 取该字段的 "func" 参数
            let field_exprs = expr_programs.get(field_index).and_then(Option::as_ref);
            // expr_programs 中可能为 None：ComputedDescriptor 应总是有 "func" 表达式。
            // 但若用户传入了不可编译常量（bytes/str 等；int 常量会编译为 Const），
            // 此时 expr_programs 对应位置为 None。理论上 Computed 总需要表达式，
            // 但为防御性，若为 None 视为编译错误。
            let field_exprs_dict =
                match field_exprs {
                    Some(d) => d.bind(py).downcast::<PyDict>().map_err(|_| {
                        ConstructError::Compilation {
                            message: "ComputedDescriptor expression program must be a dict"
                                .to_string(),
                        }
                    })?,
                    None => {
                        return Err(ConstructError::Compilation {
                            message: format!(
                                "ComputedDescriptor requires an expression program ('func'), \
                             but no expression was provided for field index {}. \
                             Use Computed(expr) with a FieldRef/ExprRef expression.",
                                field_index
                            ),
                        });
                    }
                };
            let ops_list = field_exprs_dict
                .get_item("func")
                .map_err(|e| ConstructError::Compilation {
                    message: format!("failed to get 'func' from ComputedDescriptor: {}", e),
                })?
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                        "ComputedDescriptor expression program is missing 'func' key (field index {})",
                        field_index
                    ),
                })?;
            let ops = parse_expr_ops_from_py(&ops_list)?;
            let program = ExprProgram::new(ops);
            return Ok(Node::Computed(ComputedNode::new(program)));
        }
        // BitsIntegerDescriptor → BitsIntegerNode。
        // 仅支持常量 length（int）。表达式 length（FieldRef/ExprRef）编译期拒绝。
        // Python 侧 BitsInteger(length, signed, swapped) / Bit() / Nibble() / Octet()
        // 都映射到此描述符（Bit/Nibble/Octet 是 BitsInteger 的语法糖）。
        "BitsIntegerDescriptor" => {
            return Ok(Node::BitsInteger(build_bits_integer_node(
                py,
                desc,
                field_index,
                path_for_field(field_index),
            )?));
        }
        // BitwiseDescriptor → BitwiseNode（递归编译内部 subcon，bitwise=true）。
        // 对应 Python `Bitwise(subcon)`。内部 subcon 在 bit 域上下文编译。
        "BitwiseDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "BitwiseDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                true,
            )?;
            return Ok(Node::Bitwise(BitwiseNode::new(inner_node)));
        }
        // PaddingDescriptor → 根据 bitwise 上下文选择 BitPaddingNode（bit 域）
        // 或 PaddingNode（字节域）。
        "PaddingDescriptor" => {
            return build_padding_node(py, desc, field_index, bitwise);
        }
        // BytewiseDescriptor → BytewiseNode（递归编译内部 subcon，bitwise=false）。
        // 内部 subcon 重建字节域（递归 bitwise 上下文传播）。
        "BytewiseDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "BytewiseDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            // Bytewise 把 bit 流重组为字节流，内部回到 bitwise=false 上下文
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                false,
            )?;
            return Ok(Node::Bytewise(BytewiseNode::new(inner_node)));
        }
        // BitsSwappedDescriptor → TransformNode(BitSwap)。
        // 内部 subcon 在字节域编译（变换后仍是字节，bitwise=false）。
        "BitsSwappedDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "BitsSwappedDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                false,
            )?;
            return Ok(Node::Transform(TransformNode::new(
                inner_node,
                ByteTransform::BitSwap,
            )));
        }
        // ByteSwappedDescriptor → TransformNode(ByteSwap)。
        "ByteSwappedDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "ByteSwappedDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                false,
            )?;
            return Ok(Node::Transform(TransformNode::new(
                inner_node,
                ByteTransform::ByteSwap,
            )));
        }
        // ArrayDescriptor → ArrayNode。
        // 编译路径与 BytesDescriptor 表达式长度路径同模式：
        // - count 为 int → CountSource::Const
        // - count 为 FieldRef/ExprRef → 从 expr_programs[field_index]["count"] 取 ExprOp 列表
        //
        // v0.1.1 起嵌套描述符的表达式参数递归收集（扁平键 + 同名冲突
        // 检测），inner subcon 含表达式（如 Array(N, Bytes(m))）可用；同字段内
        // 同名参数不同表达式报 Compilation。
        "ArrayDescriptor" => {
            return Ok(Node::Array(build_array_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // GreedyRangeDescriptor → GreedyRangeNode。
        // 对应 Python `GreedyRange(subcon, discard)`。无 count（读到流结束），
        // 无表达式参数（GreedyRangeDescriptor._expr_params = {}）。
        "GreedyRangeDescriptor" => {
            return Ok(Node::GreedyRange(build_greedy_range_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // PrefixedArrayDescriptor → PrefixedArrayNode。
        // 对应 Python `PrefixedArray(countfield, subcon)`。
        //
        // 编译路径：递归编译 countfield 与 subcon，二者均沿用同一 field_index
        // 和 expr_programs 切片（与 BitwiseDescriptor / ArrayDescriptor 同模式）。
        //
        // v0.1.1 起嵌套表达式递归收集（同 ArrayDescriptor）：countfield 与
        // inner 含表达式（如 `PrefixedArray(Bytes(m), Byte)`）可用；同字段内
        // 同名参数不同表达式报 Compilation。
        "PrefixedArrayDescriptor" => {
            return Ok(Node::PrefixedArray(build_prefixed_array_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // IndexDescriptor → IndexNode。
        // 对应 Python construct `Index`（core.py L2934）。
        // IndexNode 直接调 ctx.index() 读取，不走 ExprProgram。
        // IndexDescriptor 无参数（_expr_params = {}），expr_programs 对应位置为 None。
        "IndexDescriptor" => return Ok(Node::Index(IndexNode::new())),
        // ElementDescriptor → ElementNode。
        // neoconstruct 新增（Python construct 无对应物）。Element 字段为 RepeatUntil
        // 终止表达式提供"当前元素"引用入口，parse 返回 None（值由 RepeatUntilNode
        // 借用设置），build 是 no-op，sizeof=0。
        // ElementDescriptor 无参数（_expr_params = {}），expr_programs 对应位置为 None。
        "ElementDescriptor" => return Ok(Node::Element(ElementNode::new())),
        // RepeatUntilDescriptor → RepeatUntilNode。
        // 对应 Python construct `RepeatUntil(terminator, subcon, discard)`（core.py L2637）。
        // terminator 必须是表达式（FieldRef/ExprRef/int，引用 Element 字段），编译为 ExprProgram，
        // 运行时零 FFI 求值。不接收 Python lambda/callable。
        "RepeatUntilDescriptor" => {
            return Ok(Node::RepeatUntil(build_repeat_until_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // StopIfDescriptor → StopIfNode。
        // 对应 Python construct `StopIf(condfunc)`（core.py L4079）。
        // 条件分类：
        //   - Python bool 常量（True / False）→ StopIfCondition::Always / Never
        //   - FieldRef/ExprRef → StopIfCondition::Expr，从 expr_programs[field_index]["cond"]
        //     取 ExprOp 列表（与 ComputedDescriptor 的 "func" 同模式）。
        "StopIfDescriptor" => {
            return Ok(Node::StopIf(build_stop_if_node(
                py,
                desc,
                field_index,
                expr_programs,
            )?));
        }
        // 内置 Adapter 系列（Subconstruct/Peek/RawCopy/Rebuild/Pass）。
        //
        // SubconstructDescriptor → SubstructNode（纯转发）。
        // 递归编译 inner subcon（沿用 field_index，与 BitwiseDescriptor 同模式）。
        "SubconstructDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "SubstructDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                false,
            )?;
            return Ok(Node::Subconstruct(SubconstructNode::new(inner_node)));
        }
        // PeekDescriptor → PeekNode（seek 回退）。
        "PeekDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "PeekDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                false,
            )?;
            return Ok(Node::Peek(PeekNode::new(inner_node)));
        }
        // RawCopyDescriptor → RawCopyNode（捕获原始字节）。
        "RawCopyDescriptor" => {
            let inner_desc = desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "RawCopyDescriptor missing 'subcon' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let inner_node = build_node_from_descriptor(
                py,
                &inner_desc,
                field_index,
                expr_programs,
                field_names,
                false,
            )?;
            return Ok(Node::RawCopy(RawCopyNode::new(inner_node)));
        }
        // RebuildDescriptor → RebuildNode（build 时基于表达式重算）。
        // func 表达式从 expr_programs[field_index]["func"] 取（与 ComputedDescriptor 同模式）。
        "RebuildDescriptor" => {
            return Ok(Node::Rebuild(build_rebuild_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // PassDescriptor → PassNode（no-op）。
        "PassDescriptor" => return Ok(Node::Pass(PassNode::new())),
        // VarIntDescriptor → VarIntNode（LEB128 无符号变长整数）。
        // 纯 Python 描述符（无 Rust pyclass），按 type name 识别。
        "VarIntDescriptor" => return Ok(Node::VarInt(VarIntNode::new())),
        // ZigZagDescriptor → ZigZagNode（有符号变长整数）。
        "ZigZagDescriptor" => return Ok(Node::ZigZag(ZigZagNode::new())),
        // CStringDescriptor → CStringNode（C 风格 null 终止字符串）。
        // 编码字符串在编译期调 Encoding::from_user_str 解析（拒绝无后缀编码）。
        "CStringDescriptor" => {
            return Ok(Node::CString(build_cstring_node(py, desc, field_index)?));
        }
        // GreedyStringDescriptor → GreedyStringNode（读到 EOF + decode）。
        "GreedyStringDescriptor" => {
            return Ok(Node::GreedyString(build_greedy_string_node(
                py,
                desc,
                field_index,
            )?));
        }
        // PaddedStringDescriptor → PaddedStringNode（固定长度填充字符串）。
        // length 可为 int 常量或表达式（与 BytesDescriptor 同模式）。
        "PaddedStringDescriptor" => {
            return Ok(Node::PaddedString(build_padded_string_node(
                py,
                desc,
                field_index,
                expr_programs,
            )?));
        }
        // PascalStringDescriptor → PascalStringNode（长度前缀字符串）。
        // 递归编译 lengthfield（沿用 field_index，与 BitwiseDescriptor 同模式）。
        "PascalStringDescriptor" => {
            return Ok(Node::PascalString(build_pascal_string_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // NullTerminatedDescriptor → NullTerminatedNode（null 终止包装器）。
        // 递归编译 inner subcon（沿用 field_index）。
        "NullTerminatedDescriptor" => {
            return Ok(Node::NullTerminated(build_null_terminated_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // NullStrippedDescriptor → NullStrippedNode（null 剥离包装器）。
        // 递归编译 inner subcon（沿用 field_index）。
        "NullStrippedDescriptor" => {
            return Ok(Node::NullStripped(build_null_stripped_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // AdapterDescriptor → AdapterCallbackNode（用户面 Adapter 嵌入 Struct 钩子）。
        // subcon 在 Rust 内执行，_decode/_encode 通过 Py<PyAny> 引用回调。
        //
        // 识别方式（双重）：
        // 1. type name == "AdapterDescriptor"（直接匹配，用户用 AdapterDescriptor 基类）
        // 2. duck typing：desc 同时拥有可调用的 _decode 和 _encode 方法
        //    （识别任意用户 Adapter 子类，无需用户重设 __class__.__name__）。
        // 双重识别保证：直接用 AdapterDescriptor 基类的用户和继承 Adapter 的用户都能工作。
        "AdapterDescriptor" => {
            return Ok(Node::AdapterCallback(build_adapter_callback_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // === Conditional ===
        // IfThenElseDescriptor → IfThenElseNode（双分支条件）。
        // condfunc 编译期分类（与 StopIfDescriptor 同模式）：
        //   - Python bool → StopIfCondition::Always / Never
        //   - FieldRef/ExprRef → StopIfCondition::Expr（从 expr_programs[field_index]["cond"] 取）
        // thensubcon / elsesubcon 递归编译（沿用 field_index，与 BitwiseDescriptor 同模式）。
        "IfThenElseDescriptor" => {
            return Ok(Node::IfThenElse(build_if_then_else_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // SwitchDescriptor → SwitchNode（多分支条件）。
        // keyfunc 编译期分类（ConstInt / IntExpr / FieldRef / 复杂表达式拒绝）。
        // cases 是 Python dict，编译期展开为 Vec<SwitchCase>。
        // default 递归编译（None → Pass，对齐 Python L4032）。
        "SwitchDescriptor" => {
            return Ok(Node::Switch(build_switch_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // SelectDescriptor → SelectNode（多分支尝试）。
        // subcons 是 Python list，递归编译每个元素（与 PrefixedArray subcons 同模式）。
        "SelectDescriptor" => {
            let subcons_obj = desc
                .getattr("subcons")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "SelectDescriptor missing 'subcons' attribute: {} (field index {})",
                        e, field_index
                    ),
                })?;
            let subcons_list =
                subcons_obj
                    .downcast::<PyList>()
                    .map_err(|_| ConstructError::Compilation {
                        message: format!(
                            "SelectDescriptor 'subcons' must be a list (field index {})",
                            field_index
                        ),
                    })?;
            let mut nodes = Vec::with_capacity(subcons_list.len());
            for sub_desc in subcons_list.iter() {
                let sub_node = build_node_from_descriptor(
                    py,
                    &sub_desc,
                    field_index,
                    expr_programs,
                    field_names,
                    false,
                )?;
                nodes.push(sub_node);
            }
            return Ok(Node::Select(SelectNode::new(nodes)));
        }
        // FocusedSeqDescriptor → FocusedSeqNode（聚焦字段序列）。
        // parsebuildfrom 在编译期解析为 focus_idx。
        // subcons 是 Python list（Renamed 包装或匿名 subcon）。
        "FocusedSeqDescriptor" => {
            return Ok(Node::FocusedSeq(build_focused_seq_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // === Streams ===
        // SeekDescriptor → SeekNode（流定位）。
        // at 可为 int 常量或 FieldRef/ExprRef 表达式（与 StopIf condfunc 同模式）。
        // whence 是 int 0/1/2，编译期翻译为 Whence enum。
        "SeekDescriptor" => {
            return Ok(Node::Seek(build_seek_node(
                py,
                desc,
                field_index,
                expr_programs,
            )?));
        }
        // PointerDescriptor → PointerNode（绝对偏移读写）。
        // offset 可为 int 或 FieldRef/ExprRef（与 Seek at 同模式）。
        // relativeOffset 是 bool。
        // stream 参数非 None 时编译期拒绝（已知限制：换流不支持）。
        // subcon 递归编译（沿用 field_index，与 BitwiseDescriptor 同模式；已知限制：
        // subcon 不支持含表达式的子描述符）。
        "PointerDescriptor" => {
            return Ok(Node::Pointer(build_pointer_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // PrefixedDescriptor → PrefixedNode（长度前缀子流）。
        // lengthfield + subcon 双重递归编译（与 PascalString 同模式）。
        // includelength 是 bool。
        "PrefixedDescriptor" => {
            return Ok(Node::Prefixed(build_prefixed_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // === Const / Default / Check ===
        // ConstDescriptor → ConstNode（常量校验 + 值匹配）。
        // value 是任意 Python 对象；subcon 由 Python 层在缺省时推断为 Bytes(len)。
        // 递归编译 subcon（沿用 field_index，与 Subconstruct 同模式）。
        "ConstDescriptor" => {
            return Ok(Node::Const(build_const_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // DefaultDescriptor → DefaultNode（默认值填充）。
        // value 在 Python 层若为 FieldRef/ExprRef/int 则编译为 ExprProgram
        // （从 expr_programs[field_index]["value"] 取，与 Rebuild func 同模式）。
        // 递归编译 subcon。
        "DefaultDescriptor" => {
            return Ok(Node::Default(build_default_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // CheckDescriptor → CheckNode（断言，func 是 ExprProgram）。
        // 约定作为 RO 字段使用（rfield 包装）；func 从 expr_programs 取。
        "CheckDescriptor" => {
            return Ok(Node::Check(build_check_node(
                py,
                desc,
                field_index,
                expr_programs,
            )?));
        }
        // === Terminated / Probe ===
        // TerminatedDescriptor → TerminatedNode（singleton，无参数）。
        // 对应 Python construct `Terminated`（core.py L4727）。
        // _expr_params 协议返回空 dict，expr_programs 对应位置为 None。
        "TerminatedDescriptor" => return Ok(Node::Terminated(TerminatedNode::new())),
        // ProbeDescriptor → ProbeNode（调试探针）。
        // into 是可选字段名引用（FieldName）；lookahead 是可选编译期 usize 常量。
        // 注入宿主字段名作 path_label（探针输出定位到字段，lazy path 下
        // 叶节点 path 恒为 "root"，不注入则所有探针都打 "root"）。
        "ProbeDescriptor" => {
            return Ok(Node::Probe(
                build_probe_node(py, desc, field_index)?
                    .with_path_label(field_names.get(field_index).cloned()),
            ));
        }
        // === Aligned ===
        // AlignedDescriptor → AlignedNode（对齐包装）。
        // modulus 可为 int 常量或 FieldRef/ExprRef 表达式（与 SeekDescriptor at 同模式）。
        // pattern 是 1 字节 bytes，编译期提取为 u8。
        // 递归编译 subcon（沿用 field_index，与 BitwiseDescriptor 同模式）。
        "AlignedDescriptor" => {
            return Ok(Node::Aligned(build_aligned_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // === Hex / HexDump ===
        // HexDescriptor → HexNode（Hex 显示包装，Rust Node 非 AdapterCallback）。
        // 递归编译 subcon + 编译期物化 3 个 Hex 显示类（load_hex_display_classes）。
        // fmtstr 编译期预算并 intern 为 Py<PyString>。
        "HexDescriptor" => {
            return Ok(Node::Hex(build_hex_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // HexDumpDescriptor → HexDumpNode（同 Hex，仅显示类不同，2 个 HexDump 类）。
        "HexDumpDescriptor" => {
            return Ok(Node::HexDump(build_hexdump_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // === Checksum ===
        // ChecksumDescriptor → ChecksumNode。
        // hashfunc 识别：HashAlgo enum 值 → BuiltinHash；Python callable → PythonCallable。
        // bytes_source 识别：start/end 表达式 → StreamRange；field_name → ContextBytes。
        "ChecksumDescriptor" => {
            return Ok(Node::Checksum(build_checksum_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // === Enum / Mapping / Union / Sequence / Process 系列 / NamedTuple ===
        // EnumDescriptor → EnumNode（Rust Node）。
        // decmapping/encmapping 在 Python 描述符中已构造，编译期直接物化 Py<PyDict>。
        // EnumInteger 类从 neoconstruct._internals 加载（fallback 路径用）。
        "EnumDescriptor" => {
            return Ok(Node::Enum(build_enum_node(
                py,
                desc,
                field_index,
                field_names,
            )?));
        }
        // FlagsEnumDescriptor → FlagsEnumNode。
        // flags 编译期物化为 Vec<(Py<PyString>, i64)>；encmapping 物化为 Py<PyDict>。
        "FlagsEnumDescriptor" => {
            return Ok(Node::FlagsEnum(build_flags_enum_node(
                py,
                desc,
                field_index,
                field_names,
            )?));
        }
        // MappingDescriptor → MappingNode（TypeError 捕获在 Node 内实现）。
        "MappingDescriptor" => {
            return Ok(Node::Mapping(build_mapping_node(
                py,
                desc,
                field_index,
                field_names,
            )?));
        }
        // OneOfDescriptor → OneOfNode。valids 编译期转 frozenset 物化。
        "OneOfDescriptor" => {
            return Ok(Node::OneOf(build_one_of_node(
                py,
                desc,
                field_index,
                field_names,
            )?));
        }
        // NoneOfDescriptor → NoneOfNode。
        "NoneOfDescriptor" => {
            return Ok(Node::NoneOf(build_none_of_node(
                py,
                desc,
                field_index,
                field_names,
            )?));
        }
        // UnionDescriptor → UnionNode（含 ParseFrom 编译 + name→index 解析）。
        "UnionDescriptor" => {
            return Ok(Node::Union(build_union_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // SequenceDescriptor → SequenceNode（PyList sink + context nesting）。
        "SequenceDescriptor" => {
            return Ok(Node::Sequence(build_sequence_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // ProcessXorDescriptor → ProcessXorNode。
        // padfunc int/bytes 编译期物化为 XorPad::Int/Bytes；FieldRef/ExprRef 编译为 XorPad::Expr。
        "ProcessXorDescriptor" => {
            return Ok(Node::ProcessXor(build_process_xor_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // ProcessRotateLeftDescriptor → ProcessRotateLeftNode。
        // amount/group int 包装为单 op ExprProgram；FieldRef/ExprRef 同。
        "ProcessRotateLeftDescriptor" => {
            return Ok(Node::ProcessRotateLeft(build_process_rotate_left_node(
                py,
                desc,
                field_index,
                expr_programs,
                field_names,
            )?));
        }
        // NamedTupleDescriptor → NamedTupleNode。
        // factory 编译期物化（调 collections.namedtuple）；inner 类型推断 mode。
        "NamedTupleDescriptor" => {
            return Ok(Node::NamedTuple(build_named_tuple_node(
                py,
                desc,
                field_index,
                field_names,
            )?));
        }
        _ => {
            // Adapter duck typing 分支：识别用户继承的 Adapter 子类
            // （type name 非 "AdapterDescriptor"）。通过 hasattr 检查 _decode/_encode。
            if is_adapter_like(desc) {
                return Ok(Node::AdapterCallback(build_adapter_callback_node(
                    py,
                    desc,
                    field_index,
                    expr_programs,
                    field_names,
                )?));
            }
        }
    }

    // 6. 全部失败 → Compilation error
    // 用户描述符 __repr__ 经 L7 边界（Repr）：Host/Control 原样、普通异常 → User.
    let repr_str = repr_user(py, desc, &crate::path::Path::new())?;
    Err(ConstructError::Compilation {
        message: format!("未知的字段描述符类型: {}", repr_str),
    })
}

/// 构造编译期错误使用的字段路径字符串（"field {index}"）。
///
/// BitsInteger 编译期错误使用此路径（不含父 Struct 字段名上下文，
/// 后者由 `with_field_context` 在上层附加）。
fn path_for_field(field_index: usize) -> String {
    format!("field {}", field_index)
}

// ---------------------------------------------------------------------------
// Strings：Descriptor → Node 编译辅助函数
//
// 共同模式：
// - encoding 字符串在编译期调 `Encoding::from_user_str` 解析。
//   失败返回 `ConstructError::Compilation`（携带编码引导文本，由 Rust 侧
//   `Encoding::from_user_str` 生成）。Python 侧 `__init_subclass__` 会将其映射为
//   `CompilationError`。
// - term / pad / include / consume / require 等参数从 Python 描述符对象读取。
// - 含 inner / lengthfield 的 Node（NullTerminated / NullStripped / PascalString）
//   递归编译（沿用同一个 field_index 和 expr_programs 切片，与 BitwiseDescriptor /
//   ArrayDescriptor 同模式；已知限制：inner 不支持含表达式的子描述符）。
// ---------------------------------------------------------------------------

/// 从 Python 描述符对象读取 `encoding` 属性并解析为 [`Encoding`]。
///
/// 编译期一次调用，运行时零开销。
///
/// # 错误
///
/// [`ConstructError::Compilation`]：encoding 缺失、非字符串、或 [`Encoding::from_user_str`]
/// 失败（未识别 / 无后缀编码，携带编码引导文本）。
fn parse_encoding_attr(
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<Encoding, ConstructError> {
    let encoding_obj = desc
        .getattr("encoding")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "String descriptor missing 'encoding' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let encoding_str: String =
        compile_str(&encoding_obj).map_err(|_| ConstructError::Compilation {
            message: format!(
                "String descriptor 'encoding' attribute must be a str (field index {})",
                field_index
            ),
        })?;
    Encoding::from_user_str(&encoding_str).map_err(|e| match e {
        // from_user_str 失败时已是 Compilation 变体；附加 field_index 上下文。
        ConstructError::Compilation { message } => ConstructError::Compilation {
            message: format!("{} (field index {})", message, field_index),
        },
        other => other,
    })
}

/// 从 Python 描述符对象读取可选的 `term` 字节串属性。
///
/// 用于 [`CStringDescriptor`] / [`NullTerminatedDescriptor`]。
///
/// # 参数
///
/// - `desc`：Python 描述符。
/// - `encoding`：已解析的编码（用于生成默认 term）。
/// - `field_index`：字段索引（错误信息用）。
///
/// # 返回
///
/// `term` 字节串。若 Python 侧 `term=None`，返回 `encoding.default_term()`
/// （即编码单元的全零字节串）。
fn parse_term_attr(
    desc: &Bound<'_, PyAny>,
    encoding: Encoding,
    field_index: usize,
) -> Result<Vec<u8>, ConstructError> {
    let term_obj = desc
        .getattr("term")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "String descriptor missing 'term' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    // None → 默认 term（编码单元全零字节串）
    if term_obj.is_none() {
        return Ok(encoding.default_term());
    }
    compile_bytes(&term_obj).map_err(|_| ConstructError::Compilation {
        message: format!(
            "String descriptor 'term' attribute must be bytes or None (field index {})",
            field_index
        ),
    })
}

/// 从 Python 描述符对象读取 `pad` 字节串属性。
///
/// 用于 [`NullStrippedDescriptor`]。Python 侧默认 `pad=b"\x00"`。
fn parse_pad_attr(desc: &Bound<'_, PyAny>, field_index: usize) -> Result<Vec<u8>, ConstructError> {
    let pad_obj = desc
        .getattr("pad")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "String descriptor missing 'pad' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    compile_bytes(&pad_obj).map_err(|_| ConstructError::Compilation {
        message: format!(
            "String descriptor 'pad' attribute must be bytes (field index {})",
            field_index
        ),
    })
}

/// 从 Python 描述符对象读取 bool 属性（带默认值）。
fn parse_bool_attr(
    desc: &Bound<'_, PyAny>,
    name: &str,
    default: bool,
    field_index: usize,
) -> Result<bool, ConstructError> {
    match desc.getattr(name) {
        Ok(v) => compile_bool(&v).map_err(|_| ConstructError::Compilation {
            message: format!(
                "String descriptor '{}' attribute must be bool (field index {})",
                name, field_index
            ),
        }),
        Err(_) => Ok(default),
    }
}

/// 从 `CStringDescriptor` 构建 [`CStringNode`]。
///
/// 编译路径：
/// 1. 解析 `encoding` → [`Encoding`]（编译期一次）。
/// 2. 解析 `term`（None → encoding 默认 term）。
/// 3. 解析 `include` / `require`（默认 false / true）。
///
/// `consume` 参数当前被 Rust [`CStringNode`] 忽略（与 Python ``CString`` 实际行为一致）。
fn build_cstring_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<CStringNode, ConstructError> {
    let encoding = parse_encoding_attr(desc, field_index)?;
    let term = parse_term_attr(desc, encoding, field_index)?;
    let include = parse_bool_attr(desc, "include", false, field_index)?;
    let require = parse_bool_attr(desc, "require", true, field_index)?;
    let _ = py;
    Ok(CStringNode::with_options(encoding, term, include, require))
}

/// 从 `GreedyStringDescriptor` 构建 [`GreedyStringNode`]。
fn build_greedy_string_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<GreedyStringNode, ConstructError> {
    let encoding = parse_encoding_attr(desc, field_index)?;
    let _ = py;
    Ok(GreedyStringNode::new(encoding))
}

/// 从 `PaddedStringDescriptor` 构建 [`PaddedStringNode`]。
///
/// 编译路径（参照 [`build_node_from_descriptor`] 的 BytesDescriptor 分支）：
/// 1. 解析 `encoding` → [`Encoding`]。
/// 2. 解析 `length`：
///    - Python int 常量 → [`BytesLength::Const`]（校验非负）。
///    - 非常量（FieldRef/ExprRef）→ 从 `expr_programs[field_index]["length"]` 取
///      ExprOp 列表 → [`BytesLength::Expr`]。
fn build_padded_string_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<PaddedStringNode, ConstructError> {
    let encoding = parse_encoding_attr(desc, field_index)?;

    // 解析 length（与 BytesDescriptor 同模式）。
    let length_obj = desc
        .getattr("length")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PaddedStringDescriptor missing 'length' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    let length = if let Ok(n) = compile_int(&length_obj) {
        // 常量路径（校验非负）。
        if n < 0 {
            return Err(ConstructError::Compilation {
                message: format!(
                    "PaddedString length {} must be non-negative (field index {})",
                    n, field_index
                ),
            });
        }
        BytesLength::Const(n as usize)
    } else {
        // 表达式路径：从 expr_programs[field_index]["length"] 取 ExprOp 列表。
        let field_exprs = expr_programs
            .get(field_index)
            .and_then(Option::as_ref)
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "PaddedString field has non-constant length but no expression program was \
                     provided (field index {})",
                    field_index
                ),
            })?;
        let field_exprs_dict =
            field_exprs
                .bind(py)
                .downcast::<PyDict>()
                .map_err(|_| ConstructError::Compilation {
                    message: "PaddedString expression program must be a dict".to_string(),
                })?;
        let ops_list = field_exprs_dict
            .get_item("length")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "failed to get 'length' from PaddedString expression programs: {} (field index {})",
                    e, field_index
                ),
            })?
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "PaddedString field has non-constant length but 'length' key missing in \
                     expression program (field index {})",
                    field_index
                ),
            })?;
        let ops = parse_expr_ops_from_py(&ops_list)?;
        let program = ExprProgram::new(ops);
        BytesLength::Expr(program)
    };

    Ok(PaddedStringNode::new(length, encoding))
}

/// 从 `PascalStringDescriptor` 构建 [`PascalStringNode`]。
///
/// 编译路径：
/// 1. 递归编译 lengthfield（沿用 field_index；与 BitwiseDescriptor 同模式）。
/// 2. 解析 `encoding` → [`Encoding`]。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// lengthfield 支持含表达式的子描述符（递归收集）；同字段内同名参数
/// 不同表达式报 Compilation。
fn build_pascal_string_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<PascalStringNode, ConstructError> {
    let lengthfield_desc =
        desc.getattr("lengthfield")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "PascalStringDescriptor missing 'lengthfield' attribute: {} (field index {})",
                    e, field_index
                ),
            })?;
    let lengthfield_node = build_node_from_descriptor(
        py,
        &lengthfield_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
    let encoding = parse_encoding_attr(desc, field_index)?;
    Ok(PascalStringNode::new(lengthfield_node, encoding))
}

/// 从 `NullTerminatedDescriptor` 构建 [`NullTerminatedNode`]。
///
/// 编译路径：
/// 1. 递归编译 inner subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
/// 2. 解析 `term`（None → `b"\x00"` 默认；非 None → 用户传入字节串）。
/// 3. 解析 `include` / `consume` / `require`（默认 false / true / true）。
///
/// # 限制（同 ArrayDescriptor）
///
/// inner subcon 不支持含表达式的子描述符。
fn build_null_terminated_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<NullTerminatedNode, ConstructError> {
    let inner_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NullTerminatedDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &inner_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // term：Python 侧默认 b"\x00"（已在 Descriptor __init__ 保证），此处直接读取。
    // 不调用 parse_term_attr(encoding, ...)：NullTerminated 不依赖 encoding 单元，
    // term 是独立的字节串（与 CString 不同，后者默认 term 由 encoding 决定）。
    let term_obj = desc
        .getattr("term")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NullTerminatedDescriptor missing 'term' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let term: Vec<u8> = if term_obj.is_none() {
        vec![0u8]
    } else {
        compile_bytes(&term_obj).map_err(|_| ConstructError::Compilation {
            message: format!(
                "NullTerminatedDescriptor 'term' attribute must be bytes or None (field index {})",
                field_index
            ),
        })?
    };

    let include = parse_bool_attr(desc, "include", false, field_index)?;
    let consume = parse_bool_attr(desc, "consume", true, field_index)?;
    let require = parse_bool_attr(desc, "require", true, field_index)?;

    Ok(NullTerminatedNode::with_options(
        inner_node, term, include, consume, require,
    ))
}

/// 从 `NullStrippedDescriptor` 构建 [`NullStrippedNode`]。
///
/// 编译路径：
/// 1. 递归编译 inner subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
/// 2. 解析 `pad`（默认 `b"\x00"`）。
///
/// # 限制（同 ArrayDescriptor）
///
/// inner subcon 不支持含表达式的子描述符。
fn build_null_stripped_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<NullStrippedNode, ConstructError> {
    let inner_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NullStrippedDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &inner_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
    let pad = parse_pad_attr(desc, field_index)?;
    Ok(NullStrippedNode::with_pad(inner_node, pad))
}

/// 从 `BitsIntegerDescriptor` 构建 `BitsIntegerNode`，编译期完成所有 length 校验。
///
/// 仅支持常量 length（Python int）。表达式 length（FieldRef/ExprRef）
/// 返回 `Compilation` 错误。
///
/// # 编译期校验（fail-fast，比 Python 提前暴露）
///
/// - 表达式 length → `Compilation`（"BitsInteger expression length not supported"）
/// - length 为负 → `Compilation`（"length must be non-negative"，避免 usize 回绕）
/// - length > MAX_BITS_INTEGER (64) → `Compilation`（"exceeds 64-bit limit"）
///
/// `path` 参数已并入编译期错误信息：
/// 编译期错误本来没有 path（Compilation 无 path 字段），但 message 中可包含
/// field_index 与 path_for_field 上下文，便于在上层 `with_field_context`
/// 附加父字段名后定位。
fn build_bits_integer_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    path: String,
) -> Result<BitsIntegerNode, ConstructError> {
    let length_obj = desc
        .getattr("length")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "BitsIntegerDescriptor missing 'length' attribute: {} (field index {}, path {})",
                e, field_index, path
            ),
        })?;

    // 仅支持常量 length（Python int）。
    // 尝试 extract 为 i64。失败表示是表达式（FieldRef/ExprRef）或其他非 int 类型。
    let length_i64: i64 = match compile_int(&length_obj) {
        Ok(v) => v,
        Err(_) => {
            // 检查是否是表达式（FieldRef/ExprRef/其他描述符）。即使是其他类型，
            // 也不支持，统一返回 Compilation。
            return Err(ConstructError::Compilation {
                message: format!(
                    "BitsInteger expression length not supported \
                     (use a constant integer length) (field index {}, path {})",
                    field_index, path
                ),
            });
        }
    };

    // 编译期检测负 length（避免 i64 负数 as usize 回绕为巨大值）
    if length_i64 < 0 {
        return Err(ConstructError::Compilation {
            message: format!(
                "BitsInteger length {} must be non-negative (field index {}, path {})",
                length_i64, field_index, path
            ),
        });
    }

    let length = length_i64 as usize;

    // length > 64 提前暴露（避免运行时报错）
    if length > MAX_BITS_INTEGER {
        return Err(ConstructError::Compilation {
            message: format!(
                "BitsInteger length {} exceeds 64-bit limit (max {}) (field index {}, path {})",
                length, MAX_BITS_INTEGER, field_index, path
            ),
        });
    }

    let __v_signed = desc
        .getattr("signed")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "BitsIntegerDescriptor missing 'signed' attribute: {} (field index {}, path {})",
                e, field_index, path
            ),
        })?;
    let signed: bool = compile_bool(&__v_signed).map_err(|_| ConstructError::Compilation {
        message: format!(
            "BitsIntegerDescriptor 'signed' attribute must be bool (field index {}, path {})",
            field_index, path
        ),
    })?;

    let __v_swapped = desc
        .getattr("swapped")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "BitsIntegerDescriptor missing 'swapped' attribute: {} (field index {}, path {})",
                e, field_index, path
            ),
        })?;
    let swapped: bool = compile_bool(&__v_swapped).map_err(|_| ConstructError::Compilation {
        message: format!(
            "BitsIntegerDescriptor 'swapped' attribute must be bool (field index {}, path {})",
            field_index, path
        ),
    })?;

    let _ = py; // py 保留供未来扩展使用（例如从 Python 对象提取表达式程序）
    Ok(BitsIntegerNode::new(length, signed, swapped))
}

/// 从 `PaddingDescriptor` 构建 bit 域或字节域 Padding 节点。
///
/// `bitwise` 参数决定选择 [`BitPaddingNode`]（bit 域，pattern 严格 0x00/0x01）
/// 还是 [`PaddingNode`]（字节域，pattern 任意 0-255）。
///
/// 仅支持常量 length（Python int）。表达式 length（FieldRef/ExprRef）
/// 返回 `Compilation` 错误。
///
/// # 编译期校验
///
/// - 表达式 length → `Compilation`（"Padding expression length not supported"）
/// - length 为负 → `Compilation`（"length must be non-negative"）
/// - bit 域 pattern 非 {0x00, 0x01} → `Padding`（由 BitPaddingNode::new 触发）
fn build_padding_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    bitwise: bool,
) -> Result<Node, ConstructError> {
    let length_obj = desc
        .getattr("length")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PaddingDescriptor missing 'length' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    // 仅支持常量 length（Python int）。
    let length_i64: i64 = match compile_int(&length_obj) {
        Ok(v) => v,
        Err(_) => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "Padding expression length not supported \
                     (use a constant integer length) (field index {})",
                    field_index
                ),
            });
        }
    };

    // 编译期检测负 length
    if length_i64 < 0 {
        return Err(ConstructError::Compilation {
            message: format!(
                "Padding length {} must be non-negative (field index {})",
                length_i64, field_index
            ),
        });
    }

    let length = length_i64 as usize;

    // 提取 pattern（Python 侧 PaddingDescriptor.pattern 已是 int 0-255）。
    let __v_pattern = desc
        .getattr("pattern")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PaddingDescriptor missing 'pattern' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let pattern: u8 =
        compile_int(&__v_pattern)
            .map(|v| v as u8)
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "PaddingDescriptor 'pattern' attribute must be int (field index {})",
                    field_index
                ),
            })?;

    let _ = py;
    if bitwise {
        // bit 域：BitPaddingNode::new 严格校验 pattern ∈ {0x00, 0x01}，
        // 非法 pattern 返回 Padding 错误。
        Ok(Node::BitPadding(BitPaddingNode::new(length, pattern)?))
    } else {
        // 字节域：PaddingNode 接受任意 pattern 字节
        Ok(Node::Padding(PaddingNode::new_const(length, pattern)))
    }
}

/// 从 `ArrayDescriptor` 构建 `ArrayNode`。
///
/// 编译路径参照 [`build_node_from_descriptor`] 的 BytesDescriptor 分支：
///
/// 1. 从 desc 读取 count / subcon / discard。
/// 2. count 分类：
///    - Python int 常量 → [`CountSource::Const`]（校验非负）。
///    - 非常量（FieldRef/ExprRef 等）→ 从 `expr_programs[field_index]["count"]` 取
///      ExprOp 列表 → [`CountSource::Expr`]。
/// 3. 递归编译 subcon：**沿用同一个 field_index 和 expr_programs 切片**
///    （与 BitwiseDescriptor / BytewiseDescriptor 同模式）。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// inner subcon 支持含表达式的子描述符（如 `Array(N, Bytes(m))`）：Python 侧
/// 递归收集嵌套描述符的表达式参数（扁平键），Rust 侧递归编译 inner 时
/// 从同一 expr_programs 切片取。同字段内同名参数不同表达式报 Compilation。
fn build_array_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<ArrayNode, ConstructError> {
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ArrayDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 解析 count：常量 or 表达式。
    let count_obj = desc
        .getattr("count")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ArrayDescriptor missing 'count' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    let count =
        if let Ok(n) = compile_int(&count_obj) {
            // 常量路径（零运行时开销）。
            if n < 0 {
                return Err(ConstructError::Compilation {
                    message: format!(
                        "Array count {} must be non-negative (field index {})",
                        n, field_index
                    ),
                });
            }
            CountSource::Const(n as usize)
        } else {
            // 表达式路径：从 expr_programs[field_index]["count"] 取 ExprOp 列表。
            // 与 BytesDescriptor 的 "length" 键完全同模式。
            let field_exprs = expr_programs
                .get(field_index)
                .and_then(Option::as_ref)
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                    "Array field has non-constant count but no expression program was provided \
                     (field index {})",
                    field_index
                ),
                })?;

            let field_exprs_dict = field_exprs.bind(py).downcast::<PyDict>().map_err(|_| {
                ConstructError::Compilation {
                    message: "Array expression program must be a dict".to_string(),
                }
            })?;

            let ops_list = field_exprs_dict
                .get_item("count")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "failed to get 'count' from Array expression programs: {} (field index {})",
                        e, field_index
                    ),
                })?
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                        "Array field has non-constant count but 'count' key missing in expression \
                     program (field index {})",
                        field_index
                    ),
                })?;

            let ops = parse_expr_ops_from_py(&ops_list)?;
            let program = ExprProgram::new(ops);
            CountSource::Expr(program)
        };

    // 3. discard 标志（默认 false）。
    let discard: bool = desc
        .getattr("discard")
        .and_then(|d| compile_bool(&d))
        .unwrap_or(false);

    Ok(ArrayNode::new(inner_node, count, discard))
}

/// 从 `GreedyRangeDescriptor` 构建 `GreedyRangeNode`。
///
/// 编译路径：
///
/// 1. 从 desc 读取 subcon / discard。
/// 2. 递归编译 subcon（沿用同一个 field_index 和 expr_programs 切片，
///    与 BitwiseDescriptor / BytewiseDescriptor / ArrayDescriptor 同模式）。
/// 3. 提取 discard 标志（默认 false）。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// inner subcon 支持含表达式的子描述符（如 `GreedyRange(Bytes(m))`，递归收集）。
fn build_greedy_range_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<GreedyRangeNode, ConstructError> {
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "GreedyRangeDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. discard 标志（默认 false）。
    let discard: bool = desc
        .getattr("discard")
        .and_then(|d| compile_bool(&d))
        .unwrap_or(false);

    Ok(GreedyRangeNode::new(inner_node, discard))
}

/// 从 `PrefixedArrayDescriptor` 构建 `PrefixedArrayNode`。
///
/// 编译路径：
///
/// 1. 从 desc 读取 countfield / subcon。
/// 2. 递归编译 countfield：作为独立的 Node 子树（沿用同一个 field_index 和
///    expr_programs 切片，与 BitwiseDescriptor / ArrayDescriptor 同模式）。
/// 3. 递归编译 subcon（inner）：同上。
/// 4. 组装为 `PrefixedArrayNode { countfield, inner }`。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// countfield 与 inner subcon 均支持含表达式的子描述符（递归收集）；
/// 同字段内同名参数不同表达式报 Compilation。
fn build_prefixed_array_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<PrefixedArrayNode, ConstructError> {
    // 1. 递归编译 countfield（沿用 field_index）。
    let countfield_desc = desc
        .getattr("countfield")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PrefixedArrayDescriptor missing 'countfield' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let countfield_node = build_node_from_descriptor(
        py,
        &countfield_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 递归编译 subcon（沿用 field_index）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PrefixedArrayDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    Ok(PrefixedArrayNode::new(countfield_node, inner_node))
}

/// 从 `StopIfDescriptor` 构建 `StopIfNode`。
///
/// 编译路径（参照 ComputedDescriptor 的 "func" 模式）：
///
/// 1. 从 desc 读取 `condfunc` 属性。
/// 2. 分类：
///    - Python `True` / `False`（或 int 1/0）→ [`StopIfCondition::Always`] / [`StopIfCondition::Never`]。
///    - 其他（FieldRef/ExprRef 等）→ 从 `expr_programs[field_index]["cond"]` 取
///      ExprOp 列表 → [`StopIfCondition::Expr`]。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// StopIf 表达式从 `expr_programs[field_index]["cond"]` 取，任意嵌套位置
/// （含包装型描述符的 inner 子描述符）均支持（递归收集）。
fn build_stop_if_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<StopIfNode, ConstructError> {
    let cond_obj = desc
        .getattr("condfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "StopIfDescriptor missing 'condfunc' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    // 1. 尝试常量分类：True → Always，False → Never。
    //    Python 的 True/False 在 extract::<bool>() 时与 1/0 等价；这里严格区分
    //    bool 与 int 表达式：先用 is_true/is_none 检查 PyLong，避免把表达式误判为常量。
    //    实际上 Python 侧 IndexDescriptor/StopIfDescriptor 的 condfunc 是 bool 时
    //    一定是常量；FieldRef/ExprRef 不是 bool/int。
    if let Ok(b) = compile_bool(&cond_obj) {
        let cond = if b {
            StopIfCondition::Always
        } else {
            StopIfCondition::Never
        };
        return Ok(StopIfNode::new(cond));
    }

    // 2. 表达式路径：从 expr_programs[field_index]["cond"] 取 ExprOp 列表。
    //    与 ComputedDescriptor 的 "func" / ArrayDescriptor 的 "count" 同模式。
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "StopIf field has non-constant condfunc but no expression program was provided \
                 (field index {})",
                field_index
            ),
        })?;

    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "StopIf expression program must be a dict".to_string(),
            })?;

    let ops_list = field_exprs_dict
        .get_item("cond")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'cond' from StopIf expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "StopIf field has non-constant condfunc but 'cond' key missing in expression \
                 program (field index {})",
                field_index
            ),
        })?;

    let ops = parse_expr_ops_from_py(&ops_list)?;
    let program = ExprProgram::new(ops);
    Ok(StopIfNode::new(StopIfCondition::Expr(program)))
}

// ---------------------------------------------------------------------------
// Conditional：Descriptor → Node 编译辅助函数
//
// 共同模式：
// - condfunc / keyfunc 在编译期分类（常量 / 表达式），与 StopIfDescriptor 同源
// - thensubcon / elsesubcon / cases / subcons 递归编译（沿用 field_index）
// - 复杂表达式编译期拒绝（Switch keyfunc，引导用户用 Computed 预计算）
// ---------------------------------------------------------------------------

/// 从 Python 描述符的 `condfunc` 属性分类为 [`StopIfCondition`]。
///
/// 共用逻辑（StopIf / IfThenElse）：
/// - Python `True` / `False`（或 int 1/0）→ [`StopIfCondition::Always`] / [`StopIfCondition::Never`]
/// - FieldRef/ExprRef → 从 `expr_programs[field_index][param_name]` 取 ExprOp 列表 →
///   [`StopIfCondition::Expr`]
fn classify_condfunc(
    py: Python<'_>,
    cond_obj: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    param_name: &str,
    descriptor_name: &str,
) -> Result<StopIfCondition, ConstructError> {
    // 1. 尝试常量分类：True → Always，False → Never。
    if let Ok(b) = compile_bool(cond_obj) {
        return Ok(if b {
            StopIfCondition::Always
        } else {
            StopIfCondition::Never
        });
    }

    // 2. 表达式路径：从 expr_programs[field_index][param_name] 取 ExprOp 列表。
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "{} has non-constant condfunc but no expression program was provided \
                 (field index {})",
                descriptor_name, field_index
            ),
        })?;

    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "{} expression program must be a dict (field index {})",
                    descriptor_name, field_index
                ),
            })?;

    let ops_list = field_exprs_dict
        .get_item(param_name)
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get '{}' from {} expression programs: {} (field index {})",
                param_name, descriptor_name, e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "{} has non-constant condfunc but '{}' key missing in expression \
                 program (field index {})",
                descriptor_name, param_name, field_index
            ),
        })?;

    let ops = parse_expr_ops_from_py(&ops_list)?;
    Ok(StopIfCondition::Expr(ExprProgram::new(ops)))
}

/// 从 `IfThenElseDescriptor` 构建 `IfThenElseNode`。
fn build_if_then_else_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<IfThenElseNode, ConstructError> {
    let cond_obj = desc
        .getattr("condfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "IfThenElseDescriptor missing 'condfunc' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let cond = classify_condfunc(
        py,
        &cond_obj,
        field_index,
        expr_programs,
        "cond",
        "IfThenElseDescriptor",
    )?;

    let then_desc = desc
        .getattr("thensubcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "IfThenElseDescriptor missing 'thensubcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let then_node = build_node_from_descriptor(
        py,
        &then_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    let else_desc = desc
        .getattr("elsesubcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "IfThenElseDescriptor missing 'elsesubcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let else_node = build_node_from_descriptor(
        py,
        &else_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    Ok(IfThenElseNode::new(cond, then_node, else_node))
}

/// 从 `SwitchDescriptor` 构建 `SwitchNode`。
fn build_switch_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<SwitchNode, ConstructError> {
    // 1. 分类 keyfunc
    let key_obj = desc
        .getattr("keyfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "SwitchDescriptor missing 'keyfunc' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    let key = if let Ok(b) = compile_bool(&key_obj) {
        // Python bool 也是 int（True == 1, False == 0）
        SwitchKey::ConstInt(if b { 1 } else { 0 })
    } else if let Ok(k) = compile_int(&key_obj) {
        SwitchKey::ConstInt(k)
    } else {
        // 表达式路径：从 expr_programs[field_index] 取 "key"
        let field_exprs = expr_programs.get(field_index).and_then(Option::as_ref);
        let field_exprs_dict = field_exprs
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "Switch keyfunc is not a constant and no expression program was \
                     collected for this field (field index {}). Nested Switch inside \
                     wrappers (Prefixed / PrefixedArray / Bitwise / Hex / Union / \
                     Select / If / ...) is supported since v0.1.1. Supported keyfunc: \
                     int/bool constant, or an expression over field names declared \
                     earlier in the same Struct, e.g. Switch(typ, {{...}}) or \
                     Switch(typ + 1, {{...}}). Python callables/lambdas are not \
                     supported. If your case matches the supported forms, please \
                     report this as a bug.",
                    field_index
                ),
            })?
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "Switch expression program must be a dict".to_string(),
            })?;

        if let Ok(Some(key_ops)) = field_exprs_dict.get_item("key") {
            // 表达式 → IntExpr
            let ops = parse_expr_ops_from_py(&key_ops)?;
            SwitchKey::IntExpr(ExprProgram::new(ops))
        } else {
            // 都无 → keyfunc 类型不受支持
            return Err(ConstructError::Compilation {
                message: format!(
                    "Switch keyfunc could not be compiled (field index {}): expected \
                     an int/bool constant or a field-name expression (e.g. \
                     Switch(typ, {{...}}) where 'typ' is a field declared earlier in \
                     the same Struct; arithmetic like typ + 1 also works).",
                    field_index
                ),
            });
        }
    };

    // 2. 展开 cases dict
    let cases_obj = desc
        .getattr("cases")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "SwitchDescriptor missing 'cases' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let cases_dict = cases_obj
        .downcast::<PyDict>()
        .map_err(|_| ConstructError::Compilation {
            message: format!(
                "SwitchDescriptor 'cases' must be a dict (field index {})",
                field_index
            ),
        })?;
    let mut cases = Vec::with_capacity(cases_dict.len());
    for item in cases_dict.items() {
        let case_key: Bound<PyAny> = item.get_item(0).map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to read Switch case key: {} (field index {})",
                e, field_index
            ),
        })?;
        let case_subcon: Bound<PyAny> =
            item.get_item(1).map_err(|e| ConstructError::Compilation {
                message: format!(
                    "failed to read Switch case subcon: {} (field index {})",
                    e, field_index
                ),
            })?;
        let case_node = build_node_from_descriptor(
            py,
            &case_subcon,
            field_index,
            expr_programs,
            field_names,
            false,
        )?;
        cases.push(SwitchCase::new(py, case_key.clone().unbind(), case_node)?);
    }

    // 3. default subcon
    let default_obj = desc
        .getattr("default")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "SwitchDescriptor missing 'default' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let default_node = if default_obj.is_none() {
        Node::Pass(PassNode::new())
    } else {
        build_node_from_descriptor(
            py,
            &default_obj,
            field_index,
            expr_programs,
            field_names,
            false,
        )?
    };

    Ok(SwitchNode::new(key, cases, default_node))
}

/// 从 `FocusedSeqDescriptor` 构建 `FocusedSeqNode`。
fn build_focused_seq_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<FocusedSeqNode, ConstructError> {
    // 1. parsebuildfrom → focus 字段名
    let pbf_obj = desc
        .getattr("parsebuildfrom")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "FocusedSeqDescriptor missing 'parsebuildfrom' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let focus_name: String = compile_str(&pbf_obj).map_err(|_| ConstructError::Compilation {
        message: format!(
            "FocusedSeqDescriptor 'parsebuildfrom' must be a string (field index {}). \
                 neoconstruct only supports string parsebuildfrom (e.g. 'num'). Lambda \
                 context functions are not supported.",
            field_index
        ),
    })?;

    // 2. subcons list → Vec<FocusedSeqField>
    let subcons_obj = desc
        .getattr("subcons")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "FocusedSeqDescriptor missing 'subcons' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let subcons_list =
        subcons_obj
            .downcast::<PyList>()
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "FocusedSeqDescriptor 'subcons' must be a list (field index {})",
                    field_index
                ),
            })?;

    let mut fields: Vec<FocusedSeqField> = Vec::new();
    let mut focus_idx: Option<usize> = None;
    // BL-04c：focus 名与 Renamed 成员名均为包装器局部名。
    let mut focus_locals = vec![focus_name.clone()];
    focus_locals.extend(collect_local_names(subcons_list));
    let _locals_guard = LocalsGuard::push(focus_locals);

    for sub_desc_bound in subcons_list.iter() {
        // Renamed 包装：含 name + subcon；匿名 subcon：无 name。
        let name_opt: Option<String> = if sub_desc_bound.hasattr("name").unwrap_or(false) {
            let name_obj =
                sub_desc_bound
                    .getattr("name")
                    .map_err(|e| ConstructError::Compilation {
                        message: format!(
                            "FocusedSeq subcon 'name' attribute access failed: {} (field index {})",
                            e, field_index
                        ),
                    })?;
            if name_obj.is_none() {
                None
            } else {
                compile_str(&name_obj).ok()
            }
        } else {
            None
        };

        // 获取实际 subcon：Renamed.subcon 或 desc 自身
        let inner_desc = if sub_desc_bound.hasattr("subcon").unwrap_or(false) {
            sub_desc_bound
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "FocusedSeq subcon 'subcon' attribute access failed: {} (field index {})",
                        e, field_index
                    ),
                })?
        } else {
            sub_desc_bound.clone()
        };

        let node = build_node_from_descriptor(
            py,
            &inner_desc,
            field_index,
            expr_programs,
            field_names,
            false,
        )?;

        // 检查 focus_name 匹配
        if let Some(ref n) = name_opt {
            if n == &focus_name && focus_idx.is_none() {
                // 重复字段名 → 取第一个匹配（与 Python finalret 覆盖语义一致）
                focus_idx = Some(fields.len());
            }
            fields.push(FocusedSeqField::new_named(
                FieldName::new(py, n.clone()),
                node,
            ));
        } else {
            fields.push(FocusedSeqField::new_anonymous(node));
        }
    }

    // focus 字段必须存在且为命名字段
    let focus_idx = focus_idx.ok_or_else(|| ConstructError::Compilation {
        message: format!(
            "FocusedSeq parsebuildfrom='{}' does not match any named field in subcons \
             (field index {}). parsebuildfrom must match a named field (Renamed wrapper \
             with matching 'name').",
            focus_name, field_index
        ),
    })?;

    // 4. has_expressions：递归 fields 子树
    let has_expressions = fields.iter().any(|f| f.node().has_expressions());

    Ok(FocusedSeqNode::new(fields, focus_idx, has_expressions))
}

/// 从 `RepeatUntilDescriptor` 构建 `RepeatUntilNode`。
///
/// # 编译路径
///
/// 1. 从 desc 读取 terminator / subcon / discard
/// 2. 递归编译 subcon（沿用 field_index，与 BitwiseDescriptor 同模式）
/// 3. 从 `expr_programs[field_index]["terminator"]` 取 ExprOp 列表 → ExprProgram
/// 4. 从 `expr_programs[field_index]["element_field_idx"]` 取 Element 字段索引
/// 5. 从 `field_names[element_field_idx]` 取 Element 字段名（intern PyString）
///
/// 不接收 callable predicate；终止表达式编译在 Python 侧 `_compile_expr_tree`
/// 完成（与其他表达式字段同模式）。
fn build_repeat_until_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<RepeatUntilNode, ConstructError> {
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "RepeatUntilDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 从 expr_programs[field_index] 取终止表达式 + Element 字段索引。
    //    Python 侧 _mixin._compile_expressions 通过 RepeatUntilDescriptor
    //    .set_compiled_expr_params(ops, element_field_idx) 注入。
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil field has no expression program (field index {}); \
                 terminator expression is required",
                field_index
            ),
        })?;
    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "RepeatUntil expression program must be a dict".to_string(),
            })?;

    // 2a. 取终止表达式 ExprOp 列表（必填）。
    let ops_obj = field_exprs_dict
        .get_item("terminator")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'terminator' from RepeatUntil expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil missing 'terminator' in expression programs (field index {})",
                field_index
            ),
        })?;
    let ops = parse_expr_ops_from_py(&ops_obj)?;
    let terminator = ExprProgram::new(ops);

    // 2b. 取 Element 字段索引（必填，编译期由 Python 侧从终止表达式引用的
    // Element 字段推导）。
    let element_field_idx_obj = field_exprs_dict
        .get_item("element_field_idx")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'element_field_idx' from RepeatUntil expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil missing 'element_field_idx' in expression programs (field index {})",
                field_index
            ),
        })?;
    let element_field_idx: usize = compile_int(&element_field_idx_obj)
        .map(|v| v as usize)
        .map_err(|_| ConstructError::Compilation {
            message: format!(
                "RepeatUntil 'element_field_idx' must be int (field index {})",
                field_index
            ),
        })?;

    // 2c. 取 Index 字段索引列表（可选，默认空 Vec）。终止表达式中引用的 Index 字段
    // 索引（不含 element_field_idx），每次迭代同步为当前下标。
    let index_field_indices: Vec<usize> = match field_exprs_dict
        .get_item("index_field_indices")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'index_field_indices' from RepeatUntil expression programs: {} (field index {})",
                e, field_index
            ),
        })? {
        Some(obj) => {
            if obj.is_none() {
                Vec::new()
            } else {
                compile_vec(&obj, |it| exact_int(it).map(|v| v as usize)).map_err(|_| {
                    ConstructError::Compilation {
                        message: format!(
                            "RepeatUntil 'index_field_indices' must be list of int (field index {})",
                            field_index
                        ),
                    }
                })?
            }
        }
        None => Vec::new(),
    };

    // 3. 取 Element 字段名（intern PyString，set_field_at 的 key 参数）。
    let element_field_name_str =
        field_names
            .get(element_field_idx)
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "RepeatUntil element_field_idx {} out of range (field_names len {})",
                    element_field_idx,
                    field_names.len()
                ),
            })?;
    let element_field_name = crate::instance::intern_pystring(py, element_field_name_str);

    // 4. discard 标志（默认 false）。
    let discard: bool = desc
        .getattr("discard")
        .and_then(|d| compile_bool(&d))
        .unwrap_or(false);

    Ok(RepeatUntilNode::new(
        inner_node,
        terminator,
        element_field_idx,
        element_field_name,
        index_field_indices,
        discard,
    ))
}

/// 从 `RebuildDescriptor` 构建 `RebuildNode`。
///
/// 对应 Python construct `Rebuild(subcon, func)`（core.py L2975）。
///
/// # 编译路径
///
/// 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
/// 2. 从 `expr_programs[field_index]["func"]` 取 ExprOp 列表 → ExprProgram。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// subcon 支持含表达式的子描述符（递归收集）。
///
/// # 已知差异
///
/// Python Rebuild.func 可以是任意 callable lambda。neoconstruct 收窄为仅表达式
/// （FieldRef/ExprRef/int，与 RepeatUntil 同约束）。字段包装：RO 用 `rfield(Rebuild(...))`；
/// v0.1.1 起 `field(Rebuild(...))`（RW）也允许（隐式 default=None，build 用表达式值）。
fn build_rebuild_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<RebuildNode, ConstructError> {
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "RebuildDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 从 expr_programs[field_index]["func"] 取 ExprOp 列表。
    //    与 ComputedDescriptor 的 "func" 同模式。
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "Rebuild field has no expression program (field index {}); \
                 'func' expression is required. \
                 Note: Rebuild func must be an expression (FieldRef/ExprRef/int), \
                 Python callable (lambda) is not supported (same constraint as RepeatUntil).",
                field_index
            ),
        })?;
    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "Rebuild expression program must be a dict".to_string(),
            })?;
    let ops_obj = field_exprs_dict
        .get_item("func")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'func' from Rebuild expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "Rebuild missing 'func' in expression programs (field index {})",
                field_index
            ),
        })?;
    let ops = parse_expr_ops_from_py(&ops_obj)?;
    let func = ExprProgram::new(ops);

    Ok(RebuildNode::new(inner_node, func))
}

/// 从 `AdapterDescriptor` 构建 `AdapterCallbackNode`。
///
/// 对应 Python construct `Adapter(subcon)` 基类的嵌入用法（core.py L813）。
///
/// # 编译路径
///
/// 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
/// 2. 取 AdapterDescriptor 的 `_decode` / `_encode` bound method 引用。
///
/// # FFI 开销
///
/// AdapterCallbackNode 在执行树内，2 次 FFI（parse 入口 + _decode 回调）。
/// 用户主动继承 Adapter = 显式接受该折衷。
fn build_adapter_callback_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<AdapterCallbackNode, ConstructError> {
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AdapterDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let subcon_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 取 _decode / _encode bound method（含 self）。
    //    AdapterDescriptor 应是用户 Adapter 子类的实例（或包装），其 _decode/_encode
    //    是 bound method（Python descriptor 协议自动绑定 self）。
    // BL-03a：Adapter 是 A 类显式回调；取 bound method 经 L7 ① call_user（AttributeRead）：
    // 用户 __getattribute__ 抛出的异常按 Host / Control / User 分类传播，不吞。
    let decode = call_user_with(
        py,
        CallSite::AttributeRead,
        &crate::path::Path::new(),
        || desc.getattr("_decode"), // boundary-allow(R-a): A 类显式回调 Adapter._decode：取 bound method 经 call_user_with(AttributeRead) 分类，非隐式协议适配
        |e, _| ConstructError::Compilation {
            message: format!(
                "AdapterDescriptor missing '_decode' method: {} (field index {}). \
                 Ensure the field is an Adapter subclass instance with _decode defined.",
                e, field_index
            ),
        },
    )?
    .unbind();
    let encode = call_user_with(
        py,
        CallSite::AttributeRead,
        &crate::path::Path::new(),
        || desc.getattr("_encode"), // boundary-allow(R-a): A 类显式回调 Adapter._encode：取 bound method 经 call_user_with(AttributeRead) 分类，非隐式协议适配
        |e, _| ConstructError::Compilation {
            message: format!(
                "AdapterDescriptor missing '_encode' method: {} (field index {}). \
                 Ensure the field is an Adapter (or SymmetricAdapter) subclass instance.",
                e, field_index
            ),
        },
    )?
    .unbind();

    Ok(AdapterCallbackNode::new(subcon_node, decode, encode))
}

// ---------------------------------------------------------------------------
// Streams：Seek / Pointer / Prefixed 编译辅助函数
//
// 共同模式：
// - SeekDescriptor / PointerDescriptor 的 at / offset 可为 int 常量或 FieldRef/ExprRef
//   表达式。表达式路径从 expr_programs[field_index][param_name] 取 ExprOp 列表
//   （与 BytesDescriptor length / StopIfDescriptor cond / ComputedDescriptor func 同模式）。
// - PointerDescriptor / PrefixedDescriptor 的 subcon / lengthfield 递归编译
//   （沿用 field_index，与 BitwiseDescriptor / PascalStringDescriptor 同模式）。
//   v0.1.1 起嵌套表达式递归收集：subcon / lengthfield 含表达式的子描述符可用。
// ---------------------------------------------------------------------------

/// 从 Python 描述符读取 `at` / `offset` 参数并构建对应的 Seek/Pointer offset 变体。
///
/// 共用辅助函数（SeekDescriptor.at 和 PointerDescriptor.offset 同模式）。
///
/// # 参数
///
/// - `py`：GIL token。
/// - `desc`：Python 描述符。
/// - `param_name`：参数名（"at" / "offset"）。
/// - `field_index`：字段索引。
/// - `expr_programs`：每字段的表达式程序。
///
/// # 路径
///
/// - Python int 常量 → `SeekOffset::Const` / `PointerOffset::Const`
/// - FieldRef/ExprRef → 从 `expr_programs[field_index][param_name]` 取 ExprOp 列表
fn build_seek_or_pointer_offset(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    param_name: &str,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<(Option<i64>, Option<ExprProgram>), ConstructError> {
    let value_obj = desc
        .getattr(param_name)
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "descriptor missing '{}' attribute: {} (field index {})",
                param_name, e, field_index
            ),
        })?;

    // 尝试 extract 为 i64（常量路径）。失败表示是表达式。
    match compile_int(&value_obj) {
        Ok(n) => Ok((Some(n), None)),
        Err(_) => {
            // 表达式路径：从 expr_programs[field_index][param_name] 取
            let field_exprs = expr_programs
                .get(field_index)
                .and_then(Option::as_ref)
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                        "field has non-constant {} but no expression program was provided \
                         (field index {})",
                        param_name, field_index
                    ),
                })?;
            let field_exprs_dict = field_exprs.bind(py).downcast::<PyDict>().map_err(|_| {
                ConstructError::Compilation {
                    message: format!(
                        "{} expression program must be a dict (field index {})",
                        param_name, field_index
                    ),
                }
            })?;
            let ops_list = field_exprs_dict
                .get_item(param_name)
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "failed to get '{}' from expression programs: {} (field index {})",
                        param_name, e, field_index
                    ),
                })?
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                        "field has non-constant {} but '{}' key missing in expression program \
                         (field index {})",
                        param_name, param_name, field_index
                    ),
                })?;
            let ops = parse_expr_ops_from_py(&ops_list)?;
            Ok((None, Some(ExprProgram::new(ops))))
        }
    }
}

/// 从 `SeekDescriptor` 构建 [`SeekNode`]。
///
/// 编译路径（参照 StopIfDescriptor 的 "condfunc" 模式 + BytesDescriptor 的 length 模式）：
/// 1. 从 desc 读取 `at`：
///    - Python int 常量 → [`SeekOffset::Const`]
///    - FieldRef/ExprRef → 从 `expr_programs[field_index]["at"]` 取 ExprOp 列表 →
///      [`SeekOffset::Expr`]
/// 2. 从 desc 读取 `whence`（int 0/1/2）→ [`Whence::from_python_int`]
fn build_seek_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<SeekNode, ConstructError> {
    let (const_at, expr_at) =
        build_seek_or_pointer_offset(py, desc, "at", field_index, expr_programs)?;
    let at = match (const_at, expr_at) {
        (Some(n), None) => SeekOffset::Const(n),
        (None, Some(prog)) => SeekOffset::Expr(prog),
        _ => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "SeekDescriptor 'at' resolution failed (field index {})",
                    field_index
                ),
            });
        }
    };

    // whence：默认 0（Start）。Python int → Whence enum。
    let __v_whence_val = desc
        .getattr("whence")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "SeekDescriptor missing 'whence' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let whence_val: i64 =
        compile_int(&__v_whence_val).map_err(|_| ConstructError::Compilation {
            message: format!(
                "SeekDescriptor 'whence' attribute must be int 0/1/2 (field index {})",
                field_index
            ),
        })?;
    let whence = Whence::from_python_int(whence_val)?;

    Ok(SeekNode::new(at, whence))
}

/// 从 `PointerDescriptor` 构建 [`PointerNode`]`。
///
/// 编译路径（参照 PascalStringDescriptor lengthfield 递归 + StopIf condfunc 表达式）：
/// 1. 从 desc 读取 `offset`：常量 → Const；表达式 → 从 expr_programs[field_index]["offset"] 取
/// 2. 从 desc 读取 `relativeOffset`（bool，默认 False）
/// 3. 递归编译 `subcon`（沿用 field_index，与 BitwiseDescriptor 同模式；嵌套表达式递归收集）
/// 4. 校验 `stream` 属性为 None（非 None 编译期拒绝，文档化已知限制）
fn build_pointer_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<PointerNode, ConstructError> {
    // 1. offset（常量或表达式）
    let (const_off, expr_off) =
        build_seek_or_pointer_offset(py, desc, "offset", field_index, expr_programs)?;
    let offset = match (const_off, expr_off) {
        (Some(n), None) => PointerOffset::Const(n),
        (None, Some(prog)) => PointerOffset::Expr(prog),
        _ => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "PointerDescriptor 'offset' resolution failed (field index {})",
                    field_index
                ),
            });
        }
    };

    // 2. relativeOffset（bool，默认 False）
    let relative: bool = match desc.getattr("relativeOffset") {
        Ok(v) => compile_bool(&v).map_err(|_| ConstructError::Compilation {
            message: format!(
                "PointerDescriptor 'relativeOffset' attribute must be bool (field index {})",
                field_index
            ),
        })?,
        Err(_) => false,
    };

    // 3. 递归编译 subcon（沿用 field_index，与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PointerDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let subcon_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 4. 校验 stream 参数为 None（换流不支持，已知限制）
    //    若 Python 描述符没有 stream 属性，跳过校验（兼容旧版）。
    if let Ok(stream_attr) = desc.getattr("stream") {
        if !stream_attr.is_none() {
            return Err(ConstructError::Compilation {
                message: format!(
                    "PointerDescriptor 'stream' parameter (stream switching) is not supported \
                     in neoconstruct (field index {}). Use the default stream (stream=None).",
                    field_index
                ),
            });
        }
    }

    Ok(PointerNode::new(offset, relative, subcon_node))
}

/// 从 `PrefixedDescriptor` 构建 [`PrefixedNode`]`。
///
/// 编译路径（参照 PascalStringDescriptor，双重子描述符递归）：
/// 1. 递归编译 `lengthfield`（沿用 field_index，与 PascalString 同模式）
/// 2. 递归编译 `subcon`（同上）
/// 3. 读取 `includelength`（bool，默认 False）
fn build_prefixed_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<PrefixedNode, ConstructError> {
    // 1. 递归编译 lengthfield（沿用 field_index）。
    let lengthfield_desc =
        desc.getattr("lengthfield")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "PrefixedDescriptor missing 'lengthfield' attribute: {} (field index {})",
                    e, field_index
                ),
            })?;
    let lengthfield_node = build_node_from_descriptor(
        py,
        &lengthfield_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 递归编译 subcon（同上）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PrefixedDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let subcon_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 3. includelength（bool，默认 False）。
    let includelength: bool = match desc.getattr("includelength") {
        Ok(v) => compile_bool(&v).map_err(|_| ConstructError::Compilation {
            message: format!(
                "PrefixedDescriptor 'includelength' attribute must be bool (field index {})",
                field_index
            ),
        })?,
        Err(_) => false,
    };

    Ok(PrefixedNode::new(
        lengthfield_node,
        subcon_node,
        includelength,
    ))
}

/// 将 Python 侧的 ExprOp 元组列表解析为 `Vec<ExprOp>`。
///
/// Python 侧编译器（`_compile_expr_tree`）将表达式树翻译为后序遍历的元组列表，
/// 通过 FFI 传入 Rust。本函数将每个元组转换为对应的 [`ExprOp`] 枚举变体。
///
/// # 元组格式
///
/// 每个元组为 `(op_name, optional_arg)`：
/// - `("getint", idx)` → [`ExprOp::GetInt`]（idx 是字段索引）
/// - `("const", value)` → [`ExprOp::Const`]（value 是 i64）
/// - `("add",)` / `("sub",)` / ... → 对应的二元/一元运算 [`ExprOp`]
///
/// # 错误
///
/// [`ConstructError::Compilation`]：ops_list 不是列表、元素不是元组、
/// op_name 不在已知列表中、或参数类型不匹配。
fn parse_expr_ops_from_py(ops_list: &Bound<'_, PyAny>) -> Result<Vec<ExprOp>, ConstructError> {
    let list = ops_list
        .downcast::<PyList>()
        .map_err(|_| ConstructError::Compilation {
            message: format!(
                "expression ops must be a list, got {}",
                ops_list
                    .get_type()
                    .name()
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            ),
        })?;

    let mut ops = Vec::with_capacity(list.len());
    for item in list.iter() {
        let tuple = item
            .downcast::<PyTuple>()
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "each ExprOp must be a tuple, got {}",
                    item.get_type()
                        .name()
                        .map(|n| n.to_string())
                        .unwrap_or_default()
                ),
            })?;
        let __v_op_name = tuple.get_item(0).map_err(|e| ConstructError::Compilation {
            message: format!("ExprOp tuple missing op name: {}", e),
        })?;
        let op_name: String =
            compile_str(&__v_op_name).map_err(|e| ConstructError::Compilation {
                message: format!("ExprOp op name must be a string: {}", e),
            })?;
        let op = match op_name.as_str() {
            "getint" => {
                let __v_idx = tuple.get_item(1).map_err(|e| ConstructError::Compilation {
                    message: format!("getint missing index: {}", e),
                })?;
                let idx: usize = compile_int(&__v_idx).map(|v| v as usize).map_err(|e| {
                    ConstructError::Compilation {
                        message: format!("getint index must be int: {}", e),
                    }
                })?;
                ExprOp::GetInt(idx)
            }
            "const" => {
                let __v_val = tuple.get_item(1).map_err(|e| ConstructError::Compilation {
                    message: format!("const missing value: {}", e),
                })?;
                let val: i64 = compile_int(&__v_val).map_err(|e| ConstructError::Compilation {
                    message: format!("const value must be int: {}", e),
                })?;
                ExprOp::Const(val)
            }
            "add" => ExprOp::Add,
            "sub" => ExprOp::Sub,
            "mul" => ExprOp::Mul,
            "floordiv" => ExprOp::FloorDiv,
            "mod" => ExprOp::Mod,
            "bitand" => ExprOp::BitAnd,
            "bitor" => ExprOp::BitOr,
            "bitxor" => ExprOp::BitXor,
            "shl" => ExprOp::Shl,
            "shr" => ExprOp::Shr,
            "neg" => ExprOp::Neg,
            "not" => ExprOp::Not,
            "eq" => ExprOp::Eq,
            "ne" => ExprOp::Ne,
            "lt" => ExprOp::Lt,
            "le" => ExprOp::Le,
            "gt" => ExprOp::Gt,
            "ge" => ExprOp::Ge,
            other => {
                return Err(ConstructError::Compilation {
                    message: format!("unknown ExprOp: {}", other),
                });
            }
        };
        ops.push(op);
    }
    Ok(ops)
}

/// 判断给定的 Python 类型对象是否为 StructMixin 子类。
///
/// 识别条件：该类型拥有 [`STRUCTMIXIN_COMPILED_ATTR]（`_construct_compiled`）属性。
/// 该属性由纯 Python 的 StructMixin 在 `__init_subclass__` 中设置，存在即表示
/// 该类型已被编译系统接管（可能是已编译的 schema，或尚未编译的延迟桩）。
///
/// # 错误
///
/// - [`ConstructError::Generic`]：检查属性时 Python 侧抛出异常（如属性查询失败）。
fn is_structmixin_subclass(cls: &Bound<'_, PyType>) -> Result<bool, ConstructError> {
    cls.hasattr(STRUCTMIXIN_COMPILED_ATTR)
        .map_err(|e| ConstructError::Generic {
            message: format!(
                "failed to check '{}' attribute on descriptor: {}",
                STRUCTMIXIN_COMPILED_ATTR, e
            ),
            path: String::new(),
        })
}

/// 判断描述符是否"看起来像 Adapter"（duck typing 识别）。
///
/// 用于识别用户继承的 Adapter 子类（type name 非 "AdapterDescriptor"）。
/// 通过同时具备可调用的 `_decode` 和 `_encode` 方法判定。
///
/// # 防御性
///
/// - 仅检查属性存在 + callable，不调用方法（无副作用）。
/// - StructMixin 子类（同时有 _construct_compiled）已在前面分支返回，不会误判。
/// - FormatFieldDescriptor / BytesDescriptor 等无 _decode/_encode，不会误判。
///
/// # 错误
///
/// - 只读类型命名空间（MRO tp_dict），不执行用户代码，无异常路径。
fn is_adapter_like(desc: &Bound<'_, PyAny>) -> bool {
    // BL-03a：只读类型命名空间（方法定义在类上），不对实例做 hasattr/getattr。
    let ty = desc.get_type();
    type_dict_lookup(&ty, "_decode").is_some_and(|d| d.is_callable())
        && type_dict_lookup(&ty, "_encode").is_some_and(|d| d.is_callable())
}

/// 为编译期错误附加字段名上下文。
///
/// - [`ConstructError::Compilation`]：追加 `field '{name}': ` 消息前缀，
///   以便在多字段 schema 中定位出错的字段。
/// - 携带**空 path** 的错误（如 `BitPaddingNode::new` 编译期构造的
///   `Padding`——构造点尚无运行期路径）：注入字段名作为 path，
///   避免 Python 侧呈现 "Error in path \n..." 的空 path 消息形态。
/// - 其他（运行期错误，path 已有值）：原样传播。
fn with_field_context(err: ConstructError, field_name: &str) -> ConstructError {
    match err {
        ConstructError::Compilation { message } => ConstructError::Compilation {
            message: format!("field '{}': {}", field_name, message),
        },
        ConstructError::Padding { message, path } if path.is_empty() => ConstructError::Padding {
            message,
            path: field_name.to_string(),
        },
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Const / Default / Check 编译辅助函数
//
// 共同模式：
// - 递归编译 subcon（沿用 field_index，与 BitwiseDescriptor 同模式；已知限制：
//   subcon 不支持含表达式的子描述符）。
// - ConstDescriptor.value 是任意 Python 对象（int/bytes/str 等），直接 clone 引用。
// - DefaultDescriptor.value 是 FieldRef/ExprRef/int：编译为 ExprProgram（与 Rebuild func 同模式）。
// - CheckDescriptor.func 同 DefaultDescriptor.value（表达式 → ExprProgram）。
// ---------------------------------------------------------------------------

/// 从 `ConstDescriptor` 构建 `ConstNode`。
///
/// ConstDescriptor 字段：subcon（描述符）+ value（任意 Python 对象）。
/// Python 层在缺省 subcon 时已自动推断为 Bytes(len(value))（针对 bytes value）。
fn build_const_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<ConstNode, ConstructError> {
    let _ = expr_programs; // Const 不使用表达式
                           // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ConstDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 取 value（任意 Python 对象，直接 unbind 持有 Py<PyAny>）。
    let value = desc
        .getattr("value")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ConstDescriptor missing 'value' attribute: {} (field index {})",
                e, field_index
            ),
        })?
        .unbind();

    Ok(ConstNode::new(inner_node, value))
}

/// 从 `DefaultDescriptor` 构建 `DefaultNode`。
///
/// DefaultDescriptor 字段：subcon（描述符）+ value（FieldRef/ExprRef/int）。
/// value 编译为 ExprProgram（从 expr_programs[field_index]["value"] 取，与 Rebuild 同模式）。
fn build_default_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<DefaultNode, ConstructError> {
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "DefaultDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 从 expr_programs[field_index]["value"] 取 ExprOp 列表。
    //    Python 层在 _extract_and_compile_exprs 时已把 int 常量也编译为单条 Const ExprProgram。
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "DefaultDescriptor has no expression program for 'value' (field index {}). \
                 Note: value must be an expression (FieldRef/ExprRef/int), \
                 Python callable (lambda) is not supported (same constraint as Rebuild).",
                field_index
            ),
        })?;
    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "DefaultDescriptor expression program must be a dict".to_string(),
            })?;
    let ops_obj = field_exprs_dict
        .get_item("value")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'value' from DefaultDescriptor expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "DefaultDescriptor missing 'value' in expression programs (field index {})",
                field_index
            ),
        })?;
    let ops = parse_expr_ops_from_py(&ops_obj)?;
    let value_program = ExprProgram::new(ops);

    Ok(DefaultNode::new(inner_node, value_program))
}

/// 从 `CheckDescriptor` 构建 `CheckNode`。
///
/// CheckDescriptor 字段：func（FieldRef/ExprRef/int）。
/// func 编译为 ExprProgram（从 expr_programs[field_index]["func"] 取）。
fn build_check_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<CheckNode, ConstructError> {
    let _ = desc;
    // 从 expr_programs[field_index]["func"] 取（与 ComputedDescriptor 同模式）。
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "CheckDescriptor has no expression program for 'func' (field index {}). \
                 Note: func must be an expression (FieldRef/ExprRef/int), \
                 Python callable (lambda) is not supported.",
                field_index
            ),
        })?;
    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "CheckDescriptor expression program must be a dict".to_string(),
            })?;
    let ops_obj = field_exprs_dict
        .get_item("func")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'func' from CheckDescriptor expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "CheckDescriptor missing 'func' in expression programs (field index {})",
                field_index
            ),
        })?;
    let ops = parse_expr_ops_from_py(&ops_obj)?;
    let func_program = ExprProgram::new(ops);

    Ok(CheckNode::new(func_program))
}

/// 从 `ProbeDescriptor` 构建 `ProbeNode`。
///
/// ProbeDescriptor 字段：into（None 或字段名字符串）+ lookahead（None 或 usize）。
///
/// into 用 `FieldName`（而非 ExprProgram）承载，详见 probe.rs 模块级注释。
fn build_probe_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<ProbeNode, ConstructError> {
    // 1. into: None 或 字段名（PyString → FieldName）。
    let into_obj = desc
        .getattr("into")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProbeDescriptor missing 'into' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let into: Option<crate::expr::ResolvedRef> = if into_obj.is_none() {
        None
    } else {
        let name: String = compile_str(&into_obj).map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProbeDescriptor 'into' must be a string or None, got error: {} (field index {})",
                e, field_index
            ),
        })?;
        Some(resolve_context_name(py, &name, field_index)?)
    };

    // 2. lookahead: None 或 usize。
    let lookahead_obj = desc
        .getattr("lookahead")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProbeDescriptor missing 'lookahead' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let lookahead: Option<usize> = if lookahead_obj.is_none() {
        None
    } else {
        let n: usize = compile_int(&lookahead_obj).map(|v| v as usize).map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProbeDescriptor 'lookahead' must be an int or None, got error: {} (field index {})",
                e, field_index
            ),
        })?;
        Some(n)
    };

    Ok(ProbeNode::new(into, lookahead))
}

/// 从 `AlignedDescriptor` 构建 `AlignedNode`。
///
/// AlignedDescriptor 字段：modulus（int 或 FieldRef/ExprRef）+ subcon + pattern（bytes len 1）。
fn build_aligned_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<AlignedNode, ConstructError> {
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 编译 modulus（int 常量或表达式）。
    //    与 BytesDescriptor length / SeekDescriptor at 同模式：
    //    int 常量也包装为单条 Const ExprProgram。
    let modulus_obj = desc
        .getattr("modulus")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor missing 'modulus' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let modulus_program: ExprProgram = match compile_int(&modulus_obj) {
        Ok(n) => {
            // modulus < 2 编译期拒绝（PaddingError 等价）。
            if n < 2 {
                return Err(ConstructError::Compilation {
                    message: format!(
                        "Aligned modulus must be >= 2, got {} (field index {})",
                        n, field_index
                    ),
                });
            }
            // 常量包装为 Const ExprProgram（运行期 eval ~5ns）。
            ExprProgram::new(vec![ExprOp::Const(n)])
        }
        Err(_) => {
            // 表达式路径：从 expr_programs[field_index]["modulus"] 取
            let field_exprs = expr_programs
                .get(field_index)
                .and_then(Option::as_ref)
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                        "AlignedDescriptor has non-constant modulus but no expression program was provided (field index {})",
                        field_index
                    ),
                })?;
            let field_exprs_dict = field_exprs.bind(py).downcast::<PyDict>().map_err(|_| {
                ConstructError::Compilation {
                    message: "AlignedDescriptor expression program must be a dict".to_string(),
                }
            })?;
            let ops_obj = field_exprs_dict
                .get_item("modulus")
                .map_err(|e| ConstructError::Compilation {
                    message: format!(
                        "failed to get 'modulus' from AlignedDescriptor expression programs: {} (field index {})",
                        e, field_index
                    ),
                })?
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                        "AlignedDescriptor missing 'modulus' in expression programs (field index {})",
                        field_index
                    ),
                })?;
            let ops = parse_expr_ops_from_py(&ops_obj)?;
            ExprProgram::new(ops)
        }
    };

    // 3. pattern：默认 0x00。Python 限定 isinstance(bytes) and len==1。
    let pattern_obj = desc
        .getattr("pattern")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor missing 'pattern' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    // 期望 1 字节 bytes。
    let pattern_bytes_vec: Vec<u8> =
        compile_bytes(&pattern_obj).map_err(|_| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor 'pattern' must be 1-byte bytes (field index {})",
                field_index
            ),
        })?;
    let pattern_bytes: &[u8] = &pattern_bytes_vec;
    if pattern_bytes.len() != 1 {
        // pattern len != 1 编译期 PaddingError。
        return Err(ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor 'pattern' must be exactly 1 byte, got {} bytes (field index {})",
                pattern_bytes.len(),
                field_index
            ),
        });
    }
    let pattern = pattern_bytes[0];

    Ok(AlignedNode::new(inner_node, modulus_program, pattern))
}

/// 从 `HexDescriptor` 构建 `HexNode`。
///
/// HexDescriptor 字段：subcon。display_classes 与 fmtstr 在编译期物化/预算。
/// fmtstr 编译期 intern 为 `Py<PyString>`，parse 时直接借用。
fn build_hex_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<HexNode, ConstructError> {
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "HexDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 编译期物化 3 个 Hex 显示类。
    let classes = load_hex_display_classes(py)?;

    // 3. fmtstr 编译期预算（若 inner sizeof 静态可计算）。
    //    编译期 intern 为 Py<PyString>，parse 时直接借用（消除每次 PyString::new）。
    //    使用 placeholder ctx 调 sizeof（无表达式时可成功）。
    let placeholder_ctx = crate::context::Context::placeholder(py);
    let fmtstr: Option<Py<PyString>> = match inner_node.sizeof(py, &placeholder_ctx) {
        Ok(size) => {
            let fmt_str = format!("0{}X", 2 * size);
            Some(PyString::new_bound(py, &fmt_str).into_py(py))
        }
        Err(_) => None, // inner sizeof 不可静态计算 → 运行期 fallback
    };

    Ok(HexNode::new(inner_node, classes, fmtstr))
}

/// 从 `HexDumpDescriptor` 构建 `HexDumpNode`。
///
/// HexDumpDescriptor 字段：subcon。display_classes 在编译期物化（2 个 HexDump 显示类）。
fn build_hexdump_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<HexDumpNode, ConstructError> {
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "HexDumpDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 编译期物化 2 个 HexDump 显示类。
    let classes = load_hexdump_display_classes(py)?;

    Ok(HexDumpNode::new(inner_node, classes))
}

/// 从 `ChecksumDescriptor` 构建 `ChecksumNode`。
///
/// ChecksumDescriptor 字段：
/// - checksumfield（描述符）
/// - hashfunc：HashAlgo enum 实例（BuiltinHash 路径）或 Python callable（兼容路径）
/// - bytesfunc / start_expr / end_expr：bytes_source 配置
///
/// 编译期分类：
/// - hashfunc.type() == "neoconstruct._hashalgo.HashAlgo" → BuiltinHash（按 .name 取值）
/// - hashfunc.is_callable() → PythonCallable
/// - 否则 CompilationError
fn build_checksum_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<ChecksumNode, ConstructError> {
    // 1. 递归编译 checksumfield。
    let checksumfield_desc =
        desc.getattr("checksumfield")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor missing 'checksumfield' attribute: {} (field index {})",
                    e, field_index
                ),
            })?;
    let checksumfield_node = build_node_from_descriptor(
        py,
        &checksumfield_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;

    // 2. 识别 hashfunc 类型。
    let hashfunc_obj = desc
        .getattr("hashfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ChecksumDescriptor missing 'hashfunc' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    let hashfunc: HashFunc = if hashfunc_obj.is_callable() {
        // Python callable 路径
        HashFunc::PythonCallable(hashfunc_obj.unbind())
    } else {
        // 检查是否是 HashAlgo enum 实例
        let type_name =
            hashfunc_obj
                .get_type()
                .name()
                .map_err(|e| ConstructError::Compilation {
                    message: format!("failed to get hashfunc type name: {}", e),
                })?;
        let type_str = type_name
            .to_str()
            .map_err(|e| ConstructError::Compilation {
                message: format!("hashfunc type name not UTF-8: {}", e),
            })?;
        if type_str == "HashAlgo" {
            // BuiltinHash 路径：取 .name 属性识别算法
            let name_obj =
                hashfunc_obj
                    .getattr("name")
                    .map_err(|e| ConstructError::Compilation {
                        message: format!(
                            "HashAlgo instance missing .name: {} (field index {})",
                            e, field_index
                        ),
                    })?;
            let name_str: String =
                compile_str(&name_obj).map_err(|_| ConstructError::Compilation {
                    message: format!(
                        "HashAlgo.name is not a string (field index {})",
                        field_index
                    ),
                })?;
            let builtin = match name_str.as_str() {
                "MD5" => BuiltinHash::Md5,
                "SHA1" => BuiltinHash::Sha1,
                "SHA256" => BuiltinHash::Sha256,
                "SHA512" => BuiltinHash::Sha512,
                "CRC32" => BuiltinHash::Crc32,
                "ADLER32" => BuiltinHash::Adler32,
                other => {
                    return Err(ConstructError::Compilation {
                        message: format!(
                            "unknown HashAlgo name: {} (field index {})",
                            other, field_index
                        ),
                    });
                }
            };
            HashFunc::BuiltIn(builtin)
        } else {
            return Err(ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor.hashfunc must be HashAlgo enum or callable, got type '{}' (field index {})",
                    type_str, field_index
                ),
            });
        }
    };

    // 3. bytes_source 识别：先看是否有 start/end（StreamRange），否则 bytesfunc（ContextBytes）。
    //    ChecksumDescriptor.start_expr/end_expr 是 @property，hasattr 总返回 True，
    //    需检查值是否非 None。
    let start_attr = desc.getattr("start_expr").ok();
    let end_attr = desc.getattr("end_expr").ok();
    let start_is_some = start_attr.as_ref().map(|v| !v.is_none()).unwrap_or(false);
    let end_is_some = end_attr.as_ref().map(|v| !v.is_none()).unwrap_or(false);
    let has_stream_range = start_is_some && end_is_some;
    let bytes_source: BytesSource = if has_stream_range {
        // StreamRange：从 expr_programs 取 start/end
        let field_exprs = expr_programs
            .get(field_index)
            .and_then(Option::as_ref)
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor StreamRange has no expression programs (field index {})",
                    field_index
                ),
            })?;
        let field_exprs_dict =
            field_exprs
                .bind(py)
                .downcast::<PyDict>()
                .map_err(|_| ConstructError::Compilation {
                    message: "ChecksumDescriptor expression program must be a dict".to_string(),
                })?;
        let start_ops = field_exprs_dict
            .get_item("start")
            .map_err(|e| ConstructError::Compilation {
                message: format!("failed to get 'start' from ChecksumDescriptor: {}", e),
            })?
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor missing 'start' (field index {})",
                    field_index
                ),
            })?;
        let end_ops = field_exprs_dict
            .get_item("end")
            .map_err(|e| ConstructError::Compilation {
                message: format!("failed to get 'end' from ChecksumDescriptor: {}", e),
            })?
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor missing 'end' (field index {})",
                    field_index
                ),
            })?;
        let start = ExprProgram::new(parse_expr_ops_from_py(&start_ops)?);
        let end = ExprProgram::new(parse_expr_ops_from_py(&end_ops)?);
        BytesSource::StreamRange { start, end }
    } else {
        // ContextBytes：从 bytesfunc 属性取字段名
        let __v_bytesfunc_name = desc
            .getattr("bytesfunc_name")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor missing 'bytesfunc_name' attribute (ContextBytes mode): {} (field index {})",
                    e, field_index
                ),
            })?;
        let bytesfunc_name: String =
            compile_str(&__v_bytesfunc_name).map_err(|_| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor.bytesfunc_name must be a string (field index {})",
                    field_index
                ),
            })?;
        BytesSource::ContextBytes {
            source: resolve_context_name(py, &bytesfunc_name, field_index)?,
        }
    };

    Ok(ChecksumNode::new(
        checksumfield_node,
        hashfunc,
        bytes_source,
    ))
}
// ===========================================================================
// build_*_node 辅助函数
//
// 共通模式：
// - 递归编译 subcon（沿用 field_index）
// - 编译期物化 Python 对象为 Py<PyDict>/Py<PyFrozenSet>/Py<PyType>
// - 表达式参数从 expr_programs[field_index]["param"] 取
// ===========================================================================

/// 从 `EnumDescriptor` 构建 `EnumNode`。
///
/// `EnumDescriptor` 字段：`subcon` + `decmapping`（dict int→EnumIntegerString）
/// 与 `encmapping`（dict str→int）。`EnumInteger` 类从 `neoconstruct._internals` 加载。
fn build_enum_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
) -> Result<EnumNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "EnumDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        // Enum 无表达式参数，传空切片。
        &[],
        field_names,
        false,
    )?;
    let decmapping = desc
        .getattr("decmapping")
        .map_err(|e| ConstructError::Compilation {
            message: format!("EnumDescriptor missing 'decmapping': {}", e),
        })?
        .extract::<Py<PyDict>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("EnumDescriptor.decmapping not a dict: {}", e),
        })?;
    let encmapping = desc
        .getattr("encmapping")
        .map_err(|e| ConstructError::Compilation {
            message: format!("EnumDescriptor missing 'encmapping': {}", e),
        })?
        .extract::<Py<PyDict>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("EnumDescriptor.encmapping not a dict: {}", e),
        })?;
    // 加载 EnumInteger 类（从 neoconstruct._internals）。
    let enum_integer_cls = py
        .import_bound("neoconstruct._internals")
        .and_then(|m| m.getattr("EnumInteger"))
        .and_then(|a| a.extract::<Py<PyType>>())
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to load EnumInteger from neoconstruct._internals: {}",
                e
            ),
        })?;
    Ok(EnumNode::new(
        inner_node,
        decmapping,
        encmapping,
        enum_integer_cls,
    ))
}

/// 从 `FlagsEnumDescriptor` 构建 `FlagsEnumNode`。
fn build_flags_enum_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
) -> Result<FlagsEnumNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "FlagsEnumDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node =
        build_node_from_descriptor(py, &subcon_desc, field_index, &[], field_names, false)?;
    // flags 是 Python dict {name: value}，编译期物化为 Vec<(Py<PyString>, i64)>。
    let flags_dict = desc
        .getattr("flags")
        .map_err(|e| ConstructError::Compilation {
            message: format!("FlagsEnumDescriptor missing 'flags': {}", e),
        })?;
    let flags_bound = flags_dict
        .downcast::<PyDict>()
        .map_err(|_| ConstructError::Compilation {
            message: "FlagsEnumDescriptor.flags not a dict".to_string(),
        })?;
    let mut flags = Vec::with_capacity(flags_bound.len());
    for (k, v) in flags_bound.iter() {
        let name: Py<PyString> = compile_str(&k)
            .map(|s| PyString::new_bound(py, &s).unbind())
            .map_err(|_| ConstructError::Compilation {
                message: "FlagsEnum flag name not a str".to_string(),
            })?;
        let value: i64 = compile_int(&v).map_err(|_| ConstructError::Compilation {
            message: "FlagsEnum flag value not an int".to_string(),
        })?;
        flags.push((name, value));
    }
    // encmapping 同 Enum（str→int）。
    let encmapping = desc
        .getattr("encmapping")
        .map_err(|e| ConstructError::Compilation {
            message: format!("FlagsEnumDescriptor missing 'encmapping': {}", e),
        })?
        .extract::<Py<PyDict>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("FlagsEnumDescriptor.encmapping not a dict: {}", e),
        })?;
    Ok(FlagsEnumNode::new(inner_node, flags, encmapping))
}

/// 从 `MappingDescriptor` 构建 `MappingNode`（TypeError 捕获在 Node 内实现）。
fn build_mapping_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
) -> Result<MappingNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "MappingDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node =
        build_node_from_descriptor(py, &subcon_desc, field_index, &[], field_names, false)?;
    let decmapping = desc
        .getattr("decmapping")
        .map_err(|e| ConstructError::Compilation {
            message: format!("MappingDescriptor missing 'decmapping': {}", e),
        })?
        .extract::<Py<PyDict>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("MappingDescriptor.decmapping not a dict: {}", e),
        })?;
    let encmapping = desc
        .getattr("encmapping")
        .map_err(|e| ConstructError::Compilation {
            message: format!("MappingDescriptor missing 'encmapping': {}", e),
        })?
        .extract::<Py<PyDict>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("MappingDescriptor.encmapping not a dict: {}", e),
        })?;
    Ok(MappingNode::new(inner_node, decmapping, encmapping))
}

/// 从 `OneOfDescriptor` 构建 `OneOfNode`。
/// valids 编译期转 frozenset 物化（list/set 输入统一）。
fn build_one_of_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
) -> Result<OneOfNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "OneOfDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node =
        build_node_from_descriptor(py, &subcon_desc, field_index, &[], field_names, false)?;
    let valids_obj = desc
        .getattr("valids")
        .map_err(|e| ConstructError::Compilation {
            message: format!("OneOfDescriptor missing 'valids': {}", e),
        })?;
    // 转 frozenset（list/set/frozenset 输入统一）。
    let valids_frozen = py
        .eval_bound("frozenset", None, None)
        .map_err(|e| ConstructError::Compilation {
            message: format!("failed to get frozenset builtin: {}", e),
        })?
        .call1((valids_obj,))
        .map_err(|e| ConstructError::Compilation {
            message: format!("OneOfDescriptor.valids to frozenset failed: {}", e),
        })?
        .extract::<Py<PyFrozenSet>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("OneOfDescriptor.valids not convertible to frozenset: {}", e),
        })?;
    Ok(OneOfNode::new(inner_node, valids_frozen))
}

/// 从 `NoneOfDescriptor` 构建 `NoneOfNode`。
fn build_none_of_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
) -> Result<NoneOfNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NoneOfDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node =
        build_node_from_descriptor(py, &subcon_desc, field_index, &[], field_names, false)?;
    let invalids_obj = desc
        .getattr("invalids")
        .map_err(|e| ConstructError::Compilation {
            message: format!("NoneOfDescriptor missing 'invalids': {}", e),
        })?;
    let invalids_frozen = py
        .eval_bound("frozenset", None, None)
        .map_err(|e| ConstructError::Compilation {
            message: format!("failed to get frozenset builtin: {}", e),
        })?
        .call1((invalids_obj,))
        .map_err(|e| ConstructError::Compilation {
            message: format!("NoneOfDescriptor.invalids to frozenset failed: {}", e),
        })?
        .extract::<Py<PyFrozenSet>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NoneOfDescriptor.invalids not convertible to frozenset: {}",
                e
            ),
        })?;
    Ok(NoneOfNode::new(inner_node, invalids_frozen))
}

/// 从 `UnionDescriptor` 构建 `UnionNode`。
/// parsefrom 编译期分类：None / int Index / str Name（编译期 name→index 解析）/
/// 表达式 Expr（编译为 ExprProgram）。
fn build_union_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<UnionNode, ConstructError> {
    let subcons_obj = desc
        .getattr("subcons")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "UnionDescriptor missing 'subcons': {} (field {})",
                e, field_index
            ),
        })?;
    let subcons_list =
        subcons_obj
            .downcast::<PyList>()
            .map_err(|_| ConstructError::Compilation {
                message: "UnionDescriptor.subcons not a list".to_string(),
            })?;

    // 编译每个 subcon，识别 Renamed 包装提取 name。
    let mut subcons: Vec<UnionSubcon> = Vec::with_capacity(subcons_list.len());
    let mut name_to_index: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut has_expressions = false;
    // BL-04c：成员名为包装器局部名，进入作用域（候选/分支内按名消费者可见）。
    let _locals_guard = LocalsGuard::push(collect_local_names(subcons_list));
    for (idx, sub_desc) in subcons_list.iter().enumerate() {
        // 检测 Renamed 包装（type name == "Renamed"，有 name + subcon 属性）。
        let (name_opt, inner_desc) = if sub_desc
            .get_type()
            .name()
            .map(|s| s == "Renamed")
            .unwrap_or(false)
        {
            let n: String = sub_desc
                .getattr("name")
                .and_then(|n| compile_str(&n))
                .map_err(|e| ConstructError::Compilation {
                    message: format!("Union Renamed.name not a str: {}", e),
                })?;
            let inner = sub_desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!("Union Renamed.subcon missing: {}", e),
                })?;
            name_to_index.insert(n.clone(), idx);
            (Some(FieldName::new(py, n)), inner)
        } else {
            (None, sub_desc.clone())
        };
        let node = build_node_from_descriptor(
            py,
            &inner_desc,
            field_index,
            expr_programs,
            field_names,
            false,
        )?;
        if node.has_expressions() {
            has_expressions = true;
        }
        let subcon = match name_opt {
            Some(name) => UnionSubcon::new_named(name, node),
            None => UnionSubcon::new_anonymous(node),
        };
        subcons.push(subcon);
    }

    // parsefrom 分类
    let parsefrom_obj = desc
        .getattr("parsefrom")
        .map_err(|e| ConstructError::Compilation {
            message: format!("UnionDescriptor missing 'parsefrom': {}", e),
        })?;
    let parsefrom = if parsefrom_obj.is_none() {
        ParseFrom::None
    } else if let Ok(idx) = compile_int(&parsefrom_obj) {
        ParseFrom::Index(idx as usize)
    } else if let Ok(name) = compile_str(&parsefrom_obj) {
        // 编译期 name→index 解析
        let resolved = *name_to_index
            .get(&name)
            .ok_or_else(|| ConstructError::Compilation {
                message: format!("Union parsefrom name '{}' not found in subcons", name),
            })?;
        let name_py = PyString::new_bound(py, &name).unbind();
        ParseFrom::Name {
            name: name_py,
            resolved_index: resolved,
        }
    } else {
        // 表达式路径：从 expr_programs 取（key="parsefrom"）。
        let _ = expr_programs;
        return Err(ConstructError::Compilation {
            message: "Union parsefrom as expression not yet supported (use None/int/str)"
                .to_string(),
        });
    };

    Ok(UnionNode::new(subcons, parsefrom, has_expressions))
}

/// 从 `SequenceDescriptor` 构建 `SequenceNode`（RO 字段不从 list 取值）。
fn build_sequence_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<SequenceNode, ConstructError> {
    let subcons_obj = desc
        .getattr("subcons")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "SequenceDescriptor missing 'subcons': {} (field {})",
                e, field_index
            ),
        })?;
    let subcons_list =
        subcons_obj
            .downcast::<PyList>()
            .map_err(|_| ConstructError::Compilation {
                message: "SequenceDescriptor.subcons not a list".to_string(),
            })?;

    let mut fields: Vec<SequenceField> = Vec::with_capacity(subcons_list.len());
    let mut has_expressions = false;
    // BL-04c：成员名为包装器局部名（Renamed）。
    let _locals_guard = LocalsGuard::push(collect_local_names(subcons_list));
    for sub_desc in subcons_list.iter() {
        let (name_opt, inner_desc, kind) = if sub_desc
            .get_type()
            .name()
            .map(|s| s == "Renamed")
            .unwrap_or(false)
        {
            let n: String = sub_desc
                .getattr("name")
                .and_then(|n| compile_str(&n))
                .map_err(|e| ConstructError::Compilation {
                    message: format!("Sequence Renamed.name not a str: {}", e),
                })?;
            let inner = sub_desc
                .getattr("subcon")
                .map_err(|e| ConstructError::Compilation {
                    message: format!("Sequence Renamed.subcon missing: {}", e),
                })?;
            (Some(FieldName::new(py, n)), inner, FieldMode::Rw)
        } else {
            (None, sub_desc.clone(), FieldMode::Rw)
        };
        let node = build_node_from_descriptor(
            py,
            &inner_desc,
            field_index,
            expr_programs,
            field_names,
            false,
        )?;
        if node.has_expressions() {
            has_expressions = true;
        }
        let field = match name_opt {
            Some(name) => SequenceField::new_named_with_kind(py, name, node, kind),
            None => SequenceField::new_anonymous(py, node),
        };
        fields.push(field);
    }

    Ok(SequenceNode::new(fields, has_expressions))
}

/// 从 `ProcessXorDescriptor` 构建 `ProcessXorNode`。
fn build_process_xor_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<ProcessXorNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProcessXorDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
    // padfunc：int/bytes 物化；FieldRef/ExprRef 走 ExprProgram。
    let padfunc = desc
        .getattr("padfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!("ProcessXorDescriptor missing 'padfunc': {}", e),
        })?;
    let pad = if let Ok(v) = compile_int(&padfunc) {
        XorPad::Int(v as u8)
    } else if let Ok(b) = compile_bytes(&padfunc) {
        if b.len() == 1 {
            XorPad::Int(b[0])
        } else {
            XorPad::Bytes(b.to_vec())
        }
    } else {
        // 表达式路径：从 expr_programs[field_index]["pad"] 取
        let prog = compile_expr_program_from_desc(py, desc, "pad", field_index, expr_programs)?;
        XorPad::Expr(prog)
    };
    Ok(ProcessXorNode::new(inner_node, pad))
}

/// 从 `ProcessRotateLeftDescriptor` 构建 `ProcessRotateLeftNode`。
fn build_process_rotate_left_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
) -> Result<ProcessRotateLeftNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProcessRotateLeftDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
    // amount/group：int 包装为单 op Const ExprProgram；FieldRef/ExprRef 走 ExprProgram。
    let amount_prog = compile_int_or_expr_program(py, desc, "amount", field_index, expr_programs)?;
    let group_prog = compile_int_or_expr_program(py, desc, "group", field_index, expr_programs)?;
    Ok(ProcessRotateLeftNode::new(
        inner_node,
        amount_prog,
        group_prog,
    ))
}

/// 从 `NamedTupleDescriptor` 构建 `NamedTupleNode`。
fn build_named_tuple_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
) -> Result<NamedTupleNode, ConstructError> {
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NamedTupleDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node =
        build_node_from_descriptor(py, &subcon_desc, field_index, &[], field_names, false)?;
    // 编译期调用 collections.namedtuple 物化 factory
    let tuplename: String = desc
        .getattr("tuplename")
        .and_then(|n| compile_str(&n))
        .map_err(|e| ConstructError::Compilation {
            message: format!("NamedTupleDescriptor.tuplename not a str: {}", e),
        })?;
    let tuplefields_obj = desc
        .getattr("tuplefields")
        .map_err(|e| ConstructError::Compilation {
            message: format!("NamedTupleDescriptor missing 'tuplefields': {}", e),
        })?;
    // tuplefields 可为 str（空格分隔）或 list
    let field_names_list: Vec<String> = if let Ok(s) = compile_str(&tuplefields_obj) {
        s.split_whitespace().map(|s| s.to_string()).collect()
    } else if let Ok(v) = compile_vec(&tuplefields_obj, |it| exact_str(it).map(|s| s.to_string())) {
        v
    } else {
        return Err(ConstructError::Compilation {
            message: "NamedTupleDescriptor.tuplefields must be str or list".to_string(),
        });
    };
    let factory = {
        let nt_module =
            py.import_bound("collections")
                .map_err(|e| ConstructError::Compilation {
                    message: format!("failed to import collections: {}", e),
                })?;
        let namedtuple_fn =
            nt_module
                .getattr("namedtuple")
                .map_err(|e| ConstructError::Compilation {
                    message: format!("collections.namedtuple missing: {}", e),
                })?;
        let name_bound = PyString::new_bound(py, &tuplename);
        let fields_bound = PyList::new_bound(py, field_names_list.iter().map(|s| s.as_str()));
        let args_tuple = PyTuple::new_bound(py, [name_bound.into_any(), fields_bound.into_any()]);
        namedtuple_fn
            .call1(args_tuple)
            .map_err(|e| ConstructError::Compilation {
                message: format!("collections.namedtuple call failed: {}", e),
            })?
            .extract::<Py<PyType>>()
            .map_err(|e| ConstructError::Compilation {
                message: format!("namedtuple did not return a type: {}", e),
            })?
    };
    // mode：根据 inner_node 类型推断（Struct → Struct 模式；Sequence/
    // Array/GreedyRange → Sequence 模式；其他 → 编译期拒绝）。
    //
    // NamedTuple 的字段提取协议要求 inner 产出"按名可取的实例"或"按位
    // 可解包的 list"——非容器 inner（如 FormatField）在描述符编译时即可
    // 静态判定为误用，按项目 fail-fast 一贯策略在 __init_subclass__ 阶段
    // 报 CompilationError，而非延迟到 parse 期字段提取失败。
    let kind_name = |n: &Node| -> &'static str {
        match n {
            Node::FormatField(_) => "FormatField (int/float primitive)",
            Node::Bytes(_) => "Bytes",
            Node::GreedyBytes(_) => "GreedyBytes",
            Node::CString(_)
            | Node::GreedyString(_)
            | Node::PaddedString(_)
            | Node::PascalString(_)
            | Node::NullTerminated(_)
            | Node::NullStripped(_) => "String constructor",
            Node::VarInt(_) | Node::ZigZag(_) | Node::BytesInteger(_) => "integer constructor",
            _ => "non-container",
        }
    };
    let mode = match &inner_node {
        Node::Struct(_) | Node::StructRef(_) => NamedTupleMode::Struct,
        Node::Sequence(_) | Node::Array(_) | Node::GreedyRange(_) => NamedTupleMode::Sequence,
        other => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "NamedTuple subcon must be a container (Struct / Sequence / Array / \
                     GreedyRange) so fields can be extracted by name or position, got {}",
                    kind_name(other)
                ),
            });
        }
    };
    // field_names 转 Vec<Py<PyString>>
    let field_names_py: Vec<Py<PyString>> = field_names_list
        .iter()
        .map(|s| PyString::new_bound(py, s).unbind())
        .collect();
    Ok(NamedTupleNode::new(
        inner_node,
        factory,
        mode,
        field_names_py,
    ))
}

/// 辅助：从 desc.attr_name 取 int 常量包装为单 op Const ExprProgram，
/// 或从 expr_programs 取已编译 ExprProgram。
fn compile_int_or_expr_program(
    _py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    attr: &str,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<ExprProgram, ConstructError> {
    let val_obj = desc
        .getattr(attr)
        .map_err(|e| ConstructError::Compilation {
            message: format!("Descriptor missing '{}': {}", attr, e),
        })?;
    if let Ok(v) = compile_int(&val_obj) {
        Ok(ExprProgram::new(vec![ExprOp::Const(v)]))
    } else {
        // 表达式路径：从 expr_programs[field_index][attr] 取
        let field_exprs = expr_programs
            .get(field_index)
            .and_then(Option::as_ref)
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "expression for '{}' missing in expr_programs (field {})",
                    attr, field_index
                ),
            })?;
        extract_expr_program_from_dict(_py, field_exprs.bind(_py), attr, field_index)
    }
}

/// 辅助：从 desc 的 expr_programs 取指定 key 的 ExprProgram（ProcessXor pad 用）。
fn compile_expr_program_from_desc(
    py: Python<'_>,
    _desc: &Bound<'_, PyAny>,
    key: &str,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<ExprProgram, ConstructError> {
    let field_exprs = expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "expression for '{}' missing in expr_programs (field {})",
                key, field_index
            ),
        })?;
    extract_expr_program_from_dict(py, field_exprs.bind(py), key, field_index)
}

/// 辅助：从 Python dict {key: [ops]} 取 ExprProgram。
fn extract_expr_program_from_dict(
    _py: Python<'_>,
    dict: &Bound<'_, PyAny>,
    key: &str,
    field_index: usize,
) -> Result<ExprProgram, ConstructError> {
    let dict = dict
        .downcast::<PyDict>()
        .map_err(|_| ConstructError::Compilation {
            message: "expression program must be a dict".to_string(),
        })?;
    let ops_obj = dict
        .get_item(key)
        .map_err(|e| ConstructError::Compilation {
            message: format!("failed to get '{}' from expression programs: {}", key, e),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "missing '{}' in expression programs (field {})",
                key, field_index
            ),
        })?;
    // ops_obj 是 list of tuples [("const", N), ("getint", idx), ...]。
    parse_expr_ops(&ops_obj)
}

/// 辅助：把 Python ops list 转为 ExprOp Vec。
fn parse_expr_ops(ops_obj: &Bound<'_, PyAny>) -> Result<ExprProgram, ConstructError> {
    let ops_list = ops_obj
        .downcast::<PyList>()
        .map_err(|_| ConstructError::Compilation {
            message: "expression ops must be a list".to_string(),
        })?;
    let mut ops = Vec::with_capacity(ops_list.len());
    for op_item in ops_list.iter() {
        let op_tuple = op_item
            .downcast::<PyTuple>()
            .map_err(|_| ConstructError::Compilation {
                message: "expression op must be a tuple".to_string(),
            })?;
        let name: String = op_tuple
            .get_item(0)
            .and_then(|n| compile_str(&n))
            .map_err(|e| ConstructError::Compilation {
                message: format!("expression op name not a str: {}", e),
            })?;
        let op = match name.as_str() {
            "const" => {
                let v: i64 = op_tuple
                    .get_item(1)
                    .and_then(|v| compile_int(&v))
                    .map_err(|e| ConstructError::Compilation {
                        message: format!("const op value not i64: {}", e),
                    })?;
                ExprOp::Const(v)
            }
            "getint" => {
                let idx: usize = op_tuple
                    .get_item(1)
                    .and_then(|v| compile_int(&v).map(|i| i as usize))
                    .map_err(|e| ConstructError::Compilation {
                        message: format!("getint op index not usize: {}", e),
                    })?;
                ExprOp::GetInt(idx)
            }
            "add" => ExprOp::Add,
            "sub" => ExprOp::Sub,
            "mul" => ExprOp::Mul,
            "floordiv" => ExprOp::FloorDiv,
            "mod" => ExprOp::Mod,
            "bitand" => ExprOp::BitAnd,
            "bitor" => ExprOp::BitOr,
            "bitxor" => ExprOp::BitXor,
            "shl" => ExprOp::Shl,
            "shr" => ExprOp::Shr,
            "neg" => ExprOp::Neg,
            "not" => ExprOp::Not,
            "eq" => ExprOp::Eq,
            "ne" => ExprOp::Ne,
            "lt" => ExprOp::Lt,
            "le" => ExprOp::Le,
            "gt" => ExprOp::Gt,
            "ge" => ExprOp::Ge,
            _ => {
                return Err(ConstructError::Compilation {
                    message: format!("unknown expression op: {}", name),
                })
            }
        };
        ops.push(op);
    }
    Ok(ExprProgram::new(ops))
}

// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------
//
// 测试体位于 `compile/tests.rs`（S1a 纯搬移）；子文件模块中 `use super::*`
// 仍指向本模块（`crate::compile`），可见性与原内嵌 `mod tests` 一致。

#[cfg(test)]
mod tests;

#[cfg(test)]
mod host_scope_tests {
    use super::*;

    fn modes(n: usize) -> Vec<FieldMode> {
        vec![FieldMode::Rw; n]
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn host_guard_is_raii_and_reentrant() {
        assert!(current_host_fields().is_none());
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let outer_names = names(&["a", "b"]);
            let outer = HostGuard::push(&outer_names, &modes(2));
            // 消费者在字段 1：只能引用更早的字段 0（自身/更后 = 前向引用）。
            assert!(matches!(
                resolve_context_name(py, "a", 1),
                Ok(crate::expr::ResolvedRef::Frame(0))
            ));
            assert!(resolve_context_name(py, "b", 1).is_err());
            // 可重入：内层编译只看到内层表；外层名字在内层不可见。
            let inner_names = names(&["x"]);
            let inner = HostGuard::push(&inner_names, &modes(1));
            assert!(resolve_context_name(py, "b", 0).is_err());
            // 内层字段 x 对位于其后（index 1）的消费者可见。
            assert!(matches!(
                resolve_context_name(py, "x", 1),
                Ok(crate::expr::ResolvedRef::Frame(0))
            ));
            // 内层 locals 与 host 独立：内层 push 的 locals 不影响 host 表。
            let _lg = LocalsGuard::push(vec!["l".to_string()]);
            assert!(matches!(
                resolve_context_name(py, "l", 0),
                Ok(crate::expr::ResolvedRef::Local(_))
            ));
            drop(inner); // 模拟内层 Err 早退（guard Drop）
            assert!(matches!(
                resolve_context_name(py, "a", 1),
                Ok(crate::expr::ResolvedRef::Frame(0))
            ));
            drop(_lg);
            drop(outer);
            assert!(current_host_fields().is_none());
            assert!(LOCALS_STACK.with(|s| s.borrow().is_empty()));
        });
    }
}
