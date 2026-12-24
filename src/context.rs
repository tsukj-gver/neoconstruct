//! 层/职责：L6d 调用期上下文 —— 字段槽位（owned）、嵌套环境与回滚。
//! 解析/构建上下文。
//!
//! ## 用途
//!
//! `Context` 用于：
//! - 字段间引用（如 `Bytes(length)` 中 `length` 引用前序字段）。
//! - 嵌套层传递（Python construct 的 `_` 指向外层 context）。
//!
//! ## 表达式槽位：owned 强引用
//!
//! `expr_values` 按编译期字段索引存储 `Option<Py<PyAny>>` owned 强引用，供 GetInt
//! 快速访问（跳过 PyDict hash 查找）。槽位自己持有 INCREF：dict 被 Adapter 回调
//! 改写、RepeatUntil 的临时元素/下标局部变量 drop、或 fields 被替换/取出，都不会
//! 让槽位悬空（旧实现的 borrowed `*mut PyObject` 槽位已删除）。
//!
//! 槽位采用**混合存储**：前 [`MAX_INLINE_FIELDS`] 个（16 个）放在栈分配的内联数组
//! `expr_values_buf`（热路径快，避免每次 parse/build 的堆分配开销，Windows 上小对象
//! malloc ~30-50ns）；字段索引 >= 16 时，多出的槽位放进按需分配的
//! `expr_values_overflow: Vec<Option<Py<PyAny>>>`。字段数不再被静默截断。
//!
//! `expr_values_len == 0` 表示未初始化（无表达式的 Struct 或 placeholder），
//! 仅 `has_expressions=true` 的 Struct 通过 [`Context::init_expr_values`] 初始化。
//! `init_expr_values` / [`Context::inject_fields`] / [`Context::take_fields`] 都会
//! 清空旧的 owned 槽位。

use crate::error::ConstructError;
use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::sync::GILOnceCell;
use pyo3::types::{PyDict, PyString, PyType};
use std::sync::Arc;

/// 当前 frame 的宿主字段名表（EnvFrame：与 `StructNode` 共享的 `Arc` 克隆）。
pub type FrameNames = Arc<[Py<PyString>]>;
/// 内联 expr_values 缓冲区的槽位数（快路径）。
///
/// 典型 Struct 有 2-8 个字段，16 覆盖绝大多数场景。索引 < 此值的槽位位于
/// 栈上内联数组（零堆分配）；字段索引 >= 此值（字段数 > 16）时改用
/// `expr_values_overflow` 动态槽位，不再截断（旧实现静默丢弃超出的字段）。
const MAX_INLINE_FIELDS: usize = 16;

/// 局部作用域 / sink 的身份 id（sink 固定为 0；LocalScope 进入时从 `next_scope_id` 取）。
pub type ScopeId = u64;

/// 一层包装器局部作用域（[`Context::push_locals`]）：`id` 事务去重用，dict 为 owned。
pub struct LocalScopeEntry {
    pub(crate) id: ScopeId,
    pub(crate) dict: Py<PyDict>,
}

const SINK_SCOPE_ID: ScopeId = 0;

/// 解析/构建上下文。Rust 内部持有 Python dict 引用（按需创建）。
///
/// 字段值存入 `PyDict`（C API `PyDict_SetItem`），同时按编译期字段索引
/// 在 `expr_values` 中缓存 **owned 强引用**（`Option<Py<PyAny>>`），供 GetInt
/// 快速访问（跳过 hash 查找）。槽位独立持有引用，不依赖 dict 或调用方栈帧的
/// 生命周期；直接改写 fields dict（如 Adapter 回调 `context["a"] = 0`）不会让
/// 槽位悬空——表达式读到的是最近一次 `set_field_at*` 写入的 owned 快照。
///
/// `expr_values` 槽位采用**混合存储**：前 [`MAX_INLINE_FIELDS`] 个位于栈分配的内联
/// 数组（零堆分配，热路径），更多字段索引走 `expr_values_overflow`（仅 >16 字段的
/// Struct 才堆分配）。`expr_values_len == 0` 表示未初始化。仅 `has_expressions=true`
/// 的 Struct 通过 [`Context::init_expr_values`] 初始化；无表达式的 Struct（placeholder）
/// 保持 `len == 0`，零额外开销。
///
/// `fields` 为 `Option`：无表达式的入口使用 [`Context::placeholder`]
/// 创建不持有 `PyDict` 的占位 context（零 Python 对象创建）；需要字段存储的
/// 入口使用 [`Context::new_root`]。
pub struct Context<'py> {
    /// 当前层字段字典（`PyDict` 引用），按需创建。
    ///
    /// parse 时存入已解析字段；build 时存入从对象读取的字段值。
    /// 同时充当 instance dict（has_expressions 路径）。
    /// `None` 表示占位 context（不分配 `PyDict`）。
    fields: Option<Bound<'py, PyDict>>,

    /// 外层上下文（嵌套 Struct 时指向父 Context），对应 Python construct 的 `_`。
    ///
    /// 顶层 context 的 `parent` 为 `None`。
    parent: Option<&'py Context<'py>>,

    /// 按编译期字段索引存储的 owned PyObject 强引用（`Option<Py<PyAny>>`）。
    ///
    /// 索引 `< MAX_INLINE_FIELDS` 的槽位：栈分配的内联数组（零堆分配）。
    /// 索引 `>= MAX_INLINE_FIELDS` 的槽位：`expr_values_overflow`。
    /// 有效范围为 `[0..expr_values_len)`；`expr_values_len == 0` 表示未初始化。
    ///
    /// 每个槽位：
    /// - `Some(value)`：槽位独立持有强引用（INCREF）。值来自 fields dict 字段
    ///   （[`Context::set_field_at`] / [`Context::set_field_at_knownhash`]）的 owned
    ///   clone，或 RepeatUntil 的当前 Element / Index（`set_expr_value_py` /
    ///   `set_expr_value_only` 的 owned clone）。
    /// - `None`：WO 字段（不写入值）或未设置的字段。
    ///
    /// GetInt(idx) 直接读**本槽位持有的对象** → `PyLong_AsLongLong`，跳过 PyDict
    /// hash 查找。
    ///
    /// # 所有权不变量
    ///
    /// 1. 槽位只依赖自己的 `Option<Py<PyAny>>`，不借用 fields dict、也不借用调用方
    ///    栈上的临时对象。因此不存在"谁负责保活 / 何时必须恢复指针"的约定，更不会
    ///    出现悬空指针 UB。
    /// 2. 所有写入都是 owned：dict 同步写入时 clone 一份；RepeatUntil 的 Element /
    ///    Index 写入同样 clone（见 [`Context::set_expr_value_only`] /
    ///    [`Context::set_expr_value_py`]）。
    /// 3. 直接改写 fields dict（Adapter 回调、`Context::set_field`）不会改动槽位；
    ///    表达式读取到的是最近一次 set_field_at* 的 owned 快照（固定值，不是随机值）。
    /// 4. `init_expr_values` / `inject_fields` / `take_fields` 清空所有槽位（Drop →
    ///    DECREF）。清空后 get_int_at 返回 ExprFieldMissing（len>0、None）或
    ///    ExprContext（len==0）。
    /// 5. PyDict resize 不影响槽位：值对象由槽位的强引用保活，且 PyObject 在堆上。
    expr_values_buf: [Option<Py<PyAny>>; MAX_INLINE_FIELDS],

    /// 字段索引 `>= MAX_INLINE_FIELDS` 的动态槽位（索引 = `idx - MAX_INLINE_FIELDS`）。
    ///
    /// 仅当当前 Struct 字段数 > 16 时由 [`Context::init_expr_values`] 分配；
    /// ≤16 字段时 Vec 为空（零堆分配）。槽位语义（owned 强引用）与
    /// `expr_values_buf` 完全一致。
    expr_values_overflow: Vec<Option<Py<PyAny>>>,

    /// `expr_values` 中有效槽位的数量（= 字段数，不再截断）。
    ///
    /// `0` 表示未初始化（placeholder 或未调用 `init_expr_values`）。
    /// `> 0` 表示已初始化，索引 `[0..len)` 的槽位有效（内联 + overflow）。
    expr_values_len: usize,

    /// 是否继承父 context 的表达式环境（Sequence/Union/FocusedSeq 的 inline 子节点）。
    ///
    /// 这些包装器内部的表达式按**外层 Struct 字段索引**编译（见
    /// `_compile_expressions` 的递归收集），因此其 child context 在父 `expr_values`
    /// 已初始化时通过 [`Context::new_child_inherit_expr`] 对父槽位做 owned 快照
    /// （clone_ref 每个 Some 值）作为求值环境：
    ///
    /// - `init_expr_values` 在继承模式下不重置槽位；
    /// - `set_field_at*` 只写 PyDict，不覆盖继承来的槽位。
    ///
    /// 父环境未初始化时（如直接构造节点的单元测试）该标志为 false，退回各自
    /// `init_expr_values(fields.len())` 的旧行为。
    inherit_expr: bool,

    /// 当前数组迭代下标（仅 Array 系列节点设置）。
    ///
    /// `None` 表示当前不在数组迭代中（`IndexNode` 读到时返回 `Py_None`）。
    /// 栈分配，零堆开销。
    ///
    /// 嵌套数组语义（Array 内 Array）：内层覆盖外层，循环结束后恢复。
    /// 子 Struct context 通过 [`Context::new_child`] / [`Context::new_child_placeholder`]
    /// 继承父的 `_index`，使 Index 字段在子 Struct 中可读。
    _index: Option<usize>,

    /// 当前 frame 的宿主字段名表（与 `StructNode` 共享的 `Arc` 克隆）。
    ///
    /// 仅用于 `view()` 构造只读快照 `CtxView`（按名可见宿主槽位）；`None` 表示无 frame。
    names: Option<FrameNames>,

    /// 包装器局部命名成员栈（INV-CTX-6：Sequence/Union/FocusedSeq 不建子帧，
    /// 通过 [`Context::push_locals`] 在同一 frame 上压入一层局部 dict；guard Drop 弹出）。
    ///
    /// 局部名永不占槽位；`get_field` 先查 locals（内层优先）再查 sink。以 owned
    /// `Py<PyDict>` 持有（build 入口的 `py` 与 `&mut Context<'py>` 生命周期不可统一）。
    locals: Vec<LocalScopeEntry>,

    /// 活跃事务的撤销日志（`run_transaction` 入口 take/install）。
    /// `None` = 无事务；所有 mutation 以 `if let Some(log) = &mut self.undo` 记录。
    undo: Option<UndoLog>,

    /// 下一个局部作用域 id（单调递增；`LocalScopeEntry.id < scope_floor` 判定事务前已存在）。
    next_scope_id: ScopeId,
    /// 当前正在执行的字段的 locals 表（与 StructNode 共享 Arc；parse/build 每字段
    /// 进入时设置、退出清空）。`GetLocal(i)` 经 `expr::eval_expr_*` 读取：`entries[i].name` →
    /// `get_resolved(ResolvedRef::Local(name))`。None 表示当前字段无局部名表达式。
    field_locals: Option<std::sync::Arc<crate::compile::sites::LocalTable>>,
}

