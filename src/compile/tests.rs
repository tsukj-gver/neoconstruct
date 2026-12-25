// 单元测试
// ---------------------------------------------------------------------------

use super::*;
use crate::compile::expr_load::parse_expr_ops_from_py;
use crate::constructors::shared::collect_local_names;
use crate::descriptors::{BytesDescriptor, FormatFieldDescriptor, GreedyBytesDescriptor};
use crate::expr::ExprOp;
use crate::nodes::format_field::PythonFormat;
use crate::nodes::Node;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple};
use std::collections::HashMap;

/// 测试用 schema 视图：持有 Python 对象引用，方法经 `Deref` 委托给句柄。
struct TestSchema<'py> {
    bound: pyo3::Bound<'py, CompiledSchema>,
}

impl std::fmt::Debug for TestSchema<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.bound.get().fmt(f)
    }
}

impl<'py> TestSchema<'py> {
    fn into_py(self) -> Py<CompiledSchema> {
        self.bound.unbind()
    }

    fn root(&self) -> &Node {
        self.bound.get().plan().root().as_ref()
    }
}

impl std::ops::Deref for TestSchema<'_> {
    type Target = CompiledSchema;

    fn deref(&self) -> &CompiledSchema {
        self.bound.get()
    }
}

fn compile_schema_test<'py>(
    py: Python<'py>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    bitwise: bool,
) -> PyResult<TestSchema<'py>> {
    let handle: Py<CompiledSchema> =
        super::compile_schema(py, cls, field_names, descriptors, modes, bitwise)?;
    Ok(TestSchema {
        bound: handle.into_bound(py),
    })
}

fn compile_schema_py_test<'py>(
    py: Python<'py>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    bitwise: bool,
    site_programs: Option<Vec<Option<Py<PyAny>>>>,
) -> PyResult<TestSchema<'py>> {
    let handle: Py<CompiledSchema> = super::compile_schema_py(
        py,
        cls,
        field_names,
        descriptors,
        modes,
        bitwise,
        site_programs,
    )?;
    Ok(TestSchema {
        bound: handle.into_bound(py),
    })
}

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
    Python::with_gil(|py| {
        // cargo 单测不经 #[pymodule]：手动挂 pyclass 描述符的 __constructor_id__。
        let _ = crate::constructors::ensure_type_ids(py);
        f(py)
    })
}

/// 创建一个简单的 Python 类型对象（用于 compile_schema 的 cls 参数）。
fn make_dummy_class<'py>(py: Python<'py>, _name: &str) -> Bound<'py, PyType> {
    let code = format!("type('{}', (), {{}})", _name);
    py.eval_bound(&code, None, None)
        .expect("create type")
        .downcast_into::<PyType>()
        .expect("is PyType")
}

// 测试用 StructMixin 基类桩：StructRef 按**真实类型对象身份**（MRO 含 `neoconstruct._mixin`
// 的 StructMixin/BitStructMixin）识别；cargo 单测无法导入 Python 包，故把同一基类对象注入 `structmixin_bases`。
// 测试注入的 StructMixin/BitStructMixin 类型身份（StructRef 按真实类型对象身份比较；
// cargo 单测无法导入 Python 包，故用同一基类对象注入 `structmixin_bases`）。
thread_local! {
    static TEST_STRUCT_BASES: std::cell::RefCell<Option<(Py<PyType>, Py<PyType>)>> = const {
        std::cell::RefCell::new(None)
    };
}

/// 读取测试注入的基类（无则 None）。
pub(super) fn structmixin_test_bases(
    py: Python<'_>,
) -> Option<(Bound<'_, PyType>, Bound<'_, PyType>)> {
    let pair = TEST_STRUCT_BASES.with(|b| {
        b.borrow()
            .as_ref()
            .map(|(s, m)| (s.clone_ref(py), m.clone_ref(py)))
    });
    pair.map(|(s, m)| (s.bind(py).clone(), m.bind(py).clone()))
}

/// 测试用 StructMixin 基类桩：首次调用定义 `StructMixin`（及 `BitStructMixin(StructMixin)`）并注入。
fn structmixin_test_base(py: Python<'_>) -> Bound<'_, PyType> {
    if structmixin_test_bases(py).is_some() {
        return TEST_STRUCT_BASES.with(|b| b.borrow().as_ref().unwrap().0.bind(py).clone());
    }
    let globals = pyo3::types::PyDict::new_bound(py);
    py.run_bound(
        "class StructMixin:\n    pass\nclass BitStructMixin(StructMixin):\n    pass\n",
        Some(&globals),
        None,
    )
    .expect("define StructMixin base");
    let sm = globals
        .get_item("StructMixin")
        .unwrap()
        .unwrap()
        .downcast_into::<PyType>()
        .unwrap();
    let bsm = globals
        .get_item("BitStructMixin")
        .unwrap()
        .unwrap()
        .downcast_into::<PyType>()
        .unwrap();
    TEST_STRUCT_BASES.with(|b| *b.borrow_mut() = Some((sm.clone().unbind(), bsm.unbind())));
    sm
}

/// 创建一个 StructMixin 子类模拟类（有 `_construct_compiled` 属性）。
fn make_structmixin_like_class<'py>(py: Python<'py>, name: &str) -> Bound<'py, PyType> {
    let globals = pyo3::types::PyDict::new_bound(py);
    globals
        .set_item("StructMixin", structmixin_test_base(py))
        .unwrap();
    py.run_bound(
        &format!(
            "{name} = type('{name}', (StructMixin,), {{'_construct_compiled': None}})",
            name = name,
        ),
        Some(&globals),
        None,
    )
    .expect("create type");
    globals
        .get_item(name)
        .unwrap()
        .unwrap()
        .downcast_into::<PyType>()
        .expect("is PyType")
}

/// 创建一个 StructMixin 子类模拟类，带 `__init__(self, **kwargs)` 用于 parse 回调。
///
/// `StructRefNode::parse` 会调用 `cls(**dict)` 来构造嵌套实例，
/// 因此类必须接受关键字参数并设置同名属性。真实 StructMixin 子类
/// （`@dataclass`）天然满足此约束，此辅助函数模拟该行为。
fn make_structmixin_class_with_init<'py>(py: Python<'py>, name: &str) -> Bound<'py, PyType> {
    let code = format!(
        r#"
class {name}(StructMixin):
    def __init__(self, **kwargs):
        for k, v in kwargs.items():
            setattr(self, k, v)
    def __repr__(self):
        return '{name}(' + ', '.join(f'{{k}}={{v}}' for k, v in vars(self).items()) + ')'
    def __eq__(self, other):
        return isinstance(other, type(self)) and vars(self) == vars(other)
{name}._construct_compiled = None
"#,
        name = name,
    );
    let globals = pyo3::types::PyDict::new_bound(py);
    globals
        .set_item("StructMixin", structmixin_test_base(py))
        .unwrap();
    py.run_bound(&code, Some(&globals), None)
        .unwrap_or_else(|e| panic!("failed to define class: {}", e));
    globals
        .get_item(name)
        .expect("get_item ok")
        .unwrap_or_else(|| panic!("class {} not found", name))
        .extract::<Py<PyType>>()
        .expect("extract Py<PyType>")
        .into_bound(py)
}
// ======================================================================
// 编译空结构体
// ======================================================================

#[test]
fn compile_empty_schema_produces_empty_struct_node() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Empty");
        let schema = compile_schema_test(py, &cls, vec![], vec![], None, false).expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert!(s.is_empty(), "expected empty struct");
                assert_eq!(s.len(), 0);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// 编译单字段
// ======================================================================

#[test]
fn compile_single_int8ub_field() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Single");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new");
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["address".to_string()],
            vec![desc.into_any()],
            None,
            false,
        )
        .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                let fields = s.fields();
                assert_eq!(fields[0].name.rust_name(), "address");
                match &fields[0].node {
                    Node::FormatField(ff) => {
                        assert_eq!(ff.format(), PythonFormat::UnsignedInt8Big);
                        assert_eq!(ff.length(), 1);
                    }
                    other => panic!("expected FormatField, got {:?}", other),
                }
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// 编译多字段（混合类型）
// ======================================================================

#[test]
fn compile_multi_field_mixed_descriptors() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Multi");
        let int8ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let int16ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
        )
        .expect("Py::new")
        .into_any();
        let bytes4 = Py::new(py, BytesDescriptor::new(4.into_py(py)))
            .expect("Py::new")
            .into_any();
        let greedy = Py::new(py, GreedyBytesDescriptor)
            .expect("Py::new")
            .into_any();

        let names = vec![
            "a".to_string(),
            "b".to_string(),
            "c".to_string(),
            "d".to_string(),
        ];
        let descs = vec![int8ub, int16ub, bytes4, greedy];

        let schema = compile_schema_test(py, &cls, names, descs, None, false).expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 4);
                let fields = s.fields();
                assert!(matches!(fields[0].node, Node::FormatField(_)));
                assert!(matches!(fields[1].node, Node::FormatField(_)));
                assert!(matches!(fields[2].node, Node::Bytes(_)));
                assert!(matches!(fields[3].node, Node::GreedyBytes(_)));
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// 编译嵌套引用（StructRef）
// ======================================================================

#[test]
fn compile_nested_structref() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Outer");
        let inner_cls = make_structmixin_like_class(py, "Inner");
        let inner_cls_py = inner_cls.clone().unbind().into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["inner".to_string()],
            vec![inner_cls_py],
            None,
            false,
        )
        .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                match &s.fields()[0].node {
                    Node::StructRef(sr) => {
                        assert_eq!(s.fields()[0].name.rust_name(), "inner");
                        // cls 应指向 Inner 类
                        let inner_name = sr.cls().bind(py).name().expect("name");
                        assert_eq!(inner_name.to_string(), "Inner");
                    }
                    other => panic!("expected StructRef, got {:?}", other),
                }
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// 编译错误：长度不一致
// ======================================================================

#[test]
fn compile_length_mismatch_returns_error() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Bad");
        let result = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![],
            None,
            false,
        );
        let err = result.expect_err("should fail");
        let pyerr: PyErr = err;
        let msg = format!("{}", pyerr);
        assert!(
            msg.contains("长度不一致") || msg.contains("length"),
            "message should mention length mismatch: {}",
            msg
        );
    });
}

// ======================================================================
// 编译错误：未知描述符
// ======================================================================

#[test]
fn compile_unknown_descriptor_returns_compilation_error() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Bad");
        // 传入 Python int 作为描述符（非已知类型，也非 StructMixin）
        let bad_desc = py.eval_bound("42", None, None).expect("eval").unbind();
        let err = compile_schema_test(py, &cls, vec!["x".to_string()], vec![bad_desc], None, false)
            .expect_err("should fail");
        let pyerr: PyErr = err;
        let msg = format!("{}", pyerr);
        assert!(
            msg.contains("未知") || msg.contains("unknown") || msg.contains("42"),
            "message should mention unknown descriptor: {}",
            msg
        );
        // 字段名上下文应被附加
        assert!(
            msg.contains("x"),
            "message should contain field name 'x': {}",
            msg
        );
    });
}

// ======================================================================
// 编译错误：str 描述符（非类型、非描述符）
// ======================================================================

#[test]
fn compile_string_descriptor_returns_error() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Bad");
        let bad_desc = py
            .eval_bound("'not a descriptor'", None, None)
            .expect("eval")
            .unbind();
        let result =
            compile_schema_test(py, &cls, vec!["x".to_string()], vec![bad_desc], None, false);
        assert!(result.is_err(), "should fail");
    });
}

// ======================================================================
// 16 种整数格式编译
// ======================================================================

#[test]
fn compile_all_16_integer_formats() {
    with_py(|py| {
        let cls = make_dummy_class(py, "AllFormats");
        let formats: &[(&'static str, PythonFormat)] = &[
            ("Int8ub", PythonFormat::UnsignedInt8Big),
            ("Int8ul", PythonFormat::UnsignedInt8Little),
            ("Int8sb", PythonFormat::SignedInt8Big),
            ("Int8sl", PythonFormat::SignedInt8Little),
            ("Int16ub", PythonFormat::UnsignedInt16Big),
            ("Int16ul", PythonFormat::UnsignedInt16Little),
            ("Int16sb", PythonFormat::SignedInt16Big),
            ("Int16sl", PythonFormat::SignedInt16Little),
            ("Int32ub", PythonFormat::UnsignedInt32Big),
            ("Int32ul", PythonFormat::UnsignedInt32Little),
            ("Int32sb", PythonFormat::SignedInt32Big),
            ("Int32sl", PythonFormat::SignedInt32Little),
            ("Int64ub", PythonFormat::UnsignedInt64Big),
            ("Int64ul", PythonFormat::UnsignedInt64Little),
            ("Int64sb", PythonFormat::SignedInt64Big),
            ("Int64sl", PythonFormat::SignedInt64Little),
        ];

        let names: Vec<String> = formats.iter().map(|(n, _)| n.to_string()).collect();
        let descs: Vec<Py<PyAny>> = formats
            .iter()
            .map(|(n, f)| {
                Py::new(py, FormatFieldDescriptor::new(n, *f))
                    .expect("Py::new")
                    .into_any()
            })
            .collect();

        let schema = compile_schema_test(py, &cls, names, descs, None, false).expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 16);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// 端到端：compile_schema → _parse_raw → 验证
// ======================================================================

#[test]
fn end_to_end_compile_and_parse_single_field() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2E1");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();

        let schema = compile_schema_test(py, &cls, vec!["x".to_string()], vec![desc], None, false)
            .expect("compile");

        // _parse_raw 返回用户类实例
        let data = PyBytes::new_bound(py, &[0x42u8]);
        let instance = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        // 验证是 cls 的实例
        assert!(
            instance.is_instance(&cls).expect("is_instance"),
            "should be instance of dummy class"
        );
        // 通过 getattr 读字段
        let x: i64 = instance
            .getattr("x")
            .expect("getattr x")
            .extract()
            .expect("extract i64");
        assert_eq!(x, 0x42);
    });
}

#[test]
fn end_to_end_compile_and_parse_multi_field() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2E2");
        let int8ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let int16ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
        )
        .expect("Py::new")
        .into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![int8ub, int16ub],
            None,
            false,
        )
        .expect("compile");

        // 数据：a=0x01, b=0x0203
        let data = PyBytes::new_bound(py, &[0x01, 0x02, 0x03]);
        let instance = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        // 通过 getattr 读字段
        let a: i64 = instance.getattr("a").unwrap().extract().unwrap();
        let b: i64 = instance.getattr("b").unwrap().extract().unwrap();
        assert_eq!(a, 1);
        assert_eq!(b, 0x0203);
    });
}

#[test]
fn end_to_end_parse_insufficient_bytes_returns_error_with_path() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2E3");
        let int32ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int32ub", PythonFormat::UnsignedInt32Big),
        )
        .expect("Py::new")
        .into_any();

        let schema =
            compile_schema_test(py, &cls, vec!["v".to_string()], vec![int32ub], None, false)
                .expect("compile");

        // 只提供 2 字节，但 Int32ub 需要 4 字节
        let data = PyBytes::new_bound(py, &[0x01, 0x02]);
        let err = schema._parse_raw(py, &data, None).expect_err("should fail");
        let msg = format!("{}", err);
        assert!(
            msg.contains("Error in path") || msg.contains("root"),
            "error should include path: {}",
            msg
        );
        assert!(
            msg.contains("expected 4"),
            "error should mention expected 4 bytes: {}",
            msg
        );
    });
}

// ======================================================================
// 端到端：compile_schema → _build_raw → 验证
// ======================================================================

#[test]
fn end_to_end_compile_and_build_single_field() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2EB1");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();

        let schema = compile_schema_test(py, &cls, vec!["x".to_string()], vec![desc], None, false)
            .expect("compile");

        // 构造 Python 对象 {x: 0x42}
        let obj = py
            .eval_bound("type('O', (), {'x': 0x42})()", None, None)
            .expect("obj");
        let result = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(result.as_bytes(), &[0x42]);
    });
}

// ======================================================================
// 端到端：parse/build 往返一致
// ======================================================================

#[test]
fn end_to_end_round_trip_parse_build_consistency() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2ERT");
        let int8ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let int16ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
        )
        .expect("Py::new")
        .into_any();
        let bytes2 = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .expect("Py::new")
            .into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string(), "c".to_string()],
            vec![int8ub, int16ub, bytes2],
            None,
            false,
        )
        .expect("compile");

        // build：a=0x01, b=0x0203, c=b'\x04\x05'
        let obj = py
            .eval_bound(
                "type('O', (), {'a': 0x01, 'b': 0x0203, 'c': b'\\x04\\x05'})()",
                None,
                None,
            )
            .expect("obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        let built_bytes = built.as_bytes().to_vec();
        assert_eq!(built_bytes, vec![0x01, 0x02, 0x03, 0x04, 0x05]);

        // parse 回来（返回实例）
        let data = PyBytes::new_bound(py, &built_bytes);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let a: i64 = parsed.getattr("a").unwrap().extract().unwrap();
        let b: i64 = parsed.getattr("b").unwrap().extract().unwrap();
        let c_binding = parsed.getattr("c").unwrap();
        let c: &[u8] = c_binding.extract().unwrap();
        assert_eq!(a, 0x01);
        assert_eq!(b, 0x0203);
        assert_eq!(c, &[0x04, 0x05]);
    });
}

// ======================================================================
// 端到端：空 schema parse/build
// ======================================================================

#[test]
fn end_to_end_empty_schema_parse_returns_empty_instance() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2EEmpty");
        let schema = compile_schema_test(py, &cls, vec![], vec![], None, false).expect("compile");

        let data = PyBytes::new_bound(py, b"");
        let result = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        // 返回 cls 的空实例
        assert!(
            result.is_instance(&cls).expect("is_instance"),
            "should be instance of cls"
        );
        // __dict__ 应为空
        let d_binding = result.getattr("__dict__").expect("getattr __dict__");
        let d = d_binding
            .downcast::<pyo3::types::PyDict>()
            .expect("is dict");
        assert_eq!(d.len(), 0);
    });
}

#[test]
fn end_to_end_empty_schema_build_returns_empty_bytes() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2EEmptyB");
        let schema = compile_schema_test(py, &cls, vec![], vec![], None, false).expect("compile");

        let obj = py.eval_bound("object()", None, None).expect("obj");
        let result = schema._build_raw(py, &obj, None).expect("build");
        assert!(result.as_bytes().is_empty());
    });
}

// ======================================================================
// 端到端：GreedyBytes + Bytes 混合
// ======================================================================

