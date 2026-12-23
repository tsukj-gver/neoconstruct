//! 层/职责：L6b 复合节点 —— 嵌套 StructMixin 引用（运行期经类取计划）。
//! StructRefNode：嵌套引用节点。
//!
//! ## 用途
//!
//! 引用另一个 `StructMixin` 子类的执行树，用于嵌套结构（`Outer.inner: Inner`）。
//! 存储类的**弱引用**（[`WeakClass`]），运行时 upgrade 后通过
//! `cls._construct_compiled` 动态获取对方的
//! [`CompiledSchema`](crate::schema::CompiledSchema) —— 这保证互相引用（NodeA↔NodeB）可行，
//! 同时不会形成 `类 -> CompiledSchema -> Node -> 类` 的 GC 不可见强环（BL-02）。
//!
//! ## resolve_schema 机制（关键设计）
//!
//! StructRef 存**类的弱引用**（[`WeakClass`]）而非类强引用/编译产物引用。原因：
//! - **互相引用场景**（NodeA.peer: NodeB，NodeB.peer: NodeA）：NodeA 编译时 NodeB
//!   可能尚未完成编译。若存编译产物引用，NodeA 编译时无法获取 NodeB 的产物。
//!   存类弱引用，NodeA 编译成功（不增加 NodeB 类强引用；嵌套类由外层类在
//!   Python 描述符中的强引用保持存活，见 `lifecycle` 模块说明）。
//! - **运行时解析**：首次 `NodeA.parse(data)` 时，NodeB 已完成编译，
//!   [`StructRefNode::resolve_schema`] 通过 `cls._construct_compiled` 获取 NodeB 产物。
//! - **弱缓存**：`OnceLock<WeakPy>` 首次解析后缓存 schema 的弱引用（不是强根）；
//!   schema 仍存活时后续调用复用，已回收时回退到类属性重新解析。
//!
//! ## parse 委托
//!
//! StructRefNode.parse 直接委托对方 root StructNode.parse——对方 root 内部已通过
//! 借用实例 `__dict__` 流程构造实例（create_class → getattr `__dict__` → 填充 dict）。无需 Rust→Python 回调。
//! 内层含表达式时创建 `new_child_placeholder`（零 PyDict 分配），内层 parse
//! 自行 inject 实例 dict。

use crate::context::Context;
use crate::error::ConstructError;
use crate::lifecycle::{WeakClass, WeakPy};
use crate::path::Path;
use crate::schema::CompiledSchema;
use crate::stream::{BuildStream, ParseStream};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyType};
use std::sync::OnceLock;

use super::{Construct, PyTraverseError, PyVisit};

/// 引用另一个 `StructMixin` 子类的执行树，用于嵌套结构。
///
/// 存储类的**弱引用**（[`WeakClass`]），运行时 upgrade 后通过 `cls._construct_compiled`
/// 动态获取对方的 [`CompiledSchema`]。首次解析后把 schema 的**弱引用**缓存到
/// `schema_cache`（不是强根；schema 回收后回退类属性解析）。
///
/// # parse 行为
///
/// 1. [`StructRefNode::resolve_schema`] 获取对方执行树。
/// 2. 委托对方 `root.parse(...)`——对方 StructNode.parse 内部已构造实例
///    （create_class → getattr `__dict__` → 填充 dict → 可选 __post_init__）。
/// 3. 内层含表达式时创建 `new_child_placeholder`（零 PyDict 分配），内层 parse
///    自行 inject 实例 dict 到 child_ctx（parent 链用于嵌套 `_` 引用）。
/// 4. 直接返回对方产出（用户类实例）。
///
/// 全程 Rust 内部递归，无 Python 回调，严格一次 FFI。
///
/// # build 行为
///
/// 1. [`StructRefNode::resolve_schema`] 获取对方执行树。
/// 2. 递归遍历对方 `root.build(obj, ...)`，obj 已是对方类实例。
///
/// build 全程无 Python 回调，严格一次 FFI。
///
/// # sizeof
///
/// 当前 [`Construct`] trait 的 sizeof 签名不含 `Python` 参数，
/// 无法在 sizeof 中获取 GIL 来解析引用，因此 StructRefNode 的 sizeof 返回 Err
/// （嵌套 sizeof 暂不支持）。
#[derive(Debug)]
pub struct StructRefNode {
    /// 对方类（`StructMixin` 子类）的弱引用。
    ///
    /// BL-02：节点不持类强引用。类仍被外层类的 `_cached_descriptors`（描述符树）
    /// 保活；没有外部引用时类可被 Python 回收，计划随之释放。
    cls: WeakClass,
    /// 对方 [`CompiledSchema`] 的**弱**缓存（首次 parse/build 时填充）。
    ///
    /// `OnceLock` 提供线程安全的"一次写入"语义；缓存存的是弱引用，不成为强根，
    /// 也不会与对端计划/类形成 GC 不可见强环。schema 被回收后 upgrade 返回 None，
    /// `resolve_schema` 回退到 `cls._construct_compiled`。
    schema_cache: OnceLock<WeakPy>,
}