// Context 持有 owned `Py<PyAny>` 槽位与 `Bound<PyDict>`；所有引用计数操作在 GIL
// 保护下单线程访问，不可跨线程发送（pyo3 保证）。
impl<'py> Context<'py> {
    /// 创建顶层 context（parse/build 入口处调用）。
    ///
    /// 创建一个空的 `PyDict` 作为字段存储容器，`parent` 为 `None`。
    /// `expr_values_len` 初始化为 `0`——有表达式的 Struct 在 parse/build 入口
    /// 通过 [`Context::init_expr_values`] 按需初始化。
    ///
    /// 需要字段存储的入口使用此方法；无表达式的入口使用
    /// [`Context::placeholder`] 以避免创建空 dict。
    pub fn new_root(py: Python<'py>) -> PyResult<Self> {
        Ok(Self {
            fields: Some(PyDict::new_bound(py)),
            parent: None,
            expr_values_buf: [const { None }; MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: None,
            names: None,
            locals: Vec::new(),
            field_locals: None,
            undo: None,
            next_scope_id: 1,
        })
    }

    /// 创建不持有 `PyDict` 的占位 context（无表达式的 parse/build 入口使用）。
    ///
    /// 无表达式的路径不读取也不写入 context，每次 parse 创建空 `PyDict` 是纯浪费
    /// （80-150 ns 固定开销）。此方法返回 `fields = None` 的占位
    /// context，[`Context::set_field`] / [`Context::get_field`] 在占位 context 上
    /// 为无操作 / 返回 `None`。
    ///
    /// 需要字段存储的入口使用 [`Context::new_root`]。
    pub fn placeholder(_py: Python<'py>) -> Self {
        Self {
            fields: None,
            parent: None,
            expr_values_buf: [const { None }; MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: None,
            names: None,
            locals: Vec::new(),
            field_locals: None,
            undo: None,
            next_scope_id: 1,
        }
    }

    /// 创建嵌套 context（Struct 节点进入时调用）。
    ///
    /// 新建一个空 `PyDict`，`parent` 指向传入的父 context。
    /// `expr_values_len` 初始化为 `0`——内层 Struct 自行调用
    /// [`Context::init_expr_values`] 按需初始化。
    /// 嵌套层可通过 `parent` 访问外层字段（对应 Python construct 的 `_`）。
    ///
    /// 子 context 继承父的 `_index`，嵌套 Struct 内 Index() 读到的是继承的下标。
    pub fn new_child(parent: &'py Context<'py>, py: Python<'py>) -> PyResult<Self> {
        Ok(Self {
            fields: Some(PyDict::new_bound(py)),
            parent: Some(parent),
            expr_values_buf: [const { None }; MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: parent._index,
            names: None,
            locals: Vec::new(),
            field_locals: None,
            undo: None,
            next_scope_id: 1,
        })
    }

    /// 创建嵌套 context，并**继承**父 context 的 expr_values 环境（owned 快照副本）。
    ///
    /// 用于 Sequence / Union / FocusedSeq：这些包装器内部的子节点表达式在编译期
    /// 按外层 Struct 的字段索引编译（`_compile_expressions` 递归收集到宿主字段），
    /// 运行期必须在外层字段槽位上求值。若子 context 另起一套
    /// `init_expr_values(fields.len())`，就会读不到外层字段（ExprFieldMissing）
    /// 或读到错位下标。
    ///
    /// 语义：
    /// - 父 `expr_values` 已初始化（`len > 0`）→ 子 context 对每个 Some 槽位
    ///   `clone_ref` 一份 owned 强引用作为快照（子 context 自己保活，与父/ dict
    ///   生命周期解耦）并置 `inherit_expr = true`：`init_expr_values` 不再重置、
    ///   `set_field_at*` 只写子 dict 不覆盖槽位；RepeatUntil 等 owned 写入只修改
    ///   子副本。
    /// - 父 `expr_values` 未初始化（`len == 0`，如直接构造节点的单测）→ 等价于
    ///   [`Context::new_child`]：子 context 自行 `init_expr_values(fields.len())`
    ///   并在 `set_field_at` 时写槽位（既有行为不变）。
    pub fn new_child_inherit_expr(parent: &'py Context<'py>, py: Python<'py>) -> PyResult<Self> {
        let mut child = Self::new_child(parent, py)?;
        let n = parent.expr_values_len;
        if n > 0 {
            child.init_expr_values_own(n);
            for idx in 0..n {
                if let Some(value) = parent.expr_slot(idx) {
                    child.write_expr_slot_owned(idx, value.clone_ref(py));
                }
            }
            child.inherit_expr = true;
        }
        Ok(child)
    }

    /// 创建不持有 `PyDict` 的嵌套 context（有 parent，无 fields）。
    ///
    /// 用于 parse 路径优化：[`crate::nodes::struct_ref::StructRefNode`] 委托
    /// 内层 [`crate::nodes::struct_node::StructNode`] 的 parse 时，内层 parse 会
    /// 先创建实例并 [`Context::inject_fields`] 实例的 `__dict__` 到此 context。
    /// 相比 [`Context::new_child`]（创建空 `PyDict`），此方法零 `PyDict` 分配。
    ///
    /// # 参数
    ///
    /// - `parent`：外层 context（用于嵌套 `_` 引用）。
    ///
    /// # 引用计数
    ///
    /// 不创建任何 Python 对象，零开销。`parent` 仅作为引用存储（不 incref，
    /// 生命周期由 `'py` 保证）。
    ///
    /// 子 context 继承父的 `_index`。
    pub fn new_child_placeholder(parent: &'py Context<'py>) -> Self {
        Self {
            fields: None,
            parent: Some(parent),
            expr_values_buf: [const { None }; MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: parent._index,
            names: None,
            locals: Vec::new(),
            field_locals: None,
            undo: None,
            next_scope_id: 1,
        }
    }

    // ------------------------------------------------------------------
    // EnvFrame（owned 槽位唯一权威）+ 单向投影 + 包装器局部作用域
    // ------------------------------------------------------------------

    /// 开始一个 frame：owned 槽位（`names.len()` 个）为唯一权威，`sink` 为单向投影
    /// （parse：实例 `__dict__`；build：scratch dict）。
    pub fn begin_frame(&mut self, names: FrameNames, sink: Bound<'py, PyDict>) {
        debug_assert!(
            self.undo.is_none(),
            "begin_frame inside a transaction (§3.1)"
        );
        let n = names.len();
        self.fields = Some(sink);
        self.names = Some(names);
        self.locals.clear();
        self.init_expr_values(n);
    }

    /// 开始**无投影 sink** 的 frame（build 侧仅 Adapter 等消费者、无表达式：没有任何
    /// 按名 dict 读取者，sink 只会是纯开销）。槽位为唯一权威；`set_field_at*` 只写槽位。
    pub fn begin_frame_sinkless(&mut self, names: FrameNames) {
        debug_assert!(
            self.undo.is_none(),
            "begin_frame_sinkless inside a transaction (§3.1)"
        );
        let n = names.len();
        self.fields = None;
        self.names = Some(names);
        self.locals.clear();
        self.init_expr_values(n);
    }

    /// 在**已有 sink**（schema 入口已 `new_root`）的 context 上开始 frame（build 入口）。
    ///
    /// 不需要 `py` token：`&mut Context<'py>` 的 `'py` 不能与调用方的 `Python<'_>` 统一，
    /// 因此新建 sink 的职责留给入口（[`Context::new_root`]）。
    pub fn rebegin_frame(&mut self, names: FrameNames) -> PyResult<()> {
        let sink = self.fields.take().ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err("rebegin_frame without sink")
        })?;
        self.begin_frame(names, sink);
        Ok(())
    }

    /// 是否已有 frame（槽位已初始化）。
    #[inline]
    pub fn has_frame(&self) -> bool {
        self.expr_values_len > 0
    }

    /// 当前 frame 的宿主字段名表（无 frame 为 `None`）。
    pub fn frame_names(&self) -> Option<&FrameNames> {
        self.names.as_ref()
    }

    /// 压入一层包装器局部作用域（INV-CTX-6：同一 frame，不复制槽位）。
    ///
    /// 返回的 guard `Deref`/`DerefMut` 到本 `Context`；Drop 时弹出局部 dict。
    pub fn push_locals(&mut self, py: Python<'_>) -> PyResult<LocalScope<'py, '_>> {
        let id = self.next_scope_id;
        self.next_scope_id += 1;
        debug_assert!(id != SINK_SCOPE_ID, "scope id 0 is reserved for the sink");
        self.locals.push(LocalScopeEntry {
            id,
            dict: PyDict::new_bound(py).unbind(),
        });
        Ok(LocalScope {
            ctx: self,
            _py: std::marker::PhantomData,
        })
    }

    /// 写入当前最内层局部命名成员（`push_locals` 之后调用）。
    pub fn set_local(
        &mut self,
        name: &Bound<'_, PyString>,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        match self.locals.last() {
            Some(scope) => {
                let py = name.py();
                if let Some(log) = &mut self.undo {
                    log.record_dict(scope.id, scope.dict.bind(py), name, py);
                }
                scope.dict.bind(py).set_item(name, value)
            }
            None => Err(pyo3::exceptions::PyRuntimeError::new_err(
                "set_local without a local scope",
            )),
        }
    }

    /// 独立的嵌套 Struct context（INV-CTX-7：独立 frame、空 locals、无父指针）。
    ///
    /// 继承 `_index`（Index 字段在子 Struct 中可读的既有语义，与槽位/dict 权威无关）。
    /// 内层 `StructNode` 自行 `begin_frame`。
    pub fn new_struct_context(parent: &Context<'py>) -> Self {
        Self {
            fields: None,
            parent: None,
            expr_values_buf: [const { None }; MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: parent._index,
            names: None,
            locals: Vec::new(),
            field_locals: None,
            undo: None,
            next_scope_id: 1,
        }
    }

    /// 独立的嵌套 Struct context 且带 scratch sink（StructRef build 侧：内层 `needs_frame`）。
    ///
    /// 内层 `StructNode::build` 不能在 `&mut Context<'py>` 上新建 sink（`py` 与 `'py`
    /// 生命周期不可统一），由调用方在此创建；`_index` 继承语义同 [`Self::new_struct_context`]。
    pub fn new_struct_context_with_sink(parent: &Context<'_>, py: Python<'py>) -> PyResult<Self> {
        let mut ctx = Self::new_root(py)?;
        ctx._index = parent.index();
        Ok(ctx)
    }

    /// 构造只读 owned 快照（INV-CTX-3）：**新建** dict（以槽位为读源：`Some` 即存在，
    /// 值可为 `None` 对象；叠加 locals 栈自底向上、内层覆盖），再包成
    /// `types.MappingProxyType`。
    ///
    /// - 快照与 frame 再无关联：dict 是本次新建的 owned 对象，frame 不保留它，
    ///   用户可长期持有；无活 dict 写穿（INV-CTX-2）。
    /// - 只读：`ctx[k] = v` → `TypeError`（D1，经 `call_user` 归 User）；不可哈希；
    ///   `isinstance(ctx, Mapping)` 为真、`isinstance(ctx, dict)` 为假。
    /// - GC：dict/proxy 是原生 CPython 对象（自带 traverse/clear），无需自定义。
    /// - `lib.rs` 导出 `_ContextView = types.MappingProxyType` 名称别名。
    pub fn view(&self, py: Python<'_>) -> Py<PyAny> {
        let d = PyDict::new_bound(py);
        if let Some(names) = &self.names {
            for (i, name) in names.iter().enumerate() {
                if let Some(v) = self.expr_slot(i) {
                    let _ = d.set_item(name.bind(py), v.bind(py));
                }
            }
        }
        for scope in &self.locals {
            for (k, v) in scope.dict.bind(py).iter() {
                let _ = d.set_item(k, v);
            }
        }
        mapping_proxy_type(py)
            .bind(py)
            .call1((d,))
            .map(|p| p.unbind())
            .unwrap_or_else(|_| py.None())
    }

    /// 初始化 expr_values 缓冲区（清空旧槽并预分配 n 个 None 槽位）。
    ///
    /// 在 StructNode.parse/build 的 `has_expressions` 分支入口调用一次，
    /// 在遍历字段之前。槽位数 = 当前 StructNode 的字段数（**不再截断**：前
    /// [`MAX_INLINE_FIELDS`] 个内联，超出部分放进 `expr_values_overflow`）。
    ///
    /// **先清空所有旧 owned 槽位**（Drop → DECREF，包括上次使用留下的内联与
    /// overflow 槽），再把 `[0..n)` 预置为 None。后续 [`Context::set_field_at`]
    /// 按 idx 填充槽位（RW/RO 字段），WO 字段的槽位保持 None（编译期保证 GetInt
    /// 不引用 WO 字段）。
    ///
    /// 对占位 context（`fields = None`）安全：仅设置 len，不影响功能
    /// （无表达式的 Struct 不调用此方法，由编译期 `has_expressions` 标志保证）。
    ///
    /// 继承表达式环境的子 context（`inherit_expr == true`）忽略此调用：其槽位
    /// 是父环境的快照副本，长度与内容由父环境决定。
    ///
    /// # 性能
    ///
    /// n ≤ 16 时只清空栈分配的内联数组，零堆分配。
    /// n > 16 时才为超出部分分配 `expr_values_overflow`。
    #[inline]
    pub fn init_expr_values(&mut self, n: usize) {
        if self.inherit_expr {
            return;
        }
        self.init_expr_values_own(n);
    }

    /// `init_expr_values` 的实际实现（当前 context 拥有自己的表达式环境时使用）。
    #[inline]
    fn init_expr_values_own(&mut self, n: usize) {
        self.clear_expr_values();
        let overflow_len = n.saturating_sub(MAX_INLINE_FIELDS);
        if overflow_len > 0 {
            self.expr_values_overflow.resize_with(overflow_len, || None);
        }
        self.expr_values_len = n;
    }

    /// 清空所有 owned 槽位（内联 16 个 + overflow），并把 len 归 0。
    #[inline]
    fn clear_expr_values(&mut self) {
        // 只清有效范围 [0..len)：不变量保证 len 之外的槽位始终为 None（写入路径
        // 都检查 idx < len），因此无需每次清空整张 16 槽内联数组。
        let inline = self.expr_values_len.min(MAX_INLINE_FIELDS);
        for slot in &mut self.expr_values_buf[..inline] {
            *slot = None;
        }
        self.expr_values_overflow.clear();
        self.expr_values_len = 0;
    }

    /// 读取槽位（越界/未初始化/None 返回 None）。返回的 owned 槽位由 Context 保活。
    #[inline]
    fn expr_slot(&self, idx: usize) -> Option<&Py<PyAny>> {
        if idx >= self.expr_values_len {
            return None;
        }
        if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx].as_ref()
        } else {
            self.expr_values_overflow
                .get(idx - MAX_INLINE_FIELDS)
                .and_then(|slot| slot.as_ref())
        }
    }