#[test]
fn end_to_end_bytes_and_greedy_bytes() {
    with_py(|py| {
        let cls = make_dummy_class(py, "E2EBG");
        let int8ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let bytes2 = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .expect("Py::new")
            .into_any();
        let greedy = Py::new(py, GreedyBytesDescriptor)
            .expect("Py::new")
            .into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec![
                "tag".to_string(),
                "len_bytes".to_string(),
                "rest".to_string(),
            ],
            vec![int8ub, bytes2, greedy],
            None,
            false,
        )
        .expect("compile");

        // parse: tag=0xAA, len_bytes=b'\x01\x02', rest=b'\x03\x04\x05'
        let data = PyBytes::new_bound(py, &[0xAA, 0x01, 0x02, 0x03, 0x04, 0x05]);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let tag: i64 = parsed.getattr("tag").unwrap().extract().unwrap();
        let lb_binding = parsed.getattr("len_bytes").unwrap();
        let len_bytes: &[u8] = lb_binding.extract().unwrap();
        let rest_binding = parsed.getattr("rest").unwrap();
        let rest: &[u8] = rest_binding.extract().unwrap();
        assert_eq!(tag, 0xAA);
        assert_eq!(len_bytes, &[0x01, 0x02]);
        assert_eq!(rest, &[0x03, 0x04, 0x05]);

        // build 回来
        let obj = py
                .eval_bound(
                    "type('O', (), {'tag': 0xAA, 'len_bytes': b'\\x01\\x02', 'rest': b'\\x03\\x04\\x05'})()",
                    None,
                    None,
                )
                .expect("obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), &[0xAA, 0x01, 0x02, 0x03, 0x04, 0x05]);
    });
}

// ======================================================================
// 端到端：嵌套 StructRef（编译 + parse + build）
// ======================================================================

#[test]
fn end_to_end_nested_structref_parse_and_build() {
    with_py(|py| {
        // Inner 类：有 `__init__(**kwargs)` 和 `_construct_compiled`（模拟 StructMixin 子类）。
        // 我们先编译 Inner 的 schema 并安装到 Inner._construct_compiled。
        let inner_cls_py = {
            let bound = make_structmixin_class_with_init(py, "Inner");
            bound.clone().unbind()
        };

        let inner_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();

        let inner_schema = compile_schema_test(
            py,
            inner_cls_py.bind(py),
            vec!["x".to_string()],
            vec![inner_desc],
            None,
            false,
        )
        .expect("compile inner");
        let inner_schema_py = inner_schema.into_py();

        // 安装真正的 CompiledSchema 到 Inner（替换之前的 None 桩）
        inner_cls_py
            .bind(py)
            .setattr("_construct_compiled", inner_schema_py.clone_ref(py))
            .expect("setattr");
        crate::resolver::publish_schema(py, inner_cls_py.bind(py), inner_schema_py.bind(py))
            .expect("publish inner");

        // Outer 类：{ tag: Int8ub, inner: Inner }
        let outer_cls = make_dummy_class(py, "Outer");
        let tag_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let outer_schema = compile_schema_test(
            py,
            &outer_cls,
            vec!["tag".to_string(), "inner".to_string()],
            vec![tag_desc, inner_cls_py.clone_ref(py).into_any()],
            None,
            false,
        )
        .expect("compile outer");

        // parse b'\xAA\x05' → Outer 实例（tag=0xAA, inner=Inner(x=5)）
        // parse 返回 Outer 类实例（不是 dict）
        let data = PyBytes::new_bound(py, &[0xAA, 0x05]);
        let parsed = outer_schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        // 验证是 Outer 实例
        assert!(
            parsed.is_instance(&outer_cls).expect("is_instance"),
            "should be Outer instance"
        );
        let tag: i64 = parsed.getattr("tag").unwrap().extract().unwrap();
        assert_eq!(tag, 0xAA);
        // inner 应为 Inner 实例（StructRef 委托对方 root.parse 构造）
        let inner_obj = parsed.getattr("inner").unwrap();
        assert!(
            inner_obj
                .is_instance(inner_cls_py.bind(py))
                .expect("is_instance"),
            "inner should be Inner instance"
        );
        let x: i64 = inner_obj.getattr("x").unwrap().extract().unwrap();
        assert_eq!(x, 5);

        // build：构造 Outer 对象 {tag: 0xAA, inner: Inner(x=5)}
        // Inner 实例（Inner 类无 __init__，用 call + setattr 构造）
        let inner_instance = inner_cls_py.bind(py).call((), None).expect("Inner()");
        inner_instance.setattr("x", 5).expect("set x");
        // Outer 对象
        let outer_obj = outer_cls.call((), None).expect("Outer()");
        outer_obj.setattr("tag", 0xAA).expect("set tag");
        outer_obj
            .setattr("inner", inner_instance.clone().unbind())
            .expect("set inner");
        let built = outer_schema
            ._build_raw(py, &outer_obj, None)
            .expect("build");
        assert_eq!(built.as_bytes(), &[0xAA, 0x05]);
    });
}

// ======================================================================
// with_field_context 辅助函数
// ======================================================================

#[test]
fn with_field_context_prepends_field_name_to_compilation_error() {
    let err = ConstructError::Compilation {
        message: "unknown descriptor".to_string(),
    };
    let wrapped = with_field_context(err, "my_field");
    match wrapped {
        ConstructError::Compilation { message } => {
            assert!(message.contains("my_field"), "got: {}", message);
            assert!(message.contains("unknown descriptor"), "got: {}", message);
        }
        other => panic!("expected Compilation, got {:?}", other),
    }
}

#[test]
fn with_field_context_passes_through_non_compilation_errors() {
    let err = ConstructError::Stream {
        message: "oops".to_string(),
        path: "root".to_string(),
    };
    let wrapped = with_field_context(err, "field");
    assert!(matches!(wrapped, ConstructError::Stream { .. }));
}

#[test]
fn with_field_context_injects_field_name_into_empty_padding_path() {
    // 编译期构造的 Padding 错误（空 path）→ 注入字段名；非空 path 不覆盖。
    let err = ConstructError::Padding {
        message: "bit-domain padding pattern must be 0x00 or 0x01".to_string(),
        path: String::new(),
    };
    let wrapped = with_field_context(err, "pad");
    match wrapped {
        ConstructError::Padding { message, path } => {
            assert_eq!(path, "pad");
            assert!(message.contains("pattern"), "got: {}", message);
        }
        other => panic!("expected Padding, got {:?}", other),
    }
    // 非空 path（运行期错误）原样保留。
    let runtime = ConstructError::Padding {
        message: "m".to_string(),
        path: "root.pad".to_string(),
    };
    match with_field_context(runtime, "pad") {
        ConstructError::Padding { path, .. } => assert_eq!(path, "root.pad"),
        other => panic!("expected Padding, got {:?}", other),
    }
}

// ======================================================================
// __slots__ 编译期检测
// ======================================================================

#[test]
fn compile_rejects_class_with_explicit_slots() {
    // 手写 __slots__：在 __init_subclass__ 时已可见，编译期应报错。
    with_py(|py| {
        let code = "type('Slotted', (), {'__slots__': ('x', 'y')})";
        let cls_bound = py
            .eval_bound(code, None, None)
            .expect("create slotted class")
            .downcast_into::<PyType>()
            .expect("is PyType");
        let err = compile_schema_test(py, &cls_bound, vec![], vec![], None, false)
            .expect_err("should fail");
        let msg = format!("{}", err);
        assert!(
            msg.contains("__slots__") || msg.contains("slots"),
            "message should mention __slots__: {}",
            msg
        );
    });
}

#[test]
fn compile_accepts_class_without_slots() {
    // 普通 @dataclass 无 __slots__，应正常编译。
    with_py(|py| {
        let cls = make_dummy_class(py, "Normal");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let result = compile_schema_test(py, &cls, vec!["x".to_string()], vec![desc], None, false);
        assert!(result.is_ok(), "compile should succeed: {:?}", result);
    });
}

// ======================================================================
// __post_init__ 编译期检测
// ======================================================================

#[test]
fn compile_detects_post_init_when_defined() {
    // 定义带 __post_init__ 的类
    with_py(|py| {
        let globals = pyo3::types::PyDict::new_bound(py);
        py.run_bound(
            "class WithPost:\n    def __post_init__(self): pass\n",
            Some(&globals),
            None,
        )
        .expect("define class");
        let cls = globals
            .get_item("WithPost")
            .expect("get ok")
            .expect("exists")
            .extract::<Py<PyType>>()
            .expect("extract");
        let cls_bound = cls.bind(py);
        assert!(
            check_has_post_init(cls_bound),
            "should detect __post_init__"
        );
    });
}

#[test]
fn compile_returns_false_for_post_init_when_absent() {
    with_py(|py| {
        let cls = make_dummy_class(py, "NoPost");
        assert!(
            !check_has_post_init(&cls),
            "should not detect __post_init__"
        );
    });
}

#[test]
fn compile_passes_has_post_init_to_struct_node() {
    // 验证编译产物 StructNode 持有正确的 has_post_init 标志
    with_py(|py| {
        let globals = pyo3::types::PyDict::new_bound(py);
        py.run_bound(
            "class WithPost:\n    def __post_init__(self): pass\n",
            Some(&globals),
            None,
        )
        .expect("define");
        let cls = globals
            .get_item("WithPost")
            .expect("get")
            .expect("exists")
            .extract::<Py<PyType>>()
            .expect("extract");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let schema = compile_schema_test(
            py,
            cls.bind(py),
            vec!["x".to_string()],
            vec![desc],
            None,
            false,
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                // 通过 round-trip 验证 __post_init__ 被调用——这里仅检查编译成功。
                let _ = s;
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// modes 参数（FieldMode 解析）
// ======================================================================

/// 构造字段的站点程序列表：`[(consumer_desc, site_id, ops), ...]`。
fn site_program_entries(py: Python<'_>, entries: &[(&Bound<'_, PyAny>, &str, &str)]) -> Py<PyAny> {
    let tuples: Vec<Bound<'_, PyAny>> = entries
        .iter()
        .map(|(consumer, site_id, ops_code)| {
            let ops = py
                .eval_bound(ops_code, None, None)
                .expect("eval expression ops");
            PyTuple::new_bound(
                py,
                vec![
                    (*consumer).clone().into_any(),
                    PyString::new_bound(py, site_id).into_any(),
                    ops,
                ],
            )
            .into_any()
        })
        .collect();
    PyList::new_bound(py, tuples).into_any().unbind()
}

#[test]
fn compile_modes_none_defaults_all_rw() {
    // modes=None 时所有字段默认 Rw。
    with_py(|py| {
        let cls = make_dummy_class(py, "DefaultRw");
        let int8ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let int16ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
        )
        .expect("Py::new")
        .into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![int8ub, int16ub],
            None,
            false,
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                let fields = s.fields();
                assert_eq!(fields[0].mode, FieldMode::Rw);
                assert_eq!(fields[1].mode, FieldMode::Rw);
                assert!(!schema.plan().summary().uses_expr);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_modes_rw_ro_wo_parsed_correctly() {
    // modes=["rw", "ro", "wo"] 正确映射到 FieldMode。
    with_py(|py| {
        let cls = make_dummy_class(py, "MixedModes");
        let mk_desc = || {
            Py::new(
                py,
                FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
            )
            .expect("Py::new")
            .into_any()
        };
        let schema = compile_schema_test(
            py,
            &cls,
            vec![
                "rw_field".to_string(),
                "ro_field".to_string(),
                "wo_field".to_string(),
            ],
            vec![mk_desc(), mk_desc(), mk_desc()],
            Some(vec!["rw".to_string(), "ro".to_string(), "wo".to_string()]),
            false,
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                let fields = s.fields();
                assert_eq!(fields[0].mode, FieldMode::Rw, "field 0 should be Rw");
                assert_eq!(fields[1].mode, FieldMode::Ro, "field 1 should be Ro");
                assert_eq!(fields[2].mode, FieldMode::Wo, "field 2 should be Wo");
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_modes_unknown_string_returns_error() {
    // 未知 mode 字符串 → Compilation error。
    with_py(|py| {
        let cls = make_dummy_class(py, "BadMode");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["x".to_string()],
            vec![desc],
            Some(vec!["invalid".to_string()]),
            false,
        )
        .expect_err("should fail");
        let msg = format!("{}", err);
        assert!(
            msg.contains("unknown field mode") || msg.contains("invalid"),
            "message should mention unknown mode: {}",
            msg
        );
    });
}

#[test]
fn compile_modes_length_mismatch_returns_error() {
    // modes 长度与 field_names 不一致 → Compilation error。
    with_py(|py| {
        let cls = make_dummy_class(py, "ModeLenMismatch");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![desc.clone_ref(py), desc],
            Some(vec!["rw".to_string()]),
            false,
        )
        .expect_err("should fail");
        let msg = format!("{}", err);
        assert!(
            msg.contains("长度不一致") || msg.contains("length"),
            "message should mention length mismatch: {}",
            msg
        );
    });
}

// ======================================================================
// site_programs 参数（uses_expr 计算）
// ======================================================================

#[test]
fn compile_schema_without_site_programs_uses_expr_false() {
    // site_programs=None → uses_expr=false。
    with_py(|py| {
        let cls = make_dummy_class(py, "NoExpr");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let schema = compile_schema_test(py, &cls, vec!["x".to_string()], vec![desc], None, false)
            .expect("compile");
        match schema.root() {
            Node::Struct(_s) => {
                assert!(
                    !schema.plan().summary().uses_expr,
                    "should have no expressions"
                );
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_site_programs_all_none_uses_expr_false() {
    // site_programs=[None, None] → 所有字段无表达式 → uses_expr=false。
    with_py(|py| {
        let cls = make_dummy_class(py, "AllNoneExpr");
        let mk_desc = || {
            Py::new(
                py,
                FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
            )
            .expect("Py::new")
            .into_any()
        };
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![mk_desc(), mk_desc()],
            None,
            false,
            Some(vec![None, None]),
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(_s) => {
                assert!(
                    !schema.plan().summary().uses_expr,
                    "should have no expressions"
                );
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_site_programs_with_some_sets_uses_expr_true() {
    // site_programs 中任一字段带站点程序 → uses_expr=true。
    with_py(|py| {
        let cls = make_dummy_class(py, "HasExpr");
        let count_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let bytes_desc = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .expect("Py::new")
            .into_any();
        let prog = site_program_entries(
            py,
            &[(
                bytes_desc.bind(py),
                "length",
                "[('getint', 0), ('const', 2), ('mul',)]",
            )],
        );
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec!["count".to_string(), "data".to_string()],
            vec![count_desc, bytes_desc],
            None,
            false,
            Some(vec![None, Some(prog)]),
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(_s) => {
                assert!(
                    schema.plan().summary().uses_expr,
                    "should have expressions when any field has a site program"
                );
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_site_programs_with_modes_combined() {
    // modes + site_programs 同时传入：mode 正确解析 + uses_expr 正确。
    with_py(|py| {
        let cls = make_dummy_class(py, "Combined");
        let mk_desc = || {
            Py::new(
                py,
                FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
            )
            .expect("Py::new")
            .into_any()
        };
        let computed_desc = make_computed_descriptor(py).into_any();
        let prog = site_program_entries(py, &[(computed_desc.bind(py), "func", "[('const', 1)]")]);
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec![
                "count".to_string(),
                "computed".to_string(),
                "pad".to_string(),
            ],
            vec![mk_desc(), computed_desc, mk_desc()],
            Some(vec!["rw".to_string(), "ro".to_string(), "wo".to_string()]),
            false,
            Some(vec![None, Some(prog), None]),
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                let fields = s.fields();
                assert_eq!(fields[0].mode, FieldMode::Rw);
                assert_eq!(fields[1].mode, FieldMode::Ro);
                assert_eq!(fields[2].mode, FieldMode::Wo);
                assert!(schema.plan().summary().uses_expr);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_without_modes_or_site_programs_defaults_rw_no_expressions() {
    // modes=None 且 site_programs=None 时全部字段 Rw 且无表达式。
    with_py(|py| {
        let cls = make_dummy_class(py, "BackCompat");
        let desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let schema = compile_schema_test(py, &cls, vec!["x".to_string()], vec![desc], None, false)
            .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                assert_eq!(s.fields()[0].mode, FieldMode::Rw);
                assert!(!schema.plan().summary().uses_expr);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// parse_expr_ops_from_py
// ======================================================================

fn make_ops_list<'py>(py: Python<'py>, code: &str) -> Bound<'py, PyAny> {
    py.eval_bound(code, None, None).expect("eval ops list")
}

#[test]
fn parse_expr_ops_simple_getint() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('getint', 0)]");
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(ops, vec![ExprOp::GetInt(0)]);
    });
}

#[test]
fn parse_expr_ops_const_value() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('const', 42)]");
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(ops, vec![ExprOp::Const(42)]);
    });
}

#[test]
fn parse_expr_ops_binary_mul() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('getint', 0), ('const', 2), ('mul',)]");
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(ops, vec![ExprOp::GetInt(0), ExprOp::Const(2), ExprOp::Mul]);
    });
}

#[test]
fn parse_expr_ops_addition() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('getint', 0), ('const', 1), ('add',)]");
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(ops, vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Add]);
    });
}

#[test]
fn parse_expr_ops_all_comparison_ops() {
    with_py(|py| {
        for (code, expected) in [
            ("[('eq',)]", ExprOp::Eq),
            ("[('ne',)]", ExprOp::Ne),
            ("[('lt',)]", ExprOp::Lt),
            ("[('le',)]", ExprOp::Le),
            ("[('gt',)]", ExprOp::Gt),
            ("[('ge',)]", ExprOp::Ge),
        ] {
            let ops_list = make_ops_list(py, code);
            let ops = parse_expr_ops_from_py(&ops_list)
                .unwrap_or_else(|e| panic!("parse '{}' failed: {:?}", code, e));
            assert_eq!(ops, vec![expected], "mismatch for {}", code);
        }
    });
}

#[test]
fn parse_expr_ops_all_bitwise_ops() {
    with_py(|py| {
        for (code, expected) in [
            ("[('bitand',)]", ExprOp::BitAnd),
            ("[('bitor',)]", ExprOp::BitOr),
            ("[('bitxor',)]", ExprOp::BitXor),
            ("[('shl',)]", ExprOp::Shl),
            ("[('shr',)]", ExprOp::Shr),
        ] {
            let ops_list = make_ops_list(py, code);
            let ops = parse_expr_ops_from_py(&ops_list)
                .unwrap_or_else(|e| panic!("parse '{}' failed: {:?}", code, e));
            assert_eq!(ops, vec![expected], "mismatch for {}", code);
        }
    });
}

#[test]
fn parse_expr_ops_unary_neg_and_not() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('getint', 0), ('neg',), ('not',)]");
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(ops, vec![ExprOp::GetInt(0), ExprOp::Neg, ExprOp::Not]);
    });
}

#[test]
fn parse_expr_ops_floordiv_and_mod() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('getint', 0), ('const', 3), ('floordiv',), ('mod',)]");
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(
            ops,
            vec![
                ExprOp::GetInt(0),
                ExprOp::Const(3),
                ExprOp::FloorDiv,
                ExprOp::Mod
            ]
        );
    });
}

