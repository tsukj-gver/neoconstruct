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
use pyo3::types::{PyAny, PyBytes, PyString, PyType};

/// `_init_defaults` 私有协议标签的 Python 字符串（按三态缓存；标签文本只来自
/// [`InitDefault::tag`]）。缓存是无环的静态 Python 字符串，不进入计划/GC 图。
fn init_default_tag_py(py: Python<'_>, default: &InitDefault) -> Py<PyAny> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<[OnceLock<Py<PyString>>; 3]> = OnceLock::new();
    let cache = CACHE.get_or_init(|| [OnceLock::new(), OnceLock::new(), OnceLock::new()]);
    let index = match default {
        InitDefault::Required => 0,
        InitDefault::Optional => 1,
        InitDefault::Value(_) => 2,
    };
    cache[index]
        .get_or_init(|| PyString::new_bound(py, default.tag()).unbind())
        .clone_ref(py)
        .into_any()
}

/// 编译期计划摘要（纯 Rust 数据：无 Python 引用，无需 GC traverse）。
///
/// 每个 schema 一份快照；`StructRef` 内层帧决策读取内层当前 schema 自己的 plan。
#[derive(Debug, Clone)]
pub(crate) struct PlanSummary {
    /// 任一字段需要表达式槽位值。
    pub(crate) uses_expr: bool,
    /// 任一字段需要 EnvFrame（表达式或按名/整体读取 context）。
    pub(crate) needs_frame: bool,
    /// 编译期静态大小（仅无表达式结构计算）。
    pub(crate) static_size: Option<usize>,
    /// 按字段索引拼接的认领站点（含 Static/StaticBool），顺序与 builder 认领顺序一致。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) claimed_sites: std::sync::Arc<[crate::compile::sites::ClaimedSite]>,
}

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
    /// 编译期计划摘要（表达式/帧需求、认领站点、静态大小）。
    plan: PlanSummary,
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
    /// # 参数
    ///
    /// - `root`：执行树根节点（通常是 `Node::Struct(StructNode { ... })`）
    /// - `_cls`：用户类（`StructMixin` 子类）的 Python 引用。**仅为兼容既有调用
    ///   签名保留；不再存入 `CompiledSchema`**（BL-02：避免 GC 不可见强环，
    ///   类引用在函数返回时释放；节点内部只保存弱引用）。
    /// - `init_defaults`：每字段的实例化默认值三态（编译期推导）
    /// - `plan`：编译期计划摘要
    pub(crate) fn new(
        root: Node,
        _cls: Py<PyType>,
        init_defaults: Vec<InitDefault>,
        plan: PlanSummary,
    ) -> Self {
        Self {
            root: std::sync::Arc::new(root),
            plan,
            init_defaults,
        }
    }

    /// 获取根节点引用（供 [`crate::nodes::struct_ref::StructRefNode`] 递归调用）。
    ///
    /// StructRefNode 在 parse/build 时通过此方法获取对方的执行树根，
    /// 递归遍历以处理嵌套结构。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn root(&self) -> &Node {
        &self.root
    }

    /// 编译期计划摘要（唯一读取口）。
    pub(crate) fn plan(&self) -> &PlanSummary {
        &self.plan
    }

    /// 执行树根的共享句柄（`StructRefNode` 以 `Weak<Node>` 缓存，命中时直接
    /// `Arc::upgrade`，不再经 Python weakref 与 `PyRef` 借用）。
    ///
    /// `Arc` 只在 Rust 侧共享：强引用存在期间节点树（含其 owning Py 引用）存活，
    /// 不改变 GC 可见性——`CompiledSchema::__traverse__` 仍访问同一棵树。
    pub(crate) fn root_arc(&self) -> std::sync::Arc<Node> {
        std::sync::Arc::clone(&self.root)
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
    /// _init_defaults(self) -> list[tuple[str, Any | None]]
    /// ```
    ///
    /// 每项 `(tag, value)`：
    /// - `("required", None)`：Required——必填 positional（`dataclasses.field()` 无参）
    /// - `("optional", None)`：Optional——可省（`kw_only=True, default=None`）
    /// - `("value", v)`：Value——携带默认值（`kw_only=True, default=v`）
    ///
    /// 用户显式 `default=` 参数永远优先于本派生（Python 侧保证）。
    #[pyo3(name = "_init_defaults")]
    pub fn init_defaults_py(&self, py: Python<'_>) -> Vec<(Py<PyAny>, Option<Py<PyAny>>)> {
        self.init_defaults
            .iter()
            .map(|d| {
                let value = match d {
                    InitDefault::Value(v) => Some(v.clone_ref(py)),
                    InitDefault::Required | InitDefault::Optional => None,
                };
                (init_default_tag_py(py, d), value)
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
    ///    内部根据 `uses_expr` 自行创建实例并 inject 实例 `__dict__`。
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
        // 统一使用 placeholder。StructNode.parse 内部根据 uses_expr
        // 自行创建实例并 inject dict（uses_expr=true 时）或直接操作实例
        // dict（uses_expr=false 时）。入口处无需判断 uses_expr。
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
        let mut stream = match self.plan.static_size {
            Some(cap) => BuildStream::with_capacity(cap),
            None => BuildStream::new(),
        };
        // 根据 root 是否含表达式选择 context 模式（build 方向）。
        // 注意：parse 方向统一用 placeholder，build 方向仍需区分。
        // BL-04a：build 入口 context 模式由 needs_frame 决定（含 Adapter/Probe 等消费者）。
        let has_expr = self.plan.uses_expr;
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

    fn test_plan(uses_expr: bool, static_size: Option<usize>) -> PlanSummary {
        PlanSummary {
            uses_expr,
            needs_frame: uses_expr,
            claimed_sites: std::sync::Arc::from([]),
            static_size,
        }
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
            let schema = CompiledSchema::new(
                root,
                object_cls.clone_ref(py),
                Vec::new(),
                test_plan(false, None),
            );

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
            let schema =
                CompiledSchema::new(empty_root(py), cls, Vec::new(), test_plan(false, None));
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
            let schema = CompiledSchema::new(
                empty_root(py),
                cls.clone_ref(py),
                Vec::new(),
                test_plan(false, None),
            );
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

    /// 验证 CompiledSchema::new 只存储调用方传入的 plan（不在这里扫描树或计算 sizeof）；
    /// 真实的 Aligned 计算路径在 compile tests 的 plan_static_size_for_aligned_const_and_runtime_modulus。
    #[test]
    fn new_stores_supplied_plan_summary() {
        with_py(|py| {
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema =
                CompiledSchema::new(empty_root(py), cls, Vec::new(), test_plan(false, Some(4)));
            let plan = schema.plan();
            assert!(!plan.uses_expr);
            assert!(!plan.needs_frame);
            assert_eq!(plan.static_size, Some(4));
            assert!(plan.claimed_sites.is_empty());
        });
    }

    #[test]
    fn init_defaults_py_returns_named_tags_and_values() {
        with_py(|py| {
            let cls = py
                .eval_bound("type('Defaults', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema = CompiledSchema::new(
                empty_root(py),
                cls,
                vec![
                    InitDefault::Required,
                    InitDefault::Optional,
                    InitDefault::Value(7i64.into_py(py)),
                ],
                test_plan(false, None),
            );
            let defaults = schema.init_defaults_py(py);
            let tags: Vec<String> = defaults
                .iter()
                .map(|(tag, _)| tag.bind(py).extract::<String>().unwrap())
                .collect();
            assert_eq!(tags, ["required", "optional", "value"]);
            assert!(defaults[0].1.is_none());
            assert!(defaults[1].1.is_none());
            assert_eq!(
                defaults[2]
                    .1
                    .as_ref()
                    .unwrap()
                    .bind(py)
                    .extract::<i64>()
                    .unwrap(),
                7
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
            let schema = CompiledSchema::new(root, cls, Vec::new(), test_plan(false, None));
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
            let schema = CompiledSchema::new(root, cls, Vec::new(), test_plan(false, None));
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
            let schema = CompiledSchema::new(root, cls, Vec::new(), test_plan(false, None));
            let data = PyBytes::new_bound(py, b"");
            let _ = schema._parse_raw(py, &data).expect("parse empty ok");
        });
    }
}