    /// 写入 owned 强引用到槽位（idx 越界时 value 在此 drop，不 panic）。
    #[inline]
    fn write_expr_slot_owned(&mut self, idx: usize, value: Py<PyAny>) {
        if idx >= self.expr_values_len {
            return;
        }
        if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx] = Some(value);
        } else if let Some(slot) = self.expr_values_overflow.get_mut(idx - MAX_INLINE_FIELDS) {
            *slot = Some(value);
        }
    }

    /// 把 `Bound` 的 owned clone（INCREF）写入槽位；idx 越界时忽略（不 clone）。
    #[inline]
    fn write_expr_slot_bound(&mut self, idx: usize, value: &Bound<'_, PyAny>) {
        if idx < self.expr_values_len {
            self.write_expr_slot_owned(idx, value.clone().unbind());
        }
    }

    /// 按索引写入字段值（同时写 PyDict + owned expr_values 槽位）。
    ///
    /// `idx` 参数用于同步 expr_values_buf。
    /// 由 StructNode.parse/build 在每个 RW/RO 字段完成后调用。
    ///
    /// # 操作
    ///
    /// 1. `fields.set_item(name, value)` — 写入 PyDict（C API `PyDict_SetItem`，
    ///    interned key 命中 fast path，~10-15ns）
    /// 2. `expr_values[idx] = Some(value.clone().unbind())` — 写入 owned 强引用
    ///    （clone = 一次 INCREF；旧槽位 Some 被覆盖时 Drop = DECREF）
    ///
    /// # 所有权
    ///
    /// 需要 `&mut self`（写 owned 槽位）。StructNode.parse/build 中
    /// `field.node.parse(...)` 与 `ctx.set_field_at(...)` 是**顺序调用**，
    /// 不存在同时借用 ctx 的情况。
    ///
    /// 对占位 context（`fields = None`）或未初始化 expr_values（`len == 0`）
    /// 为无操作（has_expressions=false 的 Struct 不调用此方法）。
    ///
    /// # 错误
    ///
    /// `PyDict_SetItem` 失败时返回 `PyErr`（转为 `ConstructError::Generic`）。
    #[inline]
    pub fn set_field_at(
        &mut self,
        idx: usize,
        name: &Py<PyString>,
        value: &Bound<'_, PyAny>,
        py: Python<'_>,
    ) -> PyResult<()> {
        // owned 槽位是唯一权威——先写槽位（无 frame 的 placeholder 上
        // expr_values_len == 0 → no-op），再单向投影到 sink（若有）。
        // 继承表达式环境的子 context（旧语义兼容）：槽位是外层快照，本层只写 dict。
        if !self.inherit_expr {
            self.record_slot_for_undo(idx);
            self.write_expr_slot_bound(idx, value);
        }
        if self.undo.is_some() {
            if let Some(fields) = self.fields.clone() {
                self.record_sink_for_undo(&fields, name, py);
            }
        }
        if let Some(fields) = &self.fields {
            fields.set_item(name.bind(py), value)?;
        }
        Ok(())
    }

    /// 按索引写入字段值（同时写 PyDict + expr_values_buf），用 KnownHash 跳过
    /// interned key 的 hash 重算。
    ///
    /// 与 [`Context::set_field_at`] 区别：调用方提供预先缓存的 hash（如
    /// [`crate::nodes::struct_node::FieldName::cached_hash`]），用
    /// `_PyDict_SetItem_KnownHash` 替代 `PyDict_SetItem`，跳过运行期 hash 计算
    /// 与一次类型检查分支（~5-10ns/字段）。
    ///
    /// # Safety
    ///
    /// 调用方必须保证 `hash` 是 `name` 的正确 `PyObject_Hash` 返回值。
    /// interned PyString 的 hash 在其生命周期内不变（CPython 强约束）。
    ///
    /// # 适用范围
    ///
    /// 仅 StructNode.parse 的 has_expressions 路径使用（热路径）。
    /// 其他节点不在主瓶颈上，继续使用 [`Context::set_field_at`]。
    ///
    /// # 错误
    ///
    /// `_PyDict_SetItem_KnownHash` 返回 -1 时返回 `PyErr`（与 `set_field_at` 同行为）。
    #[inline]
    pub fn set_field_at_knownhash(
        &mut self,
        idx: usize,
        name: &Py<PyString>,
        value: &Bound<'_, PyAny>,
        hash: ffi::Py_hash_t,
        py: Python<'_>,
    ) -> PyResult<()> {
        // 槽位唯一权威先写，再单向投影（KnownHash 跳过 hash 重算）。
        if !self.inherit_expr {
            self.record_slot_for_undo(idx);
            self.write_expr_slot_bound(idx, value);
        }
        if self.undo.is_some() {
            if let Some(fields) = self.fields.clone() {
                self.record_sink_for_undo(&fields, name, py);
            }
        }
        if let Some(fields) = &self.fields {
            crate::instance::set_item_knownhash(py, fields, name.bind(py), value, hash)?;
        }
        Ok(())
    }

    /// 仅写入 owned 表达式槽位，不修改 PyDict（RepeatUntil Element / Index 用）。
    ///
    /// 用于 RepeatUntilNode.parse/build 在迭代时把当前元素/下标写入 Element /
    /// Index 字段槽位，终止表达式中的 `GetInt(...)` 从此槽位取值。与
    /// [`Context::set_field_at`] 不同，此方法**不写 PyDict**——确保 StructNode.parse
    /// 完成后 Element 字段在实例 `__dict__` 中的值仍是 None（语义正确：Element
    /// 字段不持有真实数据）；Index 字段的 dict 值也不被迭代下标覆盖。
    ///
    /// # 所有权
    ///
    /// 槽位是 owned `Option<Py<PyAny>>`：本方法对 `value` 做 owned clone（INCREF）
    /// 后写入。调用方随后 drop `value`、改写 dict（Adapter 回调）或覆盖原对象都
    /// 不影响槽位；循环结束后槽位仍保活最后写入的值。不再有 borrowed 指针保活
    /// 约定，也没有悬空指针风险。
    ///
    /// # 性能
    ///
    /// 一次 INCREF + 指针写入（内联槽位），零 PyDict 开销；旧槽位 Drop 时 DECREF。
    #[inline]
    pub fn set_expr_value_only(&mut self, idx: usize, value: &Bound<'_, PyAny>) {
        // idx >= expr_values_len：write_expr_slot_bound 防御性忽略（不 panic）。
        self.record_slot_for_undo(idx);
        self.write_expr_slot_bound(idx, value);
    }

    /// 仅写入 owned 表达式槽位（`&Py<PyAny>` 版本）。
    ///
    /// 与 [`Context::set_expr_value_only`] 等价，接收 `&Py<PyAny>`；通过
    /// `clone_ref(py)` 取得一份 owned 强引用写入槽位（不需要调用方维持额外引用）。
    /// RepeatUntil parse/build 的 Element / Index 写入走本方法。
    ///
    /// 槽位独立于 value / dict / 迭代 Vec 的生命周期：调用方之后 drop value 不会
    /// 让槽位悬空（这正是旧 `set_expr_value_raw` 裸指针实现的 UAF 根因，已删除）。
    #[inline]
    pub fn set_expr_value_py(&mut self, idx: usize, value: &Py<PyAny>, py: Python<'_>) {
        if idx < self.expr_values_len {
            self.record_slot_for_undo(idx);
            self.write_expr_slot_owned(idx, value.clone_ref(py));
        }
        // idx >= expr_values_len：防御性忽略（不 panic）。
    }

    /// 取走槽位的 owned 值（置 None 并返回旧值）。
    ///
    /// 仅供 RepeatUntil 在覆盖 Index 槽位前保存旧 owned 值（owned 快照），
    /// terminator 求值后用 [`Context::put_expr_value`] 恢复。不涉及裸指针。
    #[inline]
    pub(crate) fn take_expr_value(&mut self, idx: usize) -> Option<Py<PyAny>> {
        if idx >= self.expr_values_len {
            return None;
        }
        // take 本身是 mutation（槽位变 None）：事务内首次记录旧值（§3.2）。
        // record 已 take 出旧值（日志持一份、返回给调用方一份），不得二次 take。
        if let Some(old) = self.take_record_slot(idx) {
            return old;
        }
        if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx].take()
        } else {
            self.expr_values_overflow
                .get_mut(idx - MAX_INLINE_FIELDS)
                .and_then(Option::take)
        }
    }

    /// 写回槽位的 owned 值（`None` 表示清空）。
    ///
    /// 仅供 RepeatUntil 恢复 [`Context::take_expr_value`] 取走的 Index 槽位快照。
    #[inline]
    pub(crate) fn put_expr_value(&mut self, idx: usize, value: Option<Py<PyAny>>) {
        if idx >= self.expr_values_len {
            return;
        }
        if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx] = value;
        } else if let Some(slot) = self.expr_values_overflow.get_mut(idx - MAX_INLINE_FIELDS) {
            *slot = value;
        }
    }

    /// 存入字段（parse/build 每个字段完成后调用）。
    ///
    /// 对齐 Python construct `Struct._parse` 中的 `context[sc.name] = subobj`。
    ///
    /// **注意**：此方法仅写 PyDict，**不**同步 `expr_values`，是测试/bench 辅助
    /// （生产路径不使用；StructNode 用 [`Context::set_field_at`]）。由于槽位是
    /// owned 快照，改写 dict 不会制造悬空指针；表达式若读取已由 set_field_at*
    /// 写入的槽位，仍读到那个 owned 快照（与 Adapter 回调直接改 dict 同语义）。
    /// 需要表达式看到新值时必须用 [`Context::set_field_at`]。
    ///
    /// 占位 context（`fields = None`）上为无操作。
    pub fn set_field(&mut self, name: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        match &self.fields {
            Some(fields) => {
                let key = PyString::new_bound(value.py(), name);
                if let Some(log) = &mut self.undo {
                    log.record_dict(SINK_SCOPE_ID, fields, &key, value.py());
                }
                fields.set_item(name, value)
            }
            None => Ok(()),
        }
    }

    /// 读取当前层字段（表达式字段引用使用）。
    ///
    /// 返回 `None` 表示当前层无此字段。注意：此方法**不**递归查找 parent。
    /// 读取父层字段应通过 `parent()` 显式获取父 context 后调用。
    ///
    /// 占位 context（`fields = None`）始终返回 `Ok(None)`。
    pub fn get_field(&self, name: &str) -> PyResult<Option<Bound<'_, PyAny>>> {
        // 先查包装器局部命名成员（内层优先），再查投影 sink。
        if !self.locals.is_empty() || (self.fields.is_none() && self.names.is_some()) {
            // SAFETY: get_field 仅在持 GIL 的节点 parse/build 路径调用（同 tp_traverse 约定）。
            let py = unsafe { Python::assume_gil_acquired() };
            for scope in self.locals.iter().rev() {
                if let Some(v) = scope.dict.bind(py).get_item(name)? {
                    return Ok(Some(v));
                }
            }
            // 无投影 sink 的 frame（build 侧仅消费者）：按 frame 名表读 owned 槽位
            //（INV-CTX-1：槽位是唯一权威，PyDict 永远不是唯一读源）。
            if self.fields.is_none() {
                if let Some(names) = &self.names {
                    let hit = names
                        .iter()
                        .enumerate()
                        .find(|(_, n)| n.bind(py).to_str().map(|s| s == name).unwrap_or(false));
                    if let Some((i, _)) = hit {
                        if let Some(v) = self.expr_slot(i) {
                            return Ok(Some(v.bind(py).to_owned()));
                        }
                    }
                }
                return Ok(None);
            }
        }
        match &self.fields {
            Some(fields) => fields.get_item(name),
            None => Ok(None),
        }
    }

    /// 按编译期解析结果读取：`Frame(idx)` 读 owned 槽位；`Local(name)`
    /// 沿 locals 栈自顶向下取首个命中。不存在返回 `None`（防御路径，正常不可达）。
    pub fn get_resolved<'a>(
        &'a self,
        r: &crate::expr::ResolvedRef,
        py: Python<'a>,
    ) -> Option<Bound<'a, PyAny>> {
        match r {
            crate::expr::ResolvedRef::Frame(idx) => {
                self.expr_slot(*idx).map(|v| v.bind(py).to_owned())
            }
            crate::expr::ResolvedRef::Local(name) => {
                for scope in self.locals.iter().rev() {
                    if let Ok(Some(v)) = scope.dict.bind(py).get_item(name.bind(py)) {
                        return Some(v);
                    }
                }
                None
            }
        }
    }

    /// 设置当前字段的 locals 表（StructNode 每字段进入时调用；退出置 None）。
    pub fn set_field_locals(
        &mut self,
        locals: Option<std::sync::Arc<crate::compile::sites::LocalTable>>,
    ) {
        self.field_locals = locals;
    }

    /// 当前字段的 locals 表。
    pub fn field_locals(&self) -> Option<&std::sync::Arc<crate::compile::sites::LocalTable>> {
        self.field_locals.as_ref()
    }

    /// 返回父 context 的引用（若有）。
    ///
    /// 对应 Python construct 中通过 `_` 访问外层 context 的能力。
    pub fn parent(&self) -> Option<&'py Context<'py>> {
        self.parent
    }

    /// 按编译期字段索引取整数值（VM `GetInt` 指令使用）。
    ///
    /// 从 owned 槽位 `expr_values[idx]` 取对象（槽位自己持有强引用），直接调用
    /// `PyLong_AsLongLong`（~5ns），跳过 `PyDict_GetItem` hash 查找（~24ns）。
    ///
    /// 完整路径：`buf[idx]`(~1ns) → `PyLong_AsLongLong`(~5ns) = **~6ns**
    /// （跳过 PyDict hash 查找路径的 ~36ns）。
    ///
    /// # 性能关键
    ///
    /// 成功路径（expr_values 已初始化且槽位为 Some）零堆分配。
    /// 错误消息的 `String` 构造仅在错误路径触发（惰性）。
    ///
    /// # 错误
    ///
    /// - [`ConstructError::ExprContext`]：expr_values 未初始化（占位 context，
    ///   理论不发生——有表达式的 Struct 调用 init_expr_values）。
    /// - [`ConstructError::ExprFieldMissing`]：槽位为 None（WO 字段或未设置）。
    /// - [`ConstructError::ExprType`]：值无法 `PyLong_AsLongLong`（非整数类型）。
    #[inline]
    pub fn get_int_at(&self, idx: usize, _py: Python<'_>) -> Result<i64, ConstructError> {
        // 直接检查 len 而非 ok_or —— 避免在成功路径上构造错误值（含 String 堆分配）。
        if self.expr_values_len == 0 {
            return Err(ConstructError::ExprContext {
                message: "get_int_at: expr_values not initialized (placeholder context)"
                    .to_string(),
                path: String::new(),
            });
        }
        let Some(value) = self.expr_slot(idx) else {
            return Err(ConstructError::ExprFieldMissing {
                field: format!("<index {}>", idx),
                path: String::new(),
            });
        };
        // SAFETY: value 是 Context owned 槽位持有的强引用（Option<Py<PyAny>> 的
        // Some），在 &self 借用与 GIL 持有期间对象不会被释放；ptr 指向其有效
        // PyObject，调用 PyLong_AsLongLong 期间始终存活。不依赖 dict / 该 value
        // 之外的任何 owner，也不存在 borrowed 裸指针。
        // PyLong_AsLongLong 对非 PyLong 对象返回 -1 并设置 OverflowError/TypeError，
        // 我们检查返回值区分错误类型。
        let ptr = value.as_ptr();
        let v = unsafe { ffi::PyLong_AsLongLong(ptr) };
        if v == -1 {
            // 区分"值为 -1"与"转换失败"：检查 PyErr_Occurred
            // SAFETY: 持有 GIL，PyErr_Occurred 仅检查不取异常。
            let err_occurred = unsafe { ffi::PyErr_Occurred() };
            if !err_occurred.is_null() {
                unsafe { ffi::PyErr_Clear() };
                return Err(ConstructError::ExprType {
                    field: format!("<index {}>", idx),
                    expected: "integer (i64)".to_string(),
                    path: String::new(),
                });
            }
        }
        Ok(v)
    }

    /// 按编译期字段索引取原始 PyObject（ProcessXor XorPad::Expr 路径用）。
    ///
    /// 与 [`Context::get_int_at`](Self::get_int_at) 同样的快速路径，但返回
    /// 原始 PyObject 引用而非 i64。用于需要保留原对象（bytes/str/任意类型）的场景，
    /// 如 ProcessXor 的 pad 表达式 `pad_field`（pad_field 可能是 int 或 bytes）。
    ///
    /// # 性能
    ///
    /// 同 [`Context::get_int_at`](Self::get_int_at)（直接读 owned 槽位
    /// `expr_values[idx]`）。返回 owned clone 的 `Bound<'a, PyAny>`（一次 INCREF，
    /// 与槽位/dict 生命周期解耦：调用方 drop ctx 后仍可使用该 Bound）。
    ///
    /// # 错误
    ///
    /// - [`ConstructError::ExprContext`]：expr_values 未初始化。
    /// - [`ConstructError::ExprFieldMissing`]：槽位为 None。
    pub fn get_field_at<'a>(
        &'a self,
        idx: usize,
        py: Python<'a>,
    ) -> Result<Bound<'a, PyAny>, ConstructError> {
        if self.expr_values_len == 0 {
            return Err(ConstructError::ExprContext {
                message: "get_field_at: expr_values not initialized (placeholder context)"
                    .to_string(),
                path: String::new(),
            });
        }
        let Some(value) = self.expr_slot(idx) else {
            return Err(ConstructError::ExprFieldMissing {
                field: format!("<index {}>", idx),
                path: String::new(),
            });
        };
        // owned 槽位持有强引用；clone Bound 再 INCREF 一次，返回独立于 &self 的
        // owned 引用（调用方 .unbind() 后成为 Py<PyAny>，无需借用窗口）。
        Ok(value.bind(py).clone())
    }

    /// 注入一个已存在的 `PyDict` 作为 fields（借用外部 dict）。
    ///
    /// 用于 parse 路径优化：先创建实例，取其 `__dict__`，注入 context，
    /// 随后的 [`Context::set_field_at`] 直接写实例的 dict。替代
    /// [`Context::new_root`] + [`Context::take_fields`] 的"创建独立 dict 再移出"模式，
    /// 消除中间 dict 创建（节省 ~30-50ns）与 `force_setattr` 整体替换
    /// （节省 ~32-48ns）。
    ///
    /// 调用后 `self.fields = Some(dict)`。若 context 原有 fields（如
    /// [`Context::new_root`] 创建的空 dict），旧引用被 drop（引用计数 -1），
    /// 新 dict 引用接管。对 placeholder context（`fields = None`）调用时直接注入。
    ///
    /// **同时清空全部旧表达式槽位**（owned 快照属于旧 dict，不能再复用；调用方
    /// 注入后需重新 [`Context::init_expr_values`]，StructNode.parse 即如此做）。
    ///
    /// # 引用计数
    ///
    /// `dict: Bound<'py, PyDict>` 是 owned 引用（如 `PyObject_GetAttr` 返回的
    /// new reference，引用计数已 +1）。注入后由 `self.fields` 持有，Context drop
    /// 时 -1。实例同时通过 `tp_dictoffset` 持有 dict 引用，dict 不会被过早释放。
    ///
    /// # Safety
    ///
    /// 注入的 dict 必须在此 Context 存活期间保持有效。生产路径中 dict 来自实例的
    /// `__dict__`，实例存活到 parse 返回，Context 存活到调用方栈帧结束——
    /// 实例通过 `unbind()` 返回调用方，dict 因此始终有效。
    #[inline]
    pub fn inject_fields(&mut self, dict: Bound<'py, PyDict>) {
        self.fields = Some(dict);
        self.clear_expr_values();
    }

    /// 取出 fields dict 的所有权（parse 末尾将 dict 移交给实例）。
    ///
    /// 调用后 `self.fields = None`，后续访问 `fields()` 返回 `None`。
    /// 仅在 parse/build 结束、ctx 不再使用时调用。
    ///
    /// **同时清空全部 owned 表达式槽位**（Drop → DECREF）：dict 已移交调用方，
    /// 旧快照不属于任何仍有效的求值环境；清理后 get_int_at 返回 ExprContext。
    ///
    /// 用于 build 方向（has_expressions=true 时仍需要独立 dict 作为表达式存储）。
    /// parse 方向使用 [`Context::inject_fields`]（不经过此方法）。
    #[inline]
    pub fn take_fields(&mut self) -> Option<Bound<'py, PyDict>> {
        let fields = self.fields.take();
        self.clear_expr_values();
        fields
    }

    /// 借用当前层的字段字典（用于测试与调试）。
    ///
    /// 占位 context（`fields = None`）或已 [`take_fields`] 的 context 返回 `None`。
    pub fn fields(&self) -> Option<&Bound<'py, PyDict>> {
        self.fields.as_ref()
    }

    // -----------------------------------------------------------------------
    // _index（数组迭代下标）
    // -----------------------------------------------------------------------

    /// 设置当前数组迭代下标。
    ///
    /// 由 ArrayNode / GreedyRangeNode / RepeatUntilNode / PrefixedArrayNode 在
    /// 每次迭代前调用。栈字段写入，零开销。
    #[inline]
    pub fn set_index(&mut self, index: usize) {
        self._index = Some(index);
    }

    /// 清除当前数组迭代下标。
    ///
    /// 由 Array 系列节点在循环结束后调用（恢复"不在数组中"状态）。
    #[inline]
    pub fn clear_index(&mut self) {
        self._index = None;
    }

    /// 读取当前数组迭代下标。
    ///
    /// IndexNode 使用。`None` 表示不在数组迭代中。
    #[inline]
    pub fn index(&self) -> Option<usize> {
        self._index
    }

    /// 恢复 `_index` 到节点入口时的值（嵌套数组支持）。
    ///
    /// `Some(idx)` → `set_index(idx)`；`None` → `clear_index`。
    /// 嵌套数组语义：内层覆盖外层，循环结束后恢复。
    #[inline]
    pub fn restore_index(&mut self, old: Option<usize>) {
        match old {
            Some(idx) => self.set_index(idx),
            None => self.clear_index(),
        }
    }
}

