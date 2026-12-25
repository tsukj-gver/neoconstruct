//! 层/职责：L4b 族 builder——剩余族：conditional（IfThenElse/Switch/Select/FocusedSeq）、
//! adapter、lookup/struct（Enum/FlagsEnum/Mapping/OneOf/NoneOf/Union/Sequence/NamedTuple）、
//! readonly/expr（Tell/Computed/Const/Default/Check/Terminated/Probe/Checksum）。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取/校验/错误文本保持既有对外文案；
//! 本族节点构造与子槽位递归均在本模块（递归经 `build_node_with_meta` 单一分派入口，
//! bitwise=false）。值策略 `NodeMeta` 由 builder 返回；Const/Default/Computed 的值/
//! 表达式从构建出的节点读取（单一来源）。

use pyo3::prelude::*;
use pyo3::types::PyList;
use std::sync::Arc;

use crate::compile::sites;
use crate::error::ConstructError;
use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;

use super::shared::{
    collect_local_names, enter_member, record_member_type, required_attr, resolve_context_name,
    LocalScopeName, LocalsGuard, STRUCT_RENAMED_ID,
};
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

use crate::call_user::call_user_with;
use crate::call_user::CallSite;
use crate::expr::ExprOp;
use crate::expr::ExprProgram;
use crate::nodes::adapter_callback::AdapterCallbackNode;
use crate::nodes::check_node::CheckNode;
use crate::nodes::checksum::BuiltinHash;
use crate::nodes::checksum::BytesSource;
use crate::nodes::checksum::ChecksumNode;
use crate::nodes::checksum::HashFunc;
use crate::nodes::const_node::ConstNode;
use crate::nodes::default_node::DefaultNode;
use crate::nodes::enum_node::EnumNode;
use crate::nodes::flags_enum::FlagsEnumNode;
use crate::nodes::focused_seq::FocusedSeqField;
use crate::nodes::focused_seq::FocusedSeqNode;
use crate::nodes::if_then_else::IfThenElseNode;
use crate::nodes::mapping::MappingNode;
use crate::nodes::named_tuple::NamedTupleMode;
use crate::nodes::named_tuple::NamedTupleNode;
use crate::nodes::one_of::NoneOfNode;
use crate::nodes::one_of::OneOfNode;
use crate::nodes::pass::PassNode;
use crate::nodes::probe::ProbeNode;
use crate::nodes::sequence::SequenceField;
use crate::nodes::sequence::SequenceNode;
use crate::nodes::stop_if::StopIfCondition;
use crate::nodes::struct_node::FieldName;
use crate::nodes::switch::SwitchCase;
use crate::nodes::switch::SwitchKey;
use crate::nodes::switch::SwitchNode;
use crate::nodes::union::ParseFrom;
use crate::nodes::union::UnionNode;
use crate::nodes::union::UnionSubcon;
use crate::value_gate::compile_bool;
use crate::value_gate::compile_int;
use crate::value_gate::compile_str;
use crate::value_gate::compile_vec;
use crate::value_gate::exact_str;
use pyo3::types::PyDict;
use pyo3::types::PyFrozenSet;
use pyo3::types::PyString;
use pyo3::types::PyTuple;
use pyo3::types::PyType;
fn instance() -> NodeMeta {
    NodeMeta::from(ValueKind::Instance {
        expr_derived: false,
    })
}

fn control() -> NodeMeta {
    NodeMeta::from(ValueKind::Control)
}

fn conditional() -> NodeMeta {
    NodeMeta::from(ValueKind::Conditional)
}

/// 以 `(py, desc, field_index, field_names)` 签名调用 `compile` 模块 helper 并包装节点。
fn via<F, T>(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
    f: F,
    wrap: fn(T) -> Node,
    meta: NodeMeta,
) -> Result<BuiltNode, ConstructError>
where
    F: FnOnce(&mut Compiler<'_>, &Bound<'_, PyAny>) -> Result<T, ConstructError>,
{
    Ok(BuiltNode {
        node: wrap(f(c, i.desc)?),
        meta,
    })
}

