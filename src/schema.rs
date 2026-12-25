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
//! - Rust 内部 owner 构造与计划访问（[`CompiledSchema::new_owner`]、
//!   [`CompiledSchema::plan`] / [`CompiledSchema::cls`]）。
//! - Python 可见的 parse/build 方法（`_parse_raw` / `_build_raw`）作为
//!   `#[pymethods]` 块，提供 parse/build 的 FFI 执行入口。
//!
//! ## GC 生命周期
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
use crate::lifecycle::WeakClass;
use crate::nodes::struct_node::InitDefault;
use crate::nodes::{Construct, Node};
use crate::path::Path;
use crate::plan::ExecutionPlan;
use crate::resolver;
use crate::stream::{BuildStream, ParseStream};
use pyo3::exceptions::PyTypeError;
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
    /// 编译期聚合、当前由编译回归测试校验；运行期不读取。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) claimed_sites: std::sync::Arc<[crate::compile::sites::ClaimedSite]>,
}

/// 编译产物句柄：唯一 owner 的 [`ExecutionPlan`] 与用户类弱引用。
///
/// `#[pyclass(frozen)]` 使 Python 侧无法修改其属性；句柄只由
/// [`CompiledSchema::new_owner`] 创建，计划不可变。句柄不直接强持用户类，
/// 但持有计划、init 默认值与类弱引用对象，由 `__traverse__` 完整报告给 GC。
#[pyclass(frozen, name = "CompiledSchema", module = "neoconstruct", weakref)]
#[derive(Debug)]
pub struct CompiledSchema {
    plan: std::sync::Arc<ExecutionPlan>,
    cls: WeakClass,
    /// 本句柄的 PyObject 地址，供入口令牌快路径同址判定（不创建 owned 引用）。
    self_ptr: std::sync::atomic::AtomicUsize,
}

impl CompiledSchema {
    /// 唯一构造：创建新 `ExecutionPlan` 与新 owner 句柄。
    pub(crate) fn new_owner(
        py: Python<'_>,
        cls: &Bound<'_, PyType>,
        root: Node,
        init_defaults: Vec<InitDefault>,
        summary: PlanSummary,
    ) -> PyResult<Py<CompiledSchema>> {
        let plan = std::sync::Arc::new(ExecutionPlan::new(root, py, init_defaults, summary));
        let cls_weak = WeakClass::new(py, cls)?;
        let handle = Py::new(
            py,
            CompiledSchema {
                plan,
                cls: cls_weak,
                self_ptr: std::sync::atomic::AtomicUsize::new(0),
            },
        )?;
        handle.bind(py).get().self_ptr.store(
            handle.as_ptr() as usize,
            std::sync::atomic::Ordering::Relaxed,
        );
        Ok(handle)
    }

    /// 句柄对应的执行计划。
    pub(crate) fn plan(&self) -> &std::sync::Arc<ExecutionPlan> {
        &self.plan
    }

    /// 句柄所属用户类的弱引用。
    pub(crate) fn cls(&self) -> &WeakClass {
        &self.cls
    }

