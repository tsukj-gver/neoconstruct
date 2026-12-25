//! 层/职责：L6b 复合节点 —— 嵌套 StructMixin 引用（运行期经类取计划）。
//! StructRefNode：嵌套引用节点。
//!
//! ## 用途
//!
//! 引用另一个 `StructMixin` 子类的执行树，用于嵌套结构（`Outer.inner: Inner`）。
//! 存储类的**弱引用**（[`WeakClass`]），运行时经解析器获取对方当前的
//! [`ExecutionPlan`](crate::plan::ExecutionPlan) —— 这保证互相引用（NodeA↔NodeB）可行，
//! 同时不会形成 `类 -> CompiledSchema -> Node -> 类` 的 GC 不可见强环。
//!
//! ## resolve_schema 机制（关键设计）
//!
//! StructRef 存**类的弱引用**（[`WeakClass`]）而非类强引用/编译产物引用。原因：
//! - **互相引用场景**（NodeA.peer: NodeB，NodeB.peer: NodeA）：NodeA 编译时 NodeB
//!   可能尚未完成编译。若存编译产物引用，NodeA 编译时无法获取 NodeB 的产物。
//!   存类弱引用，NodeA 编译成功（不增加 NodeB 类强引用；嵌套类由外层类在
//!   Python 描述符中的强引用保持存活，见 `lifecycle` 模块说明）。
//! - **运行时解析**：节点不缓存旧树根；parse/build/sizeof 统一走解析器的注册表条目与
//!   类弱引用校验。注册表快路径命中当前纪元条目；未命中/失效时回退读目标类当前的
//!   `_construct_compiled` 并回填。类已回收/未编译/延迟桩返回 `UnresolvedReference`。
//! - **重编译可见性**：解析器条目由仓内发布写点替换；没有独立于当前计划的旧 root 缓存。
//!
//! ## parse 委托
//!
//! StructRefNode.parse 直接委托对方 root StructNode.parse——对方 root 内部已通过
//! 借用实例 `__dict__` 流程构造实例（create_class → getattr `__dict__` → 填充 dict）。无需 Rust→Python 回调。
//! 内层含表达式时创建 `new_child_placeholder`（零 PyDict 分配），内层 parse
//! 自行 inject 实例 dict。

// clippy 对 thread_local! 宏误报 missing_const_for_thread_local（初始化器已是 const）。
#![allow(clippy::missing_const_for_thread_local)]

use crate::context::Context;
use crate::error::ConstructError;
use crate::lifecycle::WeakClass;
use crate::path::Path;
use crate::plan::ExecutionPlan;
use crate::resolver;
use crate::schema::CompiledSchema;
use crate::stream::{BuildStream, ParseStream};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyType};
use std::sync::Arc;

use super::{Construct, PyTraverseError, PyVisit};

/// 引用另一个 `StructMixin` 子类的执行树，用于嵌套结构。
///
/// 节点只持用户类的弱引用；parse/build/sizeof 通过解析器获取目标类当前
/// 已发布的执行计划（不缓存树根，因此内层重编译后立即看到新计划）。
#[derive(Debug)]
pub struct StructRefNode {
    cls: WeakClass,
}

impl StructRefNode {
    pub fn new(cls: Py<PyType>) -> Self {
        let cls_weak = Python::with_gil(|py| WeakClass::new_lossy(py, cls.bind(py)));
        #[cfg(test)]
        {
            std::mem::forget(cls);
        }
        let node = Self { cls: cls_weak };
        Python::with_gil(|py| node.precheck_links(py));
        node
    }