// ---------------------------------------------------------------------------
// 事务与撤销日志
// ---------------------------------------------------------------------------

/// 事务提交策略（设计 §3.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxPolicy {
    /// Select：Ok → commit；`Err(StopField)` → commit 后传播（D3）；其它 Err → rollback 后传播（D2）。
    CommitOnOk,
    /// GreedyRange 迭代：Ok → commit；任何 Err（含 StopField）→ rollback。
    CommitOnOkRollbackAll,
    /// Peek：无论 Ok/Err 都 rollback（D4）；StopField 同样 rollback 后传播。
    AlwaysRollback,
}

/// [`Context::run_transaction`] 的结果。
pub struct TxResult<R> {
    pub value: Result<R, ConstructError>,
    pub committed: bool,
}

/// 去重键：槽位索引或 `(scope_id, key)`（key 以对象地址为身份：interned PyString 同名同对象）。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum UndoKey {
    Slot(usize),
    Dict(ScopeId, usize),
}

enum UndoEntry {
    /// 槽位旧值（`take` 出的 owned 值，不增引用）。
    Slot { idx: usize, old: Option<Py<PyAny>> },
    /// dict 键旧值：`dict` 为 owned clone（scope 已 Drop 时回放按 scope_id 是否活跃跳过）。
    Dict {
        scope_id: ScopeId,
        dict: Py<PyDict>,
        key: Py<PyString>,
        old: Option<Py<PyAny>>,
    },
}

/// 撤销日志（§3.2）：惰性分配——`new` 零堆分配，首次记录才分配 `entries`。
struct UndoLog {
    entries: Vec<UndoEntry>,
    seen_inline: u64,
    seen_ext: std::collections::BTreeSet<UndoKey>,
    saved_index: Option<usize>,
    /// 事务 begin 时的 `next_scope_id`：id ≥ 此值的 scope 诞生于事务内，其写入不记录。
    scope_floor: ScopeId,
}

impl UndoLog {
    #[inline]
    fn new(scope_floor: ScopeId, saved_index: Option<usize>) -> Self {
        Self {
            entries: Vec::new(),
            seen_inline: 0,
            seen_ext: std::collections::BTreeSet::new(),
            saved_index,
            scope_floor,
        }
    }

    #[inline]
    fn mark_seen(&mut self, key: UndoKey) -> bool {
        // 返回 true = 首次（需要记录）。
        match key {
            UndoKey::Slot(i) if i < 64 => {
                let bit = 1u64 << i;
                if self.seen_inline & bit != 0 {
                    return false;
                }
                self.seen_inline |= bit;
                true
            }
            other => self.seen_ext.insert(other),
        }
    }

    /// 返回 true = 首次记录（已入日志）；false = 该 idx 已记录（`old` 被丢弃）。
    #[inline]
    fn record_slot(&mut self, idx: usize, old: Option<Py<PyAny>>) -> bool {
        if self.mark_seen(UndoKey::Slot(idx)) {
            self.entries.push(UndoEntry::Slot { idx, old });
            true
        } else {
            false
        }
    }

    /// 记录 dict 键旧值；事务内诞生的 scope 不记录（§3.2 `scope_floor`）。
    #[inline]
    fn record_dict(
        &mut self,
        scope_id: ScopeId,
        dict: &Bound<'_, PyDict>,
        key: &Bound<'_, PyString>,
        py: Python<'_>,
    ) {
        // sink（scope 0）永不受 scope_floor 过滤；局部 scope 仅事务前已存在的才记录。
        if scope_id != SINK_SCOPE_ID && scope_id >= self.scope_floor {
            return;
        }
        if !self.mark_seen(UndoKey::Dict(scope_id, key.as_ptr() as usize)) {
            return;
        }
        let old: Option<Py<PyAny>> = match dict.get_item(key) {
            Ok(Some(v)) => Some(v.unbind()),
            _ => None,
        };
        self.entries.push(UndoEntry::Dict {
            scope_id,
            dict: dict.clone().unbind(),
            key: key.to_owned().unbind(),
            old,
        });
        let _ = py;
    }

