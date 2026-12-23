//! 层/职责：L6b 复合节点 —— 终止表达式数组与循环帧。
//! RepeatUntilNode：终止表达式数组读写。
//!
//! Python 参考：`construct/construct/core.py` `RepeatUntil`（L2637-2704）。
//!
//! ## 概述
//!
//! `RepeatUntil(terminator, subcon, discard)` 解析元素到 list 直到终止表达式
//! 求值非零（最后元素被包含），或从 list 构建字节序列直到某元素满足终止表达式。
//!
//! ## 关键设计
//!
//! - **仅接收编译期表达式**：不接收 Python lambda/callable（保持"一次 FFI"
//!   核心原则 + "白名单+兜底"二分设计）
//! - **终止表达式 = ExprProgram**：编译期从用户面表达式编译，运行时
//!   Rust 内部栈式 VM 求值（零 FFI）
//! - **Element 字段槽位（owned）**：用户声明 `e: int = rfield(Element())`，RepeatUntil
//!   在迭代时 `ctx.set_expr_value_py(element_field_idx, &elem, py)` 把当前元素的
//!   owned clone 写入 Element 字段槽位，终止表达式中的 `GetInt(element_field_idx)`
//!   即取到此值。槽位自己持有强引用：discard=True 丢弃 elem、build 的 items Vec
//!   释放后槽位仍安全；循环结束后保留最后一个元素。
//! - **不引入 ExprOp::GetElem / _current_elem_ptr**：统一通过 Element 字段槽位
//!   引用当前元素
//!
//! ## parse 流程（对齐 Python L2670-2682）
//!
//! 1. 创建空 Vec（PyList Vec 中转模式）
//! 2. 保存外层 `ctx._index`（嵌套数组支持）
//! 3. `loop`：
//!    - 设置 `ctx._index = i`（lazy path：成功路径不调 path.push_index/pop）
//!    - inner.parse → elem（失败直接上抛，不像 GreedyRange 回退）
//!    - 若 `!discard`，push elem 到 Vec
//!    - `ctx.set_expr_value_py(element_field_idx, &elem, py)` 写入 Element 槽位 owned clone
//!    - 求值终止表达式（GetInt(element_field_idx) 从 expr_values_buf 取到 elem）
//!    - 非零 → 终止（最后元素已包含在 Vec 中）；零 → 继续迭代
//! 4. 一次性 `PyList::new_bound` + 恢复 `ctx._index`
//!
//! ## build 流程（对齐 Python L2684-2701）
//!
//! 1. 收集 obj（list/tuple/iterable）到 Vec（调 collect_obj_to_vec）
//! 2. 遍历元素：
//!    - inner.build(e) 写入 stream
//!    - `ctx.set_expr_value_py(element_field_idx, e, py)` 写入 Element 槽位 owned clone
//!    - 求值终止表达式：非零 → matched=true，break
//! 3. 若 !matched → `Repeat` 错误
//!
//! ## sizeof
//!
//! 永远返回 `Err`（对齐 Python L2703-2704）。

use super::{PyTraverseError, PyVisit};
use crate::context::Context;
use crate::error::ConstructError;
use crate::expr::{eval_expr_int, ExprProgram};
use crate::path::Path;
use crate::stream::{BuildStream, ParseStream};
use pyo3::prelude::*;
use pyo3::types::PyList;
use pyo3::types::PyString;

// ---------------------------------------------------------------------------
// RepeatUntilNode
// ---------------------------------------------------------------------------