#[test]
fn parse_expr_ops_chained_addition() {
    with_py(|py| {
        // count + 1 + 1
        let ops_list = make_ops_list(
            py,
            "[('getint', 0), ('const', 1), ('add',), ('const', 1), ('add',)]",
        );
        let ops = parse_expr_ops_from_py(&ops_list).expect("parse");
        assert_eq!(
            ops,
            vec![
                ExprOp::GetInt(0),
                ExprOp::Const(1),
                ExprOp::Add,
                ExprOp::Const(1),
                ExprOp::Add,
            ]
        );
    });
}

#[test]
fn parse_expr_ops_rejects_non_list() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "('getint', 0)");
        let err = parse_expr_ops_from_py(&ops_list).expect_err("should fail");
        match err {
            ConstructError::Compilation { message } => {
                assert!(message.contains("must be a list"), "got: {}", message);
            }
            other => panic!("expected Compilation, got {:?}", other),
        }
    });
}

#[test]
fn parse_expr_ops_rejects_non_tuple_element() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[42]");
        let err = parse_expr_ops_from_py(&ops_list).expect_err("should fail");
        match err {
            ConstructError::Compilation { message } => {
                assert!(message.contains("must be a tuple"), "got: {}", message);
            }
            other => panic!("expected Compilation, got {:?}", other),
        }
    });
}

#[test]
fn parse_expr_ops_rejects_unknown_op() {
    with_py(|py| {
        let ops_list = make_ops_list(py, "[('bogus',)]");
        let err = parse_expr_ops_from_py(&ops_list).expect_err("should fail");
        match err {
            ConstructError::Compilation { message } => {
                assert!(message.contains("unknown"), "got: {}", message);
            }
            other => panic!("expected Compilation, got {:?}", other),
        }
    });
}

// ======================================================================
// compile_schema 表达式 Bytes 集成
// ======================================================================

/// 创建一个非 int 的 Py<PyAny>，用于模拟表达式对象。
fn make_non_int_marker(py: Python<'_>) -> Py<PyAny> {
    py.eval_bound("'expr_marker'", None, None)
        .expect("eval marker string")
        .unbind()
}

#[test]
fn compile_bytes_expr_produces_expr_length_node() {
    // BytesDescriptor(length=<非 int>) + 该描述符的 length 站点程序
    // → BytesNode 使用 BytesLength::Expr。
    with_py(|py| {
        let cls = make_dummy_class(py, "ExprBytes");
        let count_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let bytes_desc = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .expect("Py::new")
            .into_any();

        let prog = site_program_entries(
            py,
            &[(
                bytes_desc.bind(py),
                "length",
                "[('getint', 0), ('const', 2), ('mul',)]",
            )],
        );
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec!["count".to_string(), "data".to_string()],
            vec![count_desc, bytes_desc],
            None,
            false,
            Some(vec![None, Some(prog)]),
        )
        .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert!(schema.plan().summary().uses_expr, "should have expressions");
                let fields = s.fields();
                match &fields[1].node {
                    Node::Bytes(b) => {
                        assert!(
                            b.length().is_expr(),
                            "expected BytesLength::Expr, got {:?}",
                            b.length()
                        );
                    }
                    other => panic!("expected Node::Bytes, got {:?}", other),
                }
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bytes_const_with_none_expr_still_const() {
    // BytesDescriptor(length=4) + site_programs=None
    // → BytesNode 使用 BytesLength::Const（向后兼容）
    with_py(|py| {
        let cls = make_dummy_class(py, "ConstBytes");
        let bytes_desc = Py::new(py, BytesDescriptor::new(4.into_py(py)))
            .expect("Py::new")
            .into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["data".to_string()],
            vec![bytes_desc],
            None,
            false,
        )
        .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert!(
                    !schema.plan().summary().uses_expr,
                    "const Bytes should not set uses_expr"
                );
                let fields = s.fields();
                match &fields[0].node {
                    Node::Bytes(b) => {
                        assert!(
                            b.length().is_const(),
                            "expected BytesLength::Const, got {:?}",
                            b.length()
                        );
                        assert!(matches!(
                            b.length(),
                            crate::nodes::bytes::BytesLength::Const(4)
                        ));
                    }
                    other => panic!("expected Node::Bytes, got {:?}", other),
                }
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bytes_expr_without_site_program_returns_error() {
    // BytesDescriptor(length=<非 int>) + site_programs=None → 明确报缺少站点程序。
    with_py(|py| {
        let cls = make_dummy_class(py, "MissingExpr");
        let bytes_desc = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .expect("Py::new")
            .into_any();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["data".to_string()],
            vec![bytes_desc],
            None,
            false,
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains(
                "Bytes field has non-constant length but no expression program was provided (field index 0)"
            ),
            "got: {}",
            msg
        );
    });
}

#[test]
fn compile_bytes_expr_empty_program_returns_error() {
    // BytesDescriptor(length=<非 int>) + 空站点程序 → 编译期错误。
    with_py(|py| {
        let cls = make_dummy_class(py, "MissingKey");
        let bytes_desc = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .expect("Py::new")
            .into_any();
        let empty_prog = site_program_entries(py, &[(bytes_desc.bind(py), "length", "[]")]);
        let err = compile_schema_py_test(
            py,
            &cls,
            vec!["data".to_string()],
            vec![bytes_desc],
            None,
            false,
            Some(vec![Some(empty_prog)]),
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(msg.contains("empty expression program"), "got: {}", msg);
    });
}

#[test]
fn compile_bytes_expr_end_to_end_round_trip() {
    // 完整的编译 + parse + build 回环
    // Struct { count: Int8ub, data: Bytes(count * 2) }
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "RoundTripExpr");
        let count_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let bytes_desc = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .expect("Py::new")
            .into_any();
        let prog = site_program_entries(
            py,
            &[(
                bytes_desc.bind(py),
                "length",
                "[('getint', 0), ('const', 2), ('mul',)]",
            )],
        );
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec!["count".to_string(), "data".to_string()],
            vec![count_desc, bytes_desc],
            None,
            false,
            Some(vec![None, Some(prog)]),
        )
        .expect("compile");

        // --- parse ---
        // count=3 → data=Bytes(3*2=6) → "ABCDEF"
        let parse_data = b"\x03ABCDEF";
        let data_binding = PyBytes::new_bound(py, parse_data);
        let parsed = schema
            ._parse_raw(py, &data_binding, None)
            .expect("parse")
            .into_bound(py);
        let count_val: i64 = parsed
            .getattr("count")
            .expect("getattr count")
            .extract()
            .expect("extract count");
        assert_eq!(count_val, 3);
        let data_binding2 = parsed.getattr("data").expect("getattr data");
        let data_val: &[u8] = data_binding2
            .downcast::<PyBytes>()
            .expect("is PyBytes")
            .as_bytes();
        assert_eq!(data_val, b"ABCDEF");

        // --- build ---
        // Use cls directly to create the instance (avoid NameError)
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs.set_item("count", 3).expect("set count");
        kwargs
            .set_item("data", PyBytes::new_bound(py, b"ABCDEF"))
            .expect("set data");
        let obj = cls.call((), Some(&kwargs)).expect("create obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), parse_data);
    });
}

// ======================================================================
// TellDescriptor / ComputedDescriptor 识别
// ======================================================================

/// 创建一个 TellDescriptor Python 实例（模拟 Python 侧 Tell()）。
///
/// 使用 `type()` 动态创建类（避免 `eval_bound` 无法执行 `class` 语句的限制）。
/// 类名为 "TellDescriptor"，含 `_expr_params = {}` 类属性。
fn make_tell_descriptor(py: Python<'_>) -> Py<PyAny> {
    // type("TellDescriptor", (object,), {"_expr_params": {}})()
    py.eval_bound(
        "type('TellDescriptor', (), {'_expr_params': {}, '__constructor_id__': 'readonly.tell'})()",
        None,
        None,
    )
    .expect("create TellDescriptor")
    .unbind()
}

/// 创建一个 ComputedDescriptor Python 实例，携带 expr 引用。
///
/// 使用 `run_bound` 定义 ComputedDescriptor 类（带 property），然后实例化。
/// `expr` 参数可以是任意对象（None 即可，因为实际表达式通过站点程序传入）。
fn make_computed_descriptor(py: Python<'_>) -> Py<PyAny> {
    // 先用 run_bound 定义 ComputedDescriptor 类（带 property），然后实例化。
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class ComputedDescriptor:\n",
        "    __constructor_id__ = \'readonly.computed\'\n",
        "    def __init__(self, expr):\n",
        "        self.expr = expr\n",
        "    @property\n",
        "    def _expr_params(self):\n",
        "        return {'func': self.expr}\n",
        "    def __repr__(self):\n",
        "        return 'Computed({!r})'.format(self.expr)\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define ComputedDescriptor");
    let cls = globals
        .get_item("ComputedDescriptor")
        .expect("get_item ok")
        .expect("class exists");
    // expr=None 是占位值，实际表达式通过 func 站点程序传入。
    cls.call((Option::<Py<PyAny>>::None,), None)
        .expect("instantiate")
        .unbind()
}

#[test]
fn compile_tell_descriptor_produces_tell_node() {
    // TellDescriptor → Node::Tell
    with_py(|py| {
        let cls = make_dummy_class(py, "TellTest");
        let tell_desc = make_tell_descriptor(py).into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["pos".to_string()],
            vec![tell_desc],
            Some(vec!["ro".to_string()]), // TellDescriptor 无表达式参数
            false,
        )
        .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                match &s.fields()[0].node {
                    Node::Tell(_) => {}
                    other => panic!("expected Node::Tell, got {:?}", other),
                }
                assert_eq!(s.fields()[0].mode, FieldMode::Ro);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_computed_descriptor_produces_computed_node() {
    // ComputedDescriptor + 该描述符的 func 站点程序 → Node::Computed { expr }
    with_py(|py| {
        let cls = make_dummy_class(py, "ComputedTest");
        let count_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let computed_desc = make_computed_descriptor(py).into_any();
        // func = count * 2 → [getint 0, const 2, mul]
        let prog = site_program_entries(
            py,
            &[(
                computed_desc.bind(py),
                "func",
                "[('getint', 0), ('const', 2), ('mul',)]",
            )],
        );
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec!["count".to_string(), "doubled".to_string()],
            vec![count_desc, computed_desc],
            Some(vec!["rw".to_string(), "ro".to_string()]),
            false,
            Some(vec![None, Some(prog)]),
        )
        .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 2);
                match &s.fields()[1].node {
                    Node::Computed(c) => {
                        assert_eq!(
                            c.expr().ops(),
                            &[ExprOp::GetInt(0), ExprOp::Const(2), ExprOp::Mul]
                        );
                    }
                    other => panic!("expected Node::Computed, got {:?}", other),
                }
                assert_eq!(s.fields()[1].mode, FieldMode::Ro);
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_computed_descriptor_without_expr_program_returns_error() {
    // ComputedDescriptor + site_programs=None → Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "MissingExpr");
        let computed_desc = make_computed_descriptor(py).into_any();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["v".to_string()],
            vec![computed_desc],
            Some(vec!["ro".to_string()]),
            false,
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("ComputedDescriptor")
                || msg.contains("func")
                || msg.contains("expression"),
            "got: {}",
            msg
        );
    });
}

#[test]
fn compile_computed_descriptor_empty_program_returns_error() {
    // ComputedDescriptor + 空站点程序 → 编译期错误。
    with_py(|py| {
        let cls = make_dummy_class(py, "MissingFunc");
        let computed_desc = make_computed_descriptor(py).into_any();
        let empty_prog = site_program_entries(py, &[(computed_desc.bind(py), "func", "[]")]);
        let err = compile_schema_py_test(
            py,
            &cls,
            vec!["v".to_string()],
            vec![computed_desc],
            Some(vec!["ro".to_string()]),
            false,
            Some(vec![Some(empty_prog)]),
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(msg.contains("empty expression program"), "got: {}", msg);
    });
}

#[test]
fn compile_tell_and_computed_mixed_end_to_end() {
    // 完整端到端：Tell + Computed 混合使用。
    // Struct { start: Tell(), count: Int8ub, end: Tell(), size: Computed(end - start) }
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "Packet");
        let tell_desc = make_tell_descriptor(py).into_any();
        let count_desc = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let computed_desc = make_computed_descriptor(py).into_any();
        // size = end - start → [getint 2 (end), getint 0 (start), sub]
        let prog = site_program_entries(
            py,
            &[(
                computed_desc.bind(py),
                "func",
                "[('getint', 2), ('getint', 0), ('sub',)]",
            )],
        );
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec![
                "start".to_string(),
                "count".to_string(),
                "end".to_string(),
                "size".to_string(),
            ],
            vec![
                tell_desc.clone_ref(py),
                count_desc,
                tell_desc,
                computed_desc,
            ],
            Some(vec![
                "ro".to_string(),
                "rw".to_string(),
                "ro".to_string(),
                "ro".to_string(),
            ]),
            false,
            Some(vec![None, None, None, Some(prog)]),
        )
        .expect("compile");

        // parse: b'\x05' → start=0, count=5, end=1, size=1
        let parse_data = b"\x05";
        let data = PyBytes::new_bound(py, parse_data);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let start: i64 = parsed.getattr("start").unwrap().extract().unwrap();
        let count: i64 = parsed.getattr("count").unwrap().extract().unwrap();
        let end: i64 = parsed.getattr("end").unwrap().extract().unwrap();
        let size: i64 = parsed.getattr("size").unwrap().extract().unwrap();
        assert_eq!(start, 0);
        assert_eq!(count, 5);
        assert_eq!(end, 1);
        assert_eq!(size, 1); // end - start = 1 - 0

        // build: 实例只提供 RW 字段（count），RO 字段自动计算
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs.set_item("count", 5).expect("set count");
        let obj = cls.call((), Some(&kwargs)).expect("create obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), parse_data);
    });
}