    /// 内层 commit 合并进外层（§3.1）：按时间顺序追加外层尚未记录的 key（保留最早旧值）。
    fn merge_into(self, outer: &mut UndoLog) {
        for entry in self.entries {
            let key = match &entry {
                UndoEntry::Slot { idx, .. } => UndoKey::Slot(*idx),
                UndoEntry::Dict { scope_id, key, .. } => {
                    UndoKey::Dict(*scope_id, key.as_ptr() as usize)
                }
            };
            if outer.mark_seen(key) {
                outer.entries.push(entry);
            }
        }
    }

    /// 逆序回放。sink（scope 0）直接作用于 owned dict；局部 scope 仅当仍在活动栈中才回放。
    fn rollback(self, ctx: &mut Context<'_>, py: Python<'_>) {
        debug_assert!(ctx.undo.is_none());
        for entry in self.entries.into_iter().rev() {
            match entry {
                UndoEntry::Slot { idx, old } => ctx.put_expr_value(idx, old),
                UndoEntry::Dict {
                    scope_id,
                    dict,
                    key,
                    old,
                } => {
                    let dict_b = dict.bind(py);
                    let active = if scope_id == SINK_SCOPE_ID {
                        ctx.fields
                            .as_ref()
                            .map(|f| f.as_ptr() == dict_b.as_ptr())
                            .unwrap_or(false)
                    } else {
                        ctx.locals
                            .iter()
                            .any(|s| s.id == scope_id && s.dict.as_ptr() == dict_b.as_ptr())
                    };
                    if !active {
                        continue;
                    }
                    let key_b = key.bind(py);
                    match old {
                        Some(v) => {
                            let _ = dict_b.set_item(key_b, v.bind(py));
                        }
                        None => {
                            let _ = dict_b.del_item(key_b);
                        }
                    }
                }
            }
        }
        ctx._index = self.saved_index;
    }
}

impl<'py> Context<'py> {
    /// 事务内首次记录槽位旧值并 `take` 出槽位（不增引用）。
    ///
    /// 返回 `Some(old)` = 已记录且槽位已清空（调用方**不得**再 take）；`None` = 无事务 /
    /// 越界 / 该 idx 已记录（槽位保持原值）。
    #[inline]
    fn take_record_slot(&mut self, idx: usize) -> Option<Option<Py<PyAny>>> {
        let log = self.undo.as_mut()?;
        if idx >= self.expr_values_len {
            return None;
        }
        let old = if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx].take()
        } else {
            self.expr_values_overflow
                .get_mut(idx - MAX_INLINE_FIELDS)
                .and_then(Option::take)
        };
        // SAFETY: 调用方（节点 parse/build）恒持 GIL；仅用于 clone_ref。
        let py = unsafe { Python::assume_gil_acquired() };
        if log.record_slot(idx, old.as_ref().map(|v| v.clone_ref(py))) {
            Some(old)
        } else {
            // 已记录：放回槽位，调用方按常规路径处理。
            self.put_expr_value(idx, old);
            None
        }
    }

    /// 写路径用：事务内记录旧值（槽位清空，随后由写入填充）；旧值归日志所有。
    #[inline]
    fn record_slot_for_undo(&mut self, idx: usize) {
        drop(self.take_record_slot(idx));
    }

    #[inline]
    fn record_sink_for_undo(
        &mut self,
        fields: &Bound<'py, PyDict>,
        name: &Py<PyString>,
        py: Python<'_>,
    ) {
        if let Some(log) = &mut self.undo {
            log.record_dict(SINK_SCOPE_ID, fields, name.bind(py), py);
        }
    }

    /// 事务单一入口（§3.1）：take 外层日志（parked）→ 安装新日志 → `f(self)` → 按策略
    /// commit（内层日志 merge 进 parked）/ rollback（回放内层日志，parked 原样恢复）。
    ///
    /// placeholder / 无 frame：日志恒空，commit/rollback 均 no-op（成本 = 一次 take + 分支）。
    /// `StopField` 判定显式先于 category（D3）。
    pub fn run_transaction<R>(
        &mut self,
        py: Python<'_>,
        policy: TxPolicy,
        f: impl FnOnce(&mut Context<'py>) -> Result<R, ConstructError>,
    ) -> TxResult<R> {
        // 无 frame、无局部作用域、无外层日志的 context：任何 mutation 都无处可记
        // （placeholder 的 set_field_at*/set_expr_value* 为 no-op；set_local 需要 locals；
        // 嵌套 Struct 用独立 Context）→ 走零开销快路径，只在需要时恢复 `_index`。
        if !self.has_frame()
            && self.fields.is_none()
            && self.locals.is_empty()
            && self.undo.is_none()
        {
            let saved_index = self._index;
            let value = f(self);
            let committed = match &value {
                Ok(_) => !matches!(policy, TxPolicy::AlwaysRollback),
                Err(ConstructError::StopField { .. }) => matches!(policy, TxPolicy::CommitOnOk),
                Err(_) => false,
            };
            if !committed {
                self._index = saved_index;
            }
            return TxResult { value, committed };
        }
        let parked = self.undo.take();
        self.undo = Some(UndoLog::new(self.next_scope_id, self._index));
        let value = f(self);
        let log = self.undo.take().expect("transaction log installed");
        let committed = match &value {
            Ok(_) => !matches!(policy, TxPolicy::AlwaysRollback),
            Err(ConstructError::StopField { .. }) => {
                matches!(policy, TxPolicy::CommitOnOk)
            }
            Err(_) => false,
        };
        if committed {
            if let Some(mut outer) = parked {
                log.merge_into(&mut outer);
                self.undo = Some(outer);
            }
        } else {
            log.rollback(self, py);
            self.undo = parked;
        }
        TxResult { value, committed }
    }
}

/// 包装器局部作用域 guard（[`Context::push_locals`]）：Deref 到宿主 `Context`，
/// Drop 弹出最内层局部 dict。
pub struct LocalScope<'py, 'a> {
    ctx: &'a mut Context<'py>,
    _py: std::marker::PhantomData<Python<'py>>,
}

impl<'py, 'a> std::ops::Deref for LocalScope<'py, 'a> {
    type Target = Context<'py>;
    #[inline]
    fn deref(&self) -> &Context<'py> {
        self.ctx
    }
}

impl<'py, 'a> std::ops::DerefMut for LocalScope<'py, 'a> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Context<'py> {
        self.ctx
    }
}

impl<'py, 'a> Drop for LocalScope<'py, 'a> {
    fn drop(&mut self) {
        self.ctx.locals.pop();
    }
}

/// `types.MappingProxyType`（缓存的类型对象；P1 微测：对 2 字段快照 ≈52 ns，远低于
/// pyclass 分配 ≈147 ns）。
static MAPPING_PROXY_TYPE: GILOnceCell<Py<PyType>> = GILOnceCell::new();

