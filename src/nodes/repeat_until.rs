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
//! - **Element 字段借用模式**：用户声明 `e: int = rfield(Element())`，RepeatUntil
//!   在迭代时 `ctx.set_expr_value_raw/set_expr_value_py(element_field_idx, elem)` 借用
//!   Element 字段槽位，终止表达式中的 `GetInt(element_field_idx)` 即取到此值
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
//!    - `ctx.set_expr_value_raw(element_field_idx, elem)` 借用 Element 字段槽位
//!    - 求值终止表达式（GetInt(element_field_idx) 从 expr_values_buf 取到 elem）
//!    - 非零 → 终止（最后元素已包含在 Vec 中）；零 → 继续迭代
//! 4. 一次性 `PyList::new_bound` + 恢复 `ctx._index`
//!
//! ## build 流程（对齐 Python L2684-2701）
//!
//! 1. 收集 obj（list/tuple/iterable）到 Vec（调 collect_obj_to_vec）
//! 2. 遍历元素：
//!    - inner.build(e) 写入 stream
//!    - `ctx.set_expr_value_py(element_field_idx, e)` 借用 Element 字段槽位
//!    - 求值终止表达式：非零 → matched=true，break
//! 3. 若 !matched → `Repeat` 错误
//!
//! ## sizeof
//!
//! 永远返回 `Err`（对齐 Python L2703-2704）。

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
/// 2. `ctx.set_expr_value_raw(element_field_idx, elem)` 把当前元素借用为
///    Element 字段槽位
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
/// `expr_values_buf` 只保存 borrowed 指针（不 incref）。当前下标是临时 PyLong
/// （`i > 256` 时不在 CPython 小整数缓存中，创建它的局部变量作用域结束即被
/// DECREF），其所有权由 `IndexFieldSyncGuard` 持有到本次终止表达式求值结束；
/// 求值后 guard 再把各 Index 槽位恢复为同步前的 borrowed 指针（由 fields dict
/// 保活），避免循环结束后槽位继续指向已释放对象。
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
    /// Element 字段在当前 Struct 的 `expr_values_buf` 中的索引（编译期确定）。
    /// RepeatUntil 每次迭代调 `ctx.set_expr_value_raw/set_expr_value_py(element_field_idx, ...)`
    /// 把当前元素写入该槽位，终止表达式中的 GetInt(element_field_idx) 即取到此值。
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

/// Index 字段槽位同步的 RAII 守卫（临时下标 PyLong 的所有权 + 原槽位指针）。
///
/// [`Context::expr_values_buf`] 只保存 borrowed `*mut PyObject`，不 incref。
/// RepeatUntil 每轮迭代把当前下标写成临时 PyLong（`i > 256` 时不在 CPython
/// 小整数缓存中，若仅借用其指针，局部变量 drop 即悬空）。本守卫持有该对象的
/// 强引用，保证 `eval_terminator` / `get_int_at` 求值期间槽位指针有效；
/// [`Self::restore`] 再把各 Index 槽位恢复为同步前的指针，然后才释放该对象。
///
/// 使用约定：`sync_index_fields` 返回守卫后，调用方必须在 `eval_terminator`
/// 返回后、且不再读取这些槽位前调用 `restore(ctx)`（成功/失败路径都要）。
/// 守卫在未 restore 时 drop 会让槽位继续指向已释放对象（悬空），这正是本类型
/// 要避免的 UB。
struct IndexFieldSyncGuard {
    /// 本次写入所有 Index 字段槽位的临时下标对象。
    /// `None` 表示终止表达式未引用 Index 字段（未做任何槽位写入）。
    value: Option<Py<PyAny>>,
    /// `(字段槽位索引, 同步前的 borrowed 指针)`。
    ///
    /// 同步前指针来自 `fields` dict 中的值对象（Index 字段 parse/build 时
    /// 由 `set_field_at` 写入），由 `ctx.fields` 强引用保活，因此恢复后安全。
    previous: Vec<(usize, *mut pyo3::ffi::PyObject)>,
}