    /// 发布链条预检：只确认目标类弱引用可升级，不读注册表/当前句柄，也不报错。
    /// 未解析目标留到运行期以 `UnresolvedReference` 报告。
    pub(crate) fn precheck_links(&self, py: Python<'_>) {
        let _ = self.cls.upgrade(py);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cls(&self) -> &WeakClass {
        &self.cls
    }

    fn unresolved_error(
        &self,
        py: Python<'_>,
        cls: &Bound<'_, PyType>,
        cls_name: &str,
    ) -> Option<ConstructError> {
        let tp_dict = unsafe { (*cls.as_type_ptr()).tp_dict };
        if tp_dict.is_null() {
            return None;
        }
        let dict_bound = unsafe { Bound::from_borrowed_ptr(py, tp_dict) };
        let dict = dict_bound.downcast::<PyDict>().ok()?;
        let compiled = match dict.get_item("_construct_compiled").ok()? {
            Some(value) => value,
            None => {
                return Some(ConstructError::UnresolvedReference {
                    message: format!(
                        "class '{}' has no '_construct_compiled' attribute \
                         (not a StructMixin subclass?)",
                        cls_name
                    ),
                })
            }
        };
        if compiled.is_none() {
            return Some(ConstructError::UnresolvedReference {
                message: format!(
                    "class '{}' is still a lazy stub, forward reference unresolved",
                    cls_name
                ),
            });
        }
        if let Err(error) = compiled.downcast::<CompiledSchema>() {
            return Some(ConstructError::UnresolvedReference {
                message: format!(
                    "'_construct_compiled' of class '{}' is not a CompiledSchema: {}",
                    cls_name, error
                ),
            });
        }
        None
    }

    /// 解析目标类当前的执行计划：经注册表校验/回填，失败时保留旧错误分类与文案。
    fn resolve_plan(&self, py: Python<'_>) -> Result<Arc<ExecutionPlan>, ConstructError> {
        if let Some(plan) = resolver::resolve_cached_weak(&self.cls) {
            return Ok(plan);
        }
        let cls = self
            .cls
            .upgrade(py)
            .ok_or_else(|| ConstructError::UnresolvedReference {
                message: format!(
                    "class '{}' referenced by StructRef is no longer alive \
                     (weak reference was cleared)",
                    self.cls.name()
                ),
            })?;
        let cls_bound = cls.bind(py);
        resolver::resolve(py, cls_bound).map_err(|error| match error {
            ConstructError::UnresolvedReference { message } => self
                .unresolved_error(py, cls_bound, self.cls.name())
                .unwrap_or(ConstructError::UnresolvedReference { message }),
            other => other,
        })
    }

    /// GC traverse：访问弱类引用持有的 weakref 对象。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self { cls } = self;
        cls.visit_py(visit)
    }
}

/// `StructRefNode::sizeof` 的嵌套深度守卫：thread_local 计数 + RAII，
/// 成功 / `Err(?)` 早退 / panic 栈展开 / 重入都由 Drop 恢复。sizeof 非热路径。
struct SizeofDepthGuard;