#[test]
fn compile_tell_descriptor_in_rw_mode_still_compiles() {
    // Tell 字段理论上应使用 RO 模式，但编译器不强制拒绝其他模式。
    // （mode 与描述符类型的组合校验不在编译期强制）
    with_py(|py| {
        let cls = make_dummy_class(py, "TellRw");
        let tell_desc = make_tell_descriptor(py).into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["pos".to_string()],
            vec![tell_desc],
            Some(vec!["rw".to_string()]),
            false,
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert!(matches!(s.fields()[0].node, Node::Tell(_)));
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

// ======================================================================
// BitsIntegerDescriptor 识别与编译期校验
// ======================================================================

/// 创建一个 BitsIntegerDescriptor Python 实例（模拟 Python 侧 BitsInteger()）。
///
/// 使用 `run_bound` 定义类（带 property），然后实例化。
/// 长度/signed/swapped 通过参数注入。
fn make_bits_integer_descriptor(
    py: Python<'_>,
    length: i64,
    signed: bool,
    swapped: bool,
) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    // 定义类（含 _expr_params property，对常量 length 返回空 dict）
    let code = concat!(
        "class BitsIntegerDescriptor:\n",
        "    __constructor_id__ = 'primitive.bits_integer'\n",
        "    def __init__(self, length, signed, swapped):\n",
        "        self.length = length\n",
        "        self.signed = signed\n",
        "        self.swapped = swapped\n",
        "    @property\n",
        "    def _expr_params(self):\n",
        "        # 仅当 length 是 FieldRef/ExprRef 时返回非空，常量返回空\n",
        "        if isinstance(self.length, int):\n",
        "            return {}\n",
        "        return {'length': self.length}\n",
        "    def __repr__(self):\n",
        "        return 'BitsInteger(length={!r}, signed={!r}, swapped={!r})'.format(\n",
        "            self.length, self.signed, self.swapped)\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define BitsIntegerDescriptor");
    let cls = globals
        .get_item("BitsIntegerDescriptor")
        .expect("get_item ok")
        .expect("class exists");
    cls.call((length, signed, swapped), None)
        .expect("instantiate")
        .unbind()
}

/// 创建一个 BitsIntegerDescriptor，length 为 FieldRef 标记（模拟表达式 length）。
fn make_bits_integer_expr_length_descriptor(py: Python<'_>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class BitsIntegerDescriptor:\n",
        "    __constructor_id__ = 'primitive.bits_integer'\n",
        "    def __init__(self, length, signed, swapped):\n",
        "        self.length = length\n",
        "        self.signed = signed\n",
        "        self.swapped = swapped\n",
        "    @property\n",
        "    def _expr_params(self):\n",
        "        return {'length': self.length}\n",
        "class FakeFieldRef:\n",
        "    pass\n",
    );
    py.run_bound(code, Some(&globals), None).expect("define");
    let cls = globals
        .get_item("BitsIntegerDescriptor")
        .expect("get ok")
        .expect("exists");
    let fake_ref = globals
        .get_item("FakeFieldRef")
        .expect("get ok")
        .expect("exists")
        .call((), None)
        .expect("instantiate");
    cls.call((fake_ref, false, false), None)
        .expect("instantiate")
        .unbind()
}

#[test]
fn compile_bits_integer_descriptor_produces_bits_integer_node() {
    // BitsInteger(8) → Node::BitsInteger(BitsIntegerNode { length: 8, ... })
    with_py(|py| {
        let cls = make_dummy_class(py, "BitsIntTest");
        let desc = make_bits_integer_descriptor(py, 8, false, false).into_any();
        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                match &s.fields()[0].node {
                    Node::BitsInteger(b) => {
                        assert_eq!(b.length(), 8);
                        assert!(!b.signed());
                        assert!(!b.swapped());
                    }
                    other => panic!("expected BitsInteger, got {:?}", other),
                }
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bits_integer_descriptor_bit_nibble_octet_lengths() {
    // 测试 Bit(1), Nibble(4), Octet(8) 三种长度
    with_py(|py| {
        let cls = make_dummy_class(py, "BitNibbleOctet");
        let bit = make_bits_integer_descriptor(py, 1, false, false).into_any();
        let nibble = make_bits_integer_descriptor(py, 4, false, false).into_any();
        let octet = make_bits_integer_descriptor(py, 8, false, false).into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["bit".to_string(), "nibble".to_string(), "octet".to_string()],
            vec![bit, nibble, octet],
            None,
            false,
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                let fields = s.fields();
                assert!(matches!(
                    fields[0].node,
                    Node::BitsInteger(ref b) if b.length() == 1
                ));
                assert!(matches!(
                    fields[1].node,
                    Node::BitsInteger(ref b) if b.length() == 4
                ));
                assert!(matches!(
                    fields[2].node,
                    Node::BitsInteger(ref b) if b.length() == 8
                ));
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bits_integer_descriptor_signed_swapped() {
    // 测试 signed=true + swapped=true
    with_py(|py| {
        let cls = make_dummy_class(py, "SignedSwapped");
        let desc = make_bits_integer_descriptor(py, 16, true, true).into_any();
        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");
        match schema.root() {
            Node::Struct(s) => match &s.fields()[0].node {
                Node::BitsInteger(b) => {
                    assert_eq!(b.length(), 16);
                    assert!(b.signed());
                    assert!(b.swapped());
                }
                other => panic!("expected BitsInteger, got {:?}", other),
            },
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bits_integer_descriptor_max_length_64_succeeds() {
    // 边界：length=64 应编译成功
    with_py(|py| {
        let cls = make_dummy_class(py, "MaxLen");
        let desc = make_bits_integer_descriptor(py, 64, false, false).into_any();
        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert!(matches!(
                    &s.fields()[0].node,
                    Node::BitsInteger(b) if b.length() == 64
                ));
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bits_integer_descriptor_length_exceeds_64_returns_compilation_error() {
    // length > 64 → Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "TooLong");
        let desc = make_bits_integer_descriptor(py, 65, false, false).into_any();
        let err = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("64") || msg.contains("exceeds"),
            "message should mention 64-bit limit: {}",
            msg
        );
    });
}

#[test]
fn compile_bits_integer_descriptor_negative_length_returns_compilation_error() {
    // length < 0 → Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "Negative");
        let desc = make_bits_integer_descriptor(py, -1, false, false).into_any();
        let err = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("non-negative") || msg.contains("negative"),
            "message should mention non-negative: {}",
            msg
        );
    });
}

#[test]
fn compile_bits_integer_descriptor_zero_length_compiles_succeeds() {
    // 长度为 0：编译成功（编译期不拒绝），运行时 parse/build 时返回 FormatField 错误。
    // 本测试仅验证编译期能通过。
    with_py(|py| {
        let cls = make_dummy_class(py, "Zero");
        let desc = make_bits_integer_descriptor(py, 0, false, false).into_any();
        let result = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false);
        // 编译应成功（运行时报错）
        assert!(result.is_ok(), "compile should succeed: {:?}", result);
    });
}

#[test]
fn compile_bits_integer_descriptor_expression_length_returns_compilation_error() {
    // 表达式 length（非 int）→ Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "ExprLen");
        let desc = make_bits_integer_expr_length_descriptor(py).into_any();
        let err = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("expression length") || msg.contains("not supported"),
            "message should mention expression length not supported: {}",
            msg
        );
    });
}

// ======================================================================
// BitwiseDescriptor 识别 + bitwise 根包装
// ======================================================================

/// 创建一个 BitwiseDescriptor Python 实例（模拟 Python 侧 `Bitwise(subcon)`）。
fn make_bitwise_descriptor(py: Python<'_>, subcon: Py<PyAny>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class BitwiseDescriptor:\n",
        "    __constructor_id__ = 'wrappers.bitwise'\n",
        "    __slots__ = ('subcon',)\n",
        "    def __init__(self, subcon):\n",
        "        self.subcon = subcon\n",
        "    _expr_params = {}\n",
        "    def __repr__(self):\n",
        "        return 'Bitwise({!r})'.format(self.subcon)\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define BitwiseDescriptor");
    let cls = globals
        .get_item("BitwiseDescriptor")
        .expect("get_item ok")
        .expect("class exists");
    cls.call((subcon,), None).expect("instantiate").unbind()
}

#[test]
fn compile_bitwise_descriptor_produces_bitwise_node() {
    // Bitwise(BitsInteger(8)) → Node::Bitwise(BitwiseNode(BitsInteger(8)))
    with_py(|py| {
        let cls = make_dummy_class(py, "BitwiseTest");
        let inner = make_bits_integer_descriptor(py, 8, false, false);
        let desc = make_bitwise_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["x".to_string()], vec![desc], None, false)
            .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                match &s.fields()[0].node {
                    Node::Bitwise(b) => {
                        // inner 应该是 BitsInteger(8)
                        match b.inner() {
                            Node::BitsInteger(bi) => {
                                assert_eq!(bi.length(), 8);
                                assert!(!bi.signed());
                                assert!(!bi.swapped());
                            }
                            other => {
                                panic!("expected BitsInteger inside Bitwise, got {:?}", other)
                            }
                        }
                    }
                    other => panic!("expected Bitwise, got {:?}", other),
                }
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bitwise_descriptor_with_struct_subcon() {
    // Bitwise(Struct-like): 用 StructRef 测试
    // 实际上 Bitwise(subcon) 通常包裹 BitsInteger 或嵌套 Struct（后者通过 StructRef）
    // 这里测试 BitwiseDescriptor 至少识别 subcon 字段
    with_py(|py| {
        let cls = make_dummy_class(py, "BitwiseStruct");
        // 用 BitsInteger 作为内层（最常见用法）
        let inner = make_bits_integer_descriptor(py, 16, false, false);
        let desc = make_bitwise_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        match schema.root() {
            Node::Struct(s) => match &s.fields()[0].node {
                Node::Bitwise(b) => match b.inner() {
                    Node::BitsInteger(bi) => assert_eq!(bi.length(), 16),
                    other => panic!("expected BitsInteger, got {:?}", other),
                },
                other => panic!("expected Bitwise, got {:?}", other),
            },
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bitwise_true_wraps_root_struct_in_bitwise_node() {
    // bitwise=true 参数：根 StructNode 被包入 BitwiseNode
    // （对应 Python BitStructMixin → Bitwise(Struct(...))）
    with_py(|py| {
        let cls = make_dummy_class(py, "BitStructLike");
        let a_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();
        let b_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![a_desc, b_desc],
            None,
            true, // bitwise=true（BitStructMixin）
        )
        .expect("compile");

        // 根应是 Bitwise(BitwiseNode { inner: Struct })
        match schema.root() {
            Node::Bitwise(b) => match b.inner() {
                Node::Struct(s) => {
                    assert_eq!(s.len(), 2);
                }
                other => panic!("expected Struct inside Bitwise, got {:?}", other),
            },
            other => panic!("expected Node::Bitwise root, got {:?}", other),
        }
    });
}

#[test]
fn compile_bitwise_false_does_not_wrap_root() {
    // bitwise=false（默认）：根仍是 StructNode，不被包入 BitwiseNode
    with_py(|py| {
        let cls = make_dummy_class(py, "RegularStruct");
        let desc = make_bits_integer_descriptor(py, 8, false, false).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        // 根应是 Struct（不是 Bitwise）
        match schema.root() {
            Node::Struct(_) => {}
            other => panic!("expected Node::Struct root, got {:?}", other),
        }
    });
}

#[test]
fn compile_bitwise_descriptor_missing_subcon_returns_error() {
    // BitwiseDescriptor 无 subcon 属性 → Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "BadBitwise");
        // 创建一个空的 BitwiseDescriptor（无 subcon 属性）
        let desc = py
            .eval_bound(
                "type('BitwiseDescriptor', (), {'_expr_params': {}})()",
                None,
                None,
            )
            .expect("create empty BitwiseDescriptor")
            .unbind();

        let err = compile_schema_test(
            py,
            &cls,
            vec!["v".to_string()],
            vec![desc.into_any()],
            None,
            false,
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("subcon") || msg.contains("BitwiseDescriptor"),
            "message should mention subcon: {}",
            msg
        );
    });
}

#[test]
fn compile_bitstruct_mixin_end_to_end_round_trip() {
    // 端到端：BitStruct-like schema（bitwise=true）parse + build 往返
    // BitStruct { a: BitsInteger(4), b: BitsInteger(4) } parse b'\xA5' → a=10, b=5
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "BitStructE2E");
        let a_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();
        let b_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string()],
            vec![a_desc, b_desc],
            None,
            true, // bitwise=true
        )
        .expect("compile");

        // parse b'\xA5'
        let data = pyo3::types::PyBytes::new_bound(py, &[0xA5]);
        let instance = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let a: i64 = instance.getattr("a").unwrap().extract().unwrap();
        let b: i64 = instance.getattr("b").unwrap().extract().unwrap();
        assert_eq!(a, 0xA);
        assert_eq!(b, 0x5);

        // build back
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs.set_item("a", 0xA).unwrap();
        kwargs.set_item("b", 0x5).unwrap();
        let obj = cls.call((), Some(&kwargs)).expect("create obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), &[0xA5]);
    });
}

#[test]
fn compile_bitstruct_mixin_unaligned_inner_returns_bitfield_error() {
    // BitStruct { a: BitsInteger(5) } - 5 bit 非 8 倍数 → parse 时 BitField error
    with_py(|py| {
        let cls = make_dummy_class(py, "BadBitStruct");
        let desc = make_bits_integer_descriptor(py, 5, false, false).into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string()],
            vec![desc],
            None,
            true, // bitwise=true
        )
        .expect("compile");

        // parse 应失败（BitField 错误）
        let data = pyo3::types::PyBytes::new_bound(py, &[0xFF]);
        let err = schema._parse_raw(py, &data, None).expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("not byte-aligned") || msg.contains("BitField"),
            "got: {}",
            msg
        );
    });
}

// ======================================================================
// PaddingDescriptor / BytewiseDescriptor /
// BitsSwappedDescriptor / ByteSwappedDescriptor 识别
// ======================================================================

/// 创建一个 PaddingDescriptor Python 实例（模拟 Python 侧 `Padding(length, pattern)`）。
fn make_padding_descriptor(py: Python<'_>, length: i64, pattern: u8) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class PaddingDescriptor:\n",
        "    __constructor_id__ = 'wrappers.padding'\n",
        "    def __init__(self, length, pattern):\n",
        "        self.length = length\n",
        "        self.pattern = pattern\n",
        "    @property\n",
        "    def _expr_params(self):\n",
        "        if isinstance(self.length, int):\n",
        "            return {}\n",
        "        return {'length': self.length}\n",
        "    def __repr__(self):\n",
        "        return 'Padding(length={!r}, pattern={!r})'.format(self.length, self.pattern)\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define PaddingDescriptor");
    let cls = globals
        .get_item("PaddingDescriptor")
        .expect("get ok")
        .expect("exists");
    cls.call((length, pattern), None)
        .expect("instantiate")
        .unbind()
}

/// 创建一个 BytewiseDescriptor Python 实例。
fn make_bytewise_descriptor(py: Python<'_>, subcon: Py<PyAny>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class BytewiseDescriptor:\n",
        "    __constructor_id__ = 'wrappers.bytewise'\n",
        "    __slots__ = ('subcon',)\n",
        "    def __init__(self, subcon):\n",
        "        self.subcon = subcon\n",
        "    _expr_params = {}\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define BytewiseDescriptor");
    let cls = globals
        .get_item("BytewiseDescriptor")
        .expect("get ok")
        .expect("exists");
    cls.call((subcon,), None).expect("instantiate").unbind()
}

/// 创建一个 BitsSwappedDescriptor Python 实例。
fn make_bits_swapped_descriptor(py: Python<'_>, subcon: Py<PyAny>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class BitsSwappedDescriptor:\n",
        "    __constructor_id__ = 'wrappers.bits_swapped'\n",
        "    __slots__ = ('subcon',)\n",
        "    def __init__(self, subcon):\n",
        "        self.subcon = subcon\n",
        "    _expr_params = {}\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define BitsSwappedDescriptor");
    let cls = globals
        .get_item("BitsSwappedDescriptor")
        .expect("get ok")
        .expect("exists");
    cls.call((subcon,), None).expect("instantiate").unbind()
}

/// 创建一个 ByteSwappedDescriptor Python 实例。
fn make_byte_swapped_descriptor(py: Python<'_>, subcon: Py<PyAny>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
        "class ByteSwappedDescriptor:\n",
        "    __constructor_id__ = 'wrappers.byte_swapped'\n",
        "    __slots__ = ('subcon',)\n",
        "    def __init__(self, subcon):\n",
        "        self.subcon = subcon\n",
        "    _expr_params = {}\n",
    );
    py.run_bound(code, Some(&globals), None)
        .expect("define ByteSwappedDescriptor");
    let cls = globals
        .get_item("ByteSwappedDescriptor")
        .expect("get ok")
        .expect("exists");
    cls.call((subcon,), None).expect("instantiate").unbind()
}

// ------------------------------------------------------------------
// PaddingDescriptor 编译
// ------------------------------------------------------------------

#[test]
fn compile_padding_descriptor_byte_domain_produces_padding_node() {
    // Padding(4) 在字节域 → Node::Padding（字节级）
    with_py(|py| {
        let cls = make_dummy_class(py, "PadByte");
        let desc = make_padding_descriptor(py, 4, 0).into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["reserved".to_string()],
            vec![desc],
            None,
            false,
        )
        .expect("compile");
        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                assert!(matches!(s.fields()[0].node, Node::Padding(_)));
            }
            other => panic!("expected Node::Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_padding_descriptor_bit_domain_produces_bit_padding_node() {
    // Padding(4) 在 bit 域（bitwise=true）→ Node::BitPadding
    with_py(|py| {
        let cls = make_dummy_class(py, "PadBit");
        let desc = make_padding_descriptor(py, 4, 0).into_any();
        let schema = compile_schema_test(
            py,
            &cls,
            vec!["reserved".to_string()],
            vec![desc],
            None,
            true, // bitwise=true → 根包入 Bitwise，Padding 编译为 BitPadding
        )
        .expect("compile");
        match schema.root() {
            Node::Bitwise(b) => match b.inner() {
                Node::Struct(s) => {
                    assert!(matches!(s.fields()[0].node, Node::BitPadding(_)));
                }
                other => panic!("expected Struct, got {:?}", other),
            },
            other => panic!("expected Bitwise, got {:?}", other),
        }
    });
}

#[test]
fn compile_padding_descriptor_bit_domain_invalid_pattern_returns_error() {
    // bit 域 Padding pattern 非 {0x00, 0x01} → Padding 错误
    with_py(|py| {
        let cls = make_dummy_class(py, "BadPattern");
        let desc = make_padding_descriptor(py, 4, 0x80).into_any();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["reserved".to_string()],
            vec![desc],
            None,
            true, // bitwise=true
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("0x00") && msg.contains("0x01") && msg.contains("0x80"),
            "got: {}",
            msg
        );
    });
}

#[test]
fn compile_padding_descriptor_negative_length_returns_error() {
    // Padding(-1) → Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "NegPad");
        let desc = make_padding_descriptor(py, -1, 0).into_any();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["reserved".to_string()],
            vec![desc],
            None,
            false,
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("non-negative") || msg.contains("negative"),
            "got: {}",
            msg
        );
    });
}

#[test]
fn compile_padding_end_to_end_byte_domain_round_trip() {
    // 端到端：Padding(4) 字节域 parse/build
    // Padding 作为 RW 字段（parse 返回 None 存入实例，build 忽略 obj）
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "PadE2E");
        let int8ub = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let pad4 = make_padding_descriptor(py, 4, 0).into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["tag".to_string(), "reserved".to_string()],
            vec![int8ub, pad4],
            // Padding 用 RW 模式：build 时从实例取值（Padding.build 忽略 obj）
            Some(vec!["rw".to_string(), "rw".to_string()]),
            false,
        )
        .expect("compile");

        // parse b'\xAA\x00\x00\x00\x00' → tag=0xAA
        let data = pyo3::types::PyBytes::new_bound(py, &[0xAA, 0, 0, 0, 0]);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let tag: i64 = parsed.getattr("tag").unwrap().extract().unwrap();
        assert_eq!(tag, 0xAA);

        // build back：Padding.build 忽略 obj（这里 reserved=None）
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs.set_item("tag", 0xAA).unwrap();
        kwargs.set_item("reserved", py.None()).unwrap();
        let obj = cls.call((), Some(&kwargs)).expect("obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), &[0xAA, 0, 0, 0, 0]);
    });
}

#[test]
fn compile_padding_end_to_end_bit_domain_round_trip() {
    // 端到端：BitStruct { a: BitsInteger(4), b: Padding(4) }
    // 总 8 bit = 1 字节
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "BitPadE2E");
        let a_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();
        let pad_desc = make_padding_descriptor(py, 4, 0).into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "reserved".to_string()],
            vec![a_desc, pad_desc],
            // a 是 RW，reserved 是 RW（Padding.build 忽略 obj）
            Some(vec!["rw".to_string(), "rw".to_string()]),
            true, // bitwise=true
        )
        .expect("compile");

        // parse b'\xA5' → a=0xA
        let data = pyo3::types::PyBytes::new_bound(py, &[0xA5]);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let a: i64 = parsed.getattr("a").unwrap().extract().unwrap();
        assert_eq!(a, 0xA);

        // build back：reserved=None，Padding.build 忽略 obj
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs.set_item("a", 0xA).unwrap();
        kwargs.set_item("reserved", py.None()).unwrap();
        let obj = cls.call((), Some(&kwargs)).expect("obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), &[0xA0]);
    });
}

// ------------------------------------------------------------------
// BytewiseDescriptor 编译
// ------------------------------------------------------------------