/// 终止表达式数组节点。
///
/// 对应 Python construct `RepeatUntil(terminator, subcon, discard)`。
///
/// neoconstruct 用户面 API：
/// ```python
/// RepeatUntil(terminator, subcon, discard=False)
/// ```
/// `terminator` 是用户面表达式（引用 Element 字段），编译期翻译为 ExprProgram。
///
/// # 工作原理
///
/// 每次迭代：
/// 1. inner.parse → elem（失败直接上抛）
/// 2. `ctx.set_expr_value_py(element_field_idx, &elem, py)` 把当前元素的 owned
///    clone 写入 Element 字段槽位
/// 3. 求值终止表达式（GetInt(element_field_idx) 从 expr_values_buf 取到 elem）
/// 4. 表达式非零 → 终止（最后元素包含在内）；零 → 继续迭代
///
/// 终止表达式求值全程在 Rust 内部栈式 VM 执行，零 FFI。
///
/// # Index 字段在终止表达式中的支持
///
/// 若终止表达式引用了 Index 字段（如 `(e + i) >= 10`，i 是 `rfield(Index())`），
/// RepeatUntilNode 会在每次迭代时通过 `set_expr_value_only` 把当前 `ctx._index`
/// 值同步到 Index 字段槽位。这使 Index 字段在终止表达式中能取到当前迭代下标。
///
/// `expr_values` 槽位是 owned 强引用（`Option<Py<PyAny>>`）。当前下标
/// （`i.into_py(py)`，`i > 256` 时不在 CPython 小整数缓存中）由
/// `set_expr_value_py` clone_ref 一份写入槽位，槽位自己保活；求值后
/// `IndexFieldSnapshot` 把覆盖前的 owned 旧值写回槽位（保持"循环结束后 Index
/// 槽位恢复原值"的语义）。全程不使用裸指针，没有悬空指针风险。
///
/// # parse 行为
///
/// 对齐 Python `RepeatUntil._parse`（core.py L2670-2682），但终止条件用编译期
/// 表达式（零 FFI）。详见模块级文档。
///
/// # build 行为
///
/// 对齐 Python `RepeatUntil._build`（core.py L2684-2701）。详见模块级文档。
///
/// # sizeof 行为
///
/// 永远返回 `Err`（对齐 Python L2703-2704）。
#[derive(Debug)]
pub struct RepeatUntilNode {
    /// 元素子树（递归 Box）。
    inner: Box<crate::nodes::Node>,
    /// 终止表达式（编译期从用户面表达式编译的 ExprProgram）。
    /// 求值结果非零即终止。
    terminator: ExprProgram,
    /// Element 字段在当前 Struct 的 `expr_values` 中的索引（编译期确定）。
    /// RepeatUntil 每次迭代调 `ctx.set_expr_value_py(element_field_idx, &elem, py)`
    /// 把当前元素的 owned clone 写入该槽位，终止表达式中的
    /// GetInt(element_field_idx) 即取到此值。循环结束后槽位保留最后元素（owned）。
    element_field_idx: usize,
    /// Element 字段名（interned PyString，供调试/自省；按 idx 写槽位，不作 key）。
    element_field_name: Py<PyString>,
    /// Index 字段索引列表（编译期从终止表达式中提取的 Index 字段索引，
    /// 不含 element_field_idx）。RepeatUntil 每次迭代把这些槽位同步为当前
    /// `ctx._index` 值，使终止表达式中引用的 Index 字段能取到当前下标。
    index_field_indices: Vec<usize>,
    /// 是否丢弃解析结果（仍消耗流）。
    discard: bool,
}

/// Index 字段槽位同步的 owned 快照守卫。
///
/// 每轮迭代进入时把 Index 字段槽位原来的 owned 值 `take_expr_value` 出来保存
/// （不增引用），再用 `set_expr_value_py` 写入当前下标的 owned clone。
/// terminator 求值结束调用 [`Self::restore`] 把旧 owned 值写回即可——不涉及任何
/// 裸指针，即使 `i > 256`（不在 CPython 小整数缓存）也没有生命周期问题。
///
/// 使用约定：`sync_index_fields` 返回守卫后，调用方必须在 `eval_terminator`
/// 返回后调用 `restore(ctx)`（成功/失败路径都要），以保持"循环结束后 Index 槽位
/// 恢复为进入前值"的语义。
struct IndexFieldSnapshot {
    /// `(字段槽位索引, 覆盖前的 owned 值；None 表示原来未设置)`。
    saved: Vec<(usize, Option<Py<PyAny>>)>,
}

impl IndexFieldSnapshot {
    /// 把覆盖前的 owned 值写回各 Index 槽位。
    ///
    /// 逆序恢复：即使 index_field_indices 含重复槽位，最终也写回最早保存的旧值。
    #[inline]
    fn restore(self, ctx: &mut Context<'_>) {
        for (field_idx, old_value) in self.saved.into_iter().rev() {
            ctx.put_expr_value(field_idx, old_value);
        }
    }
}

impl RepeatUntilNode {
    /// 创建 RepeatUntilNode。
    ///
    /// # 参数
    ///
    /// - `inner`：元素子树（递归 Box 由调用方 `Box::new`）。
    /// - `terminator`：终止表达式（ExprProgram）。
    /// - `element_field_idx`：Element 字段在 Struct 中的索引。
    /// - `element_field_name`：Element 字段名（interned PyString）。
    /// - `index_field_indices`：Index 字段索引列表（终止表达式中引用的 Index 字段，
    ///   不含 element_field_idx）。每次迭代同步为当前 `ctx._index` 值。
    /// - `discard`：是否丢弃解析结果。
    pub fn new(
        inner: crate::nodes::Node,
        terminator: ExprProgram,
        element_field_idx: usize,
        element_field_name: Py<PyString>,
        index_field_indices: Vec<usize>,
        discard: bool,
    ) -> Self {
        Self {
            inner: Box::new(inner),
            terminator,
            element_field_idx,
            element_field_name,
            index_field_indices,
            discard,
        }
    }

