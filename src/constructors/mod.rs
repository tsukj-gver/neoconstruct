//! 层/职责：L4b 构造器规格注册表入口（BL-07a）——编译器/builder 骨架、`NodeMeta`、
//! Python 派生视图 `constructor_spec(id)` / `constructor_ids()`。
//!
//! BL-07a 定义与暴露；BL-07b 起 `primitive.format_field` / `primitive.bytes` / `arrays.array`
//! 由 `pilot::builder` 经 `compile::build_node_by_constructor_id` 分派，其余族仍走旧 match（07c）。

// pyo3 0.22 #[pyfunction] 宏展开生成 `PyErr.into()` 冗余转换（clippy::useless_conversion，同 schema.rs）。
#![allow(clippy::useless_conversion)]
// clippy 对带文档注释/多行初始化的 thread_local! 宏误报 missing_const_for_thread_local（初始化器已是 const）。
#![allow(clippy::missing_const_for_thread_local)]

pub mod family_c1;
pub mod family_c2;
pub mod family_c3;
pub mod family_c4;
pub mod pilot;
pub mod registry;
pub mod spec;

use crate::error::ConstructError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use pyo3::IntoPy;

use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;

pub use registry::BuilderFn;
pub use registry::ConstructorEntry;
pub use registry::{all, all_with, init_check, lookup, lookup_with, RegistryOverlay};
pub use spec::{
    ChildShape, ChildSlotSpec, ConstructorId, ConstructorSpec, ExprSiteSpec, ExprTypeRef, Family,
    LoopSlot, ParamKind, ParamSpec,
};

/// 节点元数据：完整承载值策略（`ValueKind` 含载荷；builder 返回类型强制每个 builder 给出）。
/// BL-07a 仅定义，07b 起由族 builder 填充并替代 `ValueKind::classify` 调用点。
#[derive(Debug)]
pub struct NodeMeta {
    pub value: ValueKind,
}

/// builder 产出：节点 + 元数据。
#[derive(Debug)]
pub struct BuiltNode {
    pub node: Node,
    pub meta: NodeMeta,
}

/// 子槽位递归编译回调：沿用当前字段的 field_index、表达式程序、field_names；`bitwise` 由
/// builder 显式给出（位域包装器传 `c.bitwise`，Array 保持旧语义 `false`）。
pub type CompileChildFn =
    for<'b> fn(&mut Compiler<'_>, &'b Bound<'b, PyAny>, bool) -> Result<Node, ConstructError>;

/// 子槽位递归编译并返回 `(Node, ValueKind)`（值策略单一源；需要传播内层策略的 builder 使用）。
pub type CompileChildMetaFn =
    for<'b> fn(
        &mut Compiler<'_>,
        &'b Bound<'b, PyAny>,
        bool,
    ) -> Result<(Node, crate::nodes::struct_node::ValueKind), ConstructError>;

// 测试专用注册表 overlay 的编译期接线（AC-DESC-11）：`with_overlay` 作用域内，所有
// `lookup_with` / `Compiler.overlay` 看见该 overlay；生产路径恒 `None`（无 mutable registry）。
// 用 thread_local 而非给 ~60 个递归调用点透传新参数；只在编译期读取。
thread_local! {
    static COMPILE_OVERLAY: std::cell::RefCell<Option<&'static RegistryOverlay>> =
        const { std::cell::RefCell::new(const { None }) };
}

/// 在 overlay 作用域内运行 `f`（测试钩子；overlay 须 `'static`，测试用 `Box::leak`）。
pub fn with_overlay<R>(overlay: &'static RegistryOverlay, f: impl FnOnce() -> R) -> R {
    COMPILE_OVERLAY.with(|o| *o.borrow_mut() = Some(overlay));
    let r = f();
    COMPILE_OVERLAY.with(|o| *o.borrow_mut() = None);
    r
}

/// 当前编译作用域的 overlay（生产恒 `None`）。
pub fn current_overlay() -> Option<&'static RegistryOverlay> {
    COMPILE_OVERLAY.with(|o| *o.borrow())
}

/// 编译器上下文：一次字段编译的输入（GIL、字段索引、该类表达式程序、字段名、bit 域）。
/// `overlay`：当前编译作用域的测试 overlay（见 [`current_overlay`]；生产 `None`）。
pub struct Compiler<'a> {
    pub py: Python<'a>,
    pub overlay: Option<&'a RegistryOverlay>,
    pub field_index: usize,
    pub expr_programs: &'a [Option<Py<PyAny>>],
    pub field_names: &'a [String],
    pub bitwise: bool,
    pub compile_child: CompileChildFn,
    pub compile_child_meta: CompileChildMetaFn,
}

/// builder 输入：描述符对象引用（07b 起按 spec 的 params/children 读取属性）。
pub struct DescriptorInput<'a, 'b> {
    pub desc: &'b Bound<'a, PyAny>,
}

/// `ValueKind` 变体的无载荷分类视图（仅供元数据汇总/覆盖测试分组；不是独立声明）。
pub fn value_policy_name(kind: &ValueKind) -> &'static str {
    kind.policy().as_str()
}