#[test]
fn compile_bytewise_descriptor_produces_bytewise_node() {
    // Bytewise(Int16ub) → Node::Bytewise wrapping FormatField
    with_py(|py| {
        let cls = make_dummy_class(py, "BytewiseTest");
        let inner = Py::new(
            py,
            FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
        )
        .expect("Py::new")
        .into_any();
        let desc = make_bytewise_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        match schema.root() {
            Node::Struct(s) => match &s.fields()[0].node {
                Node::Bytewise(b) => match b.inner() {
                    Node::FormatField(_) => {}
                    other => panic!("expected FormatField, got {:?}", other),
                },
                other => panic!("expected Bytewise, got {:?}", other),
            },
            other => panic!("expected Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_bytewise_inside_bitstruct_end_to_end() {
    // BitStruct { a: Nibble, b: Bytewise(Int8ub), c: Nibble }
    // 总 4+8+4 = 16 bit = 2 字节
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "BitBytewise");
        let a_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();
        let inner_format = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .expect("Py::new")
        .into_any();
        let b_desc = make_bytewise_descriptor(py, inner_format).into_any();
        let c_desc = make_bits_integer_descriptor(py, 4, false, false).into_any();

        let schema = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string(), "b".to_string(), "c".to_string()],
            vec![a_desc, b_desc, c_desc],
            None,
            true,
        )
        .expect("compile");

        // parse [0xA5, 0xF0] → a=0xA, b=0x5F, c=0x0
        let data = pyo3::types::PyBytes::new_bound(py, &[0xA5, 0xF0]);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let a: i64 = parsed.getattr("a").unwrap().extract().unwrap();
        let b: i64 = parsed.getattr("b").unwrap().extract().unwrap();
        let c: i64 = parsed.getattr("c").unwrap().extract().unwrap();
        assert_eq!(a, 0xA);
        assert_eq!(b, 0x5F);
        assert_eq!(c, 0x0);
    });
}

// ------------------------------------------------------------------
// BitsSwappedDescriptor / ByteSwappedDescriptor 编译
// ------------------------------------------------------------------

#[test]
fn compile_bits_swapped_descriptor_produces_transform_node() {
    // BitsSwapped(Bytes(2)) → Node::Transform(BitSwap)
    with_py(|py| {
        let cls = make_dummy_class(py, "BitSwapTest");
        let inner = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .expect("Py::new")
            .into_any();
        let desc = make_bits_swapped_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        match schema.root() {
            Node::Struct(s) => match &s.fields()[0].node {
                Node::Transform(t) => {
                    assert_eq!(
                        t.transform(),
                        crate::nodes::transform::ByteTransform::BitSwap
                    );
                }
                other => panic!("expected Transform, got {:?}", other),
            },
            other => panic!("expected Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_byte_swapped_descriptor_produces_transform_node() {
    // ByteSwapped(Int16ub) → Node::Transform(ByteSwap)
    with_py(|py| {
        let cls = make_dummy_class(py, "ByteSwapTest");
        let inner = Py::new(
            py,
            FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
        )
        .expect("Py::new")
        .into_any();
        let desc = make_byte_swapped_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        match schema.root() {
            Node::Struct(s) => match &s.fields()[0].node {
                Node::Transform(t) => {
                    assert_eq!(
                        t.transform(),
                        crate::nodes::transform::ByteTransform::ByteSwap
                    );
                }
                other => panic!("expected Transform, got {:?}", other),
            },
            other => panic!("expected Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_byte_swapped_end_to_end_round_trip() {
    // 端到端：ByteSwapped(Int32ub) parse/build
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "ByteSwapE2E");
        let inner = Py::new(
            py,
            FormatFieldDescriptor::new("Int32ub", PythonFormat::UnsignedInt32Big),
        )
        .expect("Py::new")
        .into_any();
        let desc = make_byte_swapped_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        // parse [0x78, 0x56, 0x34, 0x12] → ByteSwap → 0x12345678
        let data = pyo3::types::PyBytes::new_bound(py, &[0x78, 0x56, 0x34, 0x12]);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let v: i64 = parsed.getattr("v").unwrap().extract().unwrap();
        assert_eq!(v, 0x12345678);

        // build back
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs.set_item("v", 0x12345678).unwrap();
        let obj = cls.call((), Some(&kwargs)).expect("obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), &[0x78, 0x56, 0x34, 0x12]);
    });
}

#[test]
fn compile_bits_swapped_end_to_end_round_trip() {
    // 端到端：BitsSwapped(Bytes(2)) parse/build
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "BitSwapE2E");
        let inner = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .expect("Py::new")
            .into_any();
        let desc = make_bits_swapped_descriptor(py, inner).into_any();

        let schema = compile_schema_test(py, &cls, vec!["v".to_string()], vec![desc], None, false)
            .expect("compile");

        // parse [0xF0, 0x0F] → BitSwap → [0x0F, 0xF0] → Bytes(2) → b"\x0F\xF0"
        let data = pyo3::types::PyBytes::new_bound(py, &[0xF0, 0x0F]);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let v_binding = parsed.getattr("v").unwrap();
        let v: &[u8] = v_binding
            .downcast::<pyo3::types::PyBytes>()
            .unwrap()
            .as_bytes();
        assert_eq!(v, &[0x0F, 0xF0]);
    });
}

// ======================================================================
// GreedyRangeDescriptor 识别与编译
// ======================================================================

/// 创建一个 GreedyRangeDescriptor Python 实例（模拟 Python 侧 `GreedyRange(subcon, discard)`）。
fn make_greedy_range_descriptor(py: Python<'_>, subcon: Py<PyAny>, discard: bool) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    let code = concat!(
            "class GreedyRangeDescriptor:\n", "    __constructor_id__ = \'arrays.greedy_range\'\n",
            "    __slots__ = ('subcon', 'discard')\n",
            "    def __init__(self, subcon, discard):\n",
            "        self.subcon = subcon\n",
            "        self.discard = discard\n",
            "    _expr_params = {}\n",
            "    def __repr__(self):\n",
            "        return 'GreedyRange(subcon={!r}, discard={!r})'.format(self.subcon, self.discard)\n",
        );
    py.run_bound(code, Some(&globals), None)
        .expect("define GreedyRangeDescriptor");
    let cls = globals
        .get_item("GreedyRangeDescriptor")
        .expect("get ok")
        .expect("exists");
    cls.call((subcon, discard), None)
        .expect("instantiate")
        .unbind()
}

/// 创建一个 Int8ub 内层描述符（用于 GreedyRange 测试）。
fn make_int8ub_descriptor(py: Python<'_>) -> Py<PyAny> {
    Py::new(
        py,
        FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
    )
    .expect("Py::new")
    .into_any()
}

/// 创建一个 Int16ub 内层描述符（用于 GreedyRange 部分回退测试）。
fn make_int16ub_descriptor(py: Python<'_>) -> Py<PyAny> {
    Py::new(
        py,
        FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big),
    )
    .expect("Py::new")
    .into_any()
}

#[test]
fn compile_greedy_range_descriptor_produces_greedy_range_node() {
    // GreedyRange(Int8ub) → Node::GreedyRange(GreedyRangeNode { inner: FormatField })
    with_py(|py| {
        let cls = make_dummy_class(py, "GreedyRangeTest");
        let inner = make_int8ub_descriptor(py);
        let desc = make_greedy_range_descriptor(py, inner, false).into_any();

        let schema =
            compile_schema_test(py, &cls, vec!["items".to_string()], vec![desc], None, false)
                .expect("compile");

        match schema.root() {
            Node::Struct(s) => {
                assert_eq!(s.len(), 1);
                match &s.fields()[0].node {
                    Node::GreedyRange(g) => {
                        assert!(!g.discard());
                        // inner 应是 FormatField
                        match g.inner() {
                            Node::FormatField(_) => {}
                            other => {
                                panic!("expected FormatField inside GreedyRange, got {:?}", other)
                            }
                        }
                    }
                    other => panic!("expected GreedyRange, got {:?}", other),
                }
            }
            other => panic!("expected Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_greedy_range_descriptor_with_discard_flag() {
    // GreedyRange(Int8ub, discard=True) → discard 标志传递正确
    with_py(|py| {
        let cls = make_dummy_class(py, "GreedyRangeDiscard");
        let inner = make_int8ub_descriptor(py);
        let desc = make_greedy_range_descriptor(py, inner, true).into_any();

        let schema =
            compile_schema_test(py, &cls, vec!["items".to_string()], vec![desc], None, false)
                .expect("compile");

        match schema.root() {
            Node::Struct(s) => match &s.fields()[0].node {
                Node::GreedyRange(g) => assert!(g.discard(), "discard should be true"),
                other => panic!("expected GreedyRange, got {:?}", other),
            },
            other => panic!("expected Struct, got {:?}", other),
        }
    });
}

#[test]
fn compile_greedy_range_descriptor_missing_subcon_returns_error() {
    // GreedyRangeDescriptor 无 subcon 属性 → Compilation error
    with_py(|py| {
        let cls = make_dummy_class(py, "BadGreedyRange");
        // 创建一个空的 GreedyRangeDescriptor（无 subcon 属性）
        let desc = py
            .eval_bound(
                "type('GreedyRangeDescriptor', (), {'_expr_params': {}})()",
                None,
                None,
            )
            .expect("create empty GreedyRangeDescriptor")
            .unbind();

        let err = compile_schema_test(
            py,
            &cls,
            vec!["v".to_string()],
            vec![desc.into_any()],
            None,
            false,
        )
        .expect_err("should fail");
        let msg = err.to_string();
        assert!(
            msg.contains("subcon") || msg.contains("GreedyRangeDescriptor"),
            "message should mention subcon: {}",
            msg
        );
    });
}

#[test]
fn compile_greedy_range_end_to_end_round_trip() {
    // 端到端：GreedyRange(Int8ub) parse + build 往返
    // Struct { items: GreedyRange(Int8ub) }
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "GreedyRangeE2E");
        let inner = make_int8ub_descriptor(py);
        let desc = make_greedy_range_descriptor(py, inner, false).into_any();

        let schema =
            compile_schema_test(py, &cls, vec!["items".to_string()], vec![desc], None, false)
                .expect("compile");

        // parse 5 字节 → items = [1, 2, 3, 4, 5]
        let parse_data = &[0x01, 0x02, 0x03, 0x04, 0x05];
        let data = pyo3::types::PyBytes::new_bound(py, parse_data);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let items_binding = parsed.getattr("items").unwrap();
        let items = items_binding.downcast::<pyo3::types::PyList>().unwrap();
        assert_eq!(items.len(), 5);
        let v: i64 = items.get_item(0).unwrap().extract().unwrap();
        assert_eq!(v, 1);
        let v: i64 = items.get_item(4).unwrap().extract().unwrap();
        assert_eq!(v, 5);

        // build back
        let kwargs = pyo3::types::PyDict::new_bound(py);
        kwargs
            .set_item("items", pyo3::types::PyList::new_bound(py, [1, 2, 3, 4, 5]))
            .unwrap();
        let obj = cls.call((), Some(&kwargs)).expect("obj");
        let built = schema._build_raw(py, &obj, None).expect("build");
        assert_eq!(built.as_bytes(), parse_data);
    });
}

#[test]
fn compile_greedy_range_end_to_end_partial_fallback() {
    // 端到端：GreedyRange(Int16ub) 解析 5 字节 → 前 2 个元素（4 字节），第 5 字节回退
    // 验证边界：第 N 个元素失败回退
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "GreedyRangeFallback");
        let inner = make_int16ub_descriptor(py);
        let desc = make_greedy_range_descriptor(py, inner, false).into_any();

        let schema =
            compile_schema_test(py, &cls, vec!["items".to_string()], vec![desc], None, false)
                .expect("compile");

        // 5 字节：0x0102, 0x0304, 0x05（残留）
        let parse_data = &[0x01, 0x02, 0x03, 0x04, 0x05];
        let data = pyo3::types::PyBytes::new_bound(py, parse_data);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let items_binding = parsed.getattr("items").unwrap();
        let items = items_binding.downcast::<pyo3::types::PyList>().unwrap();
        // 应得到 2 个元素（前 4 字节），第 5 字节回退
        assert_eq!(items.len(), 2);
        let v0: i64 = items.get_item(0).unwrap().extract().unwrap();
        let v1: i64 = items.get_item(1).unwrap().extract().unwrap();
        assert_eq!(v0, 0x0102);
        assert_eq!(v1, 0x0304);
    });
}

#[test]
fn compile_greedy_range_end_to_end_discard_returns_empty_list() {
    // 端到端：GreedyRange(Int8ub, discard=True) 解析 5 字节 → 空 list 但消耗所有字节
    with_py(|py| {
        let cls = make_structmixin_class_with_init(py, "GreedyRangeDiscardE2E");
        let inner = make_int8ub_descriptor(py);
        let desc = make_greedy_range_descriptor(py, inner, true).into_any();

        let schema =
            compile_schema_test(py, &cls, vec!["items".to_string()], vec![desc], None, false)
                .expect("compile");

        let parse_data = &[0x01, 0x02, 0x03];
        let data = pyo3::types::PyBytes::new_bound(py, parse_data);
        let parsed = schema
            ._parse_raw(py, &data, None)
            .expect("parse")
            .into_bound(py);
        let items_binding = parsed.getattr("items").unwrap();
        let items = items_binding.downcast::<pyo3::types::PyList>().unwrap();
        // discard=True：返回空 list
        assert_eq!(items.len(), 0);
    });
}

// ---------------------------------------------------------------------------
// ConstructorId 分派 / overlay 接线 / 子构造器 bitwise 语义
// ---------------------------------------------------------------------------

fn build_pass_for_test(
    _c: &mut crate::constructors::Compiler<'_>,
    _i: &crate::constructors::DescriptorInput<'_, '_>,
) -> Result<crate::constructors::BuiltNode, ConstructError> {
    Ok(crate::constructors::BuiltNode {
        node: Node::Pass(crate::nodes::pass::PassNode::new()),
        meta: crate::constructors::NodeMeta::from(crate::nodes::struct_node::ValueKind::Void),
    })
}

const EMPTY_SPEC_PARAMS: &[crate::constructors::ParamSpec] = &[];

fn overlay_entry(
    id: &'static str,
    family: crate::constructors::Family,
) -> crate::constructors::ConstructorEntry {
    crate::constructors::ConstructorEntry {
        spec: crate::constructors::ConstructorSpec {
            id: crate::constructors::ConstructorId(id),
            family,
            params: EMPTY_SPEC_PARAMS,
            expr_sites: &[],
            children: &[],
            loop_slots: &[],
        },
        builder: Some(build_pass_for_test),
    }
}

fn make_array_like_descriptor(py: Python<'_>, count: i64, subcon: Py<PyAny>) -> Py<PyAny> {
    // 等价于 neoconstruct.Array(count, subcon)：类携带 ID（分派只看 __constructor_id__）。
    let globals = PyDict::new_bound(py);
    py.run_bound(
        "class ArrayLike:\n    __slots__ = ('count', 'subcon', 'discard')\n    __constructor_id__ = 'arrays.array'\n    def __init__(self, count, subcon):\n        self.count = count\n        self.subcon = subcon\n        self.discard = False\n    _expr_params = {}\n",
        Some(&globals),
        None,
    )
    .unwrap();
    globals
        .get_item("ArrayLike")
        .unwrap()
        .unwrap()
        .call1((count, subcon))
        .unwrap()
        .unbind()
}

#[test]
fn constructor_id_dispatch_overlay_overrides_and_adds() {
    use crate::constructors::{current_overlay, lookup_with, with_overlay, RegistryOverlay};
    use crate::nodes::struct_node::ValueKind;

    with_py(|py| {
        let byte = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .unwrap()
        .into_any();
        let array_desc = make_array_like_descriptor(py, 2, byte.clone_ref(py))
            .into_any()
            .bind(py)
            .clone();
        let ns = PyDict::new_bound(py);
        py.run_bound(
            "class Custom:\n    __constructor_id__ = 'wrappers.custom'\n",
            Some(&ns),
            None,
        )
        .unwrap();
        let custom_desc = ns
            .get_item("Custom")
            .unwrap()
            .unwrap()
            .call0()
            .unwrap()
            .into_any();
        let names: Vec<String> = Vec::new();

        // 生产（无 overlay）：自定义 ID 未登记 → 编译错误；arrays.array 走生产 builder。
        assert!(current_overlay().is_none());
        let err = build_node_with_meta(py, &custom_desc, 0, &names, false)
            .err()
            .unwrap();
        assert!(matches!(err, ConstructError::Compilation { .. }));
        let built = build_node_with_meta(py, &array_desc, 0, &names, false).unwrap();
        let (node, kind) = (built.node, built.meta.value);
        assert!(matches!(node, Node::Array(_)));
        assert!(matches!(kind, ValueKind::Instance { .. }));

        // overlay：新增 wrappers.custom + 覆盖 arrays.array（同 ID 以 overlay 为准）。
        let mut overlay: RegistryOverlay = HashMap::new();
        overlay.insert(
            "wrappers.custom",
            overlay_entry("wrappers.custom", crate::constructors::Family::Wrappers),
        );
        overlay.insert(
            "arrays.array",
            overlay_entry("arrays.array", crate::constructors::Family::Arrays),
        );
        let overlay: &'static RegistryOverlay = Box::leak(Box::new(overlay));
        with_overlay(overlay, || {
            assert!(std::ptr::eq(current_overlay().unwrap(), overlay));
            assert!(lookup_with(current_overlay(), "wrappers.custom").is_some());
            let built = build_node_with_meta(py, &custom_desc, 0, &names, false).unwrap();
            let (node, kind) = (built.node, built.meta.value);
            assert!(matches!(node, Node::Pass(_)) && matches!(kind, ValueKind::Void));
            let node = build_node_with_meta(py, &array_desc, 0, &names, false)
                .unwrap()
                .node;
            assert!(
                matches!(node, Node::Pass(_)),
                "overlay entry must override production"
            );
        });
        // 作用域结束恢复生产。
        assert!(current_overlay().is_none());
        let err = build_node_with_meta(py, &custom_desc, 0, &names, false)
            .err()
            .unwrap();
        assert!(matches!(err, ConstructError::Compilation { .. }));
    });
}

