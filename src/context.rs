//! 解析/构建上下文。
//!
//! ## 用途
//!
//! `Context` 用于：
//! - 字段间引用（如 `Bytes(length)` 中 `length` 引用前序字段）。
//! - 嵌套层传递（Python construct 的 `_` 指向外层 context）。
//!
//! ## Vec 化优化
//!
//! `expr_values_buf` 按编译期字段索引存储 borrowed PyObject 指针，供 GetInt 快速访问
//! （跳过 PyDict hash 查找）。GetInt 从 ~36ns 降至 ~6ns。
//!
//! 槽位采用**混合存储**：前 [`MAX_INLINE_FIELDS`] 个（16 个）放在栈分配的内联数组
//! `expr_values_buf`（热路径快，避免每次 parse/build 的堆分配开销，Windows 上小对象
//! malloc ~30-50ns）；字段索引 >= 16 时，多出的槽位放进按需分配的
//! `expr_values_overflow: Vec<*mut PyObject>`。字段数不再被静默截断。
//!
//! `expr_values_len == 0` 表示未初始化（无表达式的 Struct 或 placeholder），
//! 仅 `has_expressions=true` 的 Struct 通过 [`Context::init_expr_values`] 初始化。

use crate::error::ConstructError;
use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString};
/// 内联 expr_values 缓冲区的槽位数（快路径）。
///
/// 典型 Struct 有 2-8 个字段，16 覆盖绝大多数场景。索引 < 此值的槽位位于
/// 栈上内联数组（零堆分配）；字段索引 >= 此值（字段数 > 16）时改用
/// `expr_values_overflow` 动态槽位，不再截断（旧实现静默丢弃超出的字段）。
const MAX_INLINE_FIELDS: usize = 16;

/// 解析/构建上下文。Rust 内部持有 Python dict 引用（按需创建）。
///
/// 字段值存入 `PyDict`（C API `PyDict_SetItem`），同时按编译期字段索引
/// 在 `expr_values_buf` 中缓存 borrowed 指针，供 GetInt 快速访问（跳过 hash 查找）。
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

    /// 按编译期字段索引存储的 borrowed PyObject 指针，供 GetInt 快速访问。
    ///
    /// 索引 `< MAX_INLINE_FIELDS` 的槽位：栈分配的内联数组（零堆分配）。
    /// 索引 `>= MAX_INLINE_FIELDS` 的槽位：`expr_values_overflow`。
    /// 有效范围为 `[0..expr_values_len)`；`expr_values_len == 0` 表示未初始化。
    ///
    /// 每个槽位：
    /// - 非 null：通常指向 `fields` PyDict 中对应字段的值对象（borrowed，不 incref）；
    ///   RepeatUntil 迭代窗口内，Element / Index 槽位会被临时改写为当前元素 /
    ///   当前下标的 borrowed 指针（见 [`Context::set_expr_value_only`]）
    /// - null：WO 字段（不写入值）或未设置的字段
    ///
    /// GetInt(idx) 直接读 `buf[idx]` → `PyLong_AsLongLong`，跳过 PyDict hash 查找。
    ///
    /// # Safety（不变量）
    ///
    /// 1. 常规写入：仅 [`Context::set_field_at`] / [`Context::set_field_at_knownhash`]
    ///    在写 dict 的同时写槽位；对象由 `fields` dict 的强引用保活。
    /// 2. 借用写入：仅 [`Context::set_expr_value_only`] / [`Context::set_expr_value_py`] /
    ///    [`Context::set_expr_value_raw`] 在 **不写 dict、不 incref** 的情况下覆盖槽位。
    ///    调用方必须持有被借用对象的强引用，保证它在槽位被读取期间存活（见各方法
    ///    的 `# Safety`）：RepeatUntil 的 Element 槽位由迭代中的 `elems` Vec（parse）
    ///    或 `items` Vec（build）保活；Index 槽位由 `IndexFieldSyncGuard` 持有的
    ///    临时下标 PyLong 保活到 `eval_terminator` 返回，随后 guard 的 `restore`
    ///    把槽位写回 fields dict 保活的旧指针。
    /// 3. 槽位仅在 [`Context::get_int_at`] / [`Context::get_field_at`] 中解引用。
    ///    解引用时 ptr 必须指向有效对象：owner 的强引用仍存活，或槽位已恢复为
    ///    fields dict 保活的值。owner 释放后残留的 borrowed 指针不得再被读取（UB）。
    /// 4. PyDict resize 时不移动值对象（PyObject 在堆上，dict 内部数组重分配
    ///    不影响已存入值的对象指针）。
    expr_values_buf: [*mut ffi::PyObject; MAX_INLINE_FIELDS],

    /// 字段索引 `>= MAX_INLINE_FIELDS` 的动态槽位（索引 = `idx - MAX_INLINE_FIELDS`）。
    ///
    /// 仅当当前 Struct 字段数 > 16 时由 [`Context::init_expr_values`] 分配；
    /// ≤16 字段时 Vec 为空（零堆分配）。槽位语义与 `expr_values_buf` 完全一致。
    expr_values_overflow: Vec<*mut ffi::PyObject>,

    /// `expr_values` 中有效槽位的数量（= 字段数，不再截断）。
    ///
    /// `0` 表示未初始化（placeholder 或未调用 `init_expr_values`）。
    /// `> 0` 表示已初始化，索引 `[0..len)` 的槽位有效（内联 + overflow）。
    expr_values_len: usize,

    /// 是否继承父 context 的表达式环境（Sequence/Union/FocusedSeq 的 inline 子节点）。
    ///
    /// 这些包装器内部的表达式按**外层 Struct 字段索引**编译（见
    /// `_compile_expressions` 的递归收集），因此其 child context 在父 `expr_values`
    /// 已初始化时通过 [`Context::new_child_inherit_expr`] 复制一份父槽位快照作为
    /// 求值环境：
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
}