impl StructRefNode {
    /// 创建一个指向 `cls` 的 `StructRefNode`。
    ///
    /// `cls` 应为 `StructMixin` 子类（运行时通过 `_construct_compiled` 属性访问其
    /// [`CompiledSchema`]）。
    pub fn new(cls: Py<PyType>) -> Self {
        // 只存弱引用（BL-02 断直接类环）：类 → _construct_compiled → plan 是
        // 类侧的强边；plan 仍可能经 Adapter bound method/Const 等任意 Python
        // 对象间接回指类，这些强引用由 CompiledSchema::__traverse__ 报告给 GC。
        let cls_weak = Python::with_gil(|py| WeakClass::new_lossy(py, cls.bind(py)));
        #[cfg(test)]
        {
            // 仅测试构建：旧单测常把临时类按值传入后不再保留强引用；保持其存活
            // 以兼容既有单测（发布扩展不走此分支，不影响 Python GC 回归）。
            std::mem::forget(cls);
        }
        Self {
            cls: cls_weak,
            schema_cache: OnceLock::new(),
        }
    }

    /// 返回对方类弱引用句柄（测试/调试访问器；生产路径内部 upgrade）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cls(&self) -> &WeakClass {
        &self.cls
    }

    /// 运行时动态解析对方的 [`CompiledSchema`]。
    ///
    /// 优先从 `schema_cache` 读取弱引用并 upgrade（命中则直接返回）；缓存未命中/
    /// 已失效时 upgrade 弱类引用并通过 `cls._construct_compiled` 获取，随后把
    /// schema 的弱引用写入缓存。
    ///
    /// # 错误
    ///
    /// - [`ConstructError::UnresolvedReference`]：对方类未编译
    ///   （`_construct_compiled` 为 `None` 或属性不存在或类型错误）。
    fn resolve_schema<'py>(&self, py: Python<'py>) -> Result<Py<CompiledSchema>, ConstructError> {
        // 1. 弱缓存命中：schema 仍被类（或调用方）强持时复用；已回收则继续解析。
        if let Some(cached) = self.schema_cache.get() {
            if let Some(obj) = cached.upgrade(py) {
                if let Ok(schema) = obj.extract::<Py<CompiledSchema>>() {
                    return Ok(schema);
                }
            }
        }

        // 2. 弱类引用 upgrade：类已被回收（只剩计划引用）→ 结构化错误，不悬空。
        let cls_name = self.cls.name().to_string();
        let cls = self
            .cls
            .upgrade(py)
            .ok_or_else(|| ConstructError::UnresolvedReference {
                message: format!(
                    "class '{}' referenced by StructRef is no longer alive \
                     (weak reference was cleared)",
                    cls_name
                ),
            })?;
        let cls_bound = cls.bind(py);

        // BL-03a MG-1：不对用户类做 getattr（可能触发用户 __getattr__ / 元类
        // __getattribute__）。直接读类的 tp_dict（类命名空间），用 interned str 键做
        // C 级查找——零用户代码。ABI 依赖：PyTypeObject.tp_dict（项目非 abi3，同
        // pyo3 `PyType::mro()` 的非 limited 实现与 schema.rs 读 PyBytesObject 的做法）。
        let cls_type =
            cls_bound
                .downcast::<PyType>()
                .map_err(|e| ConstructError::UnresolvedReference {
                    message: format!("StructRef target '{}' is not a class: {}", cls_name, e),
                })?;
        // SAFETY: cls_type.as_type_ptr() 是有效 PyTypeObject（pyo3 downcast 保证）；
        // tp_dict 为类型存活期间有效的借用 dict；Bound 借用限定在本函数内，只读。
        let tp_dict = unsafe { (*cls_type.as_type_ptr()).tp_dict };
        // SAFETY: tp_dict 为借用的有效 PyObject；from_borrowed_ptr 不 incref。
        let cls_dict = unsafe { Bound::from_borrowed_ptr(py, tp_dict) };
        let cls_dict = cls_dict
            .downcast::<PyDict>()
            .map_err(|e| crate::error::invariant(e.into()))?;
        let compiled: Bound<'_, PyAny> = match cls_dict
            .get_item("_construct_compiled")
            .map_err(crate::error::invariant)?
        {
            Some(v) => v,
            None => {
                return Err(ConstructError::UnresolvedReference {
                    message: format!(
                        "class '{}' has no '_construct_compiled' attribute \
                             (not a StructMixin subclass?)",
                        cls_name
                    ),
                })
            }
        };

        // compiled 为 None → 对方仍是延迟桩（前向引用未解析）
        if compiled.is_none() {
            return Err(ConstructError::UnresolvedReference {
                message: format!(
                    "class '{}' is still a lazy stub, forward reference unresolved",
                    cls_name
                ),
            });
        }

        // pyclass downcast（类型检查，不执行协议）；失败文本保留 PyErr。
        let schema: Py<CompiledSchema> = compiled
            .downcast::<CompiledSchema>()
            .map_err(|e| ConstructError::UnresolvedReference {
                message: format!(
                    "'_construct_compiled' of class '{}' is not a CompiledSchema: {}",
                    cls_name, e
                ),
            })?
            .clone()
            .unbind();

        // 3. 只缓存弱引用（OnceLock::set 失败说明并发已被填充，无碍）。
        //    schema 被回收后缓存 upgrade 返回 None，回到步骤 2 重新解析。
        if let Ok(weak) = WeakPy::new(py, compiled.as_any()) {
            let _ = self.schema_cache.set(weak);
        }
        Ok(schema)
    }
}