// ---------------------------------------------------------------------------
// readonly / expr
// ---------------------------------------------------------------------------

/// `readonly.tell`：无参数。值策略 `Tell`。
pub fn build_tell(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::Tell(crate::nodes::tell::TellNode::new()),
        meta: NodeMeta::from(ValueKind::Tell),
    })
}

/// `expr.computed`：expr 站点（程序键 `func`）。值策略 `Computed(expr)`。
pub fn build_computed(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let field_index = c.field_index;
    if let Some(program) = crate::compile::sites::current_site_program(i.desc, "func")? {
        // 按站点程序直取（消费描述符身份 + site_id）。
        let node = Node::Computed(crate::nodes::computed::ComputedNode::new(program));
        let value = match &node {
            Node::Computed(cm) => ValueKind::Computed(Arc::new(cm.expr().clone())),
            _ => unreachable!(),
        };
        return Ok(BuiltNode {
            node,
            meta: NodeMeta::from(value).with_self_uses_expr(),
        });
    }
    Err(ConstructError::Compilation {
        message: format!(
            "ComputedDescriptor requires an expression program ('func'), \
             but no expression was provided for field index {}. \
             Use Computed(expr) with a FieldRef/ExprRef expression.",
            field_index
        ),
    })
}

/// `readonly.const`：value 任意对象 + subcon 子槽位。值策略 `Const(value)`。
pub fn build_const(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = via(
        c,
        i,
        build_const_node,
        Node::Const,
        NodeMeta::from(ValueKind::Instance {
            expr_derived: false,
        }),
    )?
    .node;
    let value = match &node {
        Node::Const(cn) => ValueKind::Const(cn.value().clone_ref(c.py)),
        _ => unreachable!(),
    };
    Ok(BuiltNode {
        node,
        meta: NodeMeta::from(value),
    })
}

/// `readonly.default`：subcon + value 站点程序。值策略 `Default(expr)`。
pub fn build_default(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = via(c, i, build_default_node, Node::Default, instance())?.node;
    let value = match &node {
        Node::Default(d) => ValueKind::Default(Arc::new(d.value().clone())),
        _ => unreachable!(),
    };
    Ok(BuiltNode {
        node,
        meta: NodeMeta::from(value).with_self_uses_expr(),
    })
}

/// `expr.check`：func 站点（程序键 `func`）。值策略 `Control`。
pub fn build_check(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::Check(build_check_node(c, i.desc)?);
    Ok(BuiltNode {
        node,
        meta: control().with_self_uses_expr(),
    })
}

/// `readonly.terminated`：无参数。值策略 `Control`。
pub fn build_terminated(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::Terminated(crate::nodes::terminated::TerminatedNode::new()),
        meta: control(),
    })
}

/// `readonly.probe`：into / lookahead（静态）。值策略 `Control`。
pub fn build_probe(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    // 宿主字段名注入探针（打印 "Probe, path is root.<field>"）。
    let node = Node::Probe(
        build_probe_node(c, i.desc)?.with_path_label(c.field_names.get(c.field_index).cloned()),
    );
    let has_into = matches!(&node, Node::Probe(p) if p.field_ref().is_some());
    let mut meta = control().with_self_needs_frame();
    if has_into {
        meta = meta.with_self_uses_expr();
    }
    Ok(BuiltNode { node, meta })
}

/// `readonly.checksum`：checksumfield 子槽位 + hashfunc/bytesfunc/start/end。值策略 `Control`。
pub fn build_checksum(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let mut built = via(c, i, build_checksum_node, Node::Checksum, control())?;
    let context_bytes = matches!(
        &built.node,
        Node::Checksum(cs) if matches!(
            cs.bytes_source(),
            crate::nodes::checksum::BytesSource::ContextBytes { .. }
        )
    );
    built.meta = built.meta.with_self_uses_expr();
    if context_bytes {
        built.meta = built.meta.with_self_needs_frame();
    }
    Ok(built)
}

