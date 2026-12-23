//! 层/职责：L6b 复合节点 —— 预读不消费流。
//! PeekNode：预读不消费流的节点。
//!
//! Python 参考：`construct/construct/core.py` `Peek`（L4486-4545）。
//!
//! ## 行为概述
//!
//! Peek 在 parse 时执行 inner.parse，结束后无论成功/失败都 seek 回入口位置
//! （不消费字节）。Python 用 try/except/finally 实现此语义；neoconstruct 用
//! `ParseStream::seek` + Result 匹配（Stream 抽象纯 Rust 内部）。
//!
//! ## 容错策略（DEC-09）
//!
//! inner.parse 失败按 [`ConstructError::category`] 决策：
//! - **DataMismatch**（唯一允许返回空的类别）→ seek 回入口位置，返回 `None`；
//! - **Program / Control / Host / User** → 原样传播（`ExplicitError` /
//!   `CancelParsing` 子类、`KeyboardInterrupt` / `SystemExit`、回调普通异常不吞）。

use crate::call_user::ErrorCategory;
use crate::context::Context;
use crate::context::TxPolicy;
use crate::error::ConstructError;
use crate::path::Path;
use crate::stream::{BuildStream, ParseStream};
use pyo3::prelude::*;

use super::{Construct, PyTraverseError, PyVisit};
use crate::nodes::Node;

/// 预读节点：parse 子解析后回退 stream 到入口位置（不消费字节）。
///
/// 对应 Python construct `Peek`（core.py L4486）。
///
/// # 三方法行为
///
/// - parse：记录 fallback = stream.tell()；调用 inner.parse；
///   无论成功/失败都 seek 回 fallback。成功 → 返回 inner 结果；
///   失败且为 DataMismatch → 返回 Py_None；其他类别 → 向上传播
/// - build：no-op（对齐 Python `return obj`，但 neoconstruct build 不返回值）
/// - sizeof：返回 0
#[derive(Debug)]
pub struct PeekNode {
    /// 被预读的子树根。
    inner: Box<Node>,
}

impl PeekNode {
    /// 创建 `PeekNode`，包裹给定的子树根节点。
    pub fn new(inner: Node) -> Self {
        Self {
            inner: Box::new(inner),
        }
    }

    /// 返回内部子树根节点的引用。
    pub fn inner(&self) -> &Node {
        &self.inner
    }
}

/// 判断错误是否允许被 Peek 吞掉返回 `None`（仅 DataMismatch，DEC-09）。
fn is_retryable_mismatch(e: &ConstructError) -> bool {
    e.category() == ErrorCategory::DataMismatch
}

impl PeekNode {
    /// GC traverse：访问 inner 子树。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self { inner } = self;
        inner.visit_py(visit)
    }
}