#[test]
fn array_child_compilation_keeps_legacy_bitwise_false() {
    // Array 子构造器递归 bitwise=false：Bitwise(Array(2, Padding(1))) 内的 Padding 走字节域
    // PaddingNode（而非 BitPaddingNode）（有意保持的既有行为）。
    with_py(|py| {
        let byte = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .unwrap()
        .into_any();
        let array = make_array_like_descriptor(py, 2, byte.clone_ref(py));
        let bit_array = make_bitwise_descriptor(py, array)
            .into_any()
            .bind(py)
            .clone();
        let names: Vec<String> = Vec::new();
        let node = build_node_with_meta(py, &bit_array, 0, &names, false)
            .unwrap()
            .node;
        let Node::Bitwise(b) = &node else {
            panic!("expected Bitwise")
        };
        let Node::Array(a) = b.inner() else {
            panic!("expected Array")
        };
        match a.inner() {
            Node::FormatField(_) => {}
            other => panic!("unexpected inner {:?}", other),
        }
        // 直接验证：Array 子构造器编译时 bitwise=false（Padding 在 Array 内 → 字节域 PaddingNode）。
        let pad = make_padding_descriptor(py, 1, 0).into_any();
        let array_pad = make_array_like_descriptor(py, 2, pad.clone_ref(py)).into_any();
        let bit_pad = make_bitwise_descriptor(py, array_pad)
            .into_any()
            .bind(py)
            .clone();
        let node = build_node_with_meta(py, &bit_pad, 0, &names, false)
            .unwrap()
            .node;
        let Node::Bitwise(b) = &node else {
            panic!("expected Bitwise")
        };
        let Node::Array(a) = b.inner() else {
            panic!("expected Array")
        };
        match a.inner() {
            Node::Padding(_) => {}
            Node::BitPadding(_) => {
                panic!("legacy semantics: Array child compiled with bitwise=false")
            }
            other => panic!("unexpected inner {:?}", other),
        }
    });
}

#[test]
fn builder_missing_site_program_error_texts() {
    // builder 收不到站点程序时返回 Compilation；字段路径由 with_field_context 加前缀。
    with_py(|py| {
        let compile_one = |name: &str,
                           desc: Bound<'_, PyAny>,
                           sites: Option<Py<PyAny>>|
         -> PyResult<Py<CompiledSchema>> {
            let cls = make_dummy_class(py, name);
            super::compile_schema_py(
                py,
                &cls,
                vec!["v".to_string()],
                vec![desc.unbind()],
                None,
                false,
                sites.map(|s| vec![Some(s)]),
            )
        };
        let msg = |r: PyResult<Py<CompiledSchema>>| -> String {
            match r {
                Ok(_) => panic!("expected Compilation error"),
                Err(e) => e.to_string(),
            }
        };
        let bytes_desc: Bound<'_, PyAny> =
            Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
                .unwrap()
                .into_any()
                .bind(py)
                .clone();
        let m = msg(compile_one("B1", bytes_desc.clone(), None));
        assert!(
            m.contains(
                "Bytes field has non-constant length but no expression program was provided (field index 0)"
            ),
            "{}",
            m
        );
        let bad_site = site_program_entries(py, &[(&bytes_desc, "bogus", "[('const', 1)]")]);
        let m = msg(compile_one("B2", bytes_desc.clone(), Some(bad_site)));
        assert!(
            m.contains("unknown site program") && m.contains("bogus"),
            "{}",
            m
        );
        let empty = site_program_entries(py, &[(&bytes_desc, "length", "[]")]);
        let m = msg(compile_one("B3", bytes_desc.clone(), Some(empty)));
        assert!(m.contains("empty expression program"), "{}", m);

        let byte: Bound<'_, PyAny> = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .unwrap()
        .into_any()
        .bind(py)
        .clone();
        let g = PyDict::new_bound(py);
        g.set_item("byte", &byte).unwrap();
        py.run_bound(
            concat!(
                "class Arr:\n",
                "    __slots__ = ('count', 'subcon', 'discard')\n",
                "    __constructor_id__ = 'arrays.array'\n",
                "    def __init__(self, **kw):\n",
                "        for k, v in kw.items():\n",
                "            setattr(self, k, v)\n",
                "    _expr_params = {}\n",
            ),
            Some(&g),
            None,
        )
        .unwrap();
        let arr = |kw: &[(&str, Bound<'_, PyAny>)]| -> Bound<'_, PyAny> {
            let d = PyDict::new_bound(py);
            for (k, v) in kw {
                d.set_item(k, v).unwrap();
            }
            g.get_item("Arr")
                .unwrap()
                .unwrap()
                .call((), Some(&d))
                .unwrap()
        };
        let marker = make_non_int_marker(py).into_bound(py);
        let m = msg(compile_one("A1", arr(&[("count", marker.clone())]), None));
        assert!(
            m.contains("ArrayDescriptor missing 'subcon' attribute:")
                && m.contains("(field index 0)"),
            "{}",
            m
        );
        let m = msg(compile_one("A2", arr(&[("subcon", byte.clone())]), None));
        assert!(
            m.contains("ArrayDescriptor missing 'count' attribute:"),
            "{}",
            m
        );
        let full = || arr(&[("count", marker.clone()), ("subcon", byte.clone())]);
        let m = msg(compile_one("A3", full(), None));
        assert!(
            m.contains(
                "Array field has non-constant count but no expression program was provided (field index 0)"
            ),
            "{}",
            m
        );
    });
}

// ---------------------------------------------------------------------------
// duck typing / 类名臂不被接受；StructRef 仅按 MRO 识别
// ---------------------------------------------------------------------------

#[test]
fn d07_duck_typed_adapter_without_id_is_rejected() {
    // 兼容变化：无 __constructor_id__ 的 _decode/_encode 对象不被当作 Adapter。
    with_py(|py| {
        let cls = make_dummy_class(py, "Duck");
        let duck = py
            .eval_bound(
                "type('Duck', (), {'__init__': lambda self, subcon: setattr(self, 'subcon', subcon), '_decode': lambda self, o, c: o, '_encode': lambda self, o, c: o})(None)",
                None,
                None,
            )
            .unwrap();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["a".to_string()],
            vec![duck.unbind()],
            None,
            false,
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("未知的字段描述符类型"), "{}", err);
    });
}

#[test]
fn d07_class_with_compiled_attr_but_not_structmixin_is_rejected() {
    // 仅带 `_construct_compiled` 的无关类不再是 Struct 引用。
    with_py(|py| {
        let cls = make_dummy_class(py, "Outer");
        let not_struct = py
            .eval_bound(
                "type('NotStruct', (), {'_construct_compiled': None})",
                None,
                None,
            )
            .unwrap();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["x".to_string()],
            vec![not_struct.unbind()],
            None,
            false,
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("未知的字段描述符类型"), "{}", err);
    });
}

#[test]
fn d07_collect_local_names_ignores_unrelated_renamed_and_module_names() {
    with_py(|py| {
        let subcons = py
            .eval_bound(
                concat!(
                    "[\n",
                    "    type('Renamed', (), {'__module__': 'neoconstruct._descriptors', 'name': 'evil'})(),\n",
                    "    type('User', (), {'name': 'user'})(),\n",
                    "]\n",
                ),
                None,
                None,
            )
            .unwrap();
        let names: Vec<String> =
            collect_local_names(subcons.downcast::<pyo3::types::PyList>().unwrap())
                .into_iter()
                .map(|n| n.name)
                .collect();
        assert!(names.is_empty(), "{:?}", names);
    });
}

#[test]
fn d07_spoofed_structmixin_name_and_module_is_rejected() {
    // 名称/模块 spoof（`__name__`/`__module__` 伪装成 StructMixin / neoconstruct.*）不再被识别为 Struct 引用。
    with_py(|py| {
        let cls = make_dummy_class(py, "Outer");
        let spoof = py
            .eval_bound(
                "type('Fake', (), {'__module__': 'neoconstruct._mixin', '_construct_compiled': None, '__name__': 'StructMixin'})",
                None,
                None,
            )
            .unwrap();
        let err = compile_schema_test(
            py,
            &cls,
            vec!["x".to_string()],
            vec![spoof.unbind()],
            None,
            false,
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("未知的字段描述符类型"), "{}", err);
        // 真实基类对象身份：StructMixin/BitStructMixin 子类仍被识别（注入基类桩后）。
        let _ = structmixin_test_base(py);
        let bases = structmixin_test_bases(py).unwrap();
        assert!(!bases.0.is(&bases.1));
        let bit = make_structmixin_like_class(py, "BitLike");
        assert!(is_structmixin_subclass(&bit));
    });
}

// ---------------------------------------------------------------------------
// SiteTable / site_programs 输入 / L5b 加载校验
// ---------------------------------------------------------------------------

fn ops<'py>(py: Python<'py>, code: &str) -> Bound<'py, PyAny> {
    py.eval_bound(code, None, None).unwrap()
}

#[test]
fn build_site_table_validates_site_program_ops() {
    use crate::compile::sites::build_site_table;
    with_py(|py| {
        let byte = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .unwrap()
        .into_any();
        let arr = make_array_like_descriptor(py, 0, byte.clone_ref(py))
            .into_any()
            .bind(py)
            .clone();
        arr.setattr("count", make_non_int_marker(py)).unwrap();
        let sites = |code: &str| site_program_entries(py, &[(&arr, "count", code)]);
        let sp = sites("[('getint', 0), ('const', 2), ('mul',)]");
        let table =
            build_site_table(py, 3, 3, &arr, Some(sp.bind(py)), &[false, false, false]).unwrap();
        assert_eq!(
            table.program_for_desc(&arr, "count").unwrap().ops(),
            &[ExprOp::GetInt(0), ExprOp::Const(2), ExprOp::Mul]
        );
        // 未知 site_id。
        let bad = site_program_entries(py, &[(&arr, "bogus", "[('const', 1)]")]);
        let e = build_site_table(py, 3, 3, &arr, Some(bad.bind(py)), &[]).unwrap_err();
        assert!(e.to_string().contains("unknown site program"), "{}", e);
        // 空程序 / 未知 op。
        let empty = sites("[]");
        let e = build_site_table(py, 3, 3, &arr, Some(empty.bind(py)), &[]).unwrap_err();
        assert!(e.to_string().contains("empty expression program"), "{}", e);
        let unknown_op = sites("[('bogus', 1)]");
        let e = build_site_table(py, 3, 3, &arr, Some(unknown_op.bind(py)), &[]).unwrap_err();
        assert!(e.to_string().contains("unknown ExprOp"), "{}", e);
        // GetInt 引用自身/后置字段、WO 字段。
        let forward = sites("[('getint', 3)]");
        let e = build_site_table(py, 3, 3, &arr, Some(forward.bind(py)), &[]).unwrap_err();
        assert!(
            e.to_string().contains("must reference an earlier field"),
            "{}",
            e
        );
        let wo = sites("[('getint', 1)]");
        let e =
            build_site_table(py, 3, 3, &arr, Some(wo.bind(py)), &[false, true, false]).unwrap_err();
        assert!(e.to_string().contains("write-only"), "{}", e);
        // 右嵌套 32 通过 / 33 编译期拒绝。
        let mk = |k: usize| -> String {
            let items: Vec<&str> = (0..k).map(|_| "('getint', 0)").collect();
            let adds: Vec<&str> = (1..k).map(|_| "('add',)").collect();
            if adds.is_empty() {
                format!("[{}]", items.join(", "))
            } else {
                format!("[{}, {}]", items.join(", "), adds.join(", "))
            }
        };
        let d32 = site_program_entries(py, &[(&arr, "count", &mk(32))]);
        assert!(build_site_table(py, 3, 3, &arr, Some(d32.bind(py)), &[]).is_ok());
        let d33 = site_program_entries(py, &[(&arr, "count", &mk(33))]);
        let e = build_site_table(py, 3, 3, &arr, Some(d33.bind(py)), &[]).unwrap_err();
        assert!(
            matches!(e, ConstructError::Compilation { .. })
                && e.to_string().contains("needs 33 stack slots"),
            "{}",
            e
        );
    });
}

#[test]
fn build_site_table_binds_program_only_to_its_consumer() {
    use crate::compile::sites::build_site_table;
    with_py(|py| {
        let g = PyDict::new_bound(py);
        py.run_bound(
            concat!(
                "class Seq:\n",
                "    __constructor_id__ = 'struct.sequence'\n",
                "    __slots__ = ('subcons',)\n",
                "    def __init__(self, *subcons):\n",
                "        self.subcons = list(subcons)\n",
            ),
            Some(&g),
            None,
        )
        .unwrap();
        let expr = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .unwrap()
            .into_any()
            .bind(py)
            .clone();
        let fixed = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any()
            .bind(py)
            .clone();
        let seq = g
            .get_item("Seq")
            .unwrap()
            .unwrap()
            .call1((&expr, &fixed))
            .unwrap();
        let sp = site_program_entries(py, &[(&expr, "length", "[('getint', 0)]")]);
        let t = build_site_table(py, 1, 1, &seq, Some(sp.bind(py)), &[false]).unwrap();
        assert!(t.program_for_desc(&expr, "length").is_some());
        assert!(t.program_for_desc(&fixed, "length").is_none());
    });
}

#[test]
fn a08_site_type_float_const_enum_control_nodes() {
    use crate::constructors::spec::ExprTypeRef as T;
    use crate::nodes::Node;
    with_py(|py| {
        let node = |d: &Bound<'_, PyAny>| build_node_with_meta(py, d, 1, &[], false).unwrap().node;
        let f32b = Py::new(
            py,
            FormatFieldDescriptor::new("Float32b", PythonFormat::Float32Big),
        )
        .unwrap()
        .into_any();
        let i32b = Py::new(
            py,
            FormatFieldDescriptor::new("Int32ub", PythonFormat::UnsignedInt32Big),
        )
        .unwrap()
        .into_any();
        assert_eq!(
            node(f32b.bind(py)).site_type(py),
            T::Object,
            "Float* → Object"
        );
        assert_eq!(node(i32b.bind(py)).site_type(py), T::Int);
        // Const：先精确 bool 再 int。
        let c_true = Node::Const(crate::nodes::const_node::ConstNode::new(
            node(i32b.bind(py)),
            true.into_py(py),
        ));
        assert_eq!(c_true.site_type(py), T::Bool);
        let c_int = Node::Const(crate::nodes::const_node::ConstNode::new(
            node(i32b.bind(py)),
            7i64.into_py(py),
        ));
        assert_eq!(c_int.site_type(py), T::Int);
        // Enum：仅精确 int 键 → Int；bool 键 → Object。
        let int_map = pyo3::types::PyDict::new_bound(py);
        int_map.set_item(1, "one").unwrap();
        let e_int = crate::nodes::enum_node::EnumNode::new(
            node(i32b.bind(py)),
            int_map.unbind(),
            pyo3::types::PyDict::new_bound(py).unbind(),
            py.get_type_bound::<pyo3::types::PyInt>().unbind(),
        );
        assert_eq!(Node::Enum(e_int).site_type(py), T::Int);
        let bool_map = pyo3::types::PyDict::new_bound(py);
        bool_map.set_item(true, "yes").unwrap();
        let e_bool = crate::nodes::enum_node::EnumNode::new(
            node(i32b.bind(py)),
            bool_map.unbind(),
            pyo3::types::PyDict::new_bound(py).unbind(),
            py.get_type_bound::<pyo3::types::PyInt>().unbind(),
        );
        assert_eq!(Node::Enum(e_bool).site_type(py), T::Object);
        // 控制节点：Object；Seek 无 inner：Object。
        assert_eq!(
            Node::Check(crate::nodes::check_node::CheckNode::new(
                crate::expr::ExprProgram::new(vec![crate::expr::ExprOp::Const(1)])
            ))
            .site_type(py),
            T::Object
        );
        assert_eq!(
            Node::StopIf(crate::nodes::stop_if::StopIfNode::new(
                crate::nodes::stop_if::StopIfCondition::Always
            ))
            .site_type(py),
            T::Object
        );
    });
}

#[test]
fn a08_legacy_op_error_texts_are_preserved() {
    use crate::compile::expr_load::parse_expr_ops_from_py;
    with_py(|py| {
        let cases = [
            ("[('getint',)]", "getint missing index:"),
            ("[('getint', 'x')]", "getint index must be int:"),
            ("[('const',)]", "const missing value:"),
            ("[('const', 'x')]", "const value must be int:"),
        ];
        for (code, expect) in cases {
            let e = parse_expr_ops_from_py(&ops(py, code)).err().unwrap();
            let msg = match e {
                ConstructError::Compilation { message } => message,
                other => panic!("expected Compilation, got {:?}", other),
            };
            assert!(msg.starts_with(expect), "{}: {}", code, msg);
        }
        // 新 op 走默认文案；未知 op 文案不变。
        let e = parse_expr_ops_from_py(&ops(py, "[('getlocal', 'x')]"))
            .err()
            .unwrap();
        assert!(
            e.to_string().contains("getlocal argument must be int"),
            "{}",
            e
        );
        let e = parse_expr_ops_from_py(&ops(py, "[('bogus', 1)]"))
            .err()
            .unwrap();
        assert!(e.to_string().contains("unknown ExprOp: bogus"), "{}", e);
    });
}

#[test]
fn a08_site_type_const_exact_bytes_vs_bytes_subclass() {
    use crate::constructors::spec::ExprTypeRef as T;
    use crate::nodes::Node;
    with_py(|py| {
        let i8 = Py::new(
            py,
            FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
        )
        .unwrap()
        .into_any();
        let mk_inner = || {
            build_node_with_meta(py, i8.bind(py), 1, &[], false)
                .unwrap()
                .node
        };
        let exact = Node::Const(crate::nodes::const_node::ConstNode::new(
            mk_inner(),
            pyo3::types::PyBytes::new_bound(py, b"abc")
                .into_any()
                .unbind(),
        ));
        assert_eq!(exact.site_type(py), T::Bytes);
        let sub = py
            .eval_bound("type('B', (bytes,), {})(b'abc')", None, None)
            .unwrap()
            .unbind();
        let subc = Node::Const(crate::nodes::const_node::ConstNode::new(mk_inner(), sub));
        assert_eq!(
            subc.site_type(py),
            T::Object,
            "bytes 子类 → Object（v5.1 精确 bytes）"
        );
    });
}