// SAFETY note: Context 包含 raw pointer (`expr_values_buf` 中的 `*mut ffi::PyObject`)，
// 这不会影响线程安全——指针指向 fields PyDict 中的值对象，在 GIL 保护下单线程访问。
// Context 本身因持有 `Bound<PyDict>` 而不可跨线程发送（pyo3 保证）。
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
            expr_values_buf: [std::ptr::null_mut(); MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: None,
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
            expr_values_buf: [std::ptr::null_mut(); MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: None,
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
            expr_values_buf: [std::ptr::null_mut(); MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: parent._index,
        })
    }

    /// 创建嵌套 context，并**继承**父 context 的 expr_values 环境（槽位快照副本）。
    ///
    /// 用于 Sequence / Union / FocusedSeq：这些包装器内部的子节点表达式在编译期
    /// 按外层 Struct 的字段索引编译（`_compile_expressions` 递归收集到宿主字段），
    /// 运行期必须在外层字段槽位上求值。若子 context 另起一套
    /// `init_expr_values(fields.len())`，就会读不到外层字段（ExprFieldMissing）
    /// 或读到错位下标。
    ///
    /// 语义：
    /// - 父 `expr_values` 已初始化（`len > 0`）→ 子 context 复制父槽位指针（borrowed，
    ///   值对象由父 fields dict / 迭代 owner 在子生命周期内保活）并置
    ///   `inherit_expr = true`：`init_expr_values` 不再重置、`set_field_at*` 只写
    ///   子 dict 不覆盖槽位；RepeatUntil 等借用写入只修改子副本。
    /// - 父 `expr_values` 未初始化（`len == 0`，如直接构造节点的单测）→ 等价于
    ///   [`Context::new_child`]：子 context 自行 `init_expr_values(fields.len())`
    ///   并在 `set_field_at` 时写槽位（既有行为不变）。
    pub fn new_child_inherit_expr(parent: &'py Context<'py>, py: Python<'py>) -> PyResult<Self> {
        let mut child = Self::new_child(parent, py)?;
        let n = parent.expr_values_len;
        if n > 0 {
            child.init_expr_values_own(n);
            for idx in 0..n {
                let ptr = parent.expr_slot(idx);
                child.write_expr_slot(idx, ptr);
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
            expr_values_buf: [std::ptr::null_mut(); MAX_INLINE_FIELDS],
            expr_values_overflow: Vec::new(),
            expr_values_len: 0,
            inherit_expr: false,
            _index: parent._index,
        }
    }

    /// 初始化 expr_values 缓冲区（预分配 n 个 null 槽位）。
    ///
    /// 在 StructNode.parse/build 的 `has_expressions` 分支入口调用一次，
    /// 在遍历字段之前。槽位数 = 当前 StructNode 的字段数（**不再截断**：前
    /// [`MAX_INLINE_FIELDS`] 个内联，超出部分放进 `expr_values_overflow`）。
    ///
    /// 后续 [`Context::set_field_at`] 按 idx 填充槽位（RW/RO 字段），
    /// WO 字段的槽位保持 null（编译期保证 GetInt 不引用 WO 字段）。
    ///
    /// 对占位 context（`fields = None`）安全：仅设置 len，不影响功能
    /// （无表达式的 Struct 不调用此方法，由编译期 `has_expressions` 标志保证）。
    ///
    /// 继承表达式环境的子 context（`inherit_expr == true`）忽略此调用：其槽位
    /// 是父环境的快照副本，长度与内容由父环境决定。
    ///
    /// # 性能
    ///
    /// n ≤ 16 时只填充栈分配的内联数组，零堆分配（典型 n=2-4，~2-4ns）。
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
        let inline = n.min(MAX_INLINE_FIELDS);
        self.expr_values_buf[..inline].fill(std::ptr::null_mut());
        let overflow_len = n.saturating_sub(MAX_INLINE_FIELDS);
        self.expr_values_overflow.clear();
        if overflow_len > 0 {
            self.expr_values_overflow
                .resize(overflow_len, std::ptr::null_mut());
        }
        self.expr_values_len = n;
    }

    /// 读取槽位的原始 borrowed 指针（越界/未初始化返回 null，不 deref、不 incref）。
    #[inline]
    fn expr_slot(&self, idx: usize) -> *mut ffi::PyObject {
        if idx >= self.expr_values_len {
            return std::ptr::null_mut();
        }
        if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx]
        } else {
            self.expr_values_overflow
                .get(idx - MAX_INLINE_FIELDS)
                .copied()
                .unwrap_or(std::ptr::null_mut())
        }
    }

    /// 写入槽位的原始 borrowed 指针（idx 越界时防御性忽略，不 panic）。
    #[inline]
    fn write_expr_slot(&mut self, idx: usize, ptr: *mut ffi::PyObject) {
        if idx >= self.expr_values_len {
            return;
        }
        if idx < MAX_INLINE_FIELDS {
            self.expr_values_buf[idx] = ptr;
        } else if let Some(slot) = self.expr_values_overflow.get_mut(idx - MAX_INLINE_FIELDS) {
            *slot = ptr;
        }
    }

    /// 按索引写入字段值（同时写 PyDict + expr_values_buf）。
    ///
    /// `idx` 参数用于同步 expr_values_buf。
    /// 由 StructNode.parse/build 在每个 RW/RO 字段完成后调用。
    ///
    /// # 操作
    ///
    /// 1. `fields.set_item(name, value)` — 写入 PyDict（C API `PyDict_SetItem`，
    ///    interned key 命中 fast path，~10-15ns）
    /// 2. `expr_values_buf[idx] = value.as_ptr()` — 写入 borrowed 指针（~1ns，不 incref）
    ///
    /// # 借用
    ///
    /// 需要 `&mut self`（写 expr_values_buf）。StructNode.parse/build 中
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
        if let Some(fields) = &self.fields {
            fields.set_item(name.bind(py), value)?;
            // 同步 borrowed 指针到 expr_values_buf（不 incref，依赖 dict 持有引用）。
            // 继承表达式环境的子 context（Sequence/Union/FocusedSeq）：槽位是外层
            // Struct 的字段快照，本层命名字段只写 dict，不覆盖外层槽位。
            if !self.inherit_expr {
                self.write_expr_slot(idx, value.as_ptr());
            }
            // idx >= expr_values_len：防御性忽略（不 panic）。
        }
        // 占位 context（fields = None）：无操作。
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
        if let Some(fields) = &self.fields {
            // 用 KnownHash 跳过运行期 hash 重算。
            crate::instance::set_item_knownhash(py, fields, name.bind(py), value, hash)?;
            // 同步 borrowed 指针到 expr_values_buf（与 set_field_at 一致）。
            if !self.inherit_expr {
                self.write_expr_slot(idx, value.as_ptr());
            }
        }
        // 占位 context（fields = None）：无操作。
        Ok(())
    }

    /// 仅写入 `expr_values_buf`，不修改 PyDict（RepeatUntil Element 字段借用）。
    ///
    /// 用于 RepeatUntilNode.parse/build 在迭代时把当前元素借用为 Element 字段
    /// 槽位，终止表达式中的 `GetInt(element_field_idx)` 会从此槽位取值。
    /// 与 [`Context::set_field_at`] 不同，此方法**不写 PyDict**——确保
    /// StructNode.parse 完成后，Element 字段在实例 `__dict__` 中的值仍是
    /// StructNode 在处理 e 字段时写入的 None（语义正确：Element 字段不持有
    /// 真实数据）。
    ///
    /// # Safety（borrowed 指针的所有权）
    ///
    /// `value.as_ptr()` 写入 `expr_values_buf[idx]`（borrowed 指针，**不 incref**，
    /// 不写 PyDict）。本方法返回后 `Bound` 可能被 drop，但槽位不会自动清空：
    /// 调用方必须保证 value 指向的对象至少存活到本次读取结束，并在读取完成后
    /// 恢复槽位原指针（或保证之后不再读取该槽位）。
    ///
    /// RepeatUntilNode 生产路径：
    /// - Element 槽位（`set_expr_value_raw` / `set_expr_value_py`）：value 是迭代
    ///   elem，由 `elems` Vec（parse）或 `items` Vec（build）保活，生命周期覆盖
    ///   terminator 求值；GIL 持有期间无并发释放。
    /// - Index 槽位（`RepeatUntilNode::sync_index_fields`）：value 是
    ///   `i.into_py(py)` 产生的临时 PyLong（`i > 256` 时不在小整数缓存中）。
    ///   所有权由 `IndexFieldSyncGuard` 持有到 `eval_terminator` 返回，随后 guard
    ///   调用 `restore` 把槽位恢复为同步前 fields dict 保活的指针，再释放临时对象。
    ///   若在求值前 drop 临时对象，`get_int_at` 会解引用悬空指针（UB）。
    ///
    /// # 性能
    ///
    /// ~1-2ns（直接指针写入栈分配内联数组），零 PyDict 开销。
    #[inline]
    pub fn set_expr_value_only(&mut self, idx: usize, value: &Bound<'_, PyAny>) {
        // idx >= expr_values_len：write_expr_slot 防御性忽略（不 panic）。
        self.write_expr_slot(idx, value.as_ptr());
    }

    /// 仅写入 `expr_values_buf`（raw ptr 版本，避免 RepeatUntil 热路径 clone_ref）。
    ///
    /// 与 [`Context::set_expr_value_only`] 等价，但接收 `&Py<PyAny>` 而非
    /// `&Bound<'_, PyAny>`，使调用方能直接传 `elems.last()`（borrow from Vec）
    /// 或 `&elem`（仍 owned 的本地变量），无需 clone_ref 维持 Bound 生命周期。
    ///
    /// # 性能动机
    ///
    /// `&Py<PyAny>` 版本需要维持 `&Py<PyAny>` 引用的生命周期到 `eval_terminator`
    /// 调用结束。`set_expr_value_only(elem.bind(py))` 用法中 `elem` 在 push 后必须
    /// 存活到 set_expr_value_only 调用，需要 `elems.push(elem.clone_ref(py))`
    /// 维持两份引用（vec 一份 + 本地一份）。clone_ref+drop 各一次 Py_INCREF/
    /// DECREMENT C 调用（~5-10ns/iter），N=10 时累积 50-100ns。
    ///
    /// 改用本方法后，parse 路径可：
    /// ```ignore
    /// let elem = inner.parse(...)?;
    /// let elem_ptr = elem.as_ptr();
    /// if !discard { elems.push(elem); }  // move
    /// ctx.set_expr_value_py(self.element_field_idx, ...);
    /// ```
    /// 零 incref/decref。
    ///
    /// # Safety（borrowed 指针的所有权）
    ///
    /// 同 [`Context::set_expr_value_only`]：本方法不 incref，只写裸指针；
    /// `value` 的强引用必须存活到槽位被读取结束。RepeatUntil build 路径由
    /// `items` Vec 持有元素到 `eval_terminator` 返回；提前 drop value 后再读
    /// 槽位即悬空指针 UB。
    #[inline]
    pub fn set_expr_value_py(&mut self, idx: usize, value: &Py<PyAny>) {
        // SAFETY: value.as_ptr() 返回 underlying PyObject 指针，
        // 由 value（&Py<PyAny>）保证存活。idx 越界由 write_expr_slot 忽略。
        self.write_expr_slot(idx, value.as_ptr());
    }

    /// 仅写入 `expr_values_buf`（raw `*mut PyObject` 版本，RepeatUntil 热路径专用）。
    ///
    /// 与 [`Context::set_expr_value_py`] 等价但接收裸指针，使 RepeatUntil parse
    /// 能在 `elems.push(elem)` 之前先取出 elem 的稳定堆地址，再决定 move/丢弃 elem，
    /// 避开"两份引用需 clone_ref"或"两份代码分支"两种低效模式。
    ///
    /// # 性能动机
    ///
    /// `&Py<PyAny>` 版本需要维持 `&Py<PyAny>` 引用的生命周期到 `eval_terminator`
    /// 调用结束。在 `if !discard { elems.push(elem); ... } else { ... }` 分支结构中，
    /// 两份代码需重复 set_expr_value_py + sync_index_fields + eval_terminator。
    /// raw ptr 版本允许：
    /// ```ignore
    /// let elem = inner.parse(...)?;
    /// let elem_ptr = elem.as_ptr();  // 稳定堆地址
    /// if !discard { elems.push(elem); }  // move or drop
    /// ctx.set_expr_value_raw(self.element_field_idx, elem_ptr);
    /// // 共享 sync_index_fields + eval_terminator 代码
    /// ```
    /// 单一代码路径，分支预测友好，零 clone_ref。
    ///
    /// # Safety
    ///
    /// 调用方必须保证 `ptr` 指向一个有效 PyObject，且该对象在槽位被读取期间
    /// 保持有效（不被释放）。读取方是 `get_int_at` / `get_field_at`。若 owner
    /// 释放后还有代码会读取该槽位，调用方必须先恢复原指针（或再次写入有效指针）。
    ///
    /// 生产路径安全性：RepeatUntilNode.parse 中 `ptr` 来自 `elem.as_ptr()`，
    /// - 非 discard 路径：elem 已被 move 到 Vec，PyObject 由 Vec 持有，存活到 Vec 释放
    /// - discard 路径：elem 仍 owned，在迭代作用域结束（eval_terminator 之后）drop
    ///
    /// 两种路径下 ptr 在 set_expr_value_raw + eval_terminator 期间都有效。
    /// 本方法也用于 `IndexFieldSyncGuard::restore` 写回同步前由 fields dict
    /// 保活的 Index 槽位指针（临时下标本身由 guard 持有到 restore 前）。
    #[inline]
    pub(crate) fn set_expr_value_raw(&mut self, idx: usize, ptr: *mut ffi::PyObject) {
        // idx >= expr_values_len：write_expr_slot 防御性忽略（不 panic）。
        self.write_expr_slot(idx, ptr);
    }

    /// 读取 `expr_values_buf[idx]` 的原始 borrowed 指针（不 deref、不 incref）。
    ///
    /// 供 RepeatUntil 在借用写入前保存 Index 字段槽位的原指针，并在
    /// terminator 求值后通过 [`Context::set_expr_value_raw`] 恢复。原指针通常
    /// 指向 fields dict 中保活的字段值对象。越界或未初始化时返回 null。
    #[inline]
    pub(crate) fn expr_value_ptr(&self, idx: usize) -> *mut ffi::PyObject {
        self.expr_slot(idx)
    }

    /// 存入字段（parse/build 每个字段完成后调用）。
    ///
    /// 对齐 Python construct `Struct._parse` 中的 `context[sc.name] = subobj`。
    ///
    /// **注意**：此方法仅写 PyDict，**不**同步 `expr_values`。仅用于测试或
    /// has_expressions=false 的路径。若在已调用 [`Context::init_expr_values`]
    /// 的 context 上用此方法覆盖将被 GetInt 引用的字段，会导致 expr_values
    /// 指针与 dict 不同步（GetInt 读取到旧值）。生产路径（has_expressions=true）
    /// 必须使用 [`Context::set_field_at`]。
    ///
    /// 占位 context（`fields = None`）上为无操作。
    pub fn set_field(&self, name: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        match &self.fields {
            Some(fields) => fields.set_item(name, value),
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
        match &self.fields {
            Some(fields) => fields.get_item(name),
            None => Ok(None),
        }
    }

    /// 返回父 context 的引用（若有）。
    ///
    /// 对应 Python construct 中通过 `_` 访问外层 context 的能力。
    pub fn parent(&self) -> Option<&'py Context<'py>> {
        self.parent
    }

    /// 按编译期字段索引取整数值（VM `GetInt` 指令使用）。
    ///
    /// 从 `expr_values_buf[idx]` 取 borrowed PyObject 指针，直接调用
    /// `PyLong_AsLongLong`（~5ns），跳过 `PyDict_GetItem` hash 查找（~24ns）。
    ///
    /// 完整路径：`buf[idx]`(~1ns) → `PyLong_AsLongLong`(~5ns) = **~6ns**
    /// （跳过 PyDict hash 查找路径的 ~36ns）。
    ///
    /// # 性能关键
    ///
    /// 成功路径（expr_values 已初始化且槽位非 null）零堆分配。
    /// 错误消息的 `String` 构造仅在错误路径触发（惰性）。
    ///
    /// # 错误
    ///
    /// - [`ConstructError::ExprContext`]：expr_values 未初始化（占位 context，
    ///   理论不发生——有表达式的 Struct 调用 init_expr_values）。
    /// - [`ConstructError::ExprFieldMissing`]：槽位为 null（WO 字段或未设置）。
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
        let ptr = self.expr_slot(idx);
        if ptr.is_null() {
            return Err(ConstructError::ExprFieldMissing {
                field: format!("<index {}>", idx),
                path: String::new(),
            });
        }
        // SAFETY: ptr 是 expr_values_buf 的 borrowed PyObject 指针（不 incref），
        // 解引用前必须仍有效。调用方保证读取时 owner 仍持有强引用：
        // - 常规字段：fields dict 持有值对象；
        // - RepeatUntil Element 槽位：迭代中的 elems Vec（parse）或 items Vec
        //   （build）持有元素到 eval_terminator 返回；
        // - RepeatUntil Index 槽位：IndexFieldSyncGuard 持有临时下标 PyLong 到
        //   eval_terminator 返回（i > 256 不在小整数缓存），随后恢复旧指针。
        // PyLong_AsLongLong 对非 PyLong 对象返回 -1 并设置 OverflowError/TypeError，
        // 我们检查返回值区分错误类型。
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
    /// 同 [`Context::get_int_at`](Self::get_int_at)（直接读 `expr_values_buf[idx]`）。
    /// 成功路径零堆分配（返回 `Borrowed<PyAny>`，借用 dict 中的值）。
    ///
    /// # 错误
    ///
    /// - [`ConstructError::ExprContext`]：expr_values 未初始化。
    /// - [`ConstructError::ExprFieldMissing`]：槽位为 null。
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
        let ptr = self.expr_slot(idx);
        if ptr.is_null() {
            return Err(ConstructError::ExprFieldMissing {
                field: format!("<index {}>", idx),
                path: String::new(),
            });
        }
        // SAFETY: ptr 是 expr_values_buf 的 borrowed PyObject 指针（不 incref）。
        // 常规字段由 fields dict 保活；RepeatUntil 借用槽位（Element / Index）由
        // 对应 owner 保活到本次求值结束（见 get_int_at 的 SAFETY 说明）。
        // 返回的 Bound 借用周期为 'a：调用方只能在 ptr 所指对象仍有效的窗口内
        // 使用（借用槽位在 owner 释放后残留的指针不得再解引用）。
        Ok(unsafe { Bound::from_borrowed_ptr(py, ptr) })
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
    }

    /// 取出 fields dict 的所有权（parse 末尾将 dict 移交给实例）。
    ///
    /// 调用后 `self.fields = None`，后续访问 `fields()` 返回 `None`。
    /// 仅在 parse/build 结束、ctx 不再使用时调用。
    ///
    /// 用于 build 方向（has_expressions=true 时仍需要独立 dict 作为表达式存储）。
    /// parse 方向使用 [`Context::inject_fields`]（不经过此方法）。
    #[inline]
    pub fn take_fields(&mut self) -> Option<Bound<'py, PyDict>> {
        self.fields.take()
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
            let ctx = Context::placeholder(py);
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
            let ctx = Context::new_root(py).expect("root");
            let value = py.eval_bound("42", None, None).expect("eval 42");
            ctx.set_field("count", &value).expect("set_field");
            assert_eq!(ctx.fields().expect("fields").len(), 1);
        });
    }

    #[test]
    fn get_field_returns_stored_value() {
        with_python(|py| {
            let ctx = Context::new_root(py).expect("root");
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
            let ctx = Context::new_root(py).expect("root");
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
            let ctx = Context::new_root(py).expect("root");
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
            let root = Context::new_root(py).expect("root");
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
            let ctx = Context::new_root(py).expect("root");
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
            let ctx = Context::new_root(py).expect("root");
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
    fn set_field_at_on_placeholder_is_noop() {
        with_python(|py| {
            let mut ctx = Context::placeholder(py);
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "x").unbind();
            let value = py.eval_bound("1", None, None).expect("eval 1");
            // 占位 context 上 set_field_at 为无操作，不报错。
            ctx.set_field_at(0, &key, &value, py)
                .expect("noop on placeholder");
            assert!(ctx.fields().is_none());
            // placeholder 的 fields=None，get_int_at 会因 expr_values 初始化但指针 null
            // 返回 ExprFieldMissing（因为 set_field_at 在 (None, _) 分支不写 Vec）。
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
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
    fn expr_value_ptr_and_borrow_write_support_overflow_slots() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(18);
            let key = PyString::new_bound(py, "last").unbind();
            let original = 7i64.into_py(py);
            ctx.set_field_at(17, &key, original.bind(py), py)
                .expect("set idx 17");
            let old_ptr = ctx.expr_value_ptr(17);
            assert!(!old_ptr.is_null());
            assert_eq!(old_ptr, original.as_ptr());

            // overflow 槽位同样支持 borrowed 写入与恢复。
            let temp = 300i64.into_py(py);
            ctx.set_expr_value_only(17, temp.bind(py));
            assert_eq!(ctx.get_int_at(17, py).expect("borrowed idx 17"), 300);
            assert_eq!(ctx.expr_value_ptr(17), temp.as_ptr());
            ctx.set_expr_value_raw(17, old_ptr);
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

            // 子层借用写入只影响子副本，父环境不变（borrowed 对象本作用域存活）。
            let borrowed = 77i64.into_py(py);
            child.set_expr_value_only(1, borrowed.bind(py));
            assert_eq!(child.get_int_at(1, py).expect("child borrowed m"), 77);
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
}