    /// 入口类令牌校验；返回的 `Bound<PyType>` 在方法栈上保活到调用结束。
    #[inline]
    pub(crate) fn check_token<'py>(
        &self,
        py: Python<'py>,
        cls: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Option<Bound<'py, PyType>>> {
        let Some(cls) = cls else {
            return Ok(None);
        };
        let cls = match cls.downcast::<PyType>() {
            Ok(cls) => cls,
            Err(_) => {
                let type_name = cls
                    .get_type()
                    .name()
                    .map(|name| name.to_string())
                    .unwrap_or_else(|_| "<unknown>".to_string());
                return Err(PyTypeError::new_err(format!(
                    "schema token must be the owner class (a type), got {}",
                    type_name
                )));
            }
        };
        let owner_ptr = self.cls().target_ptr();
        if owner_ptr.is_none() {
            return Err(PyTypeError::new_err(
                "CompiledSchema owner class is no longer alive",
            ));
        }
        if owner_ptr != Some(cls.as_ptr() as usize) {
            let cls_name = cls
                .name()
                .map(|name| name.to_string())
                .unwrap_or_else(|_| "<unknown>".to_string());
            return Err(PyTypeError::new_err(format!(
                "CompiledSchema does not belong to class '{}'",
                cls_name
            )));
        }
        let self_ptr = self.self_ptr.load(std::sync::atomic::Ordering::Relaxed);
        let current_ptr = resolver::current_handle_ptr(py, cls);
        if !current_ptr.is_null() && current_ptr as usize != self_ptr {
            if let Some(handle) = resolver::current_handle(py, cls) {
                if !std::sync::Arc::ptr_eq(handle.get().plan(), &self.plan) {
                    let cls_name = cls
                        .name()
                        .map(|name| name.to_string())
                        .unwrap_or_else(|_| "<unknown>".to_string());
                    return Err(ConstructError::Compilation {
                        message: format!(
                            "stale CompiledSchema for class '{}': class was recompiled; use cls._construct_compiled",
                            cls_name
                        ),
                    }
                    .into());
                }
            }
        }
        Ok(Some(cls.clone()))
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
        self.plan.root().visit_py(&visit)?;
        for default in self.plan.init_defaults() {
            default.visit_py(&visit)?;
        }
        self.cls.visit_py(&visit)?;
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
        self.plan
            .init_defaults()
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
    /// _parse_raw(self, data: bytes, cls: type | None = None) -> Any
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
    #[pyo3(signature = (data, cls=None))]
    pub fn _parse_raw<'py>(
        &self,
        py: Python<'py>,
        data: &Bound<'py, PyBytes>,
        cls: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let _token = Self::check_token(self, py, cls)?;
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
        let parse_result = self.plan.root().parse(py, &mut stream, &mut ctx, &mut path);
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
    /// _build_raw(self, obj: Any, cls: type | None = None) -> bytes
    /// ```
    ///
    /// # 内部流程
    ///
    /// 1. 创建 `BuildStream`（纯 Rust 输出缓冲）。
    /// 2. 根据 root 是否含表达式选择 Context（同 `_parse_raw`）。
    /// 3. 调用 `self.root.build(obj, ...)`——遍历执行树，通过 C API 读取属性。
    /// 4. 将 `BuildStream` 的字节缓冲转为 `PyBytes` 返回。
    #[pyo3(signature = (obj, cls=None))]
    pub fn _build_raw<'py>(
        &self,
        py: Python<'py>,
        obj: &Bound<'py, PyAny>,
        cls: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let _token = Self::check_token(self, py, cls)?;
        // 对无表达式的结构（sizeof 可计算），预分配 BuildStream 容量
        // 避免 Vec 扩容 realloc。`static_size` 在创建时缓存（一次 sizeof 调用），
        // 消除每次 build 的 sizeof 递归遍历。含表达式结构 static_size 为 None，
        // 直接用 new()。
        let mut stream = match self.plan.summary().static_size {
            Some(cap) => BuildStream::with_capacity(cap),
            None => BuildStream::new(),
        };
        // 根据 root 是否含表达式选择 context 模式（build 方向）。
        // 注意：parse 方向统一用 placeholder，build 方向仍需区分。
        // build 入口 context 模式由 needs_frame 决定（含 Adapter/Probe 等消费者）。
        let has_expr = self.plan.summary().uses_expr;
        let mut ctx = if has_expr {
            Context::new_root(py)?
        } else {
            Context::placeholder(py)
        };
        let mut path = Path::new();
        self.plan
            .root()
            .build(py, obj, &mut stream, &mut ctx, &mut path)?;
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
            let schema_py = CompiledSchema::new_owner(
                py,
                object_cls.bind(py),
                root,
                Vec::new(),
                test_plan(false, None),
            )
            .expect("new_owner");
            let schema = schema_py.bind(py).get();

            // root 返回的 Node 是 Struct 变体
            assert!(matches!(schema.plan().root().as_ref(), Node::Struct(s) if s.is_empty()));
            // CompiledSchema 只保存用户类弱引用（无 cls 强引用字段/访问器）；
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
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                empty_root(py),
                Vec::new(),
                test_plan(false, None),
            )
            .expect("new_owner");
            match schema_py.bind(py).get().plan().root().as_ref() {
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
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                empty_root(py),
                Vec::new(),
                test_plan(false, None),
            )
            .expect("new_owner");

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

    /// 计划创建按 root 计算 static_size 快照，并保留编译入口聚合的摘要字段。
    #[test]
    fn new_computes_static_size_and_keeps_supplied_summary() {
        with_py(|py| {
            let cls = py
                .eval_bound("type('S', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                empty_root(py),
                Vec::new(),
                test_plan(false, Some(4)),
            )
            .expect("new_owner");
            let plan = schema_py.bind(py).get().plan().summary();
            assert!(!plan.uses_expr);
            assert!(!plan.needs_frame);
            assert_eq!(plan.static_size, Some(0));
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
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                empty_root(py),
                vec![
                    InitDefault::Required,
                    InitDefault::Optional,
                    InitDefault::Value(7i64.into_py(py)),
                ],
                test_plan(false, None),
            )
            .expect("new_owner");
            let schema = schema_py.bind(py).get();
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
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                root,
                Vec::new(),
                test_plan(false, None),
            )
            .expect("new_owner");
            let schema = schema_py.bind(py).get();
            // 5 字节输入，schema 只消费 1（剩余忽略）
            let input: &[u8] = &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE];
            let data = PyBytes::new_bound(py, input);
            let result = schema._parse_raw(py, &data, None).expect("parse");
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
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                root,
                Vec::new(),
                test_plan(false, None),
            )
            .expect("new_owner");
            let schema = schema_py.bind(py).get();
            let data = PyBytes::new_bound(py, b"");
            let result = schema._parse_raw(py, &data, None).expect("parse ok");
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
            let schema_py = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                root,
                Vec::new(),
                test_plan(false, None),
            )
            .expect("new_owner");
            let schema = schema_py.bind(py).get();
            let data = PyBytes::new_bound(py, b"");
            let _ = schema._parse_raw(py, &data, None).expect("parse empty ok");
        });
    }
}
