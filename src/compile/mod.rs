//! 层/职责：L5b Schema 编译（同文件含 L5a 的 `compile_schema` 入口与类声明校验）—— 描述符 → Node 执行树。
//! 单元测试位于同目录 `tests.rs`（`#[cfg(test)] mod tests;`）；站点表见 `sites.rs`。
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
use crate::error::ConstructError;
use crate::expr::{ExprOp, ExprProgram};
use crate::nodes::adapter_callback::AdapterCallbackNode;
use crate::nodes::aligned::AlignedNode;
use crate::nodes::bit_padding::BitPaddingNode;
use crate::nodes::bits_integer::{BitsIntegerNode, MAX_BITS_INTEGER};
use crate::nodes::bitwise::BitwiseNode;
use crate::nodes::bytes::BytesLength;
use crate::nodes::check_node::CheckNode;
use crate::nodes::checksum::{BuiltinHash, BytesSource, ChecksumNode, HashFunc};
use crate::nodes::const_node::ConstNode;
use crate::nodes::default_node::DefaultNode;
use crate::nodes::enum_node::EnumNode;
use crate::nodes::flags_enum::FlagsEnumNode;
use crate::nodes::focused_seq::{FocusedSeqField, FocusedSeqNode};
use crate::nodes::hex::{load_hex_display_classes, load_hexdump_display_classes, HexNode};
use crate::nodes::hex_dump::HexDumpNode;
use crate::nodes::if_then_else::IfThenElseNode;
use crate::nodes::mapping::MappingNode;
use crate::nodes::named_tuple::{NamedTupleMode, NamedTupleNode};
use crate::nodes::one_of::{NoneOfNode, OneOfNode};
use crate::nodes::padding::PaddingNode;
use crate::nodes::pass::PassNode;
use crate::nodes::probe::ProbeNode;
use crate::nodes::process_rotate_left::ProcessRotateLeftNode;
use crate::nodes::process_xor::{ProcessXorNode, XorPad};
use crate::nodes::rebuild::RebuildNode;
use crate::nodes::sequence::{SequenceField, SequenceNode};
use crate::nodes::stop_if::StopIfCondition;
use crate::nodes::strings::encoding::Encoding;
use crate::nodes::strings::{
    CStringNode, GreedyStringNode, NullStrippedNode, NullTerminatedNode, PaddedStringNode,
};
use crate::nodes::struct_node::{
    FieldMode, FieldName, InitDefault, StructField, StructNode, ValueKind,
};
use crate::nodes::struct_ref::StructRefNode;
use crate::nodes::switch::{SwitchCase, SwitchKey, SwitchNode};
use crate::nodes::union::{ParseFrom, UnionNode, UnionSubcon};
use crate::nodes::{Construct, Node};
use crate::schema::CompiledSchema;
use crate::value_gate::{
    compile_bool, compile_bytes, compile_int, compile_str, compile_vec, exact_str, repr_user,
    type_dict_lookup,
};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyFrozenSet, PyList, PyString, PyTuple, PyType};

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
// Rust 侧 7 参入口（cargo 单测/内部调用）：等价于 `compile_schema_py(.., site_programs=None)`。
pub fn compile_schema(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    expr_programs: Option<Vec<Option<Py<PyAny>>>>,
    bitwise: bool,
) -> PyResult<CompiledSchema> {
    compile_schema_py(
        py,
        cls,
        field_names,
        descriptors,
        modes,
        expr_programs,
        bitwise,
        None,
    )
}