    /// 返回 inner 子树引用。
    pub fn inner(&self) -> &crate::nodes::Node {
        &self.inner
    }

    /// 返回终止表达式引用。
    pub fn terminator(&self) -> &ExprProgram {
        &self.terminator
    }

    /// 返回 Element 字段索引。
    pub fn element_field_idx(&self) -> usize {
        self.element_field_idx
    }

    /// 返回 Element 字段名（interned PyString）引用。
    pub fn element_field_name(&self) -> &Py<PyString> {
        &self.element_field_name
    }

    /// 返回 Index 字段索引列表引用。
    pub fn index_field_indices(&self) -> &[usize] {
        &self.index_field_indices
    }

    /// 是否丢弃解析结果。
    pub fn discard(&self) -> bool {
        self.discard
    }

    /// BL-04a：子树内是否有按名/整体读取 context 的消费者（结构与 `has_expressions` 同）。
    pub fn has_context_consumer(&self) -> bool {
        true
    }

    /// has_expressions 判断。
    ///
    /// **始终返回 true**：终止表达式始终引用 Element 字段，需要外层 Struct
    /// 通过 `init_expr_values` 初始化 `expr_values_buf`，使 `set_expr_value_*` 可用。
    ///
    /// 此外，inner 子树可能含表达式（当前暂不支持 inner 表达式，但
    /// 防御性返回 true 避免扩展时遗漏 init）。
    pub fn has_expressions(&self) -> bool {
        true
    }

    /// 把当前迭代下标同步到 Index 字段槽位（仅写 expr_values，不写 PyDict）。
    ///
    /// 使终止表达式中引用的 Index 字段能取到当前下标。
    ///
    /// 写入的是下标 PyLong 的 owned clone（`set_expr_value_py`），返回
    /// [`IndexFieldSnapshot`] 保存被覆盖槽位的旧 owned 值；求值结束调用
    /// `snapshot.restore(ctx)` 恢复。`expr_values` 槽位是 owned 强引用：
    /// `i > 256` 时临时 PyLong 也不依赖 guard 保活（槽位自己 INCREF），不再有
    /// 旧实现的悬空裸指针 UB。
    #[inline]
    fn sync_index_fields(
        &self,
        ctx: &mut Context<'_>,
        py: Python<'_>,
        i: usize,
    ) -> IndexFieldSnapshot {
        if self.index_field_indices.is_empty() {
            return IndexFieldSnapshot { saved: Vec::new() };
        }
        // 临时 PyLong（i > 256 不在小整数缓存）：槽位通过 set_expr_value_py
        // 持有自己的 owned clone，局部 idx_py 之后 drop 也安全。
        let idx_py: Py<PyAny> = i.into_py(py);
        let mut saved = Vec::with_capacity(self.index_field_indices.len());
        for &field_idx in &self.index_field_indices {
            // 先取走旧 owned 值（不增引用、无裸指针），再写入新下标的 owned clone。
            let old = ctx.take_expr_value(field_idx);
            saved.push((field_idx, old));
            ctx.set_expr_value_py(field_idx, &idx_py, py);
        }
        IndexFieldSnapshot { saved }
    }

    /// 求值终止表达式（快速路径 + 通用路径兜底）。
    ///
    /// 先尝试 `try_eval_simple_cmp` 命中常见模式（`e > K` / `e > threshold` 等 3-op
    /// 单/双字段比较），命中则内联求值（避免函数调用 + stack_buf 分配，每迭代省 ~10ns）。
    /// 未命中走通用 [`eval_expr_int`]（5-op `(e&0xFF)==0` / 4-op `-e>-5` 等）。
    #[inline]
    fn eval_terminator(
        &self,
        ctx: &mut Context<'_>,
        py: Python<'_>,
    ) -> Result<i64, ConstructError> {
        if let Some(fast) = self.terminator.try_eval_simple_cmp(ctx, py) {
            fast
        } else {
            eval_expr_int(&self.terminator, ctx, py)
        }
    }
}

// ---------------------------------------------------------------------------
// Construct impl
// ---------------------------------------------------------------------------

impl RepeatUntilNode {
    /// GC traverse：访问 inner 子树与 element_field_name（interned PyString）。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self {
            inner,
            terminator: _,
            element_field_idx: _,
            element_field_name,
            index_field_indices: _,
            discard: _,
        } = self;
        inner.visit_py(visit)?;
        visit.call(element_field_name)
    }
}

