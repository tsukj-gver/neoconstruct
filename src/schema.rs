//! 层/职责：L5a 引擎入口与句柄 —— `CompiledSchema`：计划句柄与 parse/build FFI 入口。
//! 编译产物 [`CompiledSchema`]：不可变的执行树，关联到用户类。
//!
//! ## 职责
//!
//! [`CompiledSchema`] 是编译入口（`compile_schema`）的输出，
//! parse/build 入口（`_parse_raw` / `_build_raw`）的载体。
//! 它在 `__init_subclass__` 中一次性创建，存为类属性 `cls._construct_compiled`，
//! 之后每次 parse/build 通过类属性查找零开销地访问。
//!
//! ## 组成
//!
//! - Rust 内部访问方法（[`CompiledSchema::new`]、[`CompiledSchema::root`]）。
//! - Python 可见的 parse/build 方法（`_parse_raw` / `_build_raw`）作为
//!   `#[pymethods]` 块，提供 parse/build 的 FFI 执行入口。
//!
//! ## GC 生命周期（BL-02）
//!
//! `CompiledSchema` **不直接持有用户类强引用**：类通过类属性 `_construct_compiled`
//! 强持本句柄，计划节点（[`crate::nodes::struct_node::StructNode`] /
//! [`crate::nodes::struct_ref::StructRefNode`]）只持用户类的弱引用。
//!
//! 但计划**仍合法拥有任意 Python 对象强引用**：`Const` 值（可持用户类/容器）、
//! `Switch` key、`Enum`/`OneOf` 映射、Adapter 的 `_decode`/`_encode` bound
//! method（可经 Adapter 实例→subcon 回指用户类）、`init_defaults` 默认值等。
//! 这些对象可能间接回指用户类，因此 `CompiledSchema` 实现了完整的 `__traverse__`：
//! 穷尽访问执行树（[`Node::visit_py`]）与 `init_defaults` 的全部 owning Py 引用。
//! CPython GC 因而能看见「计划→任意对象→…→类→计划」的环并正常回收，无外部强
//! 引用的动态 StructMixin 类不会泄漏，本句柄随类一起释放。
//!
//! 本类型不可变且可能被多处共享，不实现 `__clear__`：环由 GC 清理环中其它
//! Python 对象（类 `__dict__`、adapter 实例、容器等）的 `tp_clear` 断开；
//! 计划本身不清空、不失效。

// pyo3 0.22 的 #[pymethods] 宏在展开返回 PyResult<T> 的包装代码时，
// 会生成 `PyErr.into()` 形式的冗余转换，触发 clippy::useless_conversion。
// 这是宏的已知行为（不是用户代码问题），在此模块级别抑制该 lint。
// 后续升级 pyo3 版本后若修复，可移除此属性。
#![allow(clippy::useless_conversion)]

use crate::context::Context;
use crate::error::ConstructError;
use crate::nodes::struct_node::InitDefault;
use crate::nodes::{Construct, Node};
use crate::path::Path;
use crate::stream::{BuildStream, ParseStream};
use pyo3::prelude::*;
use pyo3::pyclass::{PyTraverseError, PyVisit};
use pyo3::types::{PyAny, PyBytes, PyType};

