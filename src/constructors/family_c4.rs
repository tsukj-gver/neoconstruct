//! 层/职责：L4b 族 builder——BL-07c-4 迁移剩余族：conditional（IfThenElse/Switch/Select/FocusedSeq）、
//! adapter、lookup/struct（Enum/FlagsEnum/Mapping/OneOf/NoneOf/Union/Sequence/NamedTuple）、
//! readonly/expr（Tell/Computed/Const/Default/Check/Terminated/Probe/Checksum）。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取/校验/错误文本与被删除的旧臂逐字一致：
//! 复用 `compile` 模块既有 helper（函数体不变；其内部递归仍经 `build_node_from_descriptor`
//! 单一分派入口，bitwise 按旧值 false）；内联臂体（Computed/Select/Tell/Terminated）原样迁入。
//! 值策略 `NodeMeta` 与旧 `ValueKind::classify` 口径一致；Const/Default/Computed 的值/表达式
//! 从构建出的节点读取（单一来源）。

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use std::sync::Arc;

use crate::compile::{
    build_adapter_callback_node, build_check_node, build_checksum_node, build_const_node,
    build_default_node, build_enum_node, build_flags_enum_node, build_focused_seq_node,
    build_if_then_else_node, build_mapping_node, build_named_tuple_node, build_none_of_node,
    build_one_of_node, build_probe_node, build_sequence_node, build_switch_node, build_union_node,
    parse_expr_ops_from_py,
};
use crate::error::ConstructError;
use crate::expr::ExprProgram;
use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;

use super::pilot::required_attr;
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

fn instance() -> NodeMeta {
    NodeMeta {
        value: ValueKind::Instance {
            expr_derived: false,
        },
    }
}

fn control() -> NodeMeta {
    NodeMeta {
        value: ValueKind::Control,
    }
}

fn conditional() -> NodeMeta {
    NodeMeta {
        value: ValueKind::Conditional,
    }
}

/// 旧 `(py, desc, field_index, expr_programs, field_names)` 签名 helper 包装。
fn via<F, T>(
    c: &Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
    f: F,
    wrap: fn(T) -> Node,
    meta: NodeMeta,
) -> Result<BuiltNode, ConstructError>
where
    F: FnOnce(
        Python<'_>,
        &Bound<'_, PyAny>,
        usize,
        &[Option<Py<PyAny>>],
        &[String],
    ) -> Result<T, ConstructError>,
{
    Ok(BuiltNode {
        node: wrap(f(
            c.py,
            i.desc,
            c.field_index,
            c.expr_programs,
            c.field_names,
        )?),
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
        meta: NodeMeta {
            value: ValueKind::Tell,
        },
    })
}

/// `expr.computed`：expr 站点（程序键 `func`）。值策略 `Computed(expr)`。
pub fn build_computed(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    if let Some(program) = crate::compile::sites::current_site_program(i.desc, "func") {
        // BL-08b-1：按站点程序直取（消费描述符身份 + site_id）。
        let node = Node::Computed(crate::nodes::computed::ComputedNode::new(program));
        let value = match &node {
            Node::Computed(cm) => ValueKind::Computed(Arc::new(cm.expr().clone())),
            _ => unreachable!(),
        };
        return Ok(BuiltNode {
            node,
            meta: NodeMeta { value },
        });
    }
    let field_exprs = c.expr_programs.get(field_index).and_then(Option::as_ref);
    let field_exprs_dict = match field_exprs {
        Some(d) => d
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "ComputedDescriptor expression program must be a dict".to_string(),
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
    let node = Node::Computed(crate::nodes::computed::ComputedNode::new(ExprProgram::new(
        ops,
    )));
    let value = match &node {
        Node::Computed(cm) => ValueKind::Computed(Arc::new(cm.expr().clone())),
        _ => unreachable!(),
    };
    Ok(BuiltNode {
        node,
        meta: NodeMeta { value },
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
        NodeMeta {
            value: ValueKind::Instance {
                expr_derived: false,
            },
        },
    )?
    .node;
    let value = match &node {
        Node::Const(cn) => ValueKind::Const(cn.value().clone_ref(c.py)),
        _ => unreachable!(),
    };
    Ok(BuiltNode {
        node,
        meta: NodeMeta { value },
    })
}

/// `readonly.default`：subcon + value（表达式程序）。值策略 `Default(expr)`。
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
        meta: NodeMeta { value },
    })
}

/// `expr.check`：func 站点（程序键 `func`）。值策略 `Control`。
pub fn build_check(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::Check(build_check_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
    )?);
    Ok(BuiltNode {
        node,
        meta: control(),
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
    // 旧臂：`build_probe_node(..).with_path_label(field_names.get(field_index).cloned())`——
    // 宿主字段名注入探针（打印 "Probe, path is root.<field>"）。
    let node = Node::Probe(
        build_probe_node(c.py, i.desc, c.field_index)?
            .with_path_label(c.field_names.get(c.field_index).cloned()),
    );
    Ok(BuiltNode {
        node,
        meta: control(),
    })
}

/// `readonly.checksum`：checksumfield 子槽位 + hashfunc/bytesfunc/start/end。值策略 `Control`。
pub fn build_checksum(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    via(c, i, build_checksum_node, Node::Checksum, control())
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
        let sub_node = (c.compile_child)(c, &sub_desc, false)?;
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
        instance(),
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
    let (node, value) = (c.compile_child_meta)(c, &sub_desc, false)?;
    Ok(BuiltNode {
        node,
        meta: NodeMeta { value },
    })
}