impl ValueKind {
    /// 无载荷分类视图。
    pub fn policy(&self) -> ValuePolicy {
        match self {
            ValueKind::Instance { .. } => ValuePolicy::Instance,
            ValueKind::Const(_) => ValuePolicy::Const,
            ValueKind::Default(_) => ValuePolicy::Default,
            ValueKind::Rebuild(_) => ValuePolicy::Rebuild,
            ValueKind::Computed(_) => ValuePolicy::Computed,
            ValueKind::Tell => ValuePolicy::Tell,
            ValueKind::Void => ValuePolicy::Void,
            ValueKind::Control => ValuePolicy::Control,
            ValueKind::Conditional => ValuePolicy::Conditional,
            ValueKind::Index => ValuePolicy::Index,
        }
    }
}

/// `ValueKind` 变体的分类视图枚举（BL-09/覆盖测试按变体分组用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValuePolicy {
    Instance,
    Const,
    Default,
    Rebuild,
    Computed,
    Tell,
    Void,
    Control,
    Conditional,
    Index,
}

impl ValuePolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            ValuePolicy::Instance => "instance",
            ValuePolicy::Const => "const",
            ValuePolicy::Default => "default",
            ValuePolicy::Rebuild => "rebuild",
            ValuePolicy::Computed => "computed",
            ValuePolicy::Tell => "tell",
            ValuePolicy::Void => "void",
            ValuePolicy::Control => "control",
            ValuePolicy::Conditional => "conditional",
            ValuePolicy::Index => "index",
        }
    }
}

/// 内部：按 ID 返回派生视图字典（`SpecView` 的固定 schema 形状；不进 `__all__`）。
///
/// 返回 `{"id": str, "family": str, "params": [(name, kind, required, int_literal_is_expr)...],
/// "expr_sites": [(site_id, param, expected_type)...], "children": [(attr, shape)...]}`。
/// 未登记 ID → `KeyError`。
#[pyfunction]
pub fn constructor_spec(py: Python<'_>, id: &str) -> PyResult<PyObject> {
    let e = lookup(id).ok_or_else(|| pyo3::exceptions::PyKeyError::new_err(id.to_string()))?;
    let s = &e.spec;
    let params: Vec<PyObject> = s
        .params
        .iter()
        .map(|p| {
            let (kind, ile) = match p.kind {
                ParamKind::Static => ("static", false),
                ParamKind::StaticOrExprSite {
                    int_literal_is_expr,
                } => ("static_or_expr_site", int_literal_is_expr),
                ParamKind::Child => ("child", false),
            };
            (p.name, kind, p.required, ile).into_py(py)
        })
        .collect();
    let sites: Vec<PyObject> = s
        .expr_sites
        .iter()
        .map(|x| (x.site_id, x.param, x.expected_type.as_str()).into_py(py))
        .collect();
    let children: Vec<PyObject> = s
        .children
        .iter()
        .map(|c| (c.attr, c.shape.as_str()).into_py(py))
        .collect();
    let d = PyDict::new_bound(py);
    d.set_item("id", s.id.as_str())?;
    d.set_item("family", s.family.prefix())?;
    d.set_item("params", PyTuple::new_bound(py, params))?;
    d.set_item("expr_sites", PyTuple::new_bound(py, sites))?;
    d.set_item("children", PyTuple::new_bound(py, children))?;
    let loops: Vec<PyObject> = s
        .loop_slots
        .iter()
        .map(|l| l.as_str().into_py(py))
        .collect();
    d.set_item("loop_slots", PyTuple::new_bound(py, loops))?;
    Ok(d.into())
}

/// 内部：全部已登记 ID（排序）。不进 `__all__`。
#[pyfunction]
pub fn constructor_ids(py: Python<'_>) -> PyObject {
    PyTuple::new_bound(py, all().iter().map(|e| e.spec.id.as_str())).into()
}

/// 模块初始化：注册表一致性检查（失败 → `PyImportError`）+ 给 pyclass 描述符类型挂 ID。
pub fn init(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    init_check().map_err(pyo3::exceptions::PyImportError::new_err)?;
    m.add_function(wrap_pyfunction!(constructor_spec, m)?)?;
    m.add_function(wrap_pyfunction!(constructor_ids, m)?)?;
    ensure_type_ids(py)?;
    Ok(())
}

/// 给 pyclass 描述符类型对象挂 `__constructor_id__`（模块初始化与 Rust 单测共用；在单例注册
/// 之前调用；`id_of_type` 只读类型 MRO，实例属性无法覆盖）。
pub(crate) fn ensure_type_ids(py: Python<'_>) -> PyResult<()> {
    py.get_type_bound::<crate::descriptors::FormatFieldDescriptor>()
        .setattr("__constructor_id__", "primitive.format_field")?;
    py.get_type_bound::<crate::descriptors::BytesDescriptor>()
        .setattr("__constructor_id__", "primitive.bytes")?;
    py.get_type_bound::<crate::descriptors::BytesIntegerDescriptor>()
        .setattr("__constructor_id__", "primitive.bytes_integer")?;
    py.get_type_bound::<crate::descriptors::GreedyBytesDescriptor>()
        .setattr("__constructor_id__", "primitive.greedy_bytes")?;
    Ok(())
}

/// 供 compile 的类型级 ID 读取（MRO `tp_dict` 直读，不触发用户 `__getattribute__`）——
/// BL-07a 仅定义，07b 起用于分派。
pub fn id_of_type(cls: &Bound<'_, pyo3::types::PyType>) -> Option<String> {
    use pyo3::types::PyTypeMethods;
    for klass in cls.mro() {
        let ty = klass.downcast::<pyo3::types::PyType>().ok()?;
        if let Some(v) = crate::value_gate::type_dict_lookup(ty, "__constructor_id__") {
            return v.extract::<String>().ok();
        }
    }
    None
}