#[pyfunction(name = "compile_schema")]
#[pyo3(signature = (cls, field_names, descriptors, modes=None, expr_programs=None, bitwise=false, site_programs=None))]
#[allow(clippy::too_many_arguments)]
pub fn compile_schema_py(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    expr_programs: Option<Vec<Option<Py<PyAny>>>>,
    bitwise: bool,
    site_programs: Option<Vec<Option<Py<PyAny>>>>,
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
    let site_programs_slice: &[Option<Py<PyAny>>] = site_programs.as_deref().unwrap_or(&[]);
    // 按站点程序（收集器 `[(consumer_desc, site_id, ops)]`）构建每字段 SiteTable；
    // 无站点输入时回退旧扁平适配器（过渡回退）。安装到 thread_local 供 builder/helper 消费。
    // 每字段 SiteTable 在构建该字段之前填入（前序字段根 SiteType 已知 → GetInt→GetField 改写可用）。
    let _sites_guard =
        sites::FieldSitesGuard::install((0..field_names.len()).map(|_| None).collect());
    // 宿主字段表 guard（RAII：成功 / `?` 早退 / panic 均弹出）。
    let _host_guard = HostGuard::push(&field_names, &modes_resolved);
    let field_names_slice: &[String] = field_names.as_slice();
    let mut fields: Vec<StructField> = Vec::with_capacity(field_names.len());
    for (i, (name, desc)) in field_names.iter().zip(descriptors.iter()).enumerate() {
        let desc_bound = desc.bind(py);
        {
            let desc_bound0 = desc.bind(py);
            let sp = site_programs_slice.get(i).and_then(Option::as_ref);
            let legacy = expr_programs_slice.get(i).and_then(Option::as_ref);
            let legacy_ok = legacy
                .map(|p| p.bind(py).is_instance_of::<PyDict>())
                .unwrap_or(false);
            if sp.is_some() || legacy_ok {
                let wo: Vec<bool> = modes_resolved
                    .iter()
                    .map(|m| matches!(m, FieldMode::Wo))
                    .collect();
                let table = sites::build_site_table(
                    py,
                    i as u32,
                    i,
                    desc_bound0,
                    sp.map(|p| p.bind(py)),
                    if legacy_ok {
                        legacy.map(|p| p.bind(py))
                    } else {
                        None
                    },
                    &wo,
                )
                .map_err(|e| with_field_context(e, name))?;
                sites::set_field_table(i, Some(table));
            }
        }
        sites::set_current_field(i);
        let (node, kind) = build_node_with_meta(
            py,
            desc_bound,
            i,
            expr_programs_slice,
            field_names_slice,
            bitwise,
        )
        .map_err(|e| with_field_context(e, name))?;
        // 成员类型已全部回填：对本字段每个站点程序按站点要求统一重新走查一次。
        sites::rewalk_field_sites(i).map_err(|e| with_field_context(e, name))?;
        // 值来源分类：全部由 builder 的 NodeMeta 返回（值策略单一源；expr_derived 已按该字段表达式程序回填）。
        // 编译路径不再调用 `ValueKind::classify`。例外：`SequenceField::new_*` 仍用
        // `classify` 推导成员值策略（nodes 单测亦在用）。
        // StructRef（唯一非 builder 路径）按该字段表达式程序回填 expr_derived（与 pilot::finish_meta 同口径）。
        let expr_derived = expr_programs_slice.get(i).is_some_and(|p| p.is_some());
        let kind = match kind {
            ValueKind::Instance { .. } => ValueKind::Instance { expr_derived },
            other => other,
        };
        // 记录根 SiteType（Switch 字段键 Int/Object、GetLoop 改写用）。
        sites::push_field_site_type(node.field_root_value_type(py));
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

    // 按字段索引的 locals 表（GetLocal(i) 名字；StructNode 持有，不扩大热路径 StructField）。
    let locals_by_field: Vec<Option<std::sync::Arc<sites::LocalTable>>> = (0..field_names.len())
        .map(sites::field_local_table)
        .collect();
    let struct_root = Node::Struct(
        StructNode::new(
            py,
            fields,
            cls.clone().unbind(),
            has_post_init,
            has_expressions,
        )
        .with_locals(locals_by_field),
    );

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
    // 沿 MRO 的 tp_dict 查找，不对用户类做 getattr（可能触发 __getattribute__）。
    Ok(type_dict_lookup(cls, "__slots__").is_some_and(|v| !v.is_none()))
}

/// 检查类是否定义了 `__post_init__`（含 MRO 查找）。
///
/// 编译期检测，决定 StructNode.parse 是否在构造实例后调用
/// `instance.__post_init__()`。
fn check_has_post_init(cls: &Bound<'_, PyType>) -> bool {
    // 只读类型命名空间（不派发描述符 / 不触发 __getattribute__）。
    type_dict_lookup(cls, "__post_init__").is_some()
}

// ---------------------------------------------------------------------------
// 按名消费者的编译期解析（设计 §4.1）
// ---------------------------------------------------------------------------

thread_local! {
    /// 编译期包装器局部名作用域栈（Sequence/Union/FocusedSeq 进入时 push，退出 pop）。
    /// 编译在 GIL 下单线程执行；用 thread_local 避免给 ~40 个 build_* 透传新参数。
    static LOCALS_STACK: std::cell::RefCell<Vec<Vec<LocalScopeName>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// 每层包装器作用域当前正在编译的成员序（与 LOCALS_STACK 同层同步 push/pop；usize::MAX = 尚未进入成员）。
    static MEMBER_INDEX_STACK: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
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

/// 包装器局部作用域中的一个名字：成员序（前向引用判定：消费者只能引用成员序更小的名字）与
/// 该成员编译完成后记录的根值类型（供表达式 `GetLocal` 做类型走查；未记录前为 None）。
#[derive(Debug)]
pub(crate) struct LocalScopeName {
    pub name: String,
    pub member_index: usize,
    pub ty: std::cell::Cell<Option<crate::constructors::spec::ExprTypeRef>>,
}

impl LocalScopeName {
    pub(crate) fn named(name: impl Into<String>, member_index: usize) -> Self {
        Self {
            name: name.into(),
            member_index,
            ty: std::cell::Cell::new(None),
        }
    }
}

/// 设置当前（最内层）成员序的 guard（Drop 恢复；无包装器作用域时为空操作）。
pub(crate) struct MemberIndexGuard(Option<usize>);

pub(crate) fn enter_member(idx: usize) -> MemberIndexGuard {
    MemberIndexGuard(MEMBER_INDEX_STACK.with(|s| {
        let mut stack = s.borrow_mut();
        if stack.is_empty() {
            None
        } else {
            Some(std::mem::replace(stack.last_mut().unwrap(), idx))
        }
    }))
}

impl Drop for MemberIndexGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.0 {
            MEMBER_INDEX_STACK.with(|s| {
                if let Some(top) = s.borrow_mut().last_mut() {
                    *top = prev;
                }
            });
        }
    }
}