// ---------------------------------------------------------------------------
// conditional
// ---------------------------------------------------------------------------

/// `conditional.if_then_else`：condfunc（bool 静态或站点 `cond`）+ thensubcon / elsesubcon 子槽位。
pub fn build_if_then_else(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(
        c,
        i,
        build_if_then_else_node,
        Node::IfThenElse,
        conditional(),
    )
}

/// `conditional.switch`：keyfunc + cases + default。
pub fn build_switch(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_switch_node, Node::Switch, conditional())
}

/// `conditional.select`：subcons 多子槽位。
pub fn build_select(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcons_desc = required_attr(c, i.desc, "SelectDescriptor", "subcons")?;
    let subcons_list =
        subcons_desc
            .downcast::<PyList>()
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "SelectDescriptor 'subcons' must be a list (field index {})",
                    field_index
                ),
            })?;
    let _ = py;
    let mut nodes = Vec::with_capacity(subcons_list.len());
    for sub_desc in subcons_list.iter() {
        let sub_node = (c.compile_child)(c, &sub_desc, false)?.node;
        nodes.push(sub_node);
    }
    Ok(BuiltNode {
        node: Node::Select(crate::nodes::select::SelectNode::new(nodes)),
        meta: conditional(),
    })
}

/// `conditional.focused_seq`：parsebuildfrom + subcons。
pub fn build_focused_seq(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_focused_seq_node, Node::FocusedSeq, instance())
}

// ---------------------------------------------------------------------------
// adapter
// ---------------------------------------------------------------------------

/// `adapter.callback`：`_decode` / `_encode` bound method（A 类显式回调）。值策略 `Instance`。
pub fn build_adapter(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(
        c,
        i,
        build_adapter_callback_node,
        Node::AdapterCallback,
        instance().with_self_needs_frame(),
    )
}

// ---------------------------------------------------------------------------
// lookup / struct
// ---------------------------------------------------------------------------

pub fn build_enum(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_enum_node, Node::Enum, instance())
}

pub fn build_flags_enum(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_flags_enum_node, Node::FlagsEnum, instance())
}

pub fn build_mapping(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_mapping_node, Node::Mapping, instance())
}

pub fn build_one_of(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_one_of_node, Node::OneOf, instance())
}

pub fn build_none_of(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_none_of_node, Node::NoneOf, instance())
}

pub fn build_union(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_union_node, Node::Union, instance())
}

pub fn build_sequence(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_sequence_node, Node::Sequence, instance())
}

pub fn build_named_tuple(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_named_tuple_node, Node::NamedTuple, instance())
}

/// `struct.renamed`：`Renamed(name, subcon)` 包装器——编译 subcon 子槽位并**透传节点与值策略**
///（内层 Const/Default/Rebuild/Computed/Tell 等的策略原样传播，单一源，不用 `classify`）。
/// 局部名由包装器 Union/Sequence/FocusedSeq 经 `collect_local_names` 读取。
pub fn build_renamed(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let sub_desc = required_attr(c, i.desc, "Renamed", "subcon")?;
    let built = (c.compile_child)(c, &sub_desc, false)?;
    Ok(BuiltNode {
        node: built.node,
        meta: NodeMeta::from(built.meta.value),
    })
}

