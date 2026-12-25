//! 层/职责：L5a 编译产物 —— 不可变 `ExecutionPlan`（执行树、计划摘要、默认值）。
//! 每个 `CompiledSchema` 句柄唯一持有其 `ExecutionPlan`；计划本身不持用户类强引用。

use crate::context::Context;
use crate::nodes::struct_node::InitDefault;
use crate::nodes::{Construct, Node};
use crate::schema::PlanSummary;
use pyo3::prelude::*;
use std::sync::Arc;

/// 一次编译产生的不可变执行计划。
///
/// `summary` 中的 `uses_expr`/`needs_frame`/`claimed_sites` 由编译入口聚合；
/// `static_size` 在计划创建时按当时的 `StructRef` 目标快照补全。
#[derive(Debug)]
pub(crate) struct ExecutionPlan {
    root: Arc<Node>,
    summary: PlanSummary,
    init_defaults: Vec<InitDefault>,
}

impl ExecutionPlan {
    pub(crate) fn new(
        root: Node,
        py: Python<'_>,
        init_defaults: Vec<InitDefault>,
        mut summary: PlanSummary,
    ) -> Self {
        summary.static_size = if summary.uses_expr {
            None
        } else {
            root.sizeof(py, &Context::placeholder(py)).ok()
        };
        Self {
            root: Arc::new(root),
            summary,
            init_defaults,
        }
    }

    pub(crate) fn root(&self) -> &Arc<Node> {
        &self.root
    }

    pub(crate) fn summary(&self) -> &PlanSummary {
        &self.summary
    }

    pub(crate) fn init_defaults(&self) -> &[InitDefault] {
        &self.init_defaults
    }
}