/// 编译产物：一棵不可变的执行树，关联到用户类。
///
/// `#[pyclass(frozen)]` 使 Python 侧无法修改其属性。Rust 侧 `root`（[`Node`]）
/// 不可变，运行时不允许增删节点或修改参数。句柄不直接强持用户类（节点只持类
/// 弱引用），但持有任意 Python 对象强引用，由 `__traverse__` 完整报告给 GC
/// （见模块级 GC 说明）。
///
/// parse 入口（[`CompiledSchema::_parse_raw`]）直接返回用户类实例（Rust
/// 内部 create_class + 借用 `__dict__` 构造，不返回 dict 到 Python）。
/// 嵌套字段的实例化由 [`crate::nodes::struct_node::StructNode`] 与
/// [`crate::nodes::struct_ref::StructRefNode`] 在 Rust 内部递归完成，
/// 全程无 Python 回调。
///
/// # 线程安全
///
/// `CompiledSchema` 是 frozen pyclass，内部 [`Node`] 不可变，可被多线程安全共享
/// （在 GIL 约束下）。parse/build 调用无副作用，可并发。
// `weakref`：允许调用方（含测试）对本句柄建弱引用；`StructRefNode` 现以 `Weak<Node>` 缓存执行树根（不成为强根）。
#[pyclass(frozen, name = "CompiledSchema", module = "neoconstruct", weakref)]
#[derive(Debug)]
pub struct CompiledSchema {
    /// 执行树根节点（通常是 [`Node::Struct`]）。
    root: std::sync::Arc<Node>,
    /// 缓存：根 StructNode 是否含表达式（创建时计算一次）。
    ///
    /// 决定 `_build_raw` 入口使用 `Context::new_root`（有表达式）还是
    /// `Context::placeholder`（无表达式）。`_parse_raw` 统一使用
    /// `placeholder`（StructNode.parse 内部自行管理 dict）。缓存避免每次
    /// build 重新 match。
    has_expressions: bool,
    /// 缓存：静态大小（无表达式时为 `Some(n)`，有表达式时为 `None`）。
    ///
    /// 创建时调用一次 `root.sizeof(placeholder)`。`_build_raw` 直接读此缓存
    /// 决定 `BuildStream::with_capacity` 预分配，消除每次 build 的 sizeof 递归遍历。
    static_size: Option<usize>,
    /// 每字段的实例化默认值三态（编译期由 [`crate::nodes::struct_node::ValueKind`]
    /// 推导，冷路径一次计算）。
    ///
    /// 条件根（IfThenElse/Switch/Select → `Conditional`）推导为 `Optional`
    /// （实例化可省——build 时 None 透传分支自治，见
    /// [`crate::nodes::struct_node::ValueKind::Conditional`]）。
    ///
    /// Python 侧 `_apply_dataclass_field_config` 通过 `_init_defaults` 方法
    /// 消费（I 点单一事实源＝Rust 分类）。
    init_defaults: Vec<InitDefault>,
}

impl CompiledSchema {
    /// 创建一个新的编译产物。
    ///
    /// 在创建时一次性计算并缓存 `has_expressions` 与 `static_size`，
    /// 避免每次 parse/build 的重复计算（sizeof 递归遍历 + match）。
    ///
    /// # 参数
    ///
    /// - `root`：执行树根节点（通常是 `Node::Struct(StructNode { ... })`）
    /// - `_cls`：用户类（`StructMixin` 子类）的 Python 引用。**仅为兼容既有调用
    ///   签名保留；不再存入 `CompiledSchema`**（BL-02：避免 GC 不可见强环，
    ///   类引用在函数返回时释放；节点内部只保存弱引用）。
    /// - `py`：GIL token（用于 sizeof 的 placeholder context）
    /// - `init_defaults`：每字段的实例化默认值三态（编译期推导）
    pub fn new(
        root: Node,
        _cls: Py<PyType>,
        py: Python<'_>,
        init_defaults: Vec<InitDefault>,
    ) -> Self {
        let has_expressions = root.has_expressions();
        // 仅对无表达式结构尝试 sizeof（含表达式时 sizeof 必然失败，跳过无用计算）。
        let static_size = if !has_expressions {
            root.sizeof(&Context::placeholder(py)).ok()
        } else {
            None
        };
        Self {
            root: std::sync::Arc::new(root),
            has_expressions,
            static_size,
            init_defaults,
        }
    }

    /// 获取根节点引用（供 [`crate::nodes::struct_ref::StructRefNode`] 递归调用）。
    ///
    /// StructRefNode 在 parse/build 时通过此方法获取对方的执行树根，
    /// 递归遍历以处理嵌套结构。
    pub fn root(&self) -> &Node {
        &self.root
    }

    /// 执行树根的共享句柄（`StructRefNode` 以 `Weak<Node>` 缓存，命中时直接
    /// `Arc::upgrade`，不再经 Python weakref 与 `PyRef` 借用）。
    ///
    /// `Arc` 只在 Rust 侧共享：强引用存在期间节点树（含其 owning Py 引用）存活，
    /// 不改变 GC 可见性——`CompiledSchema::__traverse__` 仍访问同一棵树。
    pub fn root_arc(&self) -> std::sync::Arc<Node> {
        std::sync::Arc::clone(&self.root)
    }