fn mapping_proxy_type(py: Python<'_>) -> Py<PyType> {
    MAPPING_PROXY_TYPE
        .get_or_init(py, || {
            py.import_bound("types")
                .and_then(|m| m.getattr("MappingProxyType"))
                .and_then(|t| t.downcast_into::<PyType>().map_err(PyErr::from))
                .map(|t| t.unbind())
                .expect("types.MappingProxyType")
        })
        .clone_ref(py)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 在测试运行前手动初始化 Python 解释器。
    ///
    /// pyo3 在 `extension-module` feature 关闭时仍然不会自动初始化解释器
    /// （`auto-initialize` feature 未启用）。`prepare_freethreaded_python` 是幂等的，
    /// 多次调用安全。使用 `Once` 保证只在第一次 `Python::with_gil` 前调用。
    fn ensure_python_initialized() {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            pyo3::prepare_freethreaded_python();
        });
    }

    /// 在已初始化的 Python 解释器上执行闭包。
    fn with_python<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        ensure_python_initialized();
        Python::with_gil(f)
    }

    #[test]
    fn new_root_creates_empty_dict_with_no_parent() {
        with_python(|py| {
            let ctx = Context::new_root(py).expect("new_root should succeed");
            assert!(ctx.parent().is_none());
            assert_eq!(ctx.fields().expect("fields").len(), 0);
        });
    }

    #[test]
    fn placeholder_has_no_dict_and_no_parent() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            assert!(ctx.parent().is_none());
            assert!(
                ctx.fields().is_none(),
                "placeholder should not allocate PyDict"
            );
        });
    }

    #[test]
    fn placeholder_set_field_is_noop() {
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            let value = py.eval_bound("42", None, None).expect("eval 42");
            // set_field 在占位 context 上为无操作，不报错。
            ctx.set_field("count", &value).expect("set_field noop");
            assert!(ctx.get_field("count").expect("get").is_none());
        });
    }

    #[test]
    fn new_child_links_to_parent() {
        with_python(|py| {
            let root = Context::new_root(py).expect("root");
            let child = Context::new_child(&root, py).expect("child");
            assert!(child.parent().is_some());
            let parent_ref = child.parent().expect("parent should exist");
            assert_eq!(
                parent_ref.fields().expect("fields").len(),
                root.fields().expect("fields").len()
            );
        });
    }

    #[test]
    fn new_child_placeholder_has_parent_but_no_dict() {
        // new_child_placeholder 有 parent 但 fields=None（零 PyDict 分配）。
        with_python(|py| {
            let root = Context::new_root(py).expect("root");
            let child = Context::new_child_placeholder(&root);
            assert!(child.parent().is_some(), "should link to parent");
            assert!(
                child.fields().is_none(),
                "placeholder child should not allocate PyDict"
            );
        });
    }

    #[test]
    fn new_child_placeholder_parent_chain_works() {
        // 验证 new_child_placeholder 的 parent 链可用于嵌套 _ 引用。
        with_python(|py| {
            let root = Context::new_root(py).expect("root");
            let mid = Context::new_child_placeholder(&root);
            let leaf = Context::new_child_placeholder(&mid);
            assert!(leaf.parent().is_some());
            let mid_ref = leaf.parent().expect("mid");
            assert!(mid_ref.parent().is_some());
            let root_ref = mid_ref.parent().expect("root");
            assert!(root_ref.parent().is_none());
        });
    }

    #[test]
    fn inject_fields_replaces_none_with_dict() {
        // placeholder context 上 inject_fields 后 fields 可用。
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            assert!(ctx.fields().is_none());
            let dict = PyDict::new_bound(py);
            dict.set_item("k", 1i64).expect("set k");
            ctx.inject_fields(dict);
            assert!(ctx.fields().is_some());
            assert_eq!(ctx.fields().expect("fields").len(), 1);
        });
    }

    #[test]
    fn inject_fields_replaces_existing_dict() {
        // new_root context 上 inject_fields 替换旧 dict（旧 dict drop，引用 -1）。
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            // 旧 dict 有内容
            ctx.set_field("old", &42i64.into_py(py).bind(py).clone())
                .expect("set old");
            assert_eq!(ctx.fields().expect("fields").len(), 1);

            // 注入新 dict
            let new_dict = PyDict::new_bound(py);
            new_dict.set_item("new", 99i64).expect("set new");
            ctx.inject_fields(new_dict);

            // 验证旧 dict 被替换
            let fields = ctx.fields().expect("fields");
            assert_eq!(fields.len(), 1);
            assert!(fields.contains("new").expect("contains new"));
            assert!(!fields.contains("old").expect("not contains old"));
        });
    }

    #[test]
    fn inject_fields_then_set_field_at_works() {
        // inject_fields 后 set_field_at 正常工作（模拟 has_expressions=true parse 路径）。
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            let dict = PyDict::new_bound(py);
            ctx.inject_fields(dict);
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "count").unbind();
            let value = 42i64.into_py(py);
            ctx.set_field_at(0, &key, value.bind(py), py)
                .expect("set_field_at");
            // dict 已写入
            assert_eq!(ctx.fields().expect("fields").len(), 1);
            // buf 也写入（get_int_at 能读到）
            assert_eq!(ctx.get_int_at(0, py).expect("get_int_at"), 42);
        });
    }

    #[test]
    fn new_child_placeholder_then_inject_simulates_nested_parse() {
        // 模拟 StructRef 嵌套 parse：外层 new_root → child placeholder → inject 内层 dict。
        with_python(|py| {
            let root = Context::new_root(py).expect("root");
            let mut child = Context::new_child_placeholder(&root);
            assert!(child.fields().is_none());

            // 内层 parse 创建实例后 inject dict
            let inner_dict = PyDict::new_bound(py);
            inner_dict.set_item("x", 5i64).expect("set x");
            child.inject_fields(inner_dict);

            // child 现在有 dict 且 parent 链正确
            assert_eq!(child.fields().expect("fields").len(), 1);
            assert!(child.parent().is_some());
        });
    }

    #[test]
    fn set_field_stores_value() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let value = py.eval_bound("42", None, None).expect("eval 42");
            ctx.set_field("count", &value).expect("set_field");
            assert_eq!(ctx.fields().expect("fields").len(), 1);
        });
    }

    #[test]
    fn get_field_returns_stored_value() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let value = py.eval_bound("7", None, None).expect("eval 7");
            ctx.set_field("answer", &value).expect("set");
            let retrieved = ctx.get_field("answer").expect("get");
            let retrieved = retrieved.expect("field should exist");
            let n: i64 = retrieved.extract().expect("extract i64");
            assert_eq!(n, 7);
        });
    }

    #[test]
    fn get_field_returns_none_for_missing() {
        with_python(|py| {
            let ctx = Context::new_root(py).expect("root");
            let retrieved = ctx.get_field("nonexistent").expect("get");
            assert!(retrieved.is_none());
        });
    }

    #[test]
    fn set_field_overrides_existing() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let v1 = py.eval_bound("1", None, None).expect("eval 1");
            ctx.set_field("x", &v1).expect("set v1");
            let v2 = py.eval_bound("2", None, None).expect("eval 2");
            ctx.set_field("x", &v2).expect("set v2");
            assert_eq!(ctx.fields().expect("fields").len(), 1);
            let retrieved = ctx.get_field("x").expect("get").expect("exist");
            let n: i64 = retrieved.extract().expect("extract");
            assert_eq!(n, 2);
        });
    }

    #[test]
    fn multiple_fields_stored_independently() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let a = py.eval_bound("10", None, None).expect("eval");
            let b = py.eval_bound("20", None, None).expect("eval");
            let c = py.eval_bound("30", None, None).expect("eval");
            ctx.set_field("a", &a).expect("set a");
            ctx.set_field("b", &b).expect("set b");
            ctx.set_field("c", &c).expect("set c");
            assert_eq!(ctx.fields().expect("fields").len(), 3);
            let got_a: i64 = ctx
                .get_field("a")
                .expect("get")
                .expect("exist")
                .extract()
                .expect("extract");
            let got_c: i64 = ctx
                .get_field("c")
                .expect("get")
                .expect("exist")
                .extract()
                .expect("extract");
            assert_eq!(got_a, 10);
            assert_eq!(got_c, 30);
        });
    }

    #[test]
    fn child_context_is_independent_from_parent() {
        with_python(|py| {
            let mut root = Context::new_root(py).expect("root");
            let v_root = py.eval_bound("100", None, None).expect("eval");
            root.set_field("parent_only", &v_root).expect("set");

            let child = Context::new_child(&root, py).expect("child");
            let missing = child.get_field("parent_only").expect("get");
            assert!(
                missing.is_none(),
                "child should not see parent fields directly"
            );
            assert_eq!(child.fields().expect("fields").len(), 0);
            assert_eq!(root.fields().expect("fields").len(), 1);
        });
    }

    #[test]
    fn parent_chain_depth_two() {
        with_python(|py| {
            let root = Context::new_root(py).expect("root");
            let mid = Context::new_child(&root, py).expect("mid");
            let leaf = Context::new_child(&mid, py).expect("leaf");
            assert!(leaf.parent().is_some());
            let mid_ref = leaf.parent().expect("mid");
            assert!(mid_ref.parent().is_some());
            let root_ref = mid_ref.parent().expect("root");
            assert!(root_ref.parent().is_none());
        });
    }

    #[test]
    fn set_field_with_unicode_name() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let value = py.eval_bound("1", None, None).expect("eval");
            ctx.set_field("字段", &value).expect("set unicode");
            assert_eq!(ctx.fields().expect("fields").len(), 1);
            let retrieved = ctx.get_field("字段").expect("get").expect("exist");
            let n: i64 = retrieved.extract().expect("extract");
            assert_eq!(n, 1);
        });
    }

    #[test]
    fn set_field_with_empty_name() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let value = py.eval_bound("0", None, None).expect("eval");
            ctx.set_field("", &value).expect("set empty");
            assert!(ctx.get_field("").expect("get").is_some());
        });
    }

    // ======================================================================
    // init_expr_values / set_field_at / get_int_at（Vec 化 API）
    // ======================================================================

    #[test]
    fn init_expr_values_creates_null_slots() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(3);
            // 验证 expr_values 已初始化（通过 get_int_at 返回 ExprFieldMissing
            // 而非 ExprContext 来间接验证）。
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprFieldMissing { .. }) => {}
                other => panic!("expected ExprFieldMissing for null slot, got {:?}", other),
            }
        });
    }

    #[test]
    fn set_field_at_stores_value_in_dict_and_vec() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "count").unbind();
            let value = py.eval_bound("42", None, None).expect("eval 42");
            ctx.set_field_at(0, &key, &value, py).expect("set_field_at");
            // 验证 dict 写入
            assert_eq!(ctx.fields().expect("fields").len(), 1);
            // 验证 Vec 写入（通过 get_int_at）
            assert_eq!(ctx.get_int_at(0, py).expect("get_int_at"), 42);
        });
    }

    #[test]
    fn set_field_at_on_sinkless_frame_writes_slot_only() {
        // owned 槽位是唯一权威——无投影 sink（fields=None）的 frame 上
        // set_field_at 只写槽位，表达式可读到；不创建 dict。
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "x").unbind();
            let value = py.eval_bound("1", None, None).expect("eval 1");
            ctx.set_field_at(0, &key, &value, py)
                .expect("sinkless write");
            assert!(ctx.fields().is_none());
            assert_eq!(ctx.get_int_at(0, py).expect("slot readable"), 1);
        });
    }

    #[test]
    fn set_field_at_without_init_writes_dict_only() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            // 未调用 init_expr_values → expr_values = None
            let key = PyString::new_bound(py, "x").unbind();
            let value = py.eval_bound("5", None, None).expect("eval 5");
            ctx.set_field_at(0, &key, &value, py).expect("set_field_at");
            // dict 已写入
            assert_eq!(ctx.fields().expect("fields").len(), 1);
            // 但 get_int_at 返回 ExprContext（expr_values 未初始化）
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { .. }) => {}
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    #[test]
    fn set_field_at_overrides_existing() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "x").unbind();
            let v1 = py.eval_bound("1", None, None).expect("eval 1");
            ctx.set_field_at(0, &key, &v1, py).expect("set v1");
            let v2 = py.eval_bound("2", None, None).expect("eval 2");
            ctx.set_field_at(0, &key, &v2, py).expect("set v2");
            assert_eq!(ctx.fields().expect("fields").len(), 1);
            assert_eq!(ctx.get_int_at(0, py).expect("get_int_at"), 2);
        });
    }

    #[test]
    fn get_int_at_returns_correct_value() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(3);
            let values = [10i64, 20, 30];
            let names = ["a", "b", "c"];
            for (i, (&n, &v)) in names.iter().zip(values.iter()).enumerate() {
                let key = PyString::new_bound(py, n).unbind();
                let val = v.into_py(py);
                ctx.set_field_at(i, &key, val.bind(py), py).expect("set");
            }
            assert_eq!(ctx.get_int_at(0, py).expect("idx 0"), 10);
            assert_eq!(ctx.get_int_at(1, py).expect("idx 1"), 20);
            assert_eq!(ctx.get_int_at(2, py).expect("idx 2"), 30);
        });
    }

    #[test]
    fn get_int_at_negative_value() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "offset").unbind();
            let val = (-100i64).into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set");
            // 值为 -1 边界场景的特殊验证（PyLong_AsLongLong 歧义）
            assert_eq!(ctx.get_int_at(0, py).expect("get negative"), -100);
        });
    }

    #[test]
    fn get_int_at_minus_one_value() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "x").unbind();
            let val = (-1i64).into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set");
            // -1 是 PyLong_AsLongLong 的歧义值，必须正确区分"-1 合法值"与"转换失败"
            assert_eq!(ctx.get_int_at(0, py).expect("get -1"), -1);
        });
    }

    #[test]
    fn get_int_at_i64_max() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "max").unbind();
            let val = i64::MAX.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set");
            assert_eq!(ctx.get_int_at(0, py).expect("get max"), i64::MAX);
        });
    }

    #[test]
    fn get_int_at_null_slot_returns_field_missing() {
        // WO 字段的槽位保持 null → ExprFieldMissing
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(3);
            // 只写入 idx 0 和 2（跳过 idx 1，模拟 WO 字段）
            let key_a = PyString::new_bound(py, "a").unbind();
            let val_a = 1i64.into_py(py);
            ctx.set_field_at(0, &key_a, val_a.bind(py), py)
                .expect("set a");
            let key_c = PyString::new_bound(py, "c").unbind();
            let val_c = 3i64.into_py(py);
            ctx.set_field_at(2, &key_c, val_c.bind(py), py)
                .expect("set c");
            // idx 1 为 null
            let result = ctx.get_int_at(1, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprFieldMissing { field, .. }) => {
                    assert!(
                        field.contains("1"),
                        "field should contain index 1: {}",
                        field
                    );
                }
                other => panic!("expected ExprFieldMissing, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_out_of_bounds_returns_field_missing() {
        // idx 越界 → vals.get(idx) 返回 None → null → ExprFieldMissing
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "a").unbind();
            let val = 1i64.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set a");
            // idx 5 越界（vec 只有 1 个槽位）
            let result = ctx.get_int_at(5, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprFieldMissing { field, .. }) => {
                    assert!(
                        field.contains("5"),
                        "field should contain index 5: {}",
                        field
                    );
                }
                other => panic!("expected ExprFieldMissing, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_on_placeholder_returns_expr_context() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { message, .. }) => {
                    assert!(message.contains("not initialized"));
                }
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_uninitialized_returns_expr_context() {
        with_python(|py| {
            let ctx = Context::new_root(py).expect("root");
            // 未调用 init_expr_values
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { message, .. }) => {
                    assert!(message.contains("not initialized"));
                }
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_wrong_type_returns_expr_type() {
        // 存入 str 值而非 int → PyLong_AsLongLong 失败 → ExprType
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "name").unbind();
            let str_val = PyString::new_bound(py, "hello");
            ctx.set_field_at(0, &key, &str_val, py).expect("set str");
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprType { expected, .. }) => {
                    assert!(expected.contains("integer"));
                }
                other => panic!("expected ExprType, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_overflow_returns_expr_type() {
        // 存入超大整数（超出 i64 范围）→ PyLong_AsLongLong 返回 -1 + OverflowError
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "big").unbind();
            // 2**63 + 1 = 9223372036854775809，超出 i64::MAX
            let val = py
                .eval_bound("2**63 + 1", None, None)
                .expect("eval big int");
            ctx.set_field_at(0, &key, &val, py).expect("set big");
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprType { .. }) => {}
                other => panic!("expected ExprType for overflow, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // take_fields
    // ======================================================================

    #[test]
    fn take_fields_moves_dict_ownership() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let value = py.eval_bound("42", None, None).expect("eval");
            ctx.set_field("x", &value).expect("set");
            let dict = ctx.take_fields().expect("should have dict");
            assert_eq!(dict.len(), 1);
            // take 后 fields() 返回 None
            assert!(ctx.fields().is_none());
        });
    }

    #[test]
    fn take_fields_on_placeholder_returns_none() {
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            assert!(ctx.take_fields().is_none());
        });
    }

    #[test]
    fn take_fields_twice_second_returns_none() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            let _first = ctx.take_fields().expect("first take");
            assert!(ctx.take_fields().is_none(), "second take should be None");
        });
    }

    // ======================================================================
    // _index（Array 系列支持）
    // ======================================================================

    #[test]
    fn new_root_index_is_none() {
        with_python(|py| {
            let ctx = Context::new_root(py).expect("root");
            assert!(ctx.index().is_none(), "new_root should have _index=None");
        });
    }

    #[test]
    fn placeholder_index_is_none() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            assert!(ctx.index().is_none(), "placeholder should have _index=None");
        });
    }

    #[test]
    fn set_index_then_index_returns_value() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            assert!(ctx.index().is_none());
            ctx.set_index(42);
            assert_eq!(ctx.index(), Some(42));
            ctx.set_index(0);
            assert_eq!(ctx.index(), Some(0));
        });
    }

    #[test]
    fn clear_index_resets_to_none() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.set_index(5);
            assert_eq!(ctx.index(), Some(5));
            ctx.clear_index();
            assert!(ctx.index().is_none());
        });
    }

    #[test]
    fn new_child_inherits_parent_index() {
        // 子 context 继承父的 _index
        with_python(|py| {
            let mut root = Context::new_root(py).expect("root");
            root.set_index(7);
            let child = Context::new_child(&root, py).expect("child");
            assert_eq!(child.index(), Some(7), "child should inherit parent _index");
        });
    }

    #[test]
    fn new_child_placeholder_inherits_parent_index() {
        with_python(|py| {
            let mut root = Context::new_root(py).expect("root");
            root.set_index(3);
            let child = Context::new_child_placeholder(&root);
            assert_eq!(child.index(), Some(3));
        });
    }

    #[test]
    fn new_child_inherits_none_when_parent_no_index() {
        with_python(|py| {
            let root = Context::new_root(py).expect("root");
            // 父 _index = None
            let child = Context::new_child(&root, py).expect("child");
            assert!(child.index().is_none());
        });
    }

    #[test]
    fn nested_array_index_semantics() {
        // 模拟 Array 内 Array 的嵌套语义：外层 set，内层覆盖，结束后恢复
        with_python(|py| {
            let mut outer = Context::new_root(py).expect("outer");
            // 外层 i=0
            outer.set_index(0);
            assert_eq!(outer.index(), Some(0));

            // 模拟进入内层 Array：保存 old_index，内层迭代设置自己的 _index
            let old_outer = outer.index();
            let mut inner = Context::new_child(&outer, py).expect("inner");
            // 内层继承外层 Some(0)
            assert_eq!(inner.index(), Some(0));

            inner.set_index(0); // 内层 j=0
            assert_eq!(inner.index(), Some(0));
            inner.set_index(1); // 内层 j=1
            assert_eq!(inner.index(), Some(1));

            // 内层结束：恢复 old_outer（在外层操作）
            drop(inner);
            match old_outer {
                Some(idx) => outer.set_index(idx),
                None => outer.clear_index(),
            }
            // 外层 i=1
            outer.set_index(1);
            assert_eq!(outer.index(), Some(1));
        });
    }

    // ======================================================================
    // 混合 expr_values 槽位（> MAX_INLINE_FIELDS）
    // ======================================================================

    #[test]
    fn init_expr_values_beyond_inline_capacity_keeps_all_slots() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(20);
            assert_eq!(ctx.expr_values_len, 20);
            // 20 个槽位 = 16 内联 + 4 overflow。
            assert_eq!(ctx.expr_values_overflow.len(), 4);

            for idx in [0usize, 15, 16, 19] {
                let key = PyString::new_bound(py, &format!("f{}", idx)).unbind();
                let val = (idx as i64 + 100).into_py(py);
                ctx.set_field_at(idx, &key, val.bind(py), py)
                    .expect("set_field_at");
            }
            for idx in [0usize, 15, 16, 19] {
                assert_eq!(
                    ctx.get_int_at(idx, py).expect("get_int_at"),
                    idx as i64 + 100,
                    "idx {} should be readable",
                    idx
                );
            }
            // 未写入的 overflow 槽位（idx 17）是 null → ExprFieldMissing（不 panic）。
            match ctx.get_int_at(17, py) {
                Err(ConstructError::ExprFieldMissing { .. }) => {}
                other => panic!("expected ExprFieldMissing for null slot, got {:?}", other),
            }
            // 越界索引（idx 20）仍防御性返回 ExprFieldMissing。
            match ctx.get_int_at(20, py) {
                Err(ConstructError::ExprFieldMissing { .. }) => {}
                other => panic!("expected ExprFieldMissing for idx 20, got {:?}", other),
            }
        });
    }

    #[test]
    fn init_expr_values_shrink_clears_overflow_slots() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(20);
            let key0 = PyString::new_bound(py, "a").unbind();
            let val0 = 7i64.into_py(py);
            ctx.set_field_at(0, &key0, val0.bind(py), py)
                .expect("set idx 0");
            let key19 = PyString::new_bound(py, "last").unbind();
            let val19 = 9i64.into_py(py);
            ctx.set_field_at(19, &key19, val19.bind(py), py)
                .expect("set idx 19");
            assert_eq!(ctx.get_int_at(19, py).expect("idx 19 before"), 9);

            ctx.init_expr_values(3);
            assert_eq!(ctx.expr_values_len, 3);
            assert!(ctx.expr_values_overflow.is_empty());
            match ctx.get_int_at(19, py) {
                Err(ConstructError::ExprFieldMissing { .. }) => {}
                other => panic!("expected ExprFieldMissing after shrink, got {:?}", other),
            }
            // 收缩后内联槽位也重置为 null。
            match ctx.get_int_at(0, py) {
                Err(ConstructError::ExprFieldMissing { .. }) => {}
                other => panic!("expected ExprFieldMissing for idx 0, got {:?}", other),
            }
        });
    }

    #[test]
    fn owned_expr_slots_survive_local_and_dict_drop_on_overflow() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(18);
            let key = PyString::new_bound(py, "last").unbind();
            // set_field_at 写 owned clone；local + dict 释放后槽位仍应可读。
            {
                let original = 7i64.into_py(py);
                ctx.set_field_at(17, &key, original.bind(py), py)
                    .expect("set idx 17");
            }
            // 删掉 dict 中的字段值（dict 不再持有该对象）+ 触发 GC，仅槽位持有强引用。
            ctx.fields()
                .expect("fields")
                .del_item("last")
                .expect("del dict last");
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("gc");
            assert_eq!(
                ctx.get_int_at(17, py).expect("owned slot after dict del"),
                7
            );

            // overflow 槽位同样支持 owned 写入：set_expr_value_only 写 clone，
            // 临时对象 drop 后槽位仍可读（不是 borrowed 指针）。
            {
                let temp = 300i64.into_py(py);
                ctx.set_expr_value_only(17, temp.bind(py));
            }
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("gc");
            assert_eq!(ctx.get_int_at(17, py).expect("owned idx 17"), 300);

            // 写回另一个 owned 值。
            let restored = 7i64.into_py(py);
            ctx.set_expr_value_py(17, &restored, py);
            assert_eq!(ctx.get_int_at(17, py).expect("restored idx 17"), 7);
        });
    }

    // ======================================================================
    // 子 context 继承外层表达式环境（Sequence/Union/FocusedSeq）
    // ======================================================================

    #[test]
    fn new_child_inherit_expr_copies_parent_slots_and_protects_them() {
        with_python(|py| {
            let mut parent = Context::new_root(py).expect("parent");
            parent.init_expr_values(2);
            let kn = PyString::new_bound(py, "n").unbind();
            let vn = 10i64.into_py(py);
            parent
                .set_field_at(0, &kn, vn.bind(py), py)
                .expect("parent set n");
            let km = PyString::new_bound(py, "m").unbind();
            let vm = 20i64.into_py(py);
            parent
                .set_field_at(1, &km, vm.bind(py), py)
                .expect("parent set m");

            let mut child = Context::new_child_inherit_expr(&parent, py).expect("child");
            assert!(child.inherit_expr);
            assert_eq!(child.get_int_at(0, py).expect("inherited n"), 10);
            assert_eq!(child.get_int_at(1, py).expect("inherited m"), 20);

            // 子层命名字段只写 dict，不覆盖继承来的外层槽位（即使 idx 相同）。
            let kc = PyString::new_bound(py, "n").unbind();
            let vc = 99i64.into_py(py);
            child
                .set_field_at(0, &kc, vc.bind(py), py)
                .expect("child set n");
            assert_eq!(
                child
                    .get_field("n")
                    .expect("get dict n")
                    .expect("n present")
                    .extract::<i64>()
                    .expect("extract n"),
                99
            );
            assert_eq!(child.get_int_at(0, py).expect("slot still outer n"), 10);

            // 子层 init_expr_values 是 no-op：不清空/不改变继承环境。
            child.init_expr_values(5);
            assert_eq!(child.expr_values_len, 2);
            assert_eq!(child.get_int_at(1, py).expect("inherited m"), 20);

            // 子层 owned 写入只影响子副本，父环境不变（临时对象 drop 也安全）。
            {
                let temp = 77i64.into_py(py);
                child.set_expr_value_only(1, temp.bind(py));
            }
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("gc");
            assert_eq!(child.get_int_at(1, py).expect("child owned m"), 77);
            assert_eq!(parent.get_int_at(1, py).expect("parent m unchanged"), 20);
        });
    }

    #[test]
    fn new_child_inherit_expr_falls_back_to_own_env_without_parent_values() {
        with_python(|py| {
            // 父 expr_values 未初始化（直接构造节点的单测场景）→ 子层独立环境。
            let parent = Context::new_root(py).expect("parent");
            let mut child = Context::new_child_inherit_expr(&parent, py).expect("child");
            assert!(!child.inherit_expr);
            child.init_expr_values(1);
            let key = PyString::new_bound(py, "x").unbind();
            let value = 5i64.into_py(py);
            child
                .set_field_at(0, &key, value.bind(py), py)
                .expect("child set x");
            assert_eq!(child.get_int_at(0, py).expect("child own slot"), 5);
            // 父环境仍隔离（未初始化 → ExprContext）。
            match parent.get_int_at(0, py) {
                Err(ConstructError::ExprContext { .. }) => {}
                other => panic!("expected ExprContext on parent, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // owned 槽位所有权：init / inject / take 清理旧槽（refcount 直接验证）
    // ======================================================================

    #[test]
    fn init_expr_values_clears_all_old_owned_slots() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(18);
            let key = PyString::new_bound(py, "last").unbind();
            let value = 555i64.into_py(py);
            let base = value.get_refcnt(py);
            ctx.set_field_at(17, &key, value.bind(py), py)
                .expect("set overflow slot");
            // local value + dict + owned slot。
            assert_eq!(value.get_refcnt(py), base + 2);
            assert_eq!(
                ctx.expr_values_overflow[1].as_ref().map(|v| v.as_ptr()),
                Some(value.as_ptr())
            );

            // 重新 init：所有旧 owned 槽位（含 overflow）先 Drop（DECREF）。
            ctx.init_expr_values(2);
            assert_eq!(ctx.expr_values_len, 2);
            assert!(ctx.expr_values_overflow.is_empty());
            // 仅余 local value + dict 中的字段。
            assert_eq!(value.get_refcnt(py), base + 1);
            assert!(ctx.expr_values_buf.iter().all(Option::is_none));
        });
    }

    #[test]
    fn inject_and_take_clear_owned_expr_slots() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "a").unbind();
            let value = 1099511640121i64.into_py(py);
            let base = value.get_refcnt(py);
            ctx.set_field_at(0, &key, value.bind(py), py)
                .expect("set field a");
            // local value + dict + owned slot。
            assert_eq!(value.get_refcnt(py), base + 2);
            assert_eq!(ctx.get_int_at(0, py).expect("before inject"), 1099511640121);

            // inject_fields：替换 dict + 清空旧 owned 槽位 → 只余局部 value 引用。
            let new_dict = PyDict::new_bound(py);
            ctx.inject_fields(new_dict);
            assert_eq!(ctx.expr_values_len, 0);
            assert!(ctx.expr_values_overflow.is_empty());
            assert!(ctx.expr_values_buf.iter().all(Option::is_none));
            assert_eq!(
                value.get_refcnt(py),
                base,
                "inject_fields must drop old owned expr slots"
            );
            match ctx.get_int_at(0, py) {
                Err(ConstructError::ExprContext { .. }) => {}
                other => panic!("expected ExprContext after inject, got {:?}", other),
            }

            // 重新初始化并写入，然后 take_fields：槽位清空、dict 移交调用方。
            ctx.init_expr_values(1);
            ctx.set_field_at(0, &key, value.bind(py), py)
                .expect("set field a again");
            assert_eq!(value.get_refcnt(py), base + 2);
            let taken = ctx.take_fields().expect("taken dict");
            assert_eq!(ctx.expr_values_len, 0);
            assert!(ctx.expr_values_buf.iter().all(Option::is_none));
            // 只剩 local value + taken dict。
            assert_eq!(
                value.get_refcnt(py),
                base + 1,
                "take_fields must drop old owned expr slots"
            );
            drop(taken);
            assert_eq!(value.get_refcnt(py), base);
            match ctx.get_int_at(0, py) {
                Err(ConstructError::ExprContext { .. }) => {}
                other => panic!("expected ExprContext after take, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_field_at_returns_independent_owned_bound() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "a").unbind();
            let value = 123i64.into_py(py);
            ctx.set_field_at(0, &key, value.bind(py), py)
                .expect("set field a");
            let field: Py<PyAny> = ctx.get_field_at(0, py).expect("get_field_at").unbind();
            // 清空槽位：返回的引用是独立 owned 引用，仍可安全读取。
            ctx.init_expr_values(0);
            assert_eq!(field.bind(py).extract::<i64>().expect("extract"), 123);
        });
    }
}