/// 从 Python 描述符的 `condfunc` 属性分类为 [`StopIfCondition`]。
///
/// 共用逻辑（StopIf / IfThenElse）：
/// - Python `True` / `False`（或 int 1/0）→ [`StopIfCondition::Always`] / [`StopIfCondition::Never`]
/// - FieldRef/ExprRef → 取该描述符 `param_name` 站点的程序 → [`StopIfCondition::Expr`]
pub(crate) fn classify_condfunc(
    desc: &Bound<'_, PyAny>,
    cond_obj: &Bound<'_, PyAny>,
    field_index: usize,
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

    Err(ConstructError::Compilation {
        message: format!(
            "{} has non-constant condfunc but no expression program was provided (field index {})",
            descriptor_name, field_index
        ),
    })
}
/// 包内模块属性取类型对象（仅用于 `neoconstruct._mixin` 的类型身份比较；模块属性非用户对象）。
pub(crate) fn ty_of(m: &Bound<'_, pyo3::types::PyModule>, name: &str) -> PyResult<Py<PyType>> {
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
/// `hashfunc` 是否为真实 `neoconstruct._hashalgo.HashAlgo` 实例（类型身份，不按名称）。
pub(crate) fn hash_algo_type(py: Python<'_>) -> Option<Py<PyType>> {
    let module = py.import_bound("neoconstruct._hashalgo").ok()?;
    module
        .getattr("HashAlgo")
        .ok()?
        .extract::<Py<PyType>>()
        .ok()
}
pub(crate) fn is_hash_algo_instance(obj: &Bound<'_, PyAny>) -> bool {
    let py = obj.py();
    let Some(cls) = hash_algo_type(py) else {
        return false;
    };
    obj.is_instance(cls.bind(py)).unwrap_or(false)
}
/// 从 `IfThenElseDescriptor` 构建 `IfThenElseNode`。
pub(crate) fn build_if_then_else_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<IfThenElseNode, ConstructError> {
    let field_index = c.field_index;
    let cond_obj = desc
        .getattr("condfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "IfThenElseDescriptor missing 'condfunc' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let cond = classify_condfunc(desc, &cond_obj, field_index, "cond", "IfThenElseDescriptor")?;

    let then_desc = desc
        .getattr("thensubcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "IfThenElseDescriptor missing 'thensubcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let then_node = (c.compile_child)(c, &then_desc, false)?.node;

    let else_desc = desc
        .getattr("elsesubcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "IfThenElseDescriptor missing 'elsesubcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let else_node = (c.compile_child)(c, &else_desc, false)?.node;

    Ok(IfThenElseNode::new(cond, then_node, else_node))
}
/// 从 `SwitchDescriptor` 构建 `SwitchNode`。
pub(crate) fn build_switch_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<SwitchNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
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
            return Err(ConstructError::Compilation {
                message: format!( "Switch keyfunc is not a constant and no expression program was collected for this field (field index {}). Nested Switch inside wrappers (Prefixed / PrefixedArray / Bitwise / Hex / Union / Select / If / ...) is supported since v0.1.1. Supported keyfunc: int/bool constant, or an expression over field names declared earlier in the same Struct, e.g. Switch(typ, {{...}}) or Switch(typ + 1, {{...}}). Python callables/lambdas are not supported. If your case matches the supported forms, please report this as a bug.", field_index ),
            });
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
        let case_node = (c.compile_child)(c, &case_subcon, false)?.node;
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
        (c.compile_child)(c, &default_obj, false)?.node
    };

    Ok(SwitchNode::new(key, cases, default_node))
}
/// 从 `FocusedSeqDescriptor` 构建 `FocusedSeqNode`。
pub(crate) fn build_focused_seq_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<FocusedSeqNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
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
    let mut child_needs_frame = false;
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

        let built = (c.compile_child)(c, &inner_desc, false)?;
        child_needs_frame |= built.meta.needs_frame();
        let node = built.node;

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

    Ok(FocusedSeqNode::new(fields, focus_idx, child_needs_frame))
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
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<AdapterCallbackNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AdapterDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let subcon_node = (c.compile_child)(c, &subcon_desc, false)?.node;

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
/// 从 `ConstDescriptor` 构建 `ConstNode`。
///
/// ConstDescriptor 字段：subcon（描述符）+ value（任意 Python 对象）。
/// Python 层在缺省 subcon 时已自动推断为 Bytes(len(value))（针对 bytes value）。
pub(crate) fn build_const_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<ConstNode, ConstructError> {
    let field_index = c.field_index;
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ConstDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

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
/// value 取该描述符 `value` 站点的程序（与 Rebuild 同模式）。
pub(crate) fn build_default_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<DefaultNode, ConstructError> {
    let field_index = c.field_index;
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "DefaultDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(value_program) = sites::current_site_program(desc, "value")? {
        return Ok(DefaultNode::new(inner_node, value_program));
    }
    Err(ConstructError::Compilation {
        message: format!( "DefaultDescriptor has no expression program for 'value' (field index {}). Note: value must be an expression (FieldRef/ExprRef/int), Python callable (lambda) is not supported (same constraint as Rebuild).", field_index ),
    })
}
/// 从 `CheckDescriptor` 构建 `CheckNode`。
///
/// CheckDescriptor 字段：func（FieldRef/ExprRef/int）。
/// func 取该描述符 `func` 站点的程序。
pub(crate) fn build_check_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<CheckNode, ConstructError> {
    let field_index = c.field_index;
    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(func) = sites::current_site_program(desc, "func")? {
        return Ok(CheckNode::new(func));
    }
    Err(ConstructError::Compilation {
        message: format!( "CheckDescriptor has no expression program for 'func' (field index {}). Note: func must be an expression (FieldRef/ExprRef/int), Python callable (lambda) is not supported.", field_index ),
    })
}
/// 从 `ProbeDescriptor` 构建 `ProbeNode`。
///
/// ProbeDescriptor 字段：into（None 或字段名字符串）+ lookahead（None 或 usize）。
///
/// into 用 `FieldName`（而非 ExprProgram）承载，详见 probe.rs 模块级注释。
pub(crate) fn build_probe_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<ProbeNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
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
/// 从 `ChecksumDescriptor` 构建 `ChecksumNode`。
///
/// ChecksumDescriptor 字段：
/// - checksumfield（描述符）
/// - hashfunc：HashAlgo enum 实例（BuiltinHash 路径）或 Python callable（兼容路径）
/// - bytesfunc / start_expr / end_expr：bytes_source 配置
///
/// 编译期分类：
/// - 真实 `neoconstruct._hashalgo.HashAlgo` 实例 → BuiltinHash（按 .name 取值）
/// - hashfunc.is_callable() → PythonCallable
/// - 否则 CompilationError
pub(crate) fn build_checksum_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<ChecksumNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    // 1. 递归编译 checksumfield。
    let checksumfield_desc =
        desc.getattr("checksumfield")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor missing 'checksumfield' attribute: {} (field index {})",
                    e, field_index
                ),
            })?;
    let checksumfield_node = (c.compile_child)(c, &checksumfield_desc, false)?.node;

    // 2. 识别 hashfunc 类型。
    let hashfunc_obj = desc
        .getattr("hashfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ChecksumDescriptor missing 'hashfunc' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    let hash_algo_cls = hash_algo_type(py);
    let hashfunc: HashFunc = if hash_algo_cls
        .as_ref()
        .is_some_and(|cls| hashfunc_obj.is(cls))
    {
        // HashAlgo 类对象本身不是实例（即使 callable）——只拒绝这一真实类型，
        // 其它用户可调用类对象仍走 PythonCallable 路径。
        let type_str = hashfunc_obj
            .get_type()
            .name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "<unknown>".to_string());
        return Err(ConstructError::Compilation {
            message: format!(
                "ChecksumDescriptor.hashfunc must be HashAlgo enum or callable, got type '{}' (field index {})",
                type_str, field_index
            ),
        });
    } else if hashfunc_obj.is_callable() {
        // Python callable 路径
        HashFunc::PythonCallable(hashfunc_obj.unbind())
    } else if is_hash_algo_instance(&hashfunc_obj) {
        // BuiltinHash 路径：仅真实 neoconstruct._hashalgo.HashAlgo 实例；按 .name 取算法。
        let name_obj = hashfunc_obj
            .getattr("name")
            .map_err(|e| ConstructError::Compilation {
                message: format!(
                    "HashAlgo instance missing .name: {} (field index {})",
                    e, field_index
                ),
            })?;
        let name_str: String = compile_str(&name_obj).map_err(|_| ConstructError::Compilation {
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
        // 仅错误文案使用类型名；分派已由真实类型身份完成。
        let type_str: String = match hashfunc_obj.get_type().name() {
            Ok(name) => name.to_string_lossy().into_owned(),
            Err(e) => {
                return Err(ConstructError::Compilation {
                    message: format!("failed to get hashfunc type name: {}", e),
                });
            }
        };
        return Err(ConstructError::Compilation {
            message: format!(
                "ChecksumDescriptor.hashfunc must be HashAlgo enum or callable, got type '{}' (field index {})",
                type_str, field_index
            ),
        });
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
            return Err(ConstructError::Compilation {
                message: format!(
                    "ChecksumDescriptor StreamRange has no expression programs (field index {})",
                    field_index
                ),
            });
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
/// 从 `EnumDescriptor` 构建 `EnumNode`。
///
/// `EnumDescriptor` 字段：`subcon` + `decmapping`（dict int→EnumIntegerString）
/// 与 `encmapping`（dict str→int）。`EnumInteger` 类从 `neoconstruct._internals` 加载。
pub(crate) fn build_enum_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<EnumNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "EnumDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<FlagsEnumNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "FlagsEnumDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<MappingNode, ConstructError> {
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "MappingDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<OneOfNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "OneOfDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<NoneOfNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NoneOfDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<UnionNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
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
    let mut child_needs_frame = false;
    // 成员名为包装器局部名，进入作用域（候选/分支内按名消费者可见）。
    let _locals_guard = LocalsGuard::push(collect_local_names(subcons_list));
    for (idx, sub_desc) in subcons_list.iter().enumerate() {
        let _member_guard = enter_member(idx);
        // 检测 Renamed 包装（constructor id 匹配，有 name + subcon 属性）。
        let (name_opt, inner_desc) = if crate::constructors::id_of_type(&sub_desc.get_type())
            .as_deref()
            == Some(STRUCT_RENAMED_ID)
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
        let built = (c.compile_child)(c, &inner_desc, false)?;
        child_needs_frame |= built.meta.needs_frame();
        let node = built.node;
        if let Some(name) = &name_opt {
            record_member_type(name.rust_name(), node.site_type(py));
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
        // 表达式形式的 parsefrom 不支持。
        return Err(ConstructError::Compilation {
            message: "Union parsefrom as expression not yet supported (use None/int/str)"
                .to_string(),
        });
    };

    Ok(UnionNode::new(subcons, parsefrom, child_needs_frame))
}
/// 从 `SequenceDescriptor` 构建 `SequenceNode`（RO 字段不从 list 取值）。
pub(crate) fn build_sequence_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<SequenceNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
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
    let mut child_needs_frame = false;
    // 成员名为包装器局部名（Renamed）。
    let _locals_guard = LocalsGuard::push(collect_local_names(subcons_list));
    for (member_index, sub_desc) in subcons_list.iter().enumerate() {
        let _member_guard = enter_member(member_index);
        let (name_opt, inner_desc) = if crate::constructors::id_of_type(&sub_desc.get_type())
            .as_deref()
            == Some(STRUCT_RENAMED_ID)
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
            (Some(FieldName::new(py, n)), inner)
        } else {
            (None, sub_desc.clone())
        };
        let built = (c.compile_child)(c, &inner_desc, false)?;
        child_needs_frame |= built.meta.needs_frame();
        let node = built.node;
        // Sequence 成员不会用于 Struct 字段的实例化默认值推导：Instance 的 expr_derived 保持 false。
        let value_kind = match built.meta.value {
            ValueKind::Instance { .. } => ValueKind::Instance {
                expr_derived: false,
            },
            other => other,
        };
        if let Some(name) = &name_opt {
            record_member_type(name.rust_name(), node.site_type(py));
        }
        let field = match name_opt {
            Some(name) => SequenceField::new_named(name, node, value_kind),
            None => SequenceField::new_anonymous(node, value_kind),
        };
        fields.push(field);
    }

    Ok(SequenceNode::new(fields, child_needs_frame))
}
/// 从 `NamedTupleDescriptor` 构建 `NamedTupleNode`。
pub(crate) fn build_named_tuple_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<NamedTupleNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NamedTupleDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