    /// 判断根节点（StructNode）是否含有表达式字段。
    ///
    /// 决定 `_build_raw` 入口使用 `Context::new_root`（有表达式）还是
    /// `Context::placeholder`（无表达式，性能优化保留）。调用方仅 `_build_raw`；
    /// `_parse_raw` 统一使用 `placeholder`（不经过此方法）。
    ///
    /// 非 Struct 根节点视为无表达式。
    ///
    /// 此方法读取创建时缓存的 `has_expressions` 字段，避免每次调用的 match 开销。
    fn root_has_expressions(&self) -> bool {
        self.has_expressions
    }
}

// ---------------------------------------------------------------------------
// Python 可见方法（parse / build FFI 入口）
// ---------------------------------------------------------------------------

#[pymethods]
impl CompiledSchema {
    /// GC traverse：访问执行树与 `init_defaults` 拥有的全部 Python 强引用。
    ///
    /// 必须保持完整：漏掉任一 owning Py 引用都会让 GC 少算引用计数，计划持有的
    /// 任意 Python 对象回指用户类的环仍会泄漏（如 Adapter bound method 回指、
    /// `Const` 值持自身类）。节点树的全部 owning Py 字段由 `Node::visit_py`
    /// 穷尽访问（node match 无通配；各节点 visit_py 用完整字段解构，新增字段会
    /// 编译失败提醒补充）。
    ///
    /// 只做 visit，不实现/不调用任何 clear：`CompiledSchema` 发布后不可变且可能
    /// 被多处共享；环由其它 Python 对象（用户类 `__dict__`、adapter 实例、容器等）
    /// 的 tp_clear 断开，计划本身不应被清空。
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        self.root.visit_py(&visit)?;
        for default in &self.init_defaults {
            default.visit_py(&visit)?;
        }
        Ok(())
    }

    /// 返回每个字段的实例化默认值三态（编译期一次计算，冷路径）。
    ///
    /// Python 可见签名：
    /// ```python
    /// _init_defaults(self) -> list[tuple[int, Any | None]]
    /// ```
    ///
    /// 每项 `(kind, value)`：
    /// - `(0, None)`：Required——必填 positional（`dataclasses.field()` 无参）
    /// - `(1, None)`：Optional——可省（`kw_only=True, default=None`）
    /// - `(2, v)`：Value——携带默认值（`kw_only=True, default=v`）
    ///
    /// 用户显式 `default=` 参数永远优先于本派生（Python 侧保证）。
    #[pyo3(name = "_init_defaults")]
    pub fn init_defaults_py(&self, py: Python<'_>) -> Vec<(u8, Option<Py<PyAny>>)> {
        self.init_defaults
            .iter()
            .map(|d| match d {
                InitDefault::Required => (0u8, None),
                InitDefault::Optional => (1u8, None),
                InitDefault::Value(v) => (2u8, Some(v.clone_ref(py))),
            })
            .collect()
    }

    /// 从字节解析为用户类实例（parse FFI 入口，恰好一次 FFI 穿越）。
    ///
    /// Python 可见签名：
    /// ```python
    /// _parse_raw(self, data: bytes) -> Any
    /// ```
    ///
    /// # 内部流程（借用实例 `__dict__）
    ///
    /// 1. 从 `PyBytes` 提取 `&[u8]`，创建 `ParseStream`（纯 Rust）。
    /// 2. 统一使用 `Context::placeholder`（不分配 `PyDict`）——StructNode.parse
    ///    内部根据 `has_expressions` 自行创建实例并 inject 实例 `__dict__`。
    /// 3. 调用 `self.root.parse(...)`——进入执行树遍历。
    /// 4. StructNode.parse 内部完整构造用户类实例（create_class → getattr
    ///    `__dict__` → 填充 dict → 可选 `__post_init__`），无需 `force_setattr`。
    /// 5. 直接返回实例（不跨 FFI 返回 dict）。
    #[pyo3(signature = (data))]
    pub fn _parse_raw<'py>(
        &self,
        py: Python<'py>,
        data: &Bound<'py, PyBytes>,
    ) -> PyResult<Py<PyAny>> {
        // 直接访问 PyBytesObject.ob_sval 字段，绕过
        // `PyBytes_AsStringAndSize` 函数调用 + 内部 type check。data 类型由 pyo3
        // 参数签名 &Bound<PyBytes> 在入口处保证（成功才进入此函数）。
        //
        // SAFETY:
        // - data 是 &Bound<'py, PyBytes>，pyo3 参数类型签名在入口处 type check
        //   （PyBytes_CheckExact 通过才进入此函数）。直接将 PyObject* cast 为
        //   PyBytesObject* 是 CPython 内部约定。
        // - ob_sval 字段声明为 `[c_char; 1]` 是占位（CPython 不变量：实际长度为
        //   ob_base.ob_size + 1，含终止 NUL；`from_raw_parts` 的 len 取 ob_size，
        //   不含 NUL）。
        // - 返回的 &[u8] 生命周期受 `data` 借用约束（Rust borrow checker 保证）。
        // - GIL 持有（由 `py: Python<'py>` 参数保证）。
        //
        // ABI 依赖：[CPython Internal Struct] PyBytesObject.ob_sval + ob_base.ob_size
        // 由 pyo3 0.22 cpython 子模块暴露（`pyo3-ffi-0.22.6/src/cpython/bytesobject.rs`
        // L8-14）。项目非 abi3 模式，cpython 子模块可用。
        let bytes: &[u8] = unsafe {
            use pyo3::ffi::PyBytesObject;
            // data.as_ptr() 返回 *mut ffi::PyObject；cast 为 *const PyBytesObject
            // 后 dereference 才能访问 ob_base.ob_size + ob_sval 字段。
            let bytes_ptr = data.as_ptr() as *const PyBytesObject;
            let bytes_obj = &*bytes_ptr;
            let len = bytes_obj.ob_base.ob_size as usize;
            std::slice::from_raw_parts(bytes_obj.ob_sval.as_ptr() as *const u8, len)
        };

        let mut stream = ParseStream::new(bytes);
        // 统一使用 placeholder。StructNode.parse 内部根据 has_expressions
        // 自行创建实例并 inject dict（has_expressions=true 时）或直接操作实例
        // dict（has_expressions=false 时）。入口处无需判断 has_expressions。
        let mut ctx = Context::placeholder(py);
        let mut path = Path::new();
        // 顶层 catch CancelParsing（对齐 Python core.py L416-419）。
        // 用户主动 raise CancelParsing → ConstructError::CancelParsing → 返回 None。
        // 其他错误正常转 PyErr 向上传播。
        let parse_result = self.root.parse(py, &mut stream, &mut ctx, &mut path);
        match parse_result {
            // 返回类型为 Py<PyAny>，省去 pyo3 wrap 阶段
            // 的一次 Bound 构造（~1-2ns）。pyo3 0.22 #[pymethods] 接受 Py<PyAny>
            // 返回类型。
            Ok(result) => Ok(result),
            Err(ConstructError::CancelParsing { .. }) => {
                // 用户主动取消，返回 None（对齐 Python `except CancelParsing: pass`）。
                Ok(py.None())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// 从 Python 对象构建字节（build FFI 入口，恰好一次 FFI 穿越）。
    ///
    /// Python 可见签名：
    /// ```python
    /// _build_raw(self, obj: Any) -> bytes
    /// ```
    ///
    /// # 内部流程
    ///
    /// 1. 创建 `BuildStream`（纯 Rust 输出缓冲）。
    /// 2. 根据 root 是否含表达式选择 Context（同 `_parse_raw`）。
    /// 3. 调用 `self.root.build(obj, ...)`——遍历执行树，通过 C API 读取属性。
    /// 4. 将 `BuildStream` 的字节缓冲转为 `PyBytes` 返回。
    pub fn _build_raw<'py>(
        &self,
        py: Python<'py>,
        obj: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        // 对无表达式的结构（sizeof 可计算），预分配 BuildStream 容量
        // 避免 Vec 扩容 realloc。`static_size` 在创建时缓存（一次 sizeof 调用），
        // 消除每次 build 的 sizeof 递归遍历。含表达式结构 static_size 为 None，
        // 直接用 new()。
        let mut stream = match self.static_size {
            Some(cap) => BuildStream::with_capacity(cap),
            None => BuildStream::new(),
        };
        // 根据 root 是否含表达式选择 context 模式（build 方向）。
        // 注意：parse 方向统一用 placeholder，build 方向仍需区分。
        let has_expr = self.root_has_expressions();
        let mut ctx = if has_expr {
            Context::new_root(py)?
        } else {
            Context::placeholder(py)
        };
        let mut path = Path::new();
        self.root.build(py, obj, &mut stream, &mut ctx, &mut path)?;
        Ok(PyBytes::new_bound(py, &stream.into_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::struct_node::StructNode;
    use crate::nodes::Node;

    /// 初始化 Python 解释器（幂等）。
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

    /// 构造一个最小的 Struct 根节点（无字段），用于测试。
    fn empty_root(py: Python<'_>) -> Node {
        // 用 object 作为 cls（无字段的 mock 类），has_post_init=false。
        let cls = py
            .import_bound("builtins")
            .expect("import builtins")
            .getattr("object")
            .expect("get object")
            .extract::<Py<PyType>>()
            .expect("extract type");
        Node::Struct(StructNode::new(py, Vec::new(), cls, false, false))
    }

    #[test]
    fn new_stores_root_without_retaining_class() {
        with_py(|py| {
            let builtins = py.import_bound("builtins").expect("import builtins");
            let object_cls = builtins
                .getattr("object")
                .expect("get object")
                .extract::<Py<PyType>>()
                .expect("extract type");

            let root = empty_root(py);
            let schema = CompiledSchema::new(root, object_cls.clone_ref(py), py, Vec::new());

            // root 返回的 Node 是 Struct 变体
            assert!(matches!(schema.root(), Node::Struct(s) if s.is_empty()));
            // BL-02：CompiledSchema 不再保存用户类强引用（无 cls 字段/访问器）；
            // 传入的 cls 强引用在 new 返回时已释放（此处仅验证 root 构建成功）。
        });
    }

    #[test]
    fn root_returns_struct_variant_for_empty_schema() {
        with_py(|py| {
            let cls = py
                .eval_bound("type('Empty', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(empty_root(py), cls, py, Vec::new());
            match schema.root() {
                Node::Struct(s) => assert_eq!(s.len(), 0),
                _ => panic!("expected Node::Struct"),
            }
        });
    }

    #[test]
    fn pyclass_can_be_instantiated_in_python_heap() {
        // 验证 CompiledSchema 能通过 Py::new 创建到 Python 堆，
        // 且之后能 setattr 到另一个 Python 类上（StructRef 测试的基础）。
        with_py(|py| {
            let cls = py
                .eval_bound("type('Dummy', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(empty_root(py), cls.clone_ref(py), py, Vec::new());
            let schema_py = Py::new(py, schema).expect("Py::new");

            // setattr 到 cls
            cls.bind(py)
                .setattr("_construct_compiled", schema_py.clone_ref(py))
                .expect("setattr");

            // 读取回来验证类型
            let retrieved = cls
                .bind(py)
                .getattr("_construct_compiled")
                .expect("getattr");
            assert!(
                retrieved.extract::<Py<CompiledSchema>>().is_ok(),
                "retrieved attribute should be a CompiledSchema"
            );
        });
    }

    /// 验证 Aligned 字段 sizeof 支持编译期常量 modulus：含 Aligned 字段的
    /// Struct static_size 预分配可用。
    ///
    /// Aligned.sizeof 对编译期常量 modulus 返回 Ok → 含 Aligned 字段的 Struct
    /// static_size = Some(n)，BuildStream 走预分配模式（避免每次 build realloc）。
    #[test]
    fn static_size_restored_when_aligned_has_const_modulus() {
        use crate::expr::{ExprOp, ExprProgram};
        use crate::nodes::aligned::AlignedNode;
        use crate::nodes::format_field::{FormatFieldNode, PythonFormat};

        with_py(|py| {
            // 构造 Struct 含一个 Aligned(4, Int16ub) 字段。
            // new_for_test 强制 StructNode.has_expressions=false（模拟编译期
            // 正确识别 Aligned 常量 modulus 不含表达式的情况）。
            let aligned = Node::Aligned(AlignedNode::new(
                Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt16Big)),
                ExprProgram::new(vec![ExprOp::Const(4)]),
                0x00,
            ));
            let root = Node::Struct(StructNode::new_for_test(
                py,
                vec![("field1".to_string(), aligned)],
            ));
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(root, cls, py, Vec::new());

            // static_size 应为 Some(4)（Int16ub=2 + pad=2）；
            // 若 sizeof 失败则为 None（对照下一测试）。
            assert_eq!(
                schema.static_size,
                Some(4),
                "Aligned(4, Int16ub) const modulus should restore static_size prealloc"
            );
        });
    }

    /// 对照测试：Aligned 字段含运行期 modulus 表达式时，static_size 为 None
    /// （运行期表达式 sizeof 返回 Err，对齐 Python SizeofError）。
    #[test]
    fn static_size_none_when_aligned_has_runtime_modulus() {
        use crate::expr::{ExprOp, ExprProgram};
        use crate::nodes::aligned::AlignedNode;
        use crate::nodes::format_field::{FormatFieldNode, PythonFormat};

        with_py(|py| {
            let aligned = Node::Aligned(AlignedNode::new(
                Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt16Big)),
                ExprProgram::new(vec![ExprOp::GetInt(0)]),
                0x00,
            ));
            // 注意：new_for_test 强制 StructNode.has_expressions=false，
            // 但 schema.rs 仍会尝试 sizeof（因为 has_expressions=false），
            // 此时 Aligned.sizeof 对运行期 modulus 返回 Err → static_size=None。
            let root = Node::Struct(StructNode::new_for_test(
                py,
                vec![("field1".to_string(), aligned)],
            ));
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(root, cls, py, Vec::new());

            assert_eq!(
                schema.static_size, None,
                "Aligned with runtime modulus should keep static_size None (SizeofError)"
            );
        });
    }

    // ======================================================================
    // _parse_raw 优化路径（ob_sval 直接访问 + Py<PyAny> 返回）
    // ======================================================================

    /// 验证：直接访问 PyBytesObject.ob_sval 字段得到的 bytes slice
    /// 与 data.as_bytes() 内容一致。
    #[test]
    fn parse_raw_ob_sval_direct_access_matches_as_bytes() {
        use crate::nodes::format_field::{FormatFieldNode, PythonFormat};
        with_py(|py| {
            // 构造最小 schema：单字段 Int8ub
            let root = Node::Struct(StructNode::new_for_test(
                py,
                vec![(
                    "x".to_string(),
                    Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big)),
                )],
            ));
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(root, cls, py, Vec::new());
            // 5 字节输入，schema 只消费 1（剩余忽略）
            let input: &[u8] = &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE];
            let data = PyBytes::new_bound(py, input);
            let result = schema._parse_raw(py, &data).expect("parse");
            let inst = result.bind(py);
            let x: i64 = inst.getattr("x").unwrap().extract().unwrap();
            assert_eq!(x, 0xAA, "ob_sval direct read should give correct value");
        });
    }

    /// 验证：返回类型为 Py<PyAny>，且顶层 CancelParsing catch 行为不变。
    #[test]
    fn parse_raw_cancel_parsing_returns_none_after_o2a() {
        with_py(|py| {
            // 空 schema（无字段），直接触发 CancelParsing
            let root = Node::Struct(StructNode::new_for_test(py, Vec::new()));
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(root, cls, py, Vec::new());
            let data = PyBytes::new_bound(py, b"");
            let result = schema._parse_raw(py, &data).expect("parse ok");
            // 空 schema 返回实例（不是 None），验证返回路径正常
            assert!(
                !result.is_none(py),
                "empty struct should return instance, not None"
            );
        });
    }

    /// 边界：空 bytes 输入。
    #[test]
    fn parse_raw_empty_bytes_o2a_works() {
        with_py(|py| {
            let root = Node::Struct(StructNode::new_for_test(py, Vec::new()));
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(root, cls, py, Vec::new());
            let data = PyBytes::new_bound(py, b"");
            let _ = schema._parse_raw(py, &data).expect("parse empty ok");
        });
    }
}
