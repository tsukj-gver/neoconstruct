//! 层/职责：纯值词汇叶子 —— 运行期站点类型、局部名表与编译期按名解析结果。
//!
//! 只承载共享值类型，不实现站点推导、表行为或执行逻辑；不依赖 crate 内其它模块。

use std::sync::Arc;

use pyo3::pyclass::{PyTraverseError, PyVisit};
use pyo3::types::PyString;
use pyo3::Py;

/// 站点期望类型：Int / Bool / Bytes / Object / Any。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SiteType {
    Int,
    Bool,
    Bytes,
    /// 任意 Python 对象（如 Const 值 / 原始字段值）。
    Object,
    Any,
}

impl SiteType {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            SiteType::Int => "int",
            SiteType::Bool => "bool",
            SiteType::Bytes => "bytes",
            SiteType::Object => "object",
            SiteType::Any => "any",
        }
    }
}

/// `LocalTable` 条目：局部名（`GetLocal(i)` 的下标即此表的索引）。
#[derive(Debug)]
pub(crate) struct LocalEntry {
    pub(crate) name: Py<PyString>,
}

/// 字段级 locals 表（`GetLocal(i)` 的 `i` 即本表下标）。由 `StructNode.locals_by_field` 强持有（owner），
/// 同一字段内多个站点/包装器子节点共享同一 `Arc`；`ExprProgram` 本身无 Py 载荷。
/// 运行期 `GetLocal(i)` → `entries[i].name` → `ctx.get_resolved(ResolvedRef::Local(name))`
/// （沿包装器 locals 栈自顶向下取首个命中，与 Probe.into/Checksum.bytesfunc 同一读取路径）。
#[derive(Debug, Default)]
pub(crate) struct LocalTable {
    pub(crate) entries: Box<[LocalEntry]>,
}

impl LocalTable {
    pub(crate) fn get(&self, i: u32) -> Option<&LocalEntry> {
        self.entries.get(i as usize)
    }

    /// GC：遍历名字（Arc 共享时重复 traverse 安全）。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        for e in self.entries.iter() {
            visit.call(&e.name)?
        }
        Ok(())
    }
}

/// 共享 locals 表句柄（分发给同字段多个节点）。
pub(crate) type SharedLocalTable = Arc<LocalTable>;

/// 按名消费者的编译期解析结果（编译期解析规则）。
///
/// - `Frame(idx)`：宿主 Struct 字段槽位（与 `GetInt(idx)` 同源）；
/// - `Local(name)`：包装器局部命名成员（运行期沿 locals 栈自顶向下取首个命中）。
///
/// 由 `compile` 在编译期解析（缺失/歧义/前向/WO → `CompilationError`），
/// 运行期经 `Context::get_resolved` 读取。
#[derive(Debug)]
pub(crate) enum ResolvedRef {
    Frame(usize),
    Local(Py<PyString>),
}