thread_local! {
    static SIZEOF_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const SIZEOF_DEPTH_LIMIT: u32 = 64;

impl SizeofDepthGuard {
    fn enter() -> Result<Self, ConstructError> {
        SIZEOF_DEPTH.with(|d| {
            let n = d.get();
            if n >= SIZEOF_DEPTH_LIMIT {
                Err(ConstructError::Sizeof {
                    message: "sizeof nesting exceeds 64 levels".to_string(),
                    path: String::new(),
                })
            } else {
                d.set(n + 1);
                Ok(SizeofDepthGuard)
            }
        })
    }
}

impl Drop for SizeofDepthGuard {
    fn drop(&mut self) {
        SIZEOF_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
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
        let plan = self.resolve_plan(py)?;
        let root = plan.root();

        // 嵌套 Struct 独立 Context（独立 frame、空 locals、无父指针）；
        // 内层 StructNode 自行 begin_frame（needs_frame），无 frame 时零分配。
        let mut inner_ctx = Context::new_struct_context(ctx);
        root.parse(py, stream, &mut inner_ctx, path)
    }

    fn build(
        &self,
        py: Python<'_>,
        obj: &Bound<'_, PyAny>,
        stream: &mut BuildStream,
        ctx: &mut Context<'_>,
        path: &mut Path,
    ) -> Result<(), ConstructError> {
        let plan = self.resolve_plan(py)?;
        let root = plan.root();

        // 同 parse 方向：独立 Context；内层 needs_frame 时由本层创建 scratch sink
        // （内层 StructNode::build 不能在 &mut Context 上新建 sink）。
        let mut inner_ctx = if plan.summary().needs_frame {
            Context::new_struct_context_with_sink(ctx, py).map_err(|e| ConstructError::Generic {
                message: format!("failed to create child context for nested StructRef: {}", e),
                path: path.to_string(),
            })?
        } else {
            Context::new_struct_context(ctx)
        };
        root.build(py, obj, stream, &mut inner_ctx, path)
    }

    /// 读类**当前**计划的 `static_size`（经解析器，内层重编译后立即反映）；
    /// 无静态大小 → `Sizeof`。内层 static_size 已在其编译期递归算好，不再向下递归；
    /// 深度守卫仅防御手工节点环/未来变体。
    fn sizeof(&self, py: Python<'_>, _ctx: &Context<'_>) -> Result<usize, ConstructError> {
        let _guard = SizeofDepthGuard::enter()?;
        let plan = self.resolve_plan(py)?;
        plan.summary()
            .static_size
            .ok_or_else(|| ConstructError::Sizeof {
                message: format!("nested struct '{}' has no static size", self.cls.name()),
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
        let _lock = crate::resolver::test_lock();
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
            .map(|(name, node)| StructField {
                name: crate::nodes::struct_node::FieldName::new(py, name),
                node,
                mode: FieldMode::Rw,
                kind: ValueKind::Instance {
                    expr_derived: false,
                },
            })
            .collect();
        let root = Node::Struct(StructNode::new(
            py,
            struct_fields,
            cls.clone_ref(py),
            false,
            false,
        ));
        let plan = crate::schema::PlanSummary {
            uses_expr: false,
            needs_frame: false,
            claimed_sites: std::sync::Arc::from([]),
            static_size: None,
        };
        let schema_py = CompiledSchema::new_owner(py, cls.bind(py), root, Vec::new(), plan)
            .expect("new_owner schema");
        cls.bind(py)
            .setattr("_construct_compiled", schema_py.clone_ref(py))
            .expect("setattr _construct_compiled");
        crate::resolver::publish_schema(py, cls.bind(py), schema_py.bind(py))
            .expect("publish _construct_compiled");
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
            let root_node = outer_schema_ref.bind(py).get().plan().root();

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
    fn unpublishing_current_handle_invalidates_resolver_entry() {
        // 仓内写点必须 unpublish（删条目并置 None）；之后 parse 必须报错。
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

            crate::resolver::unpublish_schema(py, inner_cls.bind(py)).expect("unpublish");

            // 第二次 parse：unpublish 后条目与属性均不存在 → UnresolvedReference。
            let mut stream2 = ParseStream::new(&[0x02]);
            let mut ctx2 = Context::new_root(py).expect("ctx");
            let mut path2 = Path::new();
            let err = struct_ref
                .parse(py, &mut stream2, &mut ctx2, &mut path2)
                .expect_err("must not resolve a deleted current handle from a stale entry");
            assert!(
                matches!(err, ConstructError::UnresolvedReference { .. }),
                "expected UnresolvedReference, got {:?}",
                err
            );
        });
    }

    // ======================================================================
    // sizeof
    // ======================================================================

    // ------------------------------------------------------------------
    // sizeof 读当前计划、RAII 深度守卫、嵌套静态大小
    // ------------------------------------------------------------------

    fn sizeof_of(node: &StructRefNode, py: Python<'_>) -> Result<usize, ConstructError> {
        let ctx = Context::placeholder(py);
        node.sizeof(py, &ctx)
    }

    #[test]
    fn sizeof_reads_current_schema_static_size() {
        with_py(|py| {
            let cls = define_test_class(py, "Sized", &["x"]);
            let _keep = install_schema_for_class(py, &cls, vec![("x".to_string(), u8_node())]);
            let node = StructRefNode::new(cls);
            assert_eq!(sizeof_of(&node, py).expect("static size"), 1);
        });
    }

    #[test]
    fn precheck_links_accepts_unpublished_target_without_error() {
        with_py(|py| {
            let cls = define_test_class(py, "PrecheckUnpublished", &["x"]);
            let node = StructRefNode::new(cls.clone_ref(py));
            node.precheck_links(py);
            let error = node.resolve_plan(py).expect_err("no current handle");
            assert!(
                matches!(error, ConstructError::UnresolvedReference { .. }),
                "expected UnresolvedReference, got {:?}",
                error
            );
        });
    }

    #[test]
    fn shared_plan_arc_adds_no_python_traversal_entries_during_structref_parse() {
        with_py(|py| {
            let inner_cls = define_test_class(py, "SharedArcInner", &["x"]);
            let inner_schema =
                install_schema_for_class(py, &inner_cls, vec![("x".to_string(), u8_node())]);
            let plan = inner_schema.bind(py).borrow().plan().clone();
            assert_eq!(std::sync::Arc::strong_count(&plan), 2);
            let gc = py.import_bound("gc").expect("gc module");
            let referents = gc.getattr("get_referents").expect("get_referents");
            let before = referents
                .call1((inner_schema.bind(py),))
                .expect("referents before")
                .len()
                .expect("referents before length");

            let node = StructRefNode::new(inner_cls.clone_ref(py));
            let mut stream = ParseStream::new(&[0x07]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let parsed = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            assert_eq!(
                parsed
                    .bind(py)
                    .getattr("x")
                    .expect("x")
                    .extract::<i64>()
                    .expect("i64"),
                7
            );
            let after = referents
                .call1((inner_schema.bind(py),))
                .expect("referents after")
                .len()
                .expect("referents after length");
            assert_eq!(
                before, after,
                "shared Arc must not add a Python GC traversal entry"
            );
            assert_eq!(std::sync::Arc::strong_count(&plan), 2);
            drop(plan);
            assert_eq!(
                std::sync::Arc::strong_count(inner_schema.bind(py).borrow().plan()),
                1
            );
        });
    }

    #[test]
    fn shared_plan_arc_does_not_keep_structref_owner_class_alive() {
        with_py(|py| {
            let cls = define_test_class(py, "SharedArcOwner", &["x"]);
            let weak_target = WeakClass::new(py, cls.bind(py)).expect("weak target");
            let root = Node::StructRef(StructRefNode {
                cls: WeakClass::new(py, cls.bind(py)).expect("weak structref"),
            });
            let schema = CompiledSchema::new_owner(
                py,
                cls.bind(py),
                root,
                Vec::new(),
                crate::schema::PlanSummary {
                    uses_expr: false,
                    needs_frame: false,
                    static_size: None,
                    claimed_sites: std::sync::Arc::from([]),
                },
            )
            .expect("new_owner");
            let plan = std::sync::Arc::clone(schema.bind(py).get().plan());
            assert_eq!(std::sync::Arc::strong_count(&plan), 2);

            drop(schema);
            drop(cls);
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("collect class");
            assert!(
                weak_target.target_ptr().is_none(),
                "shared Arc kept owner class alive"
            );
            assert_eq!(std::sync::Arc::strong_count(&plan), 1);
            drop(plan);
        });
    }

    #[test]
    fn sizeof_reflects_recompile_while_outer_static_size_stays_cached() {
        with_py(|py| {
            let inner_cls = define_test_class(py, "Inner", &["a"]);
            let old_schema =
                install_schema_for_class(py, &inner_cls, vec![("a".to_string(), u8_node())]);
            let inner_ref = StructRefNode::new(inner_cls.clone_ref(py));
            // 先走一次 parse 路径建立解析器条目（旧 schema）。
            {
                let mut stream = ParseStream::new(&[0x01]);
                let mut ctx = Context::new_root(py).expect("ctx");
                let mut path = Path::new();
                inner_ref
                    .parse(py, &mut stream, &mut ctx, &mut path)
                    .expect("parse");
            }
            // 外层：x + inner(1) → 编译期 static_size = Some(2)。
            let outer_cls = define_test_class(py, "Outer", &["x", "inner"]);
            let outer_schema = install_schema_for_class(
                py,
                &outer_cls,
                vec![
                    ("x".to_string(), u8_node()),
                    (
                        "inner".to_string(),
                        Node::StructRef(StructRefNode::new(inner_cls.clone_ref(py))),
                    ),
                ],
            );
            assert_eq!(
                outer_schema.bind(py).borrow().plan().summary().static_size,
                Some(2)
            );
            // 内层重编译为 2 字段（旧 schema 仍存活，但当前计划已替换）。
            let _new_schema = install_schema_for_class(
                py,
                &inner_cls,
                vec![("a".to_string(), u8_node()), ("b".to_string(), u8_node())],
            );
            drop(_new_schema);
            // sizeof 读当前计划 → 2。
            assert_eq!(sizeof_of(&inner_ref, py).expect("recompiled size"), 2);
            // 外层 static_size 仍是外层编译期缓存（不随内层重编译刷新，既有语义）。
            assert_eq!(
                outer_schema.bind(py).borrow().plan().summary().static_size,
                Some(2)
            );
            drop(old_schema);
        });
    }

    #[test]
    fn three_level_nested_all_static_sums() {
        with_py(|py| {
            let c = define_test_class(py, "C", &["v"]);
            let _cs = install_schema_for_class(py, &c, vec![("v".to_string(), u8_node())]);
            let b = define_test_class(py, "B", &["c", "v"]);
            let _bs = install_schema_for_class(
                py,
                &b,
                vec![
                    (
                        "c".to_string(),
                        Node::StructRef(StructRefNode::new(c.clone_ref(py))),
                    ),
                    ("v".to_string(), u8_node()),
                ],
            );
            assert_eq!(_bs.bind(py).borrow().plan().summary().static_size, Some(2));
            let a = define_test_class(py, "A", &["b", "v"]);
            let asch = install_schema_for_class(
                py,
                &a,
                vec![
                    (
                        "b".to_string(),
                        Node::StructRef(StructRefNode::new(b.clone_ref(py))),
                    ),
                    ("v".to_string(), u8_node()),
                ],
            );
            assert_eq!(asch.bind(py).borrow().plan().summary().static_size, Some(3));
        });
    }

    #[test]
    fn sizeof_errors_are_sizeof_or_unresolved_not_generic() {
        with_py(|py| {
            // 内层无静态大小（GreedyBytes）→ Sizeof。
            let dyn_cls = define_test_class(py, "Dyn", &["g"]);
            let _keep = install_schema_for_class(
                py,
                &dyn_cls,
                vec![(
                    "g".to_string(),
                    Node::GreedyBytes(crate::nodes::GreedyBytesNode::new()),
                )],
            );
            let err = sizeof_of(&StructRefNode::new(dyn_cls), py).expect_err("no static size");
            assert!(matches!(err, ConstructError::Sizeof { .. }), "{:?}", err);
            // 无 _construct_compiled → UnresolvedReference（沿用 resolver 分类）。
            let bare: Py<PyType> = py
                .eval_bound("type('Bare', (), {})", None, None)
                .unwrap()
                .extract()
                .unwrap();
            let err = sizeof_of(&StructRefNode::new(bare), py).expect_err("unresolved");
            assert!(
                matches!(err, ConstructError::UnresolvedReference { .. }),
                "{:?}",
                err
            );
        });
    }

    #[test]
    fn u1_wrappers_over_static_structref_now_sized() {
        // 包装器的 inner.sizeof 由失败变可算。
        use crate::nodes::array::{ArrayNode, CountSource};
        use crate::nodes::bytewise::BytewiseNode;
        with_py(|py| {
            let cls = define_test_class(py, "Sized", &["a", "b"]);
            let _keep = install_schema_for_class(
                py,
                &cls,
                vec![("a".to_string(), u8_node()), ("b".to_string(), u8_node())],
            );
            let ctx = Context::placeholder(py);
            let bw = BytewiseNode::new(Node::StructRef(StructRefNode::new(cls.clone_ref(py))));
            // Bytewise 报 bit 数（2 字节 → 16），与既有语义一致。
            assert_eq!(bw.sizeof(py, &ctx).expect("bytewise"), 16);
            let arr = ArrayNode::new(
                Node::StructRef(StructRefNode::new(cls)),
                CountSource::Const(3),
                false,
            );
            assert_eq!(arr.sizeof(py, &ctx).expect("array"), 6);
        });
    }

    #[test]
    fn sizeof_depth_guard_is_raii() {
        use std::cell::Cell;
        // 直接操纵 thread_local 计数验证四种路径。
        SIZEOF_DEPTH.with(|d| d.set(0));
        with_py(|py| {
            let cls = define_test_class(py, "Guard", &["x"]);
            let _keep = install_schema_for_class(py, &cls, vec![("x".to_string(), u8_node())]);
            let node = StructRefNode::new(cls);
            // 1) 达到上限 → Err，计数不变。
            SIZEOF_DEPTH.with(|d| d.set(SIZEOF_DEPTH_LIMIT));
            let err = sizeof_of(&node, py).expect_err("limit");
            assert!(matches!(err, ConstructError::Sizeof { .. }));
            assert_eq!(SIZEOF_DEPTH.with(Cell::get), SIZEOF_DEPTH_LIMIT);
            // 2) 上限 -1 → Ok 后计数回到上限 -1。
            SIZEOF_DEPTH.with(|d| d.set(SIZEOF_DEPTH_LIMIT - 1));
            assert_eq!(sizeof_of(&node, py).expect("under limit"), 1);
            assert_eq!(SIZEOF_DEPTH.with(Cell::get), SIZEOF_DEPTH_LIMIT - 1);
            SIZEOF_DEPTH.with(|d| d.set(0));
            // 3) 嵌套进入/退出对称。
            {
                let _g1 = SizeofDepthGuard::enter().unwrap();
                let _g2 = SizeofDepthGuard::enter().unwrap();
                assert_eq!(SIZEOF_DEPTH.with(Cell::get), 2);
            }
            assert_eq!(SIZEOF_DEPTH.with(Cell::get), 0);
            // 4) panic 栈展开后恢复。
            let r = std::panic::catch_unwind(|| {
                let _g = SizeofDepthGuard::enter().unwrap();
                panic!("boom");
            });
            assert!(r.is_err());
            assert_eq!(SIZEOF_DEPTH.with(Cell::get), 0);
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