// ---------------------------------------------------------------------------
// UndoLog / run_transaction（覆盖表）
// ---------------------------------------------------------------------------
#[cfg(test)]
mod transaction_tests {
    use super::*;
    fn with_python<R>(f: impl FnOnce(Python<'_>) -> R) -> R {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(f)
    }

    #[allow(dead_code)]
    fn _unused(_: &FrameNames) {}

    fn names(py: Python<'_>, n: usize) -> FrameNames {
        (0..n)
            .map(|i| PyString::new_bound(py, &format!("f{i}")).unbind())
            .collect::<Vec<_>>()
            .into()
    }

    fn val(py: Python<'_>, v: i64) -> Py<PyAny> {
        v.into_py(py)
    }

    fn slot(ctx: &Context<'_>, i: usize) -> Option<i64> {
        // SAFETY: 测试在 with_gil 内调用。
        ctx.get_int_at(i, unsafe { Python::assume_gil_acquired() })
            .ok()
    }

    fn frame(py: Python<'_>, n: usize) -> Context<'_> {
        let mut ctx = Context::placeholder(py);
        ctx.begin_frame_sinkless(names(py, n));
        ctx
    }

    #[test]
    fn placeholder_transaction_is_noop_and_fast_path() {
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |_| Ok::<u8, _>(1));
            assert!(tx.committed && matches!(&tx.value, Ok(1)));
            let tx = ctx.run_transaction(
                py,
                TxPolicy::AlwaysRollback,
                |_| -> Result<u8, ConstructError> {
                    Err(ConstructError::Stream {
                        message: "x".into(),
                        path: "root".into(),
                    })
                },
            );
            assert!(!tx.committed && tx.value.is_err());
            assert!(ctx.undo.is_none());
        });
    }

    #[test]
    fn slot_rollback_restores_old_and_none() {
        with_python(|py| {
            let mut ctx = frame(py, 4);
            let k0 = PyString::new_bound(py, "f0").unbind();
            ctx.set_field_at(0, &k0, val(py, 7).bind(py), py)
                .map_err(crate::error::invariant)
                .unwrap();
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                ctx.set_field_at(0, &k0, val(py, 99).bind(py), py)
                    .map_err(crate::error::invariant)?;
                ctx.set_field_at(1, &k0, val(py, 1).bind(py), py)
                    .map_err(crate::error::invariant)?;
                ctx.set_field_at(0, &k0, val(py, 100).bind(py), py)
                    .map_err(crate::error::invariant)?; // 同 key 二次：去重
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), Some(7));
            assert_eq!(slot(&ctx, 1), None);
        });
    }

    #[test]
    fn commit_keeps_writes_and_merges_into_outer() {
        with_python(|py| {
            let mut ctx = frame(py, 2);
            let k0 = PyString::new_bound(py, "f0").unbind();
            ctx.set_field_at(0, &k0, val(py, 1).bind(py), py)
                .map_err(crate::error::invariant)
                .unwrap();
            // 外层事务 → 内层 commit → 外层失败 → 回滚到最早旧值。
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                ctx.set_field_at(0, &k0, val(py, 2).bind(py), py)
                    .map_err(crate::error::invariant)?;
                let inner = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                    ctx.set_field_at(0, &k0, val(py, 3).bind(py), py)
                        .map_err(crate::error::invariant)?;
                    Ok(())
                });
                assert!(inner.committed);
                assert_eq!(slot(ctx, 0), Some(3));
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), Some(1));
        });
    }

    #[test]
    fn three_level_nested_same_slot_rolls_back_to_outermost() {
        with_python(|py| {
            let mut ctx = frame(py, 1);
            let k0 = PyString::new_bound(py, "f0").unbind();
            ctx.set_field_at(0, &k0, val(py, 1).bind(py), py)
                .map_err(crate::error::invariant)
                .unwrap();
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                ctx.set_field_at(0, &k0, val(py, 2).bind(py), py)
                    .map_err(crate::error::invariant)?;
                let mid = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                    ctx.set_field_at(0, &k0, val(py, 3).bind(py), py)
                        .map_err(crate::error::invariant)?;
                    let inner = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                        ctx.set_field_at(0, &k0, val(py, 4).bind(py), py)
                            .map_err(crate::error::invariant)?;
                        Ok(())
                    });
                    assert!(inner.committed);
                    Ok(())
                });
                assert!(mid.committed);
                assert_eq!(slot(ctx, 0), Some(4));
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), Some(1));
        });
    }

    #[test]
    fn overflow_slots_roll_back_t10_t10b() {
        with_python(|py| {
            let mut ctx = frame(py, 70);
            let keys: Vec<Py<PyString>> = (0..70)
                .map(|i| PyString::new_bound(py, &format!("f{i}")).unbind())
                .collect();
            for &i in &[17usize, 65] {
                ctx.set_field_at(i, &keys[i], val(py, 1).bind(py), py)
                    .map_err(crate::error::invariant)
                    .unwrap();
            }
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                for &i in &[17usize, 65] {
                    ctx.set_field_at(i, &keys[i], val(py, 9).bind(py), py)
                        .map_err(crate::error::invariant)?;
                }
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 17), Some(1));
            assert_eq!(slot(&ctx, 65), Some(1)); // 位图外 → BTreeSet 路径
        });
    }

    #[test]
    fn take_put_expr_value_recorded() {
        with_python(|py| {
            let mut ctx = frame(py, 2);
            let v = val(py, 5);
            ctx.set_expr_value_py(0, &v, py);
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                let old = ctx.take_expr_value(0);
                ctx.put_expr_value(0, Some(val(py, 6)));
                let _ = old;
                ctx.set_expr_value_only(1, val(py, 7).bind(py));
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), Some(5));
            assert_eq!(slot(&ctx, 1), None);
        });
    }

    #[test]
    fn preexisting_scope_recorded_once_in_tx_scopes_not_recorded_t7b_t7c() {
        with_python(|py| {
            let a = PyString::new_bound(py, "a").unbind();
            let b = PyString::new_bound(py, "b").unbind();
            // 事务前已存在且活跃的 S0（直接压栈，避免 guard 借用冲突）。
            let mut ctx = frame(py, 1);
            ctx.locals.push(LocalScopeEntry {
                id: 7,
                dict: PyDict::new_bound(py).unbind(),
            });
            ctx.next_scope_id = 8;
            ctx.set_local(a.bind(py), val(py, 1).bind(py)).unwrap(); // S0["a"] = old
            let tx = ctx.run_transaction(py, TxPolicy::AlwaysRollback, |ctx| {
                ctx.set_local(a.bind(py), val(py, 4).bind(py)).unwrap(); // S0 首次记录（old）
                {
                    let mut s1 = ctx.push_locals(py).unwrap(); // 事务内新生（id 8 ≥ floor）
                    s1.set_local(b.bind(py), val(py, 2).bind(py)).unwrap();
                }
                {
                    let mut s2 = ctx.push_locals(py).unwrap(); // 同 level 的 S2（id 9）
                    s2.set_local(b.bind(py), val(py, 3).bind(py)).unwrap();
                }
                ctx.set_local(a.bind(py), val(py, 5).bind(py)).unwrap(); // 同 key 去重
                Ok(())
            });
            assert!(!tx.committed);
            let got = ctx
                .get_field("a")
                .unwrap()
                .unwrap()
                .extract::<i64>()
                .unwrap();
            assert_eq!(got, 1); // 恢复为最早旧值
            assert!(ctx.get_field("b").unwrap().is_none()); // S1/S2 已随 guard 释放
            assert_eq!(ctx.locals.len(), 1); // S0 仍在
            ctx.locals.pop();
        });
    }

    #[test]
    fn tx_only_new_scopes_zero_entries_t7c() {
        with_python(|py| {
            let a = PyString::new_bound(py, "a").unbind();
            let mut ctx = frame(py, 1);
            let tx = ctx.run_transaction(py, TxPolicy::AlwaysRollback, |ctx| {
                let mut s1 = ctx.push_locals(py).unwrap();
                s1.set_local(a.bind(py), val(py, 2).bind(py)).unwrap();
                drop(s1);
                Ok(())
            });
            assert!(!tx.committed);
            assert!(ctx.locals.is_empty());
            assert!(ctx.get_field("a").unwrap().is_none());
        });
    }

    #[test]
    fn index_restored_on_rollback_t24() {
        with_python(|py| {
            let mut ctx = frame(py, 1);
            ctx.set_index(3);
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                ctx.set_index(9);
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(ctx.index(), Some(3));
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                ctx.set_index(11);
                Ok(())
            });
            assert!(tx.committed);
            assert_eq!(ctx.index(), Some(11));
        });
    }

    #[test]
    fn stopfield_policy_matrix() {
        with_python(|py| {
            let stop = || ConstructError::StopField {
                path: "root".into(),
            };
            for (policy, expect_commit) in [
                (TxPolicy::CommitOnOk, true),
                (TxPolicy::CommitOnOkRollbackAll, false),
                (TxPolicy::AlwaysRollback, false),
            ] {
                let mut ctx = frame(py, 1);
                let k0 = PyString::new_bound(py, "f0").unbind();
                let tx = ctx.run_transaction(py, policy, |ctx| {
                    ctx.set_field_at(0, &k0, val(py, 1).bind(py), py)
                        .map_err(crate::error::invariant)?;
                    Err::<(), _>(stop())
                });
                assert_eq!(tx.committed, expect_commit);
                assert_eq!(slot(&ctx, 0), if expect_commit { Some(1) } else { None });
            }
            // AlwaysRollback：Ok 也回滚（D4）。
            let mut ctx = frame(py, 1);
            let k0 = PyString::new_bound(py, "f0").unbind();
            let tx = ctx.run_transaction(py, TxPolicy::AlwaysRollback, |ctx| {
                ctx.set_field_at(0, &k0, val(py, 1).bind(py), py)
                    .map_err(crate::error::invariant)?;
                Ok(())
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), None);
        });
    }

    #[test]
    fn take_expr_value_in_transaction_returns_old_and_commit_keeps_new() {
        with_python(|py| {
            let mut ctx = frame(py, 2);
            ctx.set_expr_value_py(0, &val(py, 5), py);
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                let old = ctx.take_expr_value(0);
                assert_eq!(
                    old.as_ref().and_then(|v| v.bind(py).extract::<i64>().ok()),
                    Some(5)
                );
                ctx.put_expr_value(0, Some(val(py, 6)));
                assert_eq!(slot(ctx, 0), Some(6));
                Ok(())
            });
            assert!(tx.committed);
            assert_eq!(slot(&ctx, 0), Some(6)); // 提交后槽位为新值（不再丢失）
        });
    }

    #[test]
    fn take_expr_value_in_transaction_rollback_restores_old() {
        with_python(|py| {
            let mut ctx = frame(py, 2);
            ctx.set_expr_value_py(0, &val(py, 5), py);
            let tx = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                let _old = ctx.take_expr_value(0);
                ctx.put_expr_value(0, Some(val(py, 6)));
                Err::<(), _>(ConstructError::Stream {
                    message: "x".into(),
                    path: "root".into(),
                })
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), Some(5));
        });
    }

    #[test]
    fn sink_writes_roll_back_with_begin_frame_sink() {
        with_python(|py| {
            // 带 sink 的 frame：set_field_at / set_field 的 sink 写入必须进日志并回滚。
            let sink = PyDict::new_bound(py);
            let mut ctx = Context::placeholder(py);
            ctx.begin_frame(names(py, 2), sink.clone());
            let k0 = PyString::new_bound(py, "f0").unbind();
            ctx.set_field_at(0, &k0, val(py, 1).bind(py), py).unwrap();
            assert_eq!(
                sink.get_item("f0")
                    .unwrap()
                    .unwrap()
                    .extract::<i64>()
                    .unwrap(),
                1
            );
            let tx = ctx.run_transaction(py, TxPolicy::AlwaysRollback, |ctx| {
                ctx.set_field_at(0, &k0, val(py, 9).bind(py), py)
                    .map_err(crate::error::invariant)?;
                ctx.set_field("f1", val(py, 8).bind(py))
                    .map_err(crate::error::invariant)?;
                Ok(())
            });
            assert!(!tx.committed);
            assert_eq!(slot(&ctx, 0), Some(1));
            assert_eq!(
                sink.get_item("f0")
                    .unwrap()
                    .unwrap()
                    .extract::<i64>()
                    .unwrap(),
                1
            );
            assert!(sink.get_item("f1").unwrap().is_none()); // 事务前不存在的键被删除
        });
    }

    #[test]
    fn new_root_without_frame_rolls_back_sink_writes() {
        with_python(|py| {
            // Context::new_root：fields=Some 但未 begin_frame（expr_values_len=0）→ 不得走快路径。
            let mut ctx = Context::new_root(py).unwrap();
            ctx.set_field("a", val(py, 1).bind(py)).unwrap();
            let tx = ctx.run_transaction(py, TxPolicy::AlwaysRollback, |ctx| {
                ctx.set_field("a", val(py, 2).bind(py))
                    .map_err(crate::error::invariant)?;
                ctx.set_field("b", val(py, 3).bind(py))
                    .map_err(crate::error::invariant)?;
                Ok(())
            });
            assert!(!tx.committed);
            let f = ctx.fields().unwrap();
            assert_eq!(
                f.get_item("a").unwrap().unwrap().extract::<i64>().unwrap(),
                1
            );
            assert!(f.get_item("b").unwrap().is_none());
        });
    }

    #[test]
    #[should_panic(expected = "inside a transaction")]
    #[cfg(debug_assertions)]
    fn begin_frame_inside_transaction_is_forbidden() {
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            let _ = ctx.run_transaction(py, TxPolicy::CommitOnOk, |ctx| {
                ctx.begin_frame_sinkless(names(py, 1));
                Ok::<(), _>(())
            });
        });
    }
}
