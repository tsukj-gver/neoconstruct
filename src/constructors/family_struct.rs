//! 层/职责：L4b 结构体根节点构造——把编译后的字段与 locals 表组合为 StructNode，
//! 并在 bitwise 模式下包入 BitwiseNode。

use pyo3::prelude::*;
use pyo3::types::PyType;

use crate::nodes::bitwise::BitwiseNode;
use crate::nodes::struct_node::{StructField, StructNode, ValueKind};
use crate::nodes::struct_ref::StructRefNode;
use crate::nodes::Node;

use super::{BuiltNode, NodeMeta};

/// 根节点构造的输入（字段循环与 PlanSummary 留在 compile 入口）。
pub(crate) struct StructRootInput<'a> {
    pub(crate) py: Python<'a>,
    pub(crate) fields: Vec<StructField>,
    pub(crate) cls: Py<PyType>,
    pub(crate) has_post_init: bool,
    pub(crate) plan_needs_frame: bool,
    pub(crate) plan_uses_expr: bool,
    pub(crate) locals_by_field: Vec<Option<std::sync::Arc<crate::compile::sites::LocalTable>>>,
    pub(crate) bitwise: bool,
}

/// 构造根 StructNode（含 frame/locals/bitwise 包装）。
pub(crate) fn build_struct_root(input: StructRootInput<'_>) -> Node {
    let struct_root = Node::Struct(
        StructNode::new_with_frame(
            input.py,
            input.fields,
            input.cls,
            input.has_post_init,
            input.plan_needs_frame,
            input.plan_uses_expr,
        )
        .with_locals(input.locals_by_field),
    );
    if input.bitwise {
        Node::Bitwise(BitwiseNode::new(struct_root))
    } else {
        struct_root
    }
}

/// 构造 StructMixin 类引用的 StructRef 节点（未声明 constructor_id 的窄例外）。
pub(crate) fn build_struct_ref(cls: Py<PyType>) -> BuiltNode {
    BuiltNode {
        node: Node::StructRef(StructRefNode::new(cls)),
        meta: NodeMeta::from(ValueKind::Instance {
            expr_derived: false,
        }),
    }
}
