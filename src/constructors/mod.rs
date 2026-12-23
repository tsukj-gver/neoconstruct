//! 层/职责：L4b 构造器规格注册表入口（BL-07a）——编译器/builder 骨架、`NodeMeta`、
//! Python 派生视图 `constructor_spec(id)` / `constructor_ids()`。
//!
//! BL-07a 零行为变化：`compile/mod.rs` 仍走旧 match 分派；本模块只定义与暴露。

// pyo3 0.22 #[pyfunction] 宏展开生成 `PyErr.into()` 冗余转换（clippy::useless_conversion，同 schema.rs）。
#![allow(clippy::useless_conversion)]

pub mod registry;
pub mod spec;

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use pyo3::IntoPy;

use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;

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

/// 编译器上下文骨架（07b 起扩展：GIL、表达式程序、`bitwise` 等）。
/// `overlay`：测试专用注册表 overlay（默认 `None`；生产路径无 mutable registry）。
pub struct Compiler<'a> {
    pub py: Python<'a>,
    pub overlay: Option<&'a RegistryOverlay>,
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
    // pyclass 描述符：类型对象 setattr（在单例注册之前；id_of 只读类型 MRO，实例属性无法覆盖）。
    py.get_type_bound::<crate::descriptors::FormatFieldDescriptor>()
        .setattr("__constructor_id__", "primitive.format_field")?;
    py.get_type_bound::<crate::descriptors::BytesDescriptor>()
        .setattr("__constructor_id__", "primitive.bytes")?;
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