impl super::Construct for RepeatUntilNode {
    fn parse<'py>(
        &self,
        py: Python<'py>,
        stream: &mut ParseStream<'_>,
        ctx: &mut Context<'py>,
        path: &mut Path,
    ) -> Result<Py<PyAny>, ConstructError> {
        // PyList Vec 中转：count 未知（终止条件运行时求值）。
        // 初始容量 16，避免小 N（N≤15）时的 realloc 开销。
        //   N=10 场景：cap=0/8 时 1-3 次 realloc（~30-50ns/次），cap=16 时零 realloc。
        //   稳态场景 N=100+ 由 Rust Vec doubling 接管，初始 cap 影响可忽略。
        //   16 × 8 字节 = 128 字节 upfront 分配，相对 CPython list 节省 ~60 次 realloc。
        let mut elems: Vec<Py<PyAny>> = Vec::with_capacity(16);

        // 保存外层 _index（嵌套数组支持）。
        let old_index = ctx.index();

        let mut i: usize = 0;
        loop {
            ctx.set_index(i);
            // lazy path：成功路径不调 path.push_index/pop。

            let elem = match self.inner.parse(py, stream, ctx, path) {
                Ok(v) => v,
                Err(mut e) => {
                    // 失败直接上抛（不像 GreedyRange 回退）。
                    e.push_path_index(i);
                    ctx.restore_index(old_index);
                    return Err(e);
                }
            };

            // Element 槽位写入当前元素的 owned clone（set_expr_value_py 内
            // clone_ref，槽位自己持有强引用）。之后 elem 无论 move 到 elems
            // （非 discard）还是在迭代作用域结束 drop（discard=True），槽位都
            // 保持有效；循环结束后槽位保留最后一个元素（owned 保活）。
            ctx.set_expr_value_py(self.element_field_idx, &elem, py);
            if !self.discard {
                elems.push(elem);
            }

            // 同步 Index 字段槽位（使终止表达式中引用的 Index 字段取到当前下标）。
            // 槽位是 owned 强引用：临时下标 PyLong 的 clone 由槽位自己 INCREF
            //（i > 256 不在小整数缓存也安全）；snapshot 保存被覆盖槽位的旧 owned 值。
            let index_snapshot = self.sync_index_fields(ctx, py, i);

            // 求值终止表达式（快速路径优先，通用路径兜底）。
            // 表达式非零即终止（最后元素已包含在 Vec 中）。
            let term_result = self.eval_terminator(ctx, py);

            // 恢复 Index 槽位为进入前的 owned 值（保持循环后 Read Index 的原语义）。
            index_snapshot.restore(ctx);
            let term = match term_result {
                Ok(v) => v,
                Err(e) => {
                    ctx.restore_index(old_index);
                    return Err(e);
                }
            };
            if term != 0 {
                break;
            }

            i = i.saturating_add(1);
        }

        // 一次性创建 PyList（pyo3 内部用 PyList_New + PyList_SET_ITEM）。
        let list = PyList::new_bound(py, elems);

        ctx.restore_index(old_index);
        Ok(list.into_any().unbind())
    }

    fn build(
        &self,
        py: Python<'_>,
        obj: &Bound<'_, PyAny>,
        stream: &mut BuildStream,
        ctx: &mut Context<'_>,
        path: &mut Path,
    ) -> Result<(), ConstructError> {
        // build 路径统一调 collect_obj_to_vec 收集 obj 到 Vec。
        // 注：必须物化到 Vec——循环需要按元素迭代求值 terminator；Element 槽位
        // 写入的是各元素的 owned clone（不依赖 items Vec 的生命周期）。
        // 精确 list/tuple 直接收集；其它经 L7 normalize(Sequence)（BL-03a）。
        let items = super::common::collect_obj_to_vec(obj, "RepeatUntil", path).map_err(|e| {
            e.or_else(|_| ConstructError::Generic {
                message: "RepeatUntil build expects a list/tuple (sequence) value".to_string(),
                path: path.to_string(),
            })
        })?;

        // 保存外层 _index（嵌套数组支持）。
        let old_index = ctx.index();

        let mut matched = false;
        for (i, elem) in items.iter().enumerate() {
            ctx.set_index(i);
            // lazy path：成功路径不调 path.push_index/pop。
            let elem_bound = elem.bind(py);
            if let Err(mut e) = self.inner.build(py, elem_bound, stream, ctx, path) {
                e.push_path_index(i);
                ctx.restore_index(old_index);
                return Err(e);
            }

            // 把当前元素写入 Element 槽位（owned clone；与 parse 同模式）。
            // 槽位自己 INCREF，items Vec 之后 drop 也不影响循环结束后读取最后元素。
            ctx.set_expr_value_py(self.element_field_idx, elem, py);

            // 同步 Index 字段槽位（与 parse 同模式：owned clone + owned 旧值快照）。
            let index_snapshot = self.sync_index_fields(ctx, py, i);

            // 求值终止表达式。
            let term_result = self.eval_terminator(ctx, py);

            // 恢复 Index 槽位为进入前的 owned 值。
            index_snapshot.restore(ctx);
            let term = match term_result {
                Ok(v) => v,
                Err(e) => {
                    ctx.restore_index(old_index);
                    return Err(e);
                }
            };
            if term != 0 {
                matched = true;
                break;
            }
        }

        ctx.restore_index(old_index);

        if !matched {
            // 无元素满足终止表达式。
            return Err(ConstructError::Repeat {
                message: "expected any item to match terminator, when building".to_string(),
                path: path.to_string(),
            });
        }
        Ok(())
    }

    fn sizeof(&self, _py: Python<'_>, _ctx: &Context<'_>) -> Result<usize, ConstructError> {
        // 元素数量由终止表达式运行时决定，无静态尺寸 → SizeofError
        // （错误分类学与 Python 侧 SizeofError 类接线一致）。
        Err(ConstructError::Sizeof {
            message: "RepeatUntil size is undefined (element count is determined \
                      by the terminator expression at runtime)"
                .to_string(),
            path: String::new(),
        })
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::ExprOp;
    use crate::instance::intern_pystring;
    use crate::nodes::format_field::{FormatFieldNode, PythonFormat};
    use crate::nodes::Construct;
    use crate::nodes::Node;
    use pyo3::types::PyString;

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

    /// 构造一个 Byte（Int8ub）节点。
    fn byte_node() -> Node {
        Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big))
    }

    /// 构造一个 Int16ub 节点（2 字节）。
    fn int16ub_node() -> Node {
        Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt16Big))
    }

    /// 创建 RepeatUntilNode（terminator: e > N）。
    fn make_ru_gt(byte: Node, threshold: i64, element_field_idx: usize) -> RepeatUntilNode {
        let terminator = ExprProgram::new(vec![
            ExprOp::GetInt(element_field_idx),
            ExprOp::Const(threshold),
            ExprOp::Gt,
        ]);
        let elem_name = with_py(|py| intern_pystring(py, "e"));
        RepeatUntilNode::new(
            byte,
            terminator,
            element_field_idx,
            elem_name,
            vec![],
            false,
        )
    }

    /// 创建一个含 2 字段的 ctx（threshold: i64, e: 占位）。
    /// element_field_idx 为 1（e 字段）。
    fn setup_ctx<'py>(py: Python<'py>, threshold: i64) -> Context<'py> {
        let mut ctx = Context::new_root(py).expect("ctx");
        ctx.init_expr_values(2);
        let key0 = PyString::new_bound(py, "threshold").unbind();
        let v0 = threshold.into_py(py);
        ctx.set_field_at(0, &key0, v0.bind(py), py)
            .expect("set threshold");
        // e 字段（idx 1）保持 None（RepeatUntil 会用 owned clone 写入该槽位）
        ctx
    }

    // ======================================================================
    // 构造器 & 访问器
    // ======================================================================

    #[test]
    fn new_stores_fields() {
        let node = make_ru_gt(byte_node(), 5, 1);
        assert!(!node.discard());
        assert_eq!(node.element_field_idx(), 1);
        assert_eq!(node.terminator().ops().len(), 3);
    }

    #[test]
    fn discard_flag_stored() {
        let terminator = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(5), ExprOp::Gt]);
        let elem_name = with_py(|py| intern_pystring(py, "e"));
        let node = RepeatUntilNode::new(byte_node(), terminator, 0, elem_name, vec![], true);
        assert!(node.discard());
    }

    #[test]
    fn has_expressions_returns_true() {
        let node = make_ru_gt(byte_node(), 5, 0);
        assert!(
            node.has_expressions(),
            "v5 RepeatUntil.has_expressions should always be true"
        );
    }

    // ======================================================================
    // parse：终止表达式求值非零时终止
    // ======================================================================

    #[test]
    fn parse_terminator_match_at_element() {
        // e > 5：[1, 2, 3, 4, 5, 6] → 6 时满足，返回 [1,2,3,4,5,6]
        with_py(|py| {
            // element_field_idx=1（e 字段），threshold_field_idx=0（占位）
            let node = make_ru_gt(byte_node(), 5, 1);
            let mut stream = ParseStream::new(&[1, 2, 3, 4, 5, 6, 7, 8]);
            let mut ctx = setup_ctx(py, 0);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 6);
            let last: i64 = list.get_item(5).unwrap().extract().unwrap();
            assert_eq!(last, 6);
            assert_eq!(stream.tell(), 6);
            assert!(ctx.index().is_none());
        });
    }

    #[test]
    fn parse_first_element_matches() {
        // 边界：第一个元素就满足终止表达式
        // e > 5：[6, 7, 8] → 6 时满足，返回 [6]
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 5, 0);
            let mut stream = ParseStream::new(&[6, 7, 8]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 1);
            let v: i64 = list.get_item(0).unwrap().extract().unwrap();
            assert_eq!(v, 6);
            assert_eq!(stream.tell(), 1);
        });
    }

    // ======================================================================
    // parse：终止表达式含多种表达式类型
    // ======================================================================

    #[test]
    fn parse_terminator_eq_operator() {
        // e == 3：[1, 2, 3, 4, 5] → 第 3 个元素满足
        with_py(|py| {
            let terminator =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(3), ExprOp::Eq]);
            let elem_name = intern_pystring(py, "e");
            let node = RepeatUntilNode::new(byte_node(), terminator, 0, elem_name, vec![], false);
            let mut stream = ParseStream::new(&[1, 2, 3, 4, 5]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 3);
        });
    }

    #[test]
    fn parse_terminator_bit_op() {
        // (e & 0xFF) == 0：[1, 2, 0, ...] → 0 时满足
        with_py(|py| {
            let terminator = ExprProgram::new(vec![
                ExprOp::GetInt(0),
                ExprOp::Const(0xFF),
                ExprOp::BitAnd,
                ExprOp::Const(0),
                ExprOp::Eq,
            ]);
            let elem_name = intern_pystring(py, "e");
            let node = RepeatUntilNode::new(byte_node(), terminator, 0, elem_name, vec![], false);
            let mut stream = ParseStream::new(&[1, 2, 0, 9]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 3);
        });
    }

    #[test]
    fn parse_terminator_unary_neg() {
        // -e > -5：等价 e < 5
        // e=1 时 -1 > -5 = True → 立即终止
        with_py(|py| {
            let terminator = ExprProgram::new(vec![
                ExprOp::GetInt(0),
                ExprOp::Neg,
                ExprOp::Const(-5),
                ExprOp::Gt,
            ]);
            let elem_name = intern_pystring(py, "e");
            let node = RepeatUntilNode::new(byte_node(), terminator, 0, elem_name, vec![], false);
            let mut stream = ParseStream::new(&[1, 2, 3, 6, 0xFF]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            // e=1 → -1 > -5 = True → 立即终止（仅第一个元素）
            assert_eq!(list.len(), 1);
        });
    }

    #[test]
    fn parse_terminator_two_field_refs() {
        // e > threshold：threshold 字段引用 + Element 字段引用
        // element_field_idx=1（e 字段），threshold_field_idx=0
        with_py(|py| {
            let terminator = ExprProgram::new(vec![
                ExprOp::GetInt(1), // e (Element)
                ExprOp::GetInt(0), // threshold
                ExprOp::Gt,
            ]);
            let elem_name = intern_pystring(py, "e");
            let node = RepeatUntilNode::new(byte_node(), terminator, 1, elem_name, vec![], false);
            let mut stream = ParseStream::new(&[1, 2, 3, 4, 0xFF]);
            let mut ctx = setup_ctx(py, 3); // threshold=3
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            // e=1 → 1 > 3 no; e=2 → 2 > 3 no; e=3 → 3 > 3 no; e=4 → 4 > 3 yes
            assert_eq!(list.len(), 4);
        });
    }

    // ======================================================================
    // discard 模式
    // ======================================================================

    #[test]
    fn parse_discard_returns_empty_but_consumes() {
        // discard=True 仍消耗流、求值终止表达式，但不收集元素到 list
        with_py(|py| {
            let terminator =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(5), ExprOp::Gt]);
            let elem_name = intern_pystring(py, "e");
            let node = RepeatUntilNode::new(byte_node(), terminator, 0, elem_name, vec![], true);
            let mut stream = ParseStream::new(&[1, 2, 3, 4, 5, 6, 7]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 0);
            assert_eq!(stream.tell(), 6);
        });
    }

    // ======================================================================
    // inner 失败错误传播（lazy path）
    // ======================================================================

    #[test]
    fn parse_inner_failure_propagates_error() {
        // 子构造器解析失败 → 错误直接上抛（不像 GreedyRange 回退）
        // 用 Int16ub（2 字节）作为 inner，流只 1 字节 → 第一次解析就失败
        with_py(|py| {
            let node = make_ru_gt(int16ub_node(), 255, 0);
            let mut stream = ParseStream::new(&[0xFF]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            assert!(matches!(err, ConstructError::Stream { .. }));
        });
    }

    // ======================================================================
    // build 路径
    // ======================================================================

    #[test]
    fn build_terminator_match_stops() {
        // build 方向：e > 5，list = [1, 2, 3, 4, 5, 6, 7]
        // 期望：写到第 6 个元素（6 满足）就停止，stream = [1,2,3,4,5,6]
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 5, 0);
            let obj = py
                .eval_bound("[1, 2, 3, 4, 5, 6, 7]", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[1, 2, 3, 4, 5, 6]);
        });
    }

    #[test]
    fn build_no_match_returns_repeat_error() {
        // 无元素满足终止表达式 → Repeat 错误
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 100, 0);
            let obj = py.eval_bound("[1, 2, 3]", None, None).expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            assert!(matches!(err, ConstructError::Repeat { .. }));
        });
    }

    #[test]
    fn build_empty_list_returns_repeat_error() {
        // build 时空 list → 无元素满足 → RepeatError
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 0, 0);
            let obj = py.eval_bound("[]", None, None).expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            assert!(matches!(err, ConstructError::Repeat { .. }));
        });
    }

    #[test]
    fn build_first_element_matches() {
        // 边界：第一个元素就满足 → build 第一个即停
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 5, 0);
            let obj = py.eval_bound("[6, 7, 8]", None, None).expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[6]);
        });
    }

    #[test]
    fn build_iterable_object_works() {
        // 兜底路径：传入 generator（非 list/tuple）
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 2, 0);
            let obj = py
                .eval_bound("(x for x in [1, 2, 3, 4, 5])", None, None)
                .expect("gen");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[1, 2, 3]);
        });
    }

    // ======================================================================
    // parse ↔ build 往返
    // ======================================================================

    #[test]
    fn round_trip_preserves_data() {
        with_py(|py| {
            let node = make_ru_gt(byte_node(), 100, 0);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();

            // build
            let obj = py.eval_bound("[1, 2, 200]", None, None).expect("obj");
            let mut stream = BuildStream::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.into_bytes();
            assert_eq!(bytes, &[1, 2, 200]);

            // parse 回来
            let mut pstream = ParseStream::new(&bytes);
            let result = node
                .parse(py, &mut pstream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 3);
            let values: Vec<i64> = list.iter().map(|b| b.extract::<i64>().unwrap()).collect();
            assert_eq!(values, vec![1, 2, 200]);
        });
    }

    // ======================================================================
    // sizeof
    // ======================================================================

    #[test]
    fn sizeof_always_returns_error() {
        // sizeof 永远 Sizeof 变体（元素数量运行时未知，映射 Python SizeofError）
        with_py(|py| {
            let ctx = Context::new_root(py).expect("ctx");
            let node = make_ru_gt(byte_node(), 5, 0);
            let err = node.sizeof(py, &ctx).expect_err("should fail");
            match err {
                ConstructError::Sizeof { message, .. } => {
                    assert!(message.contains("RepeatUntil"), "got: {}", message);
                }
                other => panic!("expected Sizeof, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // Index 字段同步：临时 PyLong 生命周期回归（i > 256）
    // ======================================================================

    /// 创建 RepeatUntilNode（terminator: `e + i >= threshold`），
    /// `index_field_idx` 为需要按迭代同步下标的 Index 字段槽位。
    fn make_ru_sum_ge(
        byte: Node,
        threshold: i64,
        element_field_idx: usize,
        index_field_idx: usize,
    ) -> RepeatUntilNode {
        let terminator = ExprProgram::new(vec![
            ExprOp::GetInt(element_field_idx),
            ExprOp::GetInt(index_field_idx),
            ExprOp::Add,
            ExprOp::Const(threshold),
            ExprOp::Ge,
        ]);
        let elem_name = with_py(|py| intern_pystring(py, "e"));
        RepeatUntilNode::new(
            byte,
            terminator,
            element_field_idx,
            elem_name,
            vec![index_field_idx],
            false,
        )
    }

    /// 三字段 ctx：0=i（Index 字段，槽位初值 7，由 fields dict 持有），
    /// 1=e（Element 字段，占位空槽），2 未用。
    fn setup_index_ctx<'py>(py: Python<'py>) -> Context<'py> {
        let mut ctx = Context::new_root(py).expect("ctx");
        ctx.init_expr_values(3);
        let key = PyString::new_bound(py, "i").unbind();
        let initial = 7usize.into_py(py);
        ctx.set_field_at(0, &key, initial.bind(py), py)
            .expect("set initial index");
        ctx
    }

    #[test]
    fn parse_index_terminator_beyond_small_int_cache() {
        // terminator: e + i >= 300。前 300 个元素为 0，第 301 个元素为 1（i=300）。
        // i > 256 的临时 PyLong 不在 CPython 小整数缓存中：若槽位所有权未保活到
        // eval_terminator 结束，get_int_at 会解引用已释放对象（UB）。
        with_py(|py| {
            let node = make_ru_sum_ge(byte_node(), 300, 1, 0);
            let mut data = vec![0u8; 300];
            data.extend_from_slice(&[1, 2]);
            let mut stream = ParseStream::new(&data);
            let mut ctx = setup_index_ctx(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 301);
            assert_eq!(list.get_item(300).unwrap().extract::<i64>().unwrap(), 1);
            assert_eq!(stream.tell(), 301);
            // 循环结束后 Index 槽位已恢复为同步前由 fields dict 保活的 7
            // （不是指向已释放临时下标的悬空指针）。
            assert_eq!(ctx.get_int_at(0, py).expect("restored index"), 7);
        });
    }

    #[test]
    fn build_index_terminator_beyond_small_int_cache() {
        // build 方向同样在 i == 300 才满足终止表达式（e=1, i=300 → 301 >= 300）。
        with_py(|py| {
            let node = make_ru_sum_ge(byte_node(), 300, 1, 0);
            let mut values = vec![0i64; 300];
            values.extend_from_slice(&[1i64, 2i64]);
            let items = PyList::new_bound(py, values);
            let obj = items.into_any();
            let mut stream = BuildStream::new();
            let mut ctx = setup_index_ctx(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.as_bytes();
            assert_eq!(bytes.len(), 301);
            assert_eq!(bytes[300], 1);
            // build 路径的 guard 同样在求值后恢复 Index 槽位（非悬空）。
            assert_eq!(ctx.get_int_at(0, py).expect("restored index"), 7);
        });
    }

    // ======================================================================
    // Element 槽位 owned 强引用：循环结束后仍保活最后元素（discard / build）
    // ======================================================================

    #[test]
    fn parse_discard_keeps_owned_element_slot_after_loop() {
        // terminator e > 300，Int16ub 元素 [1, 2, 301]（301 > 256 非小整数缓存），
        // discard=True 丢弃结果 list：旧实现 elem 在迭代末尾 drop，Element 槽位
        // 悬空；修复后槽位 owned 保活最后元素 301。
        with_py(|py| {
            let terminator =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(300), ExprOp::Gt]);
            let elem_name = intern_pystring(py, "e");
            let node = RepeatUntilNode::new(int16ub_node(), terminator, 0, elem_name, vec![], true);
            // Int16ub big-endian: 1, 2, 301。
            let data: [u8; 6] = [0x00, 0x01, 0x00, 0x02, 0x01, 0x2D];
            let mut stream = ParseStream::new(&data);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let list = result.bind(py).downcast::<PyList>().expect("list");
            assert_eq!(list.len(), 0, "discard=True returns empty list");
            assert_eq!(stream.tell(), 6);
            // 循环结束后 Element 槽位仍可读（owned 301；旧实现此处为悬空指针）。
            assert_eq!(
                ctx.get_int_at(0, py)
                    .expect("owned element slot after discard"),
                301
            );
        });
    }

    #[test]
    fn build_keeps_owned_element_slot_after_items_vec_dropped() {
        // 用生成器提供元素：range 产生的新 PyLong 只由 collect_obj_to_vec 的
        // items Vec 持有；RepeatUntil.build 返回后 items drop。旧实现 Element
        // 槽位悬空；修复后槽位 owned 保活最后元素 301。
        with_py(|py| {
            let terminator =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(300), ExprOp::Gt]);
            let elem_name = intern_pystring(py, "e");
            let node =
                RepeatUntilNode::new(int16ub_node(), terminator, 0, elem_name, vec![], false);
            let obj = py
                .eval_bound("(i for i in range(1, 302))", None, None)
                .expect("generator");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes().len(), 301 * 2);
            assert_eq!(
                ctx.get_int_at(0, py)
                    .expect("owned element slot after build"),
                301
            );
        });
    }
}