#[test]
fn a08b_build_site_table_from_per_site_programs_disambiguates_same_param() {
    use crate::compile::sites::{build_site_table, current_site_program};
    with_py(|py| {
        // struct.sequence 子槽位 [Bytes(marker), Bytes(marker)]：两个 length 站点，按站点程序各发一份。
        let g = pyo3::types::PyDict::new_bound(py);
        py.run_bound(
            concat!(
                "class Seq:\n",
                "    __constructor_id__ = 'struct.sequence'\n",
                "    __slots__ = ('subcons',)\n",
                "    def __init__(self, *subcons):\n",
                "        self.subcons = list(subcons)\n",
            ),
            Some(&g),
            None,
        )
        .unwrap();
        let mk = || {
            Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
                .unwrap()
                .into_any()
        };
        let b1 = mk();
        let b2 = mk();
        let seq = g
            .get_item("Seq")
            .unwrap()
            .unwrap()
            .call1((&b1, &b2))
            .unwrap();
        let b1_bound = b1.bind(py);
        let b2_bound = b2.bind(py);
        let sp = site_program_entries(
            py,
            &[
                (b1_bound, "length", "[('getint', 0)]"),
                (
                    b2_bound,
                    "length",
                    "[('getint', 0), ('const', 1), ('add',)]",
                ),
            ],
        );
        let table = build_site_table(py, 1, 1, &seq, Some(sp.bind(py)), &[false]).unwrap();
        let p1 = table.program_for_desc(b1.bind(py), "length").unwrap();
        let p2 = table.program_for_desc(b2.bind(py), "length").unwrap();
        assert_eq!(p1.max_stack(), 1);
        assert_eq!(
            p2.ops().len(),
            3,
            "second site carries its own program (not the first)"
        );
        // 未知站点 → 编译期错误。
        let bad = site_program_entries(py, &[(b1_bound, "bogus", "[('const', 1)]")]);
        let e = build_site_table(py, 1, 1, &seq, Some(bad.bind(py)), &[false]).unwrap_err();
        assert!(e.to_string().contains("unknown site program"), "{}", e);
        // 无当前字段时 current_site_program 为 None。
        assert!(current_site_program(b1.bind(py), "length")
            .ok()
            .flatten()
            .is_none());
    });
}

#[test]
fn build_site_table_shares_one_program_for_reused_consumer() {
    use crate::compile::sites::build_site_table;
    with_py(|py| {
        let g = PyDict::new_bound(py);
        py.run_bound(
            concat!(
                "class Seq:\n",
                "    __constructor_id__ = 'struct.sequence'\n",
                "    __slots__ = ('subcons',)\n",
                "    def __init__(self, *subcons):\n",
                "        self.subcons = list(subcons)\n",
            ),
            Some(&g),
            None,
        )
        .unwrap();
        let only = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .unwrap()
            .into_any()
            .bind(py)
            .clone();
        let seq = g
            .get_item("Seq")
            .unwrap()
            .unwrap()
            .call1((&only, &only))
            .unwrap();
        // 同一描述符实例复用：收集器按实例去重只发一条站点程序，两个子槽位共用它。
        let sp = site_program_entries(py, &[(&only, "length", "[('getint', 0)]")]);
        let t = build_site_table(py, 1, 1, &seq, Some(sp.bind(py)), &[false]).unwrap();
        assert_eq!(
            t.program_for_desc(&only, "length").unwrap().ops(),
            &[ExprOp::GetInt(0)]
        );
        assert!(t.rewalk_all_sites(1).is_ok());
        // 同一描述符实例复用：两次 builder 调用按必需目录依次认领 ordinal 0/1。
        let _guard = sites::FieldSitesGuard::install(vec![None, Some(t)]);
        sites::set_current_field(1);
        let spec = &crate::constructors::lookup("primitive.bytes")
            .expect("bytes spec")
            .spec;
        let first = sites::claim_builder_sites(&only, spec).expect("claim 1");
        let second = sites::claim_builder_sites(&only, spec).expect("claim 2");
        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_eq!(first[0].key.ordinal, 0);
        assert_eq!(second[0].key.ordinal, 1);
        assert!(first[0].is_expr && second[0].is_expr);
        assert!(matches!(
            sites::claim_builder_sites(&only, spec),
            Err(ConstructError::Invariant { .. })
        ));
        let all = sites::finish_field_claims(1).expect("all required sites claimed");
        assert_eq!(all, [first[0], second[0]]);
    });
}

#[test]
fn compile_schema_entry_takes_six_arguments() {
    // 入口签名固定为 (py, cls, field_names, descriptors, modes, bitwise)。
    type Entry = for<'py, 'cls> fn(
        Python<'py>,
        &Bound<'cls, PyType>,
        Vec<String>,
        Vec<Py<PyAny>>,
        Option<Vec<String>>,
        bool,
    ) -> PyResult<Py<CompiledSchema>>;
    let _: Entry = super::compile_schema;
}

fn make_probe_descriptor(py: Python<'_>, into: Option<&str>) -> Py<PyAny> {
    let obj = py
        .eval_bound(
            "type('ProbeDescriptor', (), {'__constructor_id__': 'readonly.probe', 'into': None, 'lookahead': None})()",
            None,
            None,
        )
        .expect("ProbeDescriptor");
    if let Some(name) = into {
        obj.setattr("into", name).expect("set into");
    }
    obj.unbind()
}

fn make_adapter_descriptor(py: Python<'_>, subcon: Py<PyAny>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    py.run_bound(
        concat!(
            "class AdapterDescriptor:\n",
            "    __constructor_id__ = 'adapter.callback'\n",
            "    def __init__(self, subcon):\n",
            "        self.subcon = subcon\n",
            "        self._decode = lambda obj, context, path: obj\n",
            "        self._encode = lambda obj, context, path: obj\n",
            "    _expr_params = {}\n",
        ),
        Some(&globals),
        None,
    )
    .expect("define AdapterDescriptor");
    let cls = globals.get_item("AdapterDescriptor").unwrap().unwrap();
    cls.call1((subcon,)).unwrap().unbind()
}

fn make_checksum_descriptor(
    py: Python<'_>,
    checksumfield: Py<PyAny>,
    bytesfunc_name: &str,
) -> Py<PyAny> {
    let hashfunc = py
        .eval_bound("lambda data: data", None, None)
        .expect("callable hashfunc")
        .unbind();
    make_checksum_descriptor_with_hashfunc(py, checksumfield, bytesfunc_name, hashfunc)
}

fn make_checksum_descriptor_with_hashfunc(
    py: Python<'_>,
    checksumfield: Py<PyAny>,
    bytesfunc_name: &str,
    hashfunc: Py<PyAny>,
) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    py.run_bound(
        concat!(
            "class ChecksumDescriptor:\n",
            "    __constructor_id__ = 'readonly.checksum'\n",
            "    def __init__(self, checksumfield, bytesfunc_name, hashfunc):\n",
            "        self.checksumfield = checksumfield\n",
            "        self.hashfunc = hashfunc\n",
            "        self.start_expr = None\n",
            "        self.end_expr = None\n",
            "        self.bytesfunc_name = bytesfunc_name\n",
            "    _expr_params = {}\n",
        ),
        Some(&globals),
        None,
    )
    .expect("define ChecksumDescriptor");
    let cls = globals.get_item("ChecksumDescriptor").unwrap().unwrap();
    cls.call1((checksumfield, bytesfunc_name, hashfunc))
        .unwrap()
        .unbind()
}

fn make_if_descriptor(
    py: Python<'_>,
    cond: Py<PyAny>,
    thensubcon: Py<PyAny>,
    elsesubcon: Py<PyAny>,
) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    py.run_bound(
        concat!(
            "class IfThenElseDescriptor:\n",
            "    __constructor_id__ = 'conditional.if_then_else'\n",
            "    def __init__(self, condfunc, thensubcon, elsesubcon):\n",
            "        self.condfunc = condfunc\n",
            "        self.thensubcon = thensubcon\n",
            "        self.elsesubcon = elsesubcon\n",
            "    _expr_params = {}\n",
        ),
        Some(&globals),
        None,
    )
    .expect("define IfThenElseDescriptor");
    let cls = globals.get_item("IfThenElseDescriptor").unwrap().unwrap();
    cls.call1((cond, thensubcon, elsesubcon)).unwrap().unbind()
}

fn make_sequence_descriptor(py: Python<'_>, subcons: Vec<Py<PyAny>>) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    py.run_bound(
        concat!(
            "class SequenceDescriptor:\n",
            "    __constructor_id__ = 'struct.sequence'\n",
            "    def __init__(self, subcons):\n",
            "        self.subcons = list(subcons)\n",
            "    _expr_params = {}\n",
        ),
        Some(&globals),
        None,
    )
    .expect("define SequenceDescriptor");
    let cls = globals.get_item("SequenceDescriptor").unwrap().unwrap();
    let list = PyList::new_bound(py, subcons.iter().map(|p| p.bind(py)));
    cls.call1((list,)).unwrap().unbind()
}

fn int8ub_desc(py: Python<'_>) -> Py<PyAny> {
    Py::new(
        py,
        FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big),
    )
    .unwrap()
    .into_any()
}

fn make_stub_descriptor(
    py: Python<'_>,
    constructor_id: &str,
    attrs: Vec<(&str, Py<PyAny>)>,
) -> Py<PyAny> {
    let globals = PyDict::new_bound(py);
    py.run_bound("class D:\n    pass\n", Some(&globals), None)
        .expect("define D");
    let cls = globals.get_item("D").unwrap().unwrap();
    cls.setattr("__constructor_id__", constructor_id)
        .expect("set id");
    let obj = cls.call0().expect("instantiate D");
    for (name, value) in attrs {
        obj.setattr(name, value).expect("set attr");
    }
    obj.unbind()
}

fn make_aligned_descriptor(py: Python<'_>, modulus: Py<PyAny>, subcon: Py<PyAny>) -> Py<PyAny> {
    make_stub_descriptor(
        py,
        "wrappers.aligned",
        vec![
            ("modulus", modulus),
            ("subcon", subcon),
            (
                "pattern",
                PyBytes::new_bound(py, b"\x00").into_any().unbind(),
            ),
        ],
    )
}

fn make_pointer_descriptor(py: Python<'_>, offset: Py<PyAny>, subcon: Py<PyAny>) -> Py<PyAny> {
    make_stub_descriptor(
        py,
        "streams.pointer",
        vec![
            ("offset", offset),
            ("subcon", subcon),
            ("relativeOffset", false.into_py(py)),
            ("stream", py.None()),
        ],
    )
}

fn make_seek_descriptor(py: Python<'_>, at: Py<PyAny>) -> Py<PyAny> {
    make_stub_descriptor(
        py,
        "streams.seek",
        vec![("at", at), ("whence", 0i64.into_py(py))],
    )
}

fn make_rotleft_descriptor(py: Python<'_>, amount: Py<PyAny>, group: Py<PyAny>) -> Py<PyAny> {
    make_stub_descriptor(
        py,
        "wrappers.process_rotate_left",
        vec![
            ("amount", amount),
            ("group", group),
            ("subcon", int8ub_desc(py)),
        ],
    )
}

fn make_padded_string_descriptor(py: Python<'_>, length: Py<PyAny>) -> Py<PyAny> {
    make_stub_descriptor(
        py,
        "strings.padded_string",
        vec![("length", length), ("encoding", "utf8".into_py(py))],
    )
}

fn make_prefixed_array_descriptor(
    py: Python<'_>,
    countfield: Py<PyAny>,
    subcon: Py<PyAny>,
) -> Py<PyAny> {
    make_stub_descriptor(
        py,
        "arrays.prefixed_array",
        vec![("countfield", countfield), ("subcon", subcon)],
    )
}

fn make_switch_descriptor(
    py: Python<'_>,
    keyfunc: Py<PyAny>,
    case_key: Py<PyAny>,
    case_subcon: Py<PyAny>,
) -> Py<PyAny> {
    let cases = PyDict::new_bound(py);
    cases
        .set_item(case_key.bind(py), case_subcon)
        .expect("set switch case");
    make_stub_descriptor(
        py,
        "conditional.switch",
        vec![
            ("keyfunc", keyfunc),
            ("cases", cases.into_any().unbind()),
            ("default", py.None()),
        ],
    )
}

fn make_stop_if_descriptor(py: Python<'_>, cond: Py<PyAny>) -> Py<PyAny> {
    make_stub_descriptor(py, "arrays.stop_if", vec![("condfunc", cond)])
}

/// 为 cargo 测试（无 neoconstruct 包）伪造 `_mixin._FieldDescriptor` 类型身份。
/// `is_field_ref_like` 只做真实类型身份比较；这里注入对象后保持到进程结束（只影响该比较）。
fn make_field_ref_key(py: Python<'_>) -> Py<PyAny> {
    let sys = py.import_bound("sys").expect("import sys");
    let modules = sys
        .getattr("modules")
        .expect("sys.modules")
        .downcast_into::<PyDict>()
        .expect("dict modules");
    if !modules.contains("neoconstruct._mixin").unwrap_or(false) {
        let types = py.import_bound("types").expect("import types");
        let module_type = types.getattr("ModuleType").expect("ModuleType");
        let neo = module_type.call1(("neoconstruct",)).expect("neo module");
        let mixin = module_type
            .call1(("neoconstruct._mixin",))
            .expect("mixin module");
        let fd = py
            .eval_bound("type('FieldDescriptor', (), {})", None, None)
            .expect("FieldDescriptor");
        let er = py
            .eval_bound("type('ExprRef', (), {})", None, None)
            .expect("ExprRef");
        mixin
            .setattr("_FieldDescriptor", fd)
            .expect("set _FieldDescriptor");
        mixin.setattr("_ExprRef", er).expect("set _ExprRef");
        neo.setattr("_mixin", mixin.clone()).expect("set _mixin");
        modules.set_item("neoconstruct", neo).expect("set package");
        modules
            .set_item("neoconstruct._mixin", mixin)
            .expect("set mixin");
    }
    let mixin = modules
        .get_item("neoconstruct._mixin")
        .expect("get mixin")
        .expect("mixin exists");
    let fd = mixin.getattr("_FieldDescriptor").expect("fake FD");
    let globals = PyDict::new_bound(py);
    globals.set_item("FD", fd).expect("set FD global");
    py.eval_bound("FD()", Some(&globals), None)
        .expect("field ref instance")
        .unbind()
}

#[test]
fn plan_self_flags_for_probe_adapter_and_checksum() {
    with_py(|py| {
        let cls = make_dummy_class(py, "SelfFlags");

        // Probe() 无 into：uses_expr=false, needs_frame=true。
        let s = compile_schema_test(
            py,
            &cls,
            vec!["p".to_string()],
            vec![make_probe_descriptor(py, None)],
            None,
            false,
        )
        .expect("probe compile");
        assert!(!s.plan().summary().uses_expr);
        assert!(s.plan().summary().needs_frame);

        // Probe(into="x")：既有按名消费者也有表达式槽位需求（U4）。
        let s = compile_schema_test(
            py,
            &cls,
            vec!["x".to_string(), "p".to_string()],
            vec![int8ub_desc(py), make_probe_descriptor(py, Some("x"))],
            None,
            false,
        )
        .expect("probe into compile");
        assert!(s.plan().summary().uses_expr);
        assert!(s.plan().summary().needs_frame);

        // Adapter：无表达式，但读取 context 快照需要帧。
        let s = compile_schema_test(
            py,
            &cls,
            vec!["v".to_string()],
            vec![make_adapter_descriptor(py, int8ub_desc(py))],
            None,
            false,
        )
        .expect("adapter compile");
        assert!(!s.plan().summary().uses_expr);
        assert!(s.plan().summary().needs_frame);

        // Checksum ContextBytes：站点全是静态（无表达式程序），uses_expr 来自 builder 自标志。
        let crc_body = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any();
        let checksum = make_checksum_descriptor(
            py,
            Py::new(py, BytesDescriptor::new(2.into_py(py)))
                .unwrap()
                .into_any(),
            "body",
        );
        let s = compile_schema_test(
            py,
            &cls,
            vec!["body".to_string(), "crc".to_string()],
            vec![crc_body, checksum],
            None,
            false,
        )
        .expect("checksum compile");
        assert!(s.plan().summary().uses_expr);
        assert!(s.plan().summary().needs_frame);
        assert!(
            s.plan()
                .summary()
                .claimed_sites
                .iter()
                .all(|site| !site.is_expr),
            "checksum start/end are static here; uses_expr must come from self flag"
        );
    });
}

#[test]
fn plan_self_uses_expr_for_value_strategy_builders() {
    with_py(|py| {
        let cls = make_dummy_class(py, "SelfValueKinds");
        let ops = "[('const', 1)]";

        let computed = make_computed_descriptor(py).into_any();
        let sp = site_program_entries(py, &[(computed.bind(py), "func", ops)]);
        let s = compile_schema_py_test(
            py,
            &cls,
            vec!["c".to_string()],
            vec![computed],
            None,
            false,
            Some(vec![Some(sp)]),
        )
        .expect("computed compile");
        assert!(s.plan().summary().uses_expr && s.plan().summary().needs_frame);

        let default =
            make_stub_descriptor(py, "readonly.default", vec![("subcon", int8ub_desc(py))]);
        let sp = site_program_entries(py, &[(default.bind(py), "value", ops)]);
        let s = compile_schema_py_test(
            py,
            &cls,
            vec!["d".to_string()],
            vec![default],
            None,
            false,
            Some(vec![Some(sp)]),
        )
        .expect("default compile");
        assert!(s.plan().summary().uses_expr && s.plan().summary().needs_frame);

        let rebuild =
            make_stub_descriptor(py, "wrappers.rebuild", vec![("subcon", int8ub_desc(py))]);
        let sp = site_program_entries(py, &[(rebuild.bind(py), "func", ops)]);
        let s = compile_schema_py_test(
            py,
            &cls,
            vec!["r".to_string()],
            vec![rebuild],
            None,
            false,
            Some(vec![Some(sp)]),
        )
        .expect("rebuild compile");
        assert!(s.plan().summary().uses_expr && s.plan().summary().needs_frame);

        let check = make_stub_descriptor(py, "readonly.check", vec![]);
        let sp = site_program_entries(py, &[(check.bind(py), "func", ops)]);
        let s = compile_schema_py_test(
            py,
            &cls,
            vec!["k".to_string()],
            vec![check],
            None,
            false,
            Some(vec![Some(sp)]),
        )
        .expect("check compile");
        assert!(s.plan().summary().uses_expr && s.plan().summary().needs_frame);
    });
}