impl Construct for PeekNode {
    fn parse<'py>(
        &self,
        py: Python<'py>,
        stream: &mut ParseStream<'_>,
        ctx: &mut Context<'py>,
        path: &mut Path,
    ) -> Result<Py<PyAny>, ConstructError> {
        let fallback = stream.tell();
        // BL-04b：Peek 无副作用——context 事务 AlwaysRollback（D4：成功也回滚；StopField 回滚后传播）。
        let tx = ctx.run_transaction(py, TxPolicy::AlwaysRollback, |ctx| {
            self.inner.parse(py, stream, ctx, path)
        });
        // 无论成功/失败，最终都 seek 回 fallback（对齐 Python finally）
        let seek_outcome = stream.seek(fallback, path);
        match tx.value {
            Ok(value) => {
                // seek 自身失败转 Err（优先于已成功的 parse 结果）
                seek_outcome?;
                Ok(value)
            }
            // StopField：哨兵不是“候选不匹配”，不吞；回滚后原样传播（T13b）。
            Err(e) if matches!(e, ConstructError::StopField { .. }) => {
                seek_outcome?;
                Err(e)
            }
            Err(e) => {
                // seek 失败优先上报（即使原错误被吞）
                seek_outcome?;
                if is_retryable_mismatch(&e) {
                    // 唯一允许返回空的类别：吞掉，返回 None
                    // （对齐 Python `except ConstructError: pass`，但仅限 DataMismatch）。
                    return Ok(py.None());
                }
                // Program / Control / Host / User：原样传播。
                Err(e)
            }
        }
    }

    fn build(
        &self,
        _py: Python<'_>,
        _obj: &Bound<'_, PyAny>,
        _stream: &mut BuildStream,
        _ctx: &mut Context<'_>,
        _path: &mut Path,
    ) -> Result<(), ConstructError> {
        // build no-op（对齐 Python `return obj`，但 neoconstruct build 不返回值）
        Ok(())
    }

    fn sizeof(&self, _py: Python<'_>, _ctx: &Context<'_>) -> Result<usize, ConstructError> {
        Ok(0)
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::bytes::BytesNode;
    use crate::nodes::format_field::{FormatFieldNode, PythonFormat};

    fn ensure_python() {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(pyo3::prepare_freethreaded_python);
    }

    fn with_py<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        ensure_python();
        Python::with_gil(f)
    }

    // ======================================================================
    // 构造器
    // ======================================================================

    #[test]
    fn new_stores_inner() {
        let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big));
        let node = PeekNode::new(inner);
        assert!(matches!(node.inner(), Node::FormatField(_)));
    }

    // ======================================================================
    // parse — 成功路径
    // ======================================================================

    #[test]
    fn parse_returns_inner_value_without_consuming_stream() {
        // PE-1: Peek(Int8ub) parse 1 字节 → 返回值，stream.tell() 不变
        with_py(|py| {
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big));
            let node = PeekNode::new(inner);

            let mut stream = ParseStream::new(&[0x42, 0x99]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let v: i64 = result.bind(py).extract().unwrap();
            assert_eq!(v, 0x42);
            // stream.tell() 应仍为 0（Peek 不消费字节）
            assert_eq!(stream.tell(), 0);
        });
    }

    #[test]
    fn parse_does_not_advance_stream_after_success() {
        with_py(|py| {
            let inner = Node::Bytes(BytesNode::new_const(3));
            let node = PeekNode::new(inner);

            let mut stream = ParseStream::new(&[0x01, 0x02, 0x03, 0x04]);
            // 先消费 1 字节使 tell != 0
            let _ = stream.read(1, &Path::new()).expect("read 1");
            assert_eq!(stream.tell(), 1);

            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let _ = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // Peek 应 seek 回 fallback=1，不推进
            assert_eq!(stream.tell(), 1);
        });
    }

    // ======================================================================
    // parse — 失败路径（吞掉错误）
    // ======================================================================

    #[test]
    fn parse_returns_none_when_inner_fails() {
        // PE-2: Peek(Int32ub) parse 1 字节 → inner 失败 → Peek 吞掉返回 None，
        // stream 已 seek 回 fallback
        with_py(|py| {
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt32Big));
            let node = PeekNode::new(inner);

            let mut stream = ParseStream::new(&[0x01]); // 仅 1 字节，Int32ub 需要 4 字节
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("Peek should swallow inner error");
            assert!(result.bind(py).is_none());
            assert_eq!(stream.tell(), 0); // seek 回 fallback
        });
    }

    #[test]
    fn parse_preserves_stream_position_on_failure() {
        with_py(|py| {
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt16Big));
            let node = PeekNode::new(inner);

            let mut stream = ParseStream::new(&[0xAA, 0xBB]);
            // 先消费 1 字节
            let _ = stream.read(1, &Path::new()).expect("read 1");
            assert_eq!(stream.tell(), 1);

            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            // 残留 1 字节，Int16ub 需要 2 → 失败
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("Peek should swallow");
            assert!(result.bind(py).is_none());
            // seek 回 fallback=1（入口位置）
            assert_eq!(stream.tell(), 1);
        });
    }

    // ======================================================================
    // build (no-op)
    // ======================================================================

    #[test]
    fn build_is_noop_returns_ok() {
        // PE-4: Peek.build no-op
        with_py(|py| {
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big));
            let node = PeekNode::new(inner);

            let obj = py.eval_bound("42", None, None).expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert!(stream.as_bytes().is_empty(), "Peek build should not write");
        });
    }

    #[test]
    fn build_does_not_advance_stream() {
        with_py(|py| {
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big));
            let node = PeekNode::new(inner);

            let obj = py.eval_bound("None", None, None).expect("obj");
            let mut stream = BuildStream::new();
            stream.write(b"abc");
            let pos_before = stream.tell();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.tell(), pos_before);
        });
    }

    // ======================================================================
    // sizeof
    // ======================================================================

    #[test]
    fn sizeof_returns_zero() {
        // PE-5: Peek.sizeof() = 0
        with_py(|py| {
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big));
            let node = PeekNode::new(inner);
            let ctx = Context::placeholder(py);
            assert_eq!(node.sizeof(py, &ctx).expect("sizeof"), 0);
        });
    }

    #[test]
    fn sizeof_zero_regardless_of_inner_size() {
        with_py(|py| {
            // inner 是 Int32ub（4 字节），但 Peek.sizeof 仍为 0
            let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt32Big));
            let node = PeekNode::new(inner);
            let ctx = Context::placeholder(py);
            assert_eq!(node.sizeof(py, &ctx).expect("sizeof"), 0);
        });
    }

    // ======================================================================
    // is_retryable_mismatch（DEC-09 分类）
    // ======================================================================

    #[test]
    fn is_retryable_mismatch_only_data_mismatch() {
        with_py(|_py| {
            // 控制流（Explicit）不被 Peek 吞掉：原始异常保存在变体中原样重抛。
            let explicit = ConstructError::Explicit {
                message: "user-raised".to_string(),
                path: "root".to_string(),
                original: pyo3::exceptions::PyValueError::new_err("user-raised"),
            };
            assert!(!is_retryable_mismatch(&explicit));
            assert_eq!(explicit.category(), ErrorCategory::Control);

            // 宿主异常（KeyboardInterrupt 等）不被 Peek 吞掉。
            let host = ConstructError::Host(pyo3::exceptions::PyKeyboardInterrupt::new_err(()));
            assert!(!is_retryable_mismatch(&host));
            assert_eq!(host.category(), ErrorCategory::Host);

            // 数据不匹配错误仍被吞掉（返回 None）。
            let stream_err = ConstructError::Stream {
                message: "test".to_string(),
                path: "root".to_string(),
            };
            assert!(is_retryable_mismatch(&stream_err));

            let generic_err = ConstructError::Generic {
                message: "test".to_string(),
                path: "root".to_string(),
            };
            assert!(is_retryable_mismatch(&generic_err));

            let select_err = ConstructError::Select {
                message: "test".to_string(),
                path: "root".to_string(),
            };
            assert!(is_retryable_mismatch(&select_err));
        });
    }

    // ======================================================================
    // Debug
    // ======================================================================

    #[test]
    fn debug_format_includes_peek_node() {
        let inner = Node::Bytes(BytesNode::new_const(1));
        let node = PeekNode::new(inner);
        let s = format!("{:?}", node);
        assert!(s.contains("PeekNode"), "got: {}", s);
    }
}