impl IndexFieldSyncGuard {
    /// 恢复同步前的槽位指针，然后释放临时下标对象。
    ///
    /// 先恢复槽位、后 drop `value`：保证任何时刻槽位都不指向已释放对象。
    #[inline]
    fn restore(self, ctx: &mut Context<'_>) {
        let Self { value, previous } = self;
        // 逆序恢复：即使 index_field_indices 含重复槽位，最终也写回最早保存
        // 的原指针，不会把后来保存的临时下标指针留在槽位里。
        for (field_idx, old_ptr) in previous.into_iter().rev() {
            ctx.set_expr_value_raw(field_idx, old_ptr);
        }
        drop(value);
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

    /// 把当前迭代下标同步到 Index 字段槽位（仅写 expr_values_buf，不写 PyDict）。
    ///
    /// 使终止表达式中引用的 Index 字段能取到当前下标。
    ///
    /// 返回的 [`IndexFieldSyncGuard`] 持有临时下标 PyLong 的所有权，并记录
    /// 同步前的槽位指针。`expr_values_buf` 保存的是 borrowed 指针（不 incref）：
    /// 调用方必须把 guard 持有到本次 [`Self::eval_terminator`] 结束，随后调用
    /// `guard.restore(ctx)` 恢复原槽位并释放下标对象。若像旧实现那样在函数
    /// 返回时直接 drop 临时 PyLong，`i > 256`（不在小整数缓存）时
    /// `eval_terminator` → `get_int_at` 会解引用已释放对象（UB）。
    #[inline]
    fn sync_index_fields(
        &self,
        ctx: &mut Context<'_>,
        py: Python<'_>,
        i: usize,
    ) -> IndexFieldSyncGuard {
        if self.index_field_indices.is_empty() {
            return IndexFieldSyncGuard {
                value: None,
                previous: Vec::new(),
            };
        }
        // 临时 PyLong：i > 256 时不在 CPython 小整数缓存中，必须由 guard
        // 持有到 terminator 求值结束（提前 drop 会让槽位指针悬空）。
        let idx_py = i.into_py(py);
        let idx_bound = idx_py.bind(py);
        let mut previous = Vec::with_capacity(self.index_field_indices.len());
        for &field_idx in &self.index_field_indices {
            // 先保存同步前的 borrowed 指针（fields dict 保活），求值后恢复。
            previous.push((field_idx, ctx.expr_value_ptr(field_idx)));
            ctx.set_expr_value_only(field_idx, idx_bound);
        }
        IndexFieldSyncGuard {
            value: Some(idx_py),
            previous,
        }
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

            // 避免 clone_ref（Py_INCREF+Py_DECREF 各一次 C 调用，~5-10ns/iter）
            // + 单一代码路径（无 if/else 重复 sync_index_fields + eval_terminator）。
            //
            // 取 elem 的 PyObject 指针（稳定堆地址，与 Py<PyAny> 包装无关）后，
            // 根据 discard 决定 move elem 到 Vec 或就地丢弃（discard 路径 elem 在
            // 迭代作用域结束 drop，已晚于 eval_terminator 调用）。
            //
            // SAFETY: elem_ptr 由 elem.as_ptr() 取得。非 discard 路径 elem 被 move
            // 到 Vec 中，PyObject 由 Vec 持有；discard 路径 elem 仍 owned 到作用域
            // 结束。set_expr_value_raw + sync_index_fields + eval_terminator 期间
            // elem_ptr 始终有效。
            let elem_ptr = elem.as_ptr();
            if !self.discard {
                elems.push(elem);
            }
            ctx.set_expr_value_raw(self.element_field_idx, elem_ptr);

            // 同步 Index 字段槽位（使终止表达式中引用的 Index 字段取到当前下标）。
            // `expr_values_buf` 保存 borrowed 指针：guard 持有临时下标 PyLong 的
            // 所有权直到 eval_terminator 结束（i > 256 时不在小整数缓存中，
            // 提前 drop 会让槽位悬空 → get_int_at UB）。
            let index_guard = self.sync_index_fields(ctx, py, i);

            // 求值终止表达式（快速路径优先，通用路径兜底）。
            // 表达式非零即终止（最后元素已包含在 Vec 中）。
            let term_result = self.eval_terminator(ctx, py);

            // 先恢复 Index 槽位为同步前指针（fields dict 保活）并释放临时下标对象。
            index_guard.restore(ctx);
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
        // 注：必须物化到 Vec——终止表达式求值需要 owned elem
        // 引用写入 expr_values_buf。
        let items = super::common::collect_obj_to_vec(obj, "RepeatUntil", path)?;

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

            // 把当前元素借用为 Element 字段槽位（与 parse 同模式，仅写 expr_values_buf）。
            // 用 set_expr_value_py 避免 elem.bind(py) 重复构造 Bound。
            ctx.set_expr_value_py(self.element_field_idx, elem);

            // 同步 Index 字段槽位（与 parse 同模式）。
            // guard 保活临时下标 PyLong 到 eval_terminator 结束（见 parse 注释）。
            let index_guard = self.sync_index_fields(ctx, py, i);

            // 求值终止表达式。
            let term_result = self.eval_terminator(ctx, py);

            // 恢复 Index 槽位并释放临时下标对象。
            index_guard.restore(ctx);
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

    fn sizeof(&self, _ctx: &Context<'_>) -> Result<usize, ConstructError> {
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
        // e 字段（idx 1）保持 null（RepeatUntil 会借用 set_expr_value_only）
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
            let err = node.sizeof(&ctx).expect_err("should fail");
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
}