#[test]
fn plan_matrix_for_static_and_expression_leaf_sites() {
    with_py(|py| {
        let cls = make_dummy_class(py, "PlanMatrix");
        let n = || int8ub_desc(py);
        let int = |v: i64| v.into_py(py);
        let marker = || make_non_int_marker(py);
        let getint0 = "[('getint', 0)]";
        let bool_getint0 = "[('getint', 0), ('tobool',)]";

        let check = |name: &str,
                     names: Vec<&str>,
                     descs: Vec<Py<PyAny>>,
                     sps: Option<Vec<Option<Py<PyAny>>>>,
                     uses: bool,
                     needs: bool,
                     expected_is_expr: Vec<bool>| {
            let names: Vec<String> = names.into_iter().map(|s| s.to_string()).collect();
            let schema = match sps {
                Some(sps) => compile_schema_py_test(py, &cls, names, descs, None, false, Some(sps)),
                None => compile_schema_test(py, &cls, names, descs, None, false),
            }
            .unwrap_or_else(|e| panic!("{name} compile failed: {e}"));
            let plan = schema.plan().summary();
            assert_eq!(plan.uses_expr, uses, "{name} uses_expr");
            assert_eq!(plan.needs_frame, needs, "{name} needs_frame");
            let actual: Vec<bool> = plan.claimed_sites.iter().map(|s| s.is_expr).collect();
            assert_eq!(actual, expected_is_expr, "{name} claimed is_expr");
            let static_n = actual.iter().filter(|b| !**b).count();
            let expr_n = actual.iter().filter(|b| **b).count();
            assert_eq!(
                (static_n, expr_n),
                (
                    expected_is_expr.iter().filter(|b| !**b).count(),
                    expected_is_expr.iter().filter(|b| **b).count()
                ),
                "{name} static/expr counts"
            );
        };

        let aligned = make_aligned_descriptor(py, int(4), n());
        check(
            "aligned_const",
            vec!["x"],
            vec![aligned],
            None,
            false,
            false,
            vec![false],
        );
        let aligned = make_aligned_descriptor(py, marker(), n());
        let sp = site_program_entries(py, &[(aligned.bind(py), "modulus", getint0)]);
        check(
            "aligned_expr",
            vec!["n", "x"],
            vec![n(), aligned],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );

        let rotleft = make_rotleft_descriptor(py, int(1), int(8));
        check(
            "rotleft_static",
            vec!["x"],
            vec![rotleft],
            None,
            false,
            false,
            vec![false, false],
        );
        let rotleft = make_rotleft_descriptor(py, marker(), int(8));
        let sp = site_program_entries(py, &[(rotleft.bind(py), "amount", getint0)]);
        check(
            "rotleft_amount_expr",
            vec!["n", "x"],
            vec![n(), rotleft],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true, false],
        );
        let rotleft = make_rotleft_descriptor(py, int(1), marker());
        let sp = site_program_entries(py, &[(rotleft.bind(py), "group", getint0)]);
        check(
            "rotleft_group_expr",
            vec!["n", "x"],
            vec![n(), rotleft],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![false, true],
        );
        let rotleft = make_rotleft_descriptor(py, marker(), marker());
        let sp = site_program_entries(
            py,
            &[
                (rotleft.bind(py), "amount", getint0),
                (rotleft.bind(py), "group", getint0),
            ],
        );
        check(
            "rotleft_both_expr",
            vec!["n", "x"],
            vec![n(), rotleft],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true, true],
        );

        let pointer = make_pointer_descriptor(py, int(0), n());
        check(
            "pointer_const",
            vec!["x"],
            vec![pointer],
            None,
            false,
            false,
            vec![false],
        );
        let pointer = make_pointer_descriptor(py, marker(), n());
        let sp = site_program_entries(py, &[(pointer.bind(py), "offset", getint0)]);
        check(
            "pointer_expr",
            vec!["n", "x"],
            vec![n(), pointer],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );
        let seek = make_seek_descriptor(py, int(0));
        check(
            "seek_const",
            vec!["x"],
            vec![seek],
            None,
            false,
            false,
            vec![false],
        );
        let seek = make_seek_descriptor(py, marker());
        let sp = site_program_entries(py, &[(seek.bind(py), "at", getint0)]);
        check(
            "seek_expr",
            vec!["n", "x"],
            vec![n(), seek],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );

        let stop = make_stop_if_descriptor(py, true.into_py(py));
        check(
            "stop_if_true",
            vec!["x"],
            vec![stop],
            None,
            false,
            false,
            vec![false],
        );
        let stop = make_stop_if_descriptor(py, false.into_py(py));
        check(
            "stop_if_false",
            vec!["x"],
            vec![stop],
            None,
            false,
            false,
            vec![false],
        );
        let stop = make_stop_if_descriptor(py, marker());
        let sp = site_program_entries(py, &[(stop.bind(py), "cond", bool_getint0)]);
        check(
            "stop_if_expr",
            vec!["n", "x"],
            vec![n(), stop],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );

        let switch = make_switch_descriptor(py, int(1), int(1), n());
        check(
            "switch_const_int",
            vec!["x"],
            vec![switch],
            None,
            false,
            false,
            vec![false],
        );
        let switch = make_switch_descriptor(
            py,
            PyBytes::new_bound(py, b"x").into_any().unbind(),
            PyBytes::new_bound(py, b"x").into_any().unbind(),
            n(),
        );
        check(
            "switch_const_obj",
            vec!["x"],
            vec![switch],
            None,
            false,
            false,
            vec![false],
        );
        let field_ref = make_field_ref_key(py);
        let switch = make_switch_descriptor(py, field_ref, int(1), n());
        let sp = site_program_entries(py, &[(switch.bind(py), "key", getint0)]);
        check(
            "switch_field_int_expr",
            vec!["n", "x"],
            vec![n(), switch],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );
        // Object 字段（Bytes）作为 key：单 GetInt 加载后改写为 GetField → Object。
        let object_field = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any();
        let field_ref = make_field_ref_key(py);
        let switch = make_switch_descriptor(
            py,
            field_ref,
            PyBytes::new_bound(py, b"x").into_any().unbind(),
            n(),
        );
        let sp = site_program_entries(py, &[(switch.bind(py), "key", getint0)]);
        check(
            "switch_field_object_expr",
            vec!["b", "x"],
            vec![object_field, switch],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![false, true],
        );

        let array = make_array_like_descriptor(py, 2, n());
        check(
            "array_const",
            vec!["x"],
            vec![array],
            None,
            false,
            false,
            vec![false],
        );
        let array = make_stub_descriptor(
            py,
            "arrays.array",
            vec![
                ("count", marker()),
                ("subcon", n()),
                ("discard", false.into_py(py)),
            ],
        );
        let sp = site_program_entries(py, &[(array.bind(py), "count", getint0)]);
        check(
            "array_expr",
            vec!["n", "x"],
            vec![n(), array],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );
        let prefixed_array = make_prefixed_array_descriptor(py, n(), n());
        check(
            "prefixed_array_static",
            vec!["x"],
            vec![prefixed_array],
            None,
            false,
            false,
            vec![],
        );
        let inner_bytes = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .unwrap()
            .into_any();
        let prefixed_array = make_prefixed_array_descriptor(py, n(), inner_bytes.clone_ref(py));
        let sp = site_program_entries(py, &[(inner_bytes.bind(py), "length", getint0)]);
        check(
            "prefixed_array_child_expr",
            vec!["n", "x"],
            vec![n(), prefixed_array],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );
        let padded = make_padded_string_descriptor(py, int(4));
        check(
            "padded_string_const",
            vec!["x"],
            vec![padded],
            None,
            false,
            false,
            vec![false],
        );
        let padded = make_padded_string_descriptor(py, marker());
        let sp = site_program_entries(py, &[(padded.bind(py), "length", getint0)]);
        check(
            "padded_string_expr",
            vec!["n", "x"],
            vec![n(), padded],
            Some(vec![None, Some(sp)]),
            true,
            true,
            vec![true],
        );
    });
}

#[test]
fn plan_static_size_for_aligned_const_and_runtime_modulus() {
    with_py(|py| {
        let cls = make_dummy_class(py, "AlignedPlan");
        let aligned = make_aligned_descriptor(py, 4i64.into_py(py), make_int16ub_descriptor(py));
        let schema =
            compile_schema_test(py, &cls, vec!["x".to_string()], vec![aligned], None, false)
                .expect("aligned const compile");
        assert_eq!(schema.plan().summary().static_size, Some(4));
        assert!(!schema.plan().summary().uses_expr && !schema.plan().summary().needs_frame);

        let aligned = make_aligned_descriptor(py, make_non_int_marker(py), int8ub_desc(py));
        let sp = site_program_entries(py, &[(aligned.bind(py), "modulus", "[('getint', 0)]")]);
        let schema = compile_schema_py_test(
            py,
            &cls,
            vec!["n".to_string(), "x".to_string()],
            vec![int8ub_desc(py), aligned],
            None,
            false,
            Some(vec![None, Some(sp)]),
        )
        .expect("aligned runtime modulus compile");
        assert_eq!(schema.plan().summary().static_size, None);
        assert!(schema.plan().summary().uses_expr && schema.plan().summary().needs_frame);
    });
}

#[test]
fn plan_static_bool_sites_are_claimed_without_uses_expr() {
    with_py(|py| {
        let cls = make_dummy_class(py, "StaticSites");
        let bytes_static = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any();
        let s = compile_schema_test(
            py,
            &cls,
            vec!["b".to_string()],
            vec![bytes_static],
            None,
            false,
        )
        .expect("bytes const compile");
        assert!(!s.plan().summary().uses_expr);
        assert!(!s.plan().summary().needs_frame);
        assert_eq!(s.plan().summary().claimed_sites.len(), 1);
        let site = s.plan().summary().claimed_sites[0];
        assert!(!site.is_expr);
        assert_eq!(site.key.consumer.as_str(), "primitive.bytes");
        assert_eq!(site.key.param, "length");
        assert_eq!(site.key.ordinal, 0);

        // If(True, Bytes(2))：cond 为 StaticBool、分支 Bytes(2) 为静态站点，均须认领但不算表达式。
        let b_then = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any();
        let b_else = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any();
        let if_desc = make_if_descriptor(py, true.into_py(py), b_then, b_else);
        let s = compile_schema_test(py, &cls, vec!["x".to_string()], vec![if_desc], None, false)
            .expect("if true compile");
        assert!(!s.plan().summary().uses_expr);
        assert!(!s.plan().summary().needs_frame);
        assert_eq!(s.plan().summary().claimed_sites.len(), 3);
        assert!(s
            .plan()
            .summary()
            .claimed_sites
            .iter()
            .all(|site| !site.is_expr));
        assert_eq!(
            s.plan().summary().claimed_sites[0].key.consumer.as_str(),
            "conditional.if_then_else"
        );
        assert_eq!(s.plan().summary().claimed_sites[0].key.param, "condfunc");
        assert_eq!(
            s.plan().summary().claimed_sites[1].key.consumer.as_str(),
            "primitive.bytes"
        );
        assert_eq!(
            s.plan().summary().claimed_sites[2].key.consumer.as_str(),
            "primitive.bytes"
        );
    });
}

#[test]
fn plan_claims_order_and_parent_child_separation() {
    with_py(|py| {
        let cls = make_dummy_class(py, "Claims");
        let bytes_expr = Py::new(py, BytesDescriptor::new(make_non_int_marker(py)))
            .unwrap()
            .into_any();
        let bytes_static = Py::new(py, BytesDescriptor::new(2.into_py(py)))
            .unwrap()
            .into_any();
        let seq = make_sequence_descriptor(
            py,
            vec![bytes_expr.clone_ref(py), bytes_static.clone_ref(py)],
        );
        let sp = site_program_entries(py, &[(bytes_expr.bind(py), "length", "[('getint', 0)]")]);
        let s = compile_schema_py_test(
            py,
            &cls,
            vec!["n".to_string(), "s".to_string()],
            vec![int8ub_desc(py), seq.clone_ref(py)],
            None,
            false,
            Some(vec![None, Some(sp.clone_ref(py))]),
        )
        .expect("sequence compile");
        let claims = &s.plan().summary().claimed_sites;
        assert_eq!(claims.len(), 2);
        assert!(claims[0].is_expr);
        assert!(!claims[1].is_expr);
        assert_eq!(claims[0].key.ordinal, 0);
        assert_eq!(claims[1].key.ordinal, 1);
        assert_eq!(claims[0].key.consumer.as_str(), "primitive.bytes");
        assert_eq!(claims[0].key.param, "length");
        assert_eq!(claims[0].key.field, 1);
        assert_eq!(claims[1].key.field, 1);
        assert!(s.plan().summary().uses_expr);
        assert!(s.plan().summary().needs_frame);

        // Sequence builder 自身没有直接站点：子 builder 的 claim 只聚合 flags，不进入父 sites。
        let table =
            sites::build_site_table(py, 1, 1, seq.bind(py), Some(sp.bind(py)), &[false, false])
                .expect("site table");
        let _guard = sites::FieldSitesGuard::install(vec![None, Some(table)]);
        sites::set_current_field(1);
        let built = build_node_with_meta(
            py,
            seq.bind(py),
            1,
            &["n".to_string(), "s".to_string()],
            false,
        )
        .expect("build sequence");
        assert!(built.meta.sites.is_empty());
        assert!(built.meta.uses_expr());
        assert!(built.meta.needs_frame());
        let field_claims = sites::finish_field_claims(1).expect("claims validated");
        assert_eq!(field_claims.len(), 2);
        assert_eq!(field_claims, claims.to_vec());
    });
}

#[test]
fn struct_ref_plan_is_independent_from_inner_schema() {
    with_py(|py| {
        let inner_cls = make_structmixin_like_class(py, "InnerPlan");
        let inner_schema = compile_schema_test(
            py,
            &inner_cls,
            vec!["x".to_string(), "p".to_string()],
            vec![int8ub_desc(py), make_probe_descriptor(py, None)],
            None,
            false,
        )
        .expect("inner compile");
        assert!(!inner_schema.plan().summary().uses_expr);
        assert!(inner_schema.plan().summary().needs_frame);
        let inner_py = inner_schema.into_py();
        inner_cls
            .setattr("_construct_compiled", inner_py.clone_ref(py))
            .expect("install inner schema");
        crate::resolver::publish_schema(py, &inner_cls, inner_py.bind(py))
            .expect("publish inner schema");

        let outer_cls = make_dummy_class(py, "OuterPlan");
        let outer = compile_schema_test(
            py,
            &outer_cls,
            vec!["x".to_string(), "inner".to_string()],
            vec![int8ub_desc(py), inner_cls.clone().unbind().into_any()],
            None,
            false,
        )
        .expect("outer compile");
        assert!(!outer.plan().summary().uses_expr);
        assert!(!outer.plan().summary().needs_frame);
        assert!(outer.plan().summary().claimed_sites.is_empty());
    });
}

#[test]
fn hash_algo_dispatch_uses_real_type_identity() {
    with_py(|py| {
        let cls = make_dummy_class(py, "HashAlgoIdentity");
        let sys = py.import_bound("sys").expect("sys");
        let modules = sys
            .getattr("modules")
            .expect("modules")
            .downcast_into::<PyDict>()
            .expect("modules dict");
        let previous_package = modules.get_item("neoconstruct").expect("get package");
        let previous_hash_module = modules
            .get_item("neoconstruct._hashalgo")
            .expect("get hash module");

        // Prefer the real extension module when available; otherwise install a scoped fake
        // and restore sys.modules at the end of this test.
        let real_hash_module = py.import_bound("neoconstruct._hashalgo").ok();
        let (hash_cls, using_fake) = match real_hash_module {
            Some(module) => (module.getattr("HashAlgo").expect("real HashAlgo"), false),
            None => {
                let types = py.import_bound("types").expect("types");
                let module_type = types.getattr("ModuleType").expect("ModuleType");
                let hash_module = module_type
                    .call1(("neoconstruct._hashalgo",))
                    .expect("hash module");
                let globals = PyDict::new_bound(py);
                py.run_bound(
                    concat!(
                        "class HashAlgo:\n",
                        "    def __init__(self, name):\n",
                        "        self.name = name\n",
                    ),
                    Some(&globals),
                    None,
                )
                .expect("define HashAlgo");
                let hash_cls = globals.get_item("HashAlgo").unwrap().unwrap();
                hash_module
                    .setattr("HashAlgo", hash_cls.clone())
                    .expect("set HashAlgo");
                let package = match &previous_package {
                    Some(package) => package.clone(),
                    None => module_type
                        .call1(("neoconstruct",))
                        .expect("package module"),
                };
                modules
                    .set_item("neoconstruct", package)
                    .expect("set package");
                modules
                    .set_item("neoconstruct._hashalgo", hash_module)
                    .expect("set hash module");
                (hash_cls, true)
            }
        };

        let body = || {
            Py::new(py, BytesDescriptor::new(2.into_py(py)))
                .unwrap()
                .into_any()
        };
        let compile_with = |hashfunc: Py<PyAny>| {
            let checksum = make_checksum_descriptor_with_hashfunc(py, body(), "body", hashfunc);
            compile_schema_test(
                py,
                &cls,
                vec!["body".to_string(), "crc".to_string()],
                vec![body(), checksum],
                None,
                false,
            )
        };
        let assert_rejected = |hashfunc: Py<PyAny>, label: &str| {
            let err = compile_with(hashfunc).expect_err(label);
            assert!(
                format!("{}", err).contains("must be HashAlgo enum or callable"),
                "{label}: {err}"
            );
        };

        // Real HashAlgo member (or scoped fake instance) is accepted via type identity.
        let good = if using_fake {
            hash_cls.call1(("CRC32",)).expect("HashAlgo.CRC32")
        } else {
            hash_cls.getattr("CRC32").expect("HashAlgo.CRC32")
        };
        let schema = compile_with(good.unbind()).expect("real HashAlgo type accepted");
        assert!(schema.plan().summary().uses_expr && schema.plan().summary().needs_frame);

        // Same type name but a different class is rejected.
        let lookalike = py
            .eval_bound("type('HashAlgo', (), {'name': 'CRC32'})()", None, None)
            .expect("lookalike")
            .unbind();
        assert_rejected(lookalike, "lookalike");
        // The HashAlgo class object itself is a type (and callable) but not an instance.
        assert_rejected(hash_cls.clone().unbind(), "class object");
        assert_rejected("CRC32".into_py(py), "string");
        assert_rejected(42i64.into_py(py), "int");
        assert_rejected(py.None(), "None");

        // Normal Python callable path is unchanged.
        let callable = py
            .eval_bound("lambda data: data", None, None)
            .expect("callable")
            .unbind();
        compile_with(callable).expect("callable hashfunc accepted");
        // Arbitrary user callable classes (Python classes are callable) stay on the
        // PythonCallable path; only the real HashAlgo class object is rejected.
        let user_callable_class = py
            .eval_bound("type('UserHash', (), {})", None, None)
            .expect("user callable class")
            .unbind();
        compile_with(user_callable_class).expect("callable class accepted");

        if using_fake {
            match previous_hash_module {
                Some(module) => modules
                    .set_item("neoconstruct._hashalgo", module)
                    .expect("restore hash module"),
                None => {
                    let _ = modules.del_item("neoconstruct._hashalgo");
                }
            }
            match previous_package {
                Some(package) => modules
                    .set_item("neoconstruct", package)
                    .expect("restore package"),
                None => {
                    let _ = modules.del_item("neoconstruct");
                }
            }
        }
    });
}