impl StructRefNode {
    /// GC traverse：访问弱类引用持有的 weakref 对象与弱 schema 缓存对象。
    ///
    /// 二者都是本节点 own 的普通 Python 对象（不是被弱引用的目标类/schema），
    /// 必须 visit 才能让 GC 正确计算引用计数；目标本身按弱引用语义不计强边。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self { cls, schema_cache } = self;
        cls.visit_py(visit)?;
        if let Some(weak) = schema_cache.get() {
            weak.visit_py(visit)?;
        }
        Ok(())
    }
}

impl Construct for StructRefNode {
    fn parse<'py>(
        &self,
        py: Python<'py>,
        stream: &mut ParseStream<'_>,
        ctx: &mut Context<'py>,
        path: &mut Path,
    ) -> Result<Py<PyAny>, ConstructError> {
        let schema = self.resolve_schema(py)?;
        let schema_bound = schema.bind(py);
        let root = schema_bound.get().root();

        // 当内层结构含表达式时，创建 child context 隔离 dict/expr_values，
        // 避免内层表达式污染外层的 context（expr_values、PyDict 字段）。
        //
        // child_ctx 用 new_child_placeholder（零 PyDict 分配），内层
        // StructNode.parse 会先创建实例并 inject 实例 dict 到 child_ctx。
        // parent 链保持正确（用于嵌套 `_` 引用）。
        let inner_has_expr = root.has_expressions();
        if inner_has_expr {
            let mut child_ctx = Context::new_child_placeholder(ctx);
            root.parse(py, stream, &mut child_ctx, path)
        } else {
            // 无表达式的内层：直接用传入的 ctx（placeholder），内层不读写 ctx。
            root.parse(py, stream, ctx, path)
        }
    }

    fn build(
        &self,
        py: Python<'_>,
        obj: &Bound<'_, PyAny>,
        stream: &mut BuildStream,
        ctx: &mut Context<'_>,
        path: &mut Path,
    ) -> Result<(), ConstructError> {
        let schema = self.resolve_schema(py)?;
        let schema_bound = schema.bind(py);
        let root = schema_bound.get().root();

        // 同 parse 方向，内层含表达式时创建 child context。
        let inner_has_expr = root.has_expressions();
        if inner_has_expr {
            let mut child_ctx =
                Context::new_child(ctx, py).map_err(|e| ConstructError::Generic {
                    message: format!("failed to create child context for nested StructRef: {}", e),
                    path: path.to_string(),
                })?;
            root.build(py, obj, stream, &mut child_ctx, path)
        } else {
            root.build(py, obj, stream, ctx, path)
        }
    }

    fn sizeof(&self, _ctx: &Context<'_>) -> Result<usize, ConstructError> {
        // sizeof 签名无 py 参数，无法解析引用获取对方 schema。
        // 对应 Python construct 的 SizeofError（嵌套引用大小未知）。
        Err(ConstructError::Generic {
            message: "StructRefNode size cannot be determined without resolving the reference"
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
    use crate::nodes::format_field::{FormatFieldNode, PythonFormat};
    use crate::nodes::struct_node::StructNode;
    use crate::nodes::{Construct, Node};
    use pyo3::types::PyDict;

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

    /// 定义一个简单的 Python 类，用于测试嵌套引用。
    ///
    /// 返回类的 `Py<PyType>`。类有 `__init__(self, x=0, y=0)` 和 `__eq__`。
    fn define_test_class(py: Python<'_>, name: &str, fields: &[&str]) -> Py<PyType> {
        let fields_init = fields
            .iter()
            .map(|f| format!("{}=0", f))
            .collect::<Vec<_>>()
            .join(", ");
        let fields_assign = fields
            .iter()
            .map(|f| format!("self.{} = {}", f, f))
            .collect::<Vec<_>>()
            .join("\n        ");
        let fields_eq = fields
            .iter()
            .map(|f| format!("getattr(other, '{}', None) == self.{}", f, f))
            .collect::<Vec<_>>()
            .join(" and ");

        let code = format!(
            r#"
class {name}:
    def __init__(self, {fields_init}):
        {fields_assign}
    def __repr__(self):
        return '{name}(' + ', '.join(f'{{k}}={{v}}' for k, v in vars(self).items()) + ')'
    def __eq__(self, other):
        if not isinstance(other, {name}):
            return False
        return {fields_eq}
"#,
            name = name,
            fields_init = fields_init,
            fields_assign = fields_assign,
            fields_eq = fields_eq,
        );

        let globals = PyDict::new_bound(py);
        py.run_bound(&code, Some(&globals), None)
            .unwrap_or_else(|e| panic!("failed to define class: {}", e));
        globals
            .get_item(name)
            .expect("get_item ok")
            .unwrap_or_else(|| panic!("class {} not found after definition", name))
            .extract::<Py<PyType>>()
            .expect("extract Py<PyType>")
    }

    /// 构造一个单字段（Int8ub）的 Inner CompiledSchema 并安装到类上。
    fn install_schema_for_class(
        py: Python<'_>,
        cls: &Py<PyType>,
        fields: Vec<(String, Node)>,
    ) -> Py<CompiledSchema> {
        // 将 String 字段名转换为 StructField（interned + mode=Rw）。
        use crate::nodes::struct_node::{FieldMode, StructField, ValueKind};
        let struct_fields = fields
            .into_iter()
            .map(|(name, node)| {
                let kind = ValueKind::classify(py, &node, false);
                StructField {
                    name: crate::nodes::struct_node::FieldName::new(py, name),
                    node,
                    mode: FieldMode::Rw,
                    kind,
                }
            })
            .collect();
        let root = Node::Struct(StructNode::new(
            py,
            struct_fields,
            cls.clone_ref(py),
            false,
            false,
        ));
        let schema = CompiledSchema::new(root, cls.clone_ref(py), py, Vec::new());
        let schema_py = Py::new(py, schema).expect("Py::new schema");
        cls.bind(py)
            .setattr("_construct_compiled", schema_py.clone_ref(py))
            .expect("setattr _construct_compiled");
        schema_py
    }

    /// 构造一个 Int8ub 节点。
    fn u8_node() -> Node {
        Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big))
    }

    // ======================================================================
    // 基本 parse/build
    // ======================================================================

    #[test]
    fn parse_returns_instance_not_dict() {
        // 关键验证：parse 返回对方类的实例（通过 Rust→Python 回调构造），
        // 而非裸 dict。
        with_py(|py| {
            let inner_cls = define_test_class(py, "Inner", &["x"]);
            install_schema_for_class(py, &inner_cls, vec![("x".to_string(), u8_node())]);

            let struct_ref = StructRefNode::new(inner_cls.clone_ref(py));
            let mut stream = ParseStream::new(&[0x05]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();

            let result = struct_ref
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");

            // 验证是 Inner 实例
            let result_bound = result.bind(py);
            assert!(
                result_bound
                    .is_instance(inner_cls.bind(py))
                    .expect("is_instance"),
                "result should be an Inner instance"
            );
            // 验证字段值
            let x: i64 = result_bound
                .getattr("x")
                .expect("getattr x")
                .extract()
                .expect("extract x");
            assert_eq!(x, 5);
        });
    }

    #[test]
    fn build_writes_from_instance_attributes() {
        with_py(|py| {
            let inner_cls = define_test_class(py, "Inner", &["x"]);
            install_schema_for_class(py, &inner_cls, vec![("x".to_string(), u8_node())]);

            let struct_ref = StructRefNode::new(inner_cls.clone_ref(py));

            // 构造 Inner 实例（x=200）
            let instance = inner_cls.bind(py).call((), None).expect("call default");
            instance.setattr("x", 200).expect("setattr x");

            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            struct_ref
                .build(py, &instance, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[200]);
        });
    }

    #[test]
    fn round_trip_preserves_instance() {
        with_py(|py| {
            let inner_cls = define_test_class(py, "Inner", &["x"]);
            install_schema_for_class(py, &inner_cls, vec![("x".to_string(), u8_node())]);

            let struct_ref = StructRefNode::new(inner_cls.clone_ref(py));
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();

            // build 实例 x=42
            let instance = inner_cls.bind(py).call((), None).expect("call");
            instance.setattr("x", 42).expect("set x");
            let mut stream = BuildStream::new();
            struct_ref
                .build(py, &instance, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.into_bytes();
            assert_eq!(bytes, &[42]);

            // parse 回来
            let mut pstream = ParseStream::new(&bytes);
            let result = struct_ref
                .parse(py, &mut pstream, &mut ctx, &mut path)
                .expect("parse");
            // 验证实例相等
            let result_eq = instance.eq(result.bind(py)).expect("eq");
            assert!(result_eq, "parsed instance should equal original");
        });
    }

    // ======================================================================
    // 多字段嵌套引用
    // ======================================================================

    #[test]
    fn multi_field_nested_parse_and_build() {
        with_py(|py| {
            let point_cls = define_test_class(py, "Point", &["x", "y"]);
            install_schema_for_class(
                py,
                &point_cls,
                vec![("x".to_string(), u8_node()), ("y".to_string(), u8_node())],
            );

            let struct_ref = StructRefNode::new(point_cls.clone_ref(py));

            // parse b'\x01\x02'
            let mut stream = ParseStream::new(&[0x01, 0x02]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = struct_ref
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let result_bound = result.bind(py);
            assert!(
                result_bound
                    .is_instance(point_cls.bind(py))
                    .expect("is_instance"),
                "should be Point"
            );
            let x: i64 = result_bound.getattr("x").unwrap().extract().unwrap();
            let y: i64 = result_bound.getattr("y").unwrap().extract().unwrap();
            assert_eq!(x, 1);
            assert_eq!(y, 2);

            // build
            let instance = point_cls.bind(py).call((), None).expect("call");
            instance.setattr("x", 1).unwrap();
            instance.setattr("y", 2).unwrap();
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            struct_ref
                .build(py, &instance, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[1, 2]);
        });
    }

    // ======================================================================
    // 嵌套结构：外层 Struct + 内层 StructRef
    // ======================================================================

    #[test]
    fn outer_struct_with_inner_structref() {
        with_py(|py| {
            // Inner: { x: Int8ub }
            let inner_cls = define_test_class(py, "Inner", &["x"]);
            install_schema_for_class(py, &inner_cls, vec![("x".to_string(), u8_node())]);

            // Outer: { tag: Int8ub, inner: Inner }
            // Outer 是用户类实例：parse 产出 Outer 实例
            let outer_cls = define_test_class(py, "Outer", &["tag", "inner"]);
            let outer_fields = vec![
                ("tag".to_string(), u8_node()),
                (
                    "inner".to_string(),
                    Node::StructRef(StructRefNode::new(inner_cls.clone_ref(py))),
                ),
            ];
            // 用 install_schema_for_class 复用 intern + StructNode::new 装配逻辑
            install_schema_for_class(py, &outer_cls, outer_fields);

            // parse b'\xAA\x05'
            let outer_root = outer_cls.bind(py).getattr("_construct_compiled").unwrap();
            let outer_schema_ref: Py<CompiledSchema> = outer_root.extract().unwrap();
            let root_node = outer_schema_ref.bind(py).get().root();

            let mut stream = ParseStream::new(&[0xAA, 0x05]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = root_node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // parse 返回 Outer 类实例（不是 dict）
            let inst = result.bind(py);
            assert!(
                inst.is_instance(outer_cls.bind(py)).expect("is_instance"),
                "should be Outer instance"
            );
            let tag: i64 = inst.getattr("tag").unwrap().extract().unwrap();
            assert_eq!(tag, 0xAA);
            // inner 应该是 Inner 实例（StructRef 委托对方 root.parse 构造）
            let inner_obj = inst.getattr("inner").unwrap();
            assert!(
                inner_obj
                    .is_instance(inner_cls.bind(py))
                    .expect("is_instance"),
                "inner should be Inner instance"
            );
            let x: i64 = inner_obj.getattr("x").unwrap().extract().unwrap();
            assert_eq!(x, 5);
        });
    }

    // ======================================================================
    // 未解析引用 → UnresolvedReference
    // ======================================================================

    #[test]
    fn unresolved_when_attribute_missing() {
        // 类无 _construct_compiled 属性
        with_py(|py| {
            let cls = py
                .eval_bound("type('NoCompiled', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let struct_ref = StructRefNode::new(cls);

            let mut stream = ParseStream::new(&[0x01]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = struct_ref
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            assert!(
                matches!(err, ConstructError::UnresolvedReference { .. }),
                "expected UnresolvedReference, got {:?}",
                err
            );
        });
    }

    #[test]
    fn unresolved_when_attribute_is_none() {
        // _construct_compiled 存在但为 None（延迟桩未解析）
        with_py(|py| {
            let cls = py
                .eval_bound("type('Stub', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            cls.bind(py)
                .setattr("_construct_compiled", py.None())
                .unwrap();

            let struct_ref = StructRefNode::new(cls);
            let mut stream = ParseStream::new(&[0x01]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = struct_ref
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            match err {
                ConstructError::UnresolvedReference { message } => {
                    assert!(
                        message.contains("lazy stub") || message.contains("unresolved"),
                        "message should mention lazy stub: {}",
                        message
                    );
                }
                other => panic!("expected UnresolvedReference, got {:?}", other),
            }
        });
    }

    #[test]
    fn unresolved_when_attribute_is_wrong_type() {
        // _construct_compiled 存在但不是 CompiledSchema
        with_py(|py| {
            let cls = py
                .eval_bound("type('Wrong', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract");
            // 设置为字符串而非 CompiledSchema
            cls.bind(py)
                .setattr("_construct_compiled", "not a schema")
                .unwrap();

            let struct_ref = StructRefNode::new(cls);
            let mut stream = ParseStream::new(&[0x01]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = struct_ref
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            assert!(
                matches!(err, ConstructError::UnresolvedReference { .. }),
                "expected UnresolvedReference, got {:?}",
                err
            );
        });
    }

    // ======================================================================
    // 缓存机制
    // ======================================================================

    #[test]
    fn schema_cache_avoids_repeated_lookup() {
        // 首次 resolve_schema 后弱缓存命中：在 schema 仍被调用方强持的前提下，
        // 删除 _construct_compiled 属性后再次 parse 仍应成功（用弱缓存 upgrade）。
        with_py(|py| {
            let inner_cls = define_test_class(py, "Cached", &["x"]);
            // 保留 schema 强引用（模拟调用方/其他持有者保活）；弱缓存本身不是强根。
            let _schema_keepalive =
                install_schema_for_class(py, &inner_cls, vec![("x".to_string(), u8_node())]);

            let struct_ref = StructRefNode::new(inner_cls.clone_ref(py));

            // 第一次 parse（填充缓存）
            let mut stream = ParseStream::new(&[0x01]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let r1 = struct_ref
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("first parse");
            let x1: i64 = r1.bind(py).getattr("x").unwrap().extract().unwrap();
            assert_eq!(x1, 1);

            // 删除 _construct_compiled 属性
            inner_cls
                .bind(py)
                .delattr("_construct_compiled")
                .expect("delattr");

            // 第二次 parse（应从缓存读取，不依赖属性）
            let mut stream2 = ParseStream::new(&[0x02]);
            let mut ctx2 = Context::new_root(py).expect("ctx");
            let mut path2 = Path::new();
            let r2 = struct_ref
                .parse(py, &mut stream2, &mut ctx2, &mut path2)
                .expect("second parse (cached)");
            let x2: i64 = r2.bind(py).getattr("x").unwrap().extract().unwrap();
            assert_eq!(x2, 2);
        });
    }

    // ======================================================================
    // sizeof
    // ======================================================================

    #[test]
    fn sizeof_returns_err_because_cannot_resolve_without_gil() {
        with_py(|py| {
            let cls = define_test_class(py, "Sized", &["x"]);
            install_schema_for_class(py, &cls, vec![("x".to_string(), u8_node())]);
            let struct_ref = StructRefNode::new(cls);
            let ctx = Context::new_root(py).expect("ctx");
            let err = struct_ref.sizeof(&ctx).expect_err("should fail");
            assert!(matches!(err, ConstructError::Generic { .. }));
        });
    }

    // ======================================================================
    // 访问器
    // ======================================================================

    #[test]
    fn cls_returns_stored_class_reference() {
        with_py(|py| {
            let cls = py
                .eval_bound("type('Foo', (), {})", None, None)
                .expect("type")
                .extract::<Py<PyType>>()
                .expect("extract");
            let node = StructRefNode::new(cls.clone_ref(py));
            assert!(node.cls().upgrade(py).expect("class alive").is(&cls));
        });
    }
}

#[cfg(test)]
mod tp_dict_tests {
    use super::*;

    /// 直接读 `tp_dict` 取类命名空间：对类 setattr 后命中；不经过用户元类
    /// `__getattribute__`（会抛错）。
    #[test]
    fn tp_dict_read_class_namespace_without_metaclass_dispatch() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(
                "Meta = type('Meta', (type,), {'__getattribute__': lambda s, n: (_ for _ in ()).throw(KeyboardInterrupt())})\nHost = Meta('Host', (object,), {'_construct_compiled': 42})",
                Some(&globals),
                None,
            )
            .unwrap();
            let cls = globals.get_item("Host").unwrap().unwrap();
            let cls_type = cls.downcast::<PyType>().unwrap();
            let tp_dict = unsafe { (*cls_type.as_type_ptr()).tp_dict };
            let dict_bound = unsafe { Bound::from_borrowed_ptr(py, tp_dict) };
            let d = dict_bound
                .downcast::<pyo3::types::PyDict>()
                .expect("tp_dict is a dict");
            let v: i64 = d
                .get_item("_construct_compiled")
                .unwrap()
                .unwrap()
                .extract()
                .unwrap();
            assert_eq!(v, 42);
            assert!(crate::value_gate::type_dict_lookup(cls_type, "_construct_compiled").is_some());
        });
    }
}