/// 记录刚编译完成的成员的根值类型（顶层作用域内同名条目）。
pub(crate) fn record_member_type(name: &str, ty: crate::constructors::spec::ExprTypeRef) {
    LOCALS_STACK.with(|s| {
        if let Some(top) = s.borrow().last() {
            for e in top.iter() {
                if e.name == name {
                    e.ty.set(Some(ty));
                }
            }
        }
    });
}

/// 进入包装器局部作用域（RAII guard，Drop pop）。
struct LocalsGuard;

impl LocalsGuard {
    fn push(names: Vec<LocalScopeName>) -> Self {
        LOCALS_STACK.with(|s| s.borrow_mut().push(names));
        MEMBER_INDEX_STACK.with(|s| s.borrow_mut().push(usize::MAX));
        LocalsGuard
    }
}

impl Drop for LocalsGuard {
    fn drop(&mut self) {
        LOCALS_STACK.with(|s| {
            s.borrow_mut().pop();
        });
        MEMBER_INDEX_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}
/// 收集包装器局部名（wrapper-local）：`Renamed(name, subcon)`（`struct.renamed`）成员的 name，
/// 以及**已注册构造器**（内部描述符，按 `__constructor_id__` 判定）自带的 `name` 属性。
///
/// 不再按类型名 `"Renamed"` / `__module__` 元数据判定。`getattr("name")` 只对
/// `struct.renamed` 或 MRO 中**未定义 `__getattr__`** 的已注册构造器执行（避免触发用户子类的
/// `__getattr__` 副作用）；仅接受精确 str（C 级 to_cow）。
fn collect_local_names(subcons: &Bound<'_, pyo3::types::PyList>) -> Vec<LocalScopeName> {
    let mut names = Vec::new();
    for (member_index, sub) in subcons.iter().enumerate() {
        let ty = sub.get_type();
        let id = crate::constructors::id_of_type(&ty);
        let is_renamed = id.as_deref() == Some(STRUCT_RENAMED_ID);
        let registered = crate::constructors::lookup_with(
            crate::constructors::current_overlay(),
            &id.unwrap_or_default(),
        )
        .is_some();
        if !is_renamed && !(registered && type_dict_lookup(&ty, "__getattr__").is_none()) {
            continue;
        }
        if let Ok(name_obj) = sub.getattr("name") {
            if let Ok(s) = name_obj.downcast::<pyo3::types::PyString>() {
                names.push(LocalScopeName::named(
                    s.to_cow().map(|c| c.to_string()).unwrap_or_default(),
                    member_index,
                ));
            }
        }
    }
    names
}

/// `struct.renamed`（`Renamed(name, subcon)` 包装器）的 ConstructorId 字面量。
pub(crate) const STRUCT_RENAMED_ID: &str = "struct.renamed";

// ---------------------------------------------------------------------------
// 描述符 → 节点
// ---------------------------------------------------------------------------

/// 子槽位递归编译回调（供 constructors::Compiler 的 builder 使用）。
/// 沿用当前字段的 field_index、表达式程序、field_names；bitwise 由 builder 显式给出。
fn compile_child_from_compiler(
    c: &mut crate::constructors::Compiler<'_>,
    desc: &Bound<'_, PyAny>,
    bitwise: bool,
) -> Result<Node, ConstructError> {
    Ok(compile_child_meta_from_compiler(c, desc, bitwise)?.0)
}

/// 子槽位递归编译并返回值策略（供需要传播内层 ValueKind 的 builder，如 `struct.renamed`）。
fn compile_child_meta_from_compiler(
    c: &mut crate::constructors::Compiler<'_>,
    desc: &Bound<'_, PyAny>,
    bitwise: bool,
) -> Result<(Node, crate::nodes::struct_node::ValueKind), ConstructError> {
    build_node_with_meta(
        c.py,
        desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
        bitwise,
    )
}

/// `ConstructorId` 分派——类型 MRO 读 `__constructor_id__` → `lookup_with(overlay)` →
/// builder。注册表未登记的族返回 `None` 继续走旧路径。
/// 返回 `(node, Some(meta.value))`；`expr_derived` 由编译器按站点程序回填（设计 §2.2）。
fn build_node_by_constructor_id(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
    bitwise: bool,
) -> Result<Option<(Node, crate::nodes::struct_node::ValueKind)>, ConstructError> {
    let cls = desc.get_type();
    let Some(id) = crate::constructors::id_of_type(&cls) else {
        return Ok(None);
    };
    let overlay = crate::constructors::current_overlay();
    let entry = match crate::constructors::lookup_with(overlay, &id) {
        Some(e) => e,
        None => {
            // 有 ID 但未登记：视为显式声明了未知构造器 → 编译错误（不回落旧路径）。
            return Err(ConstructError::Compilation {
                message: format!(
                    "descriptor type '{}' declares unknown __constructor_id__ '{}' (field index {})",
                    cls.name().map(|n| n.to_string()).unwrap_or_default(),
                    id,
                    field_index
                ),
            });
        }
    };
    let Some(builder) = entry.builder else {
        return Err(ConstructError::Compilation {
            message: format!(
                "constructor '{}' has no builder (not migrated; field index {})",
                id, field_index
            ),
        });
    };
    let mut compiler = crate::constructors::Compiler {
        py,
        overlay,
        field_index,
        expr_programs,
        field_names,
        bitwise,
        compile_child: compile_child_from_compiler,
        compile_child_meta: compile_child_meta_from_compiler,
    };
    let input = crate::constructors::DescriptorInput { desc };
    let built = builder(&mut compiler, &input)?;
    let expr_derived = expr_programs.get(field_index).is_some_and(|p| p.is_some());
    let built = crate::constructors::pilot::finish_meta(built, expr_derived);
    Ok(Some((built.node, built.meta.value)))
}

/// 带值策略的节点构建：注册表族直接用 builder 返回的 `ValueKind`（值策略单一源），
/// 非 builder 路径（StructRef 窄例外）由调用方按字段表达式程序回填 `expr_derived`。
fn build_node_with_meta(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
    bitwise: bool,
) -> Result<(Node, crate::nodes::struct_node::ValueKind), ConstructError> {
    if let Some((node, kind)) =
        build_node_by_constructor_id(py, desc, field_index, expr_programs, field_names, bitwise)?
    {
        return Ok((node, kind));
    }
    build_node_struct_ref_or_unknown(py, desc, field_index)
}

/// 唯一的非 ConstructorId 路径：StructMixin **类引用**窄例外 → `Node::StructRef`；
/// 其余一律 CompilationError（未知描述符）。旧类名臂 / extract / Adapter duck typing 均已删除
///（无 `__constructor_id__` 的 `_decode`/`_encode` 对象不被接受，见 tests）。
/// StructRef 的值策略为 `Instance{expr_derived}`（由调用方按字段表达式程序回填）。
fn build_node_struct_ref_or_unknown(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    _field_index: usize,
) -> Result<(Node, crate::nodes::struct_node::ValueKind), ConstructError> {
    if let Ok(cls_type) = desc.downcast::<PyType>() {
        if is_structmixin_subclass(cls_type) {
            let cls: Py<PyType> = cls_type.clone().unbind();
            return Ok((
                Node::StructRef(StructRefNode::new(cls)),
                crate::nodes::struct_node::ValueKind::Instance {
                    expr_derived: false,
                },
            ));
        }
    }
    // 全部失败 → Compilation error
    // 用户描述符 __repr__ 经 L7 边界（Repr）：Host/Control 原样、普通异常 → User.
    let repr_str = repr_user(py, desc, &crate::path::Path::new())?;
    Err(ConstructError::Compilation {
        message: format!("未知的字段描述符类型: {}", repr_str),
    })
}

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
// 旧路径入口包装：先做一次 ConstructorId 分派（build_node_with_meta），未命中走旧 match。
// 递归子构造器统一经此入口（单一分派，不重复 MRO/ID 查找）。
fn build_node_from_descriptor(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
    field_names: &[String],
    bitwise: bool,
) -> Result<Node, ConstructError> {
    build_node_with_meta(py, desc, field_index, expr_programs, field_names, bitwise).map(|(n, _)| n)
}

/// 构造编译期错误使用的字段路径字符串（"field {index}"）。
///
/// BitsInteger 编译期错误使用此路径（不含父 Struct 字段名上下文，
/// 后者由 `with_field_context` 在上层附加）。
pub(crate) fn path_for_field(field_index: usize) -> String {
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
pub(crate) fn parse_encoding_attr(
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
pub(crate) fn build_cstring_node(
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
pub(crate) fn build_greedy_string_node(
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
pub(crate) fn build_padded_string_node(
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
    } else if let Some(program) = sites::current_site_program(desc, "length")? {
        // 按站点程序（消费描述符身份 + site_id）直取。
        BytesLength::Expr(program)
    } else {
        // 旧扁平回退：从 expr_programs[field_index]["length"] 取 ExprOp 列表。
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

/// [`build_null_terminated_node`] 的后半段（inner 已由调用方编译）。
pub(crate) fn build_null_terminated_node_with(
    _py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    inner_node: Node,
) -> Result<NullTerminatedNode, ConstructError> {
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

/// [`build_null_stripped_node`] 的后半段（inner 已由调用方编译）。
pub(crate) fn build_null_stripped_node_with(
    _py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    inner_node: Node,
) -> Result<NullStrippedNode, ConstructError> {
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
pub(crate) fn build_bits_integer_node(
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
pub(crate) fn build_padding_node(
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
    desc: &Bound<'_, PyAny>,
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
    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(prog) = sites::current_site_program(desc, param_name)? {
        return Ok(StopIfCondition::Expr(prog));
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
pub(crate) fn build_if_then_else_node(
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
        desc,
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

/// 包内模块属性取类型对象（仅用于 `neoconstruct._mixin` 的类型身份比较；模块属性非用户对象）。
fn ty_of(m: &Bound<'_, pyo3::types::PyModule>, name: &str) -> PyResult<Py<PyType>> {
    Ok(m.getattr(name)?.downcast_into::<PyType>()?.unbind()) // boundary-allow(R-a): 包内模块属性（非用户对象）按名取类型对象，调用方为 _FieldDescriptor/_ExprRef 身份比较（同 structmixin_bases）
}

/// keyfunc 是否为字段引用——**真实类型身份**比较（`neoconstruct._mixin._FieldDescriptor` /
/// `_ExprRef` 类型对象经 GILOnceCell 惰性导入缓存；不按名字/模块字符串、不读实例属性、不猜字段存在性）。
pub(crate) fn is_field_ref_like(obj: &Bound<'_, PyAny>) -> bool {
    use pyo3::sync::GILOnceCell;
    static TYPES: GILOnceCell<(Py<PyType>, Py<PyType>)> = GILOnceCell::new();
    let py = obj.py();
    let Some(pair) = TYPES
        .get_or_try_init(py, || -> PyResult<(Py<PyType>, Py<PyType>)> {
            let m = py.import_bound("neoconstruct._mixin")?;
            // boundary-allow(R-a): 包内模块属性（非用户对象）取真实类型对象做身份比较（同 structmixin_bases）
            let fd = ty_of(&m, "_FieldDescriptor")?;
            // boundary-allow(R-a): 包内模块属性（非用户对象）取真实类型对象做身份比较（同 structmixin_bases）
            let er = ty_of(&m, "_ExprRef")?;
            Ok((fd, er))
        })
        .ok()
    else {
        return false;
    };
    let ty = obj.get_type();
    ty.is(pair.0.bind(py)) || ty.is(pair.1.bind(py))
}

/// 字段键程序 → `IntExpr`（Int/Bool 字段）或 `Object`（Bytes/Object 字段：单 `GetInt(idx)`
/// 改写为 `GetField(idx)`，对象读取）。算术组合（如 `typ + 1`）只能产生 Int；对象字段参与算术由 L5b 拒绝。
pub(crate) fn field_key_switch_key(prog: ExprProgram) -> SwitchKey {
    if prog.has_object_ops() {
        // L5b 已把 Bytes/Object 字段的 GetInt 改写为 GetField → 对象键。
        return SwitchKey::Object(prog);
    }
    let ops = prog.ops();
    if let [ExprOp::GetInt(idx)] = ops {
        if let Some(ty) = sites::field_site_type(*idx) {
            if !matches!(
                ty,
                crate::constructors::spec::ExprTypeRef::Int
                    | crate::constructors::spec::ExprTypeRef::Bool
            ) {
                return SwitchKey::Object(ExprProgram::new(vec![ExprOp::GetField(*idx)]));
            }
        }
    }
    SwitchKey::IntExpr(prog)
}

/// 从 `SwitchDescriptor` 构建 `SwitchNode`。
pub(crate) fn build_switch_node(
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
    } else if is_field_ref_like(&key_obj) {
        // 字段键（_FieldDescriptor/_ExprRef 按**类型**识别，不按字段存在性猜）。
        let prog = if let Some(prog) = sites::current_site_program(desc, "key")? {
            prog
        } else {
            // 旧扁平回退：从 expr_programs[field_index] 取 "key"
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
            match field_exprs_dict.get_item("key") {
                Ok(Some(key_ops)) => ExprProgram::new(parse_expr_ops_from_py(&key_ops)?),
                _ => {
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
            }
        };
        field_key_switch_key(prog)
    } else if key_obj.is_callable() {
        return Err(ConstructError::Compilation {
            message: format!(
                "Switch keyfunc must not be a Python callable (field index {})",
                field_index
            ),
        });
    } else {
        // 精确 str/bytes、Enum 成员、其它非 callable 常量 → ConstObj（对象身份保留）。
        SwitchKey::ConstObj(key_obj.clone().unbind())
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
pub(crate) fn build_focused_seq_node(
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
    // focus 名与 Renamed 成员名均为包装器局部名。
    let mut focus_locals = collect_local_names(subcons_list);
    if !focus_locals.iter().any(|e| e.name == focus_name) {
        focus_locals.push(LocalScopeName::named(focus_name.clone(), 0));
    }
    let _locals_guard = LocalsGuard::push(focus_locals);
    for (member_index, sub_desc_bound) in subcons_list.iter().enumerate() {
        let _member_guard = enter_member(member_index);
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

        if let Some(n) = &name_opt {
            record_member_type(n, node.site_type(py));
        }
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
pub(crate) fn build_rebuild_node(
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

    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(func) = sites::current_site_program(desc, "func")? {
        return Ok(RebuildNode::new(inner_node, func));
    }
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
pub(crate) fn build_adapter_callback_node(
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
    // Adapter 是 A 类显式回调；取 bound method 经 L7 ① call_user（AttributeRead）：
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
pub(crate) fn build_seek_or_pointer_offset(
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

    // 尝试 extract 为 i64（常量路径）。失败表示是表达式：优先取站点程序（其编译期校验错误
    // 必须传播，不得被 guard 吞掉后退回旧路径）。
    let site_program = sites::current_site_program(desc, param_name)?;
    match compile_int(&value_obj) {
        Ok(n) => Ok((Some(n), None)),
        Err(_) if site_program.is_some() => Ok((None, site_program)),
        Err(_) => {
            // 旧扁平回退：从 expr_programs[field_index][param_name] 取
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

/// 将 Python 侧的 ExprOp 元组列表解析为 `Vec<ExprOp>`。
///
/// `parse_expr_ops_from_py` 入口的旧参数错误文案（兼容锁定）。
fn legacy_op_error_text(op: &str, e: &crate::expr::OpParseError) -> String {
    use crate::expr::OpParseError;
    match (op, e) {
        ("getint", OpParseError::MissingArg { msg, .. }) => {
            format!("getint missing index: {}", msg)
        }
        ("getint", OpParseError::NotInt { msg, .. }) => {
            format!("getint index must be int: {}", msg)
        }
        ("const", OpParseError::MissingArg { msg, .. }) => format!("const missing value: {}", msg),
        ("const", OpParseError::NotInt { msg, .. }) => format!("const value must be int: {}", msg),
        (_, other) => other.default_message(),
    }
}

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
pub(crate) fn parse_expr_ops_from_py(
    ops_list: &Bound<'_, PyAny>,
) -> Result<Vec<ExprOp>, ConstructError> {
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
        // 参数错误文本保持本入口**旧口径**（逐字）：`getint missing index: …` / `getint index must be int: …` /
        // `const missing value: …` / `const value must be int: …`；其它 op 用 parse_op 默认文案。
        let op = crate::expr::parse_op(&op_name, tuple)
            .map_err(|e| ConstructError::Compilation {
                message: legacy_op_error_text(&op_name, &e),
            })?
            .ok_or_else(|| ConstructError::Compilation {
                message: format!("unknown ExprOp: {}", op_name),
            })?;
        ops.push(op);
    }
    Ok(ops)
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
            .filter(|(_, names)| names.iter().any(|n| n.name == name))
            .map(|(level, _)| level)
            .collect()
    });
    // 同层只可引用前序成员：名字所在成员序 ≥ 当前编译中的消费者成员序 → 前向引用。
    // 同层只可引用前序成员：名字**声明层**的成员序 ≥ 该层当前正在编译的消费者成员序 → 前向引用。
    // 按层比较（嵌套包装器各有自己的成员序），外层已声明成员对内层可见。
    let forward = LOCALS_STACK.with(|s| {
        let stack = s.borrow();
        let consumer = MEMBER_INDEX_STACK.with(|m| m.borrow().clone());
        stack
            .iter()
            .enumerate()
            .rev()
            .find_map(|(level, names)| {
                let n = names.iter().find(|n| n.name == name)?;
                let c = consumer.get(level).copied()?;
                Some((n.member_index, c))
            })
            .filter(|(declared, c)| *declared >= *c)
    });
    if let Some((m, c)) = forward {
        return Err(compile_err(format!(
            "forward local reference '{}': wrapper member index {} is not declared before the consumer (member index {})",
            name, m, c
        )));
    }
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

/// 表达式 `GetLocal(name)` 的可见性校验——与按名消费者 `resolve_context_name` 同规则
/// （宿主字段与局部名同名 → 歧义；不可见 → unresolved；解析到宿主字段也拒绝：Python 收集器只对
/// 非宿主字段的命名引用发射 getlocal，到这里说明作用域不一致）。
pub(crate) fn resolve_local_name(
    name: &str,
    consumer_index: usize,
) -> Result<crate::constructors::spec::ExprTypeRef, ConstructError> {
    Python::with_gil(|py| -> Result<_, ConstructError> {
        match resolve_context_name(py, name, consumer_index)? {
            crate::expr::ResolvedRef::Local(_) => {
                let ty = LOCALS_STACK.with(|s| {
                    s.borrow()
                        .iter()
                        .rev()
                        .flat_map(|names| names.iter())
                        .find(|n| n.name == name)
                        .and_then(|n| n.ty.get())
                });
                Ok(ty.unwrap_or(crate::constructors::spec::ExprTypeRef::Any))
            }
            crate::expr::ResolvedRef::Frame(_) => Err(ConstructError::Compilation {
                message: format!(
                    "local-name reference '{}' resolves to a struct field; use the field reference directly",
                    name
                ),
            }),
        }
    })
}

/// 真实 `StructMixin` / `BitStructMixin` 类型对象（惰性导入 `neoconstruct._mixin`，GILOnceCell 缓存）。
///
/// `compile_schema` 只在 Python 包已加载后被调用（`#[pymodule]` 入口），故导入不会形成循环；
/// 导入失败（如 cargo 单测无包）返回 `None` → 一切类引用都不被识别为 StructRef。
fn structmixin_bases(py: Python<'_>) -> Option<(Bound<'_, PyType>, Bound<'_, PyType>)> {
    use pyo3::sync::GILOnceCell;
    static BASES: GILOnceCell<(Py<PyType>, Py<PyType>)> = GILOnceCell::new();
    #[cfg(test)]
    if let Some(b) = crate::compile::tests::structmixin_test_bases(py) {
        return Some(b);
    }
    let (s, b) = BASES
        .get_or_try_init(py, || -> PyResult<(Py<PyType>, Py<PyType>)> {
            let m = py.import_bound("neoconstruct._mixin")?;
            Ok((
                m.getattr("StructMixin")?
                    .downcast_into::<PyType>()?
                    .unbind(),
                m.getattr("BitStructMixin")?
                    .downcast_into::<PyType>()?
                    .unbind(),
            ))
        })
        .ok()?;
    Some((s.bind(py).clone(), b.bind(py).clone()))
}

/// StructMixin **类引用**识别（窄例外）：PyType 的 MRO 中含真实 `StructMixin` /
/// `BitStructMixin` 类型对象（**类型身份比较**，不按类名/`__module__`/`_construct_compiled` 属性——
/// 那些 spoof 一个 `__name__`/`__module__` 即可伪造）。
fn is_structmixin_subclass(cls: &Bound<'_, PyType>) -> bool {
    use pyo3::types::PyTypeMethods;
    let Some((sm, bsm)) = structmixin_bases(cls.py()) else {
        return false;
    };
    cls.mro().iter().any(|k| k.is(&sm) || k.is(&bsm))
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
pub(crate) fn build_const_node(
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
pub(crate) fn build_default_node(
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

    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(value_program) = sites::current_site_program(desc, "value")? {
        return Ok(DefaultNode::new(inner_node, value_program));
    }
    // 2. 旧扁平回退：从 expr_programs[field_index]["value"] 取 ExprOp 列表。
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
pub(crate) fn build_check_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<CheckNode, ConstructError> {
    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(func) = sites::current_site_program(desc, "func")? {
        return Ok(CheckNode::new(func));
    }
    // 旧扁平回退：从 expr_programs[field_index]["func"] 取（与 ComputedDescriptor 同模式）。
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
pub(crate) fn build_probe_node(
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
pub(crate) fn build_aligned_node(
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
    let modulus_site = sites::current_site_program(desc, "modulus")?;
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
        // 表达式：站点程序优先（编译期校验错误经 `?` 传播，不被 guard 吞掉）。
        Err(_) if modulus_site.is_some() => modulus_site.unwrap(),
        Err(_) => {
            // 旧扁平回退：从 expr_programs[field_index]["modulus"] 取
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
pub(crate) fn build_hex_node(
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
pub(crate) fn build_hexdump_node(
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
pub(crate) fn build_checksum_node(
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
        // 按站点程序直取（消费描述符身份 + site_id）。
        if let (Some(start), Some(end)) = (
            sites::current_site_program(desc, "start")?,
            sites::current_site_program(desc, "end")?,
        ) {
            BytesSource::StreamRange { start, end }
        } else {
            // 旧扁平回退：从 expr_programs 取 start/end
            let field_exprs = expr_programs
                .get(field_index)
                .and_then(Option::as_ref)
                .ok_or_else(|| ConstructError::Compilation {
                    message: format!(
                    "ChecksumDescriptor StreamRange has no expression programs (field index {})",
                    field_index
                ),
                })?;
            let field_exprs_dict = field_exprs.bind(py).downcast::<PyDict>().map_err(|_| {
                ConstructError::Compilation {
                    message: "ChecksumDescriptor expression program must be a dict".to_string(),
                }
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
        }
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
pub(crate) fn build_enum_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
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
        expr_programs, // BL-08b-1：六类 wrapper 共享字段站点/表达式（AC-EXPR-15）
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
pub(crate) fn build_flags_enum_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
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
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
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
pub(crate) fn build_mapping_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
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
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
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
pub(crate) fn build_one_of_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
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
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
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
pub(crate) fn build_none_of_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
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
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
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
pub(crate) fn build_union_node(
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
    // 成员名为包装器局部名，进入作用域（候选/分支内按名消费者可见）。
    let _locals_guard = LocalsGuard::push(collect_local_names(subcons_list));
    for (idx, sub_desc) in subcons_list.iter().enumerate() {
        let _member_guard = enter_member(idx);
        // 检测 Renamed 包装（type name == "Renamed"，有 name + subcon 属性）。
        let (name_opt, inner_desc) = if sub_desc
            .get_type()
            .name()
            .map(|_| {
                crate::constructors::id_of_type(&sub_desc.get_type()).as_deref()
                    == Some(STRUCT_RENAMED_ID)
            })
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
        if let Some(name) = &name_opt {
            record_member_type(name.rust_name(), node.site_type(py));
        }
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
pub(crate) fn build_sequence_node(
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
    // 成员名为包装器局部名（Renamed）。
    let _locals_guard = LocalsGuard::push(collect_local_names(subcons_list));
    for (member_index, sub_desc) in subcons_list.iter().enumerate() {
        let _member_guard = enter_member(member_index);
        let (name_opt, inner_desc, kind) = if sub_desc
            .get_type()
            .name()
            .map(|_| {
                crate::constructors::id_of_type(&sub_desc.get_type()).as_deref()
                    == Some(STRUCT_RENAMED_ID)
            })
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
        if let Some(name) = &name_opt {
            record_member_type(name.rust_name(), node.site_type(py));
        }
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
pub(crate) fn build_process_xor_node(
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
pub(crate) fn build_process_rotate_left_node(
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
pub(crate) fn build_named_tuple_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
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
    let inner_node = build_node_from_descriptor(
        py,
        &subcon_desc,
        field_index,
        expr_programs,
        field_names,
        false,
    )?;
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
    } else if let Some(prog) = sites::current_site_program(desc, attr)? {
        // 按站点程序直取（消费描述符身份 + site_id）。
        Ok(prog)
    } else {
        // 旧扁平回退：从 expr_programs[field_index][attr] 取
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
    desc: &Bound<'_, PyAny>,
    key: &str,
    field_index: usize,
    expr_programs: &[Option<Py<PyAny>>],
) -> Result<ExprProgram, ConstructError> {
    // 按站点程序直取（消费描述符身份 + site_id；ProcessXor 的 pad 站点 site_id="pad"）。
    if let Some(prog) = sites::current_site_program(desc, key)? {
        return Ok(prog);
    }
    // 旧扁平回退。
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
        // 单一 op 名称表（`expr::parse_op`）；参数错误为**非稳定文案**（Switch key 程序）：`{op}: {默认文案}`。
        let op = crate::expr::parse_op(&name, op_tuple)
            .map_err(|e| ConstructError::Compilation {
                message: format!("{}: {}", name, e.default_message()),
            })?
            .ok_or_else(|| ConstructError::Compilation {
                message: format!("unknown expression op: {}", name),
            })?;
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

pub mod sites;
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
            let _lg = LocalsGuard::push(vec![LocalScopeName::named("l", 0)]);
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
