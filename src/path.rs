//! 层/职责：L6d/L7 共享叶子值 —— 错误路径 `Path`（lazy 模式）。
//!
//! ## 用途
//!
//! `Path` 表示当前字段位置。成功路径只使用零分配的 [`Path::Root`]；
//! 错误路径由 `ConstructError::push_path_segment` / `push_path_index` 在错误值上
//! 重建 `"root.header.flags[2]"` 形式的字符串，不再在遍历过程中维护可变的路径栈。
//! `Path` 对象本身保持 `Root` 态不变。
//!
//! ## 格式说明
//!
//! 当前实现的 Display 格式为 `"root.field1.field2[N]"`：
//! 根路径输出 `"root"`；字段用 `.` 分隔；索引用 `[N]` 后缀。
//!
//! ## 与 Python construct 的格式差异
//!
//! Python construct 的实际 path 格式（见 `construct/construct/core.py` `Renamed._parse`）：
//! - 根路径为 `"(parsing)"` / `"(building)"` / `"(sizeof)"`（取决于操作类型）。
//! - 字段用 `" -> "` 分隔，如 `"(parsing) -> header -> flags"`。
//!
//! 本项目选择了 `"root.field1.field2[N]"` 的简化格式。两者不一致。
//! Path 是 Rust 内部错误追踪机制，通过 `error.rs` 的 `full_message()`
//! 最终生成给 Python 用户的错误消息。后续若需要严格对齐 Python construct 的 path 格式，
//! 可调整 `Path::Display` 实现，无需改动调用方。

use std::fmt;

/// 错误路径的 lazy 表示：只保留根态，扩展路径由错误值上的 path 文本重建。
#[derive(Debug, Clone)]
pub enum Path {
    /// 仅含根段。零分配；[`Path::new`] 的常态。
    Root,
}

impl Path {
    /// 创建新的根路径（零分配）。
    pub fn new() -> Self {
        Path::Root
    }
}

impl Default for Path {
    /// `Path` 的默认值与 [`Path::new`] 一致（`Path::Root`，零分配）。
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for Path {
    /// 根路径固定输出 `"root"`。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Path::Root => f.write_str("root"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_returns_root_variant() {
        assert!(matches!(Path::new(), Path::Root));
    }

    #[test]
    fn root_to_string_returns_literal() {
        assert_eq!(Path::new().to_string(), "root");
    }

    #[test]
    fn default_equals_new() {
        assert_eq!(Path::default().to_string(), Path::new().to_string());
    }

    #[test]
    fn default_returns_root_variant() {
        assert!(matches!(Path::default(), Path::Root));
    }
}
