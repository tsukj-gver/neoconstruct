//! 层/职责：L3 数据载体 —— 4 个 frozen 描述符 pyclass（纯编译输入，无执行语义）。
//! 类型描述符 pyclass：Python 可见的二进制格式声明对象。
//!
//! ## 三种描述符形态
//!
//! | 描述符 | Python 侧 | Rust 侧 | 用途 |
//! |--------|-----------|---------|------|
//! | [`FormatFieldDescriptor`] | 预定义单例（`Int8ub` 等 16 种） | 预编译的 [`PythonFormat`] | 整数格式字段 |
//! | [`BytesDescriptor`] | 可实例化（`Bytes(n)`） | 固定 `length` | 固定长度原始字节 |
//! | [`GreedyBytesDescriptor`] | 预定义单例（`GreedyBytes`） | 单元结构 | 剩余全部字节 |
//!
//! ## 与编译器（compile_schema）的协作
//!
//! 用户通过 `field(Int8ub)` 或 `field(Bytes(4))` 将描述符传入字段声明。
//! `__init_subclass__` 收集描述符列表后调用 [`crate::compile::compile_schema`]，
//! 后者通过 pyo3 `extract::<Py<FormatFieldDescriptor>>()` 等类型安全地识别描述符，
//! 读取内部参数构建对应的执行树节点（[`crate::nodes::Node`]）。
//!
//! ## 不可变性
//!
//! 所有描述符均为 `#[pyclass(frozen)]`，Python 侧无法修改其属性。
//! 这保证编译期确定的格式参数在运行时不被篡改。

// pyo3 0.22 的 #[pymethods] 宏在展开返回 PyResult<T> 的包装代码时，
// 会生成 `PyErr.into()` 形式的冗余转换，触发 clippy::useless_conversion。
// 这是宏的已知行为（不是用户代码问题），在此模块级别抑制该 lint
// （与 src/schema.rs 模块级说明相同；后续升级 pyo3 若修复可移除）。
#![allow(clippy::useless_conversion)]

use crate::nodes::format_field::PythonFormat;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

// ---------------------------------------------------------------------------
// FormatFieldDescriptor
// ---------------------------------------------------------------------------

/// 整数格式描述符。对应 Python 侧的 `Int8ub`、`Int16sb` 等预定义单例。
///
/// 每个 `Int*ub` / `Int*sb` / `Int*ul` / `Int*sl` 预定义单例在模块加载时
/// 创建为一个 `FormatFieldDescriptor` 实例，作为模块级常量。
///
/// 用户通过 `field(Int8ub)` 传入，编译器（`compile_schema`）通过 pyo3 `extract`
/// 识别此类型，读取内部的 `format` 字段构建对应的 `FormatFieldNode`。
#[pyclass(frozen, name = "FormatFieldDescriptor", module = "neoconstruct")]
#[derive(Debug, Clone, Copy)]
pub struct FormatFieldDescriptor {
    /// Python 可见属性：格式名（如 `"Int8ub"`）。
    #[pyo3(get)]
    pub name: &'static str,
    /// Rust 内部：预编译的整数格式枚举（不暴露给 Python）。
    pub format: PythonFormat,
    /// Rust 内部：字节长度（等于 `format.byte_length()`，缓存避免重复计算）。
    pub length: usize,
}

impl FormatFieldDescriptor {
    /// 创建一个格式字段描述符（Rust 内部使用，用于构建模块级单例）。
    ///
    /// Python 用户不应直接构造此类——应使用预定义的 `Int8ub` 等模块级常量。
    ///
    /// # 参数
    ///
    /// - `name`：格式名（与 Python 侧的标识符一致，如 `"Int8ub"`）
    /// - `format`：预编译的整数格式
    pub fn new(name: &'static str, format: PythonFormat) -> Self {
        Self {
            name,
            length: format.byte_length(),
            format,
        }
    }
}

#[pymethods]
impl FormatFieldDescriptor {
    /// 返回格式的 Python 可读表示。
    fn __repr__(&self) -> String {
        format!("FormatFieldDescriptor({:?})", self.name)
    }

    /// 支持 pickle：还原为 `neoconstruct` 顶层的同名单例。
    ///
    /// 该类没有公开的 `#[new]`（用户只能使用预定义单例），因此归约为
    /// ``(_restore_format_field_descriptor, (self.name,))``，反序列化得到
    /// 同一个单例对象。
    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        let restore = py
            .import_bound("neoconstruct._mixin")?
            .getattr("_restore_format_field_descriptor")?
            .unbind();
        let name: Py<PyAny> = self.name.into_py(py);
        let args = PyTuple::new_bound(py, [name]).into_any().unbind();
        Ok((restore, args))
    }
}

// ---------------------------------------------------------------------------
// BytesDescriptor
// ---------------------------------------------------------------------------

/// 可实例化字节描述符：对应 Python 侧的 `Bytes(n)`。
///
/// 用户在 Python 中通过 `Bytes(4)` 或 `Bytes(count)` 创建实例，传入 `field(Bytes(4))`。
/// 编译器读取 `length` 字段，若为 Python int 则构建常量 BytesNode，若为表达式对象
/// 则取该描述符 `length` 站点的程序构建表达式 BytesNode（详见 `compile_schema`）。
///
/// # `length` 参数
///
/// `length` 类型为 `Py<PyAny>`，可接受：
/// - Python int（常量长度）→ [`crate::nodes::bytes::BytesNode::new_const`]
/// - 表达式对象（FieldRef/ExprRef，编译后为 ExprProgram）→
///   [`crate::nodes::bytes::BytesNode::new_expr`]
///
/// 失去 `Copy` trait（`Py<PyAny>` 非 Copy），但不影响 frozen 语义——不可变性
/// 通过 `#[pyclass(frozen)]` 保证。
#[pyclass(frozen, name = "BytesDescriptor", module = "neoconstruct")]
#[derive(Debug)]
pub struct BytesDescriptor {
    /// Python 可见属性：长度参数（int 或表达式对象）。
    #[pyo3(get)]
    pub length: Py<PyAny>,
}

#[pymethods]
impl BytesDescriptor {
    /// 创建一个 `Bytes` 描述符。
    ///
    /// Python 用法：
    /// - `Bytes(4)` → 常量长度
    /// - `Bytes(count)` → 表达式长度（count 是 FieldRef）
    /// - `Bytes(count + 1)` → 表达式长度（count + 1 是 ExprRef）
    ///
    /// pyo3 `#[new]` 接受 `Py<PyAny>`，Python 侧传入 int 或表达式对象均可。
    #[new]
    pub fn new(length: Py<PyAny>) -> Self {
        Self { length }
    }

    /// 暴露表达式参数供编译器检测。
    ///
    /// compile_schema 的 Python 包装层（`_extract_and_compile_exprs`）通过
    /// `getattr(subcon, "_expr_params")` 读取此属性，检测其中是否含 FieldRef/ExprRef。
    /// 返回 `{"length": <length 对象>}`。
    #[getter]
    fn _expr_params(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let dict = pyo3::types::PyDict::new_bound(py);
        dict.set_item("length", self.length.bind(py))?;
        Ok(dict.into_any().unbind())
    }

    /// 返回描述符的 Python 可读表示。
    fn __repr__(&self, py: Python<'_>) -> String {
        format!("BytesDescriptor(length={:?})", self.length.bind(py))
    }

    /// 支持 pickle：按构造参数 `length` 重建等价描述符。
    fn __reduce__<'py>(&self, py: Python<'py>) -> (Py<PyAny>, Py<PyAny>) {
        let cls = py.get_type_bound::<Self>().into_any().unbind();
        let args = PyTuple::new_bound(py, [self.length.clone_ref(py)])
            .into_any()
            .unbind();
        (cls, args)
    }
}

// ---------------------------------------------------------------------------
// GreedyBytesDescriptor
// ---------------------------------------------------------------------------

/// 剩余字节描述符：对应 Python 侧的 `GreedyBytes` 预定义单例。
///
/// 在流中读取/写入所有剩余字节。编译器识别此类型后构建
/// [`crate::nodes::greedy_bytes::GreedyBytesNode`]。
#[pyclass(frozen, name = "GreedyBytesDescriptor", module = "neoconstruct")]
#[derive(Debug, Clone, Copy, Default)]
pub struct GreedyBytesDescriptor;

#[pymethods]
impl GreedyBytesDescriptor {
    /// 创建一个 `GreedyBytes` 描述符实例。
    ///
    /// Python 用户通常直接使用模块级常量 `GreedyBytes`，但也可通过
    /// `GreedyBytesDescriptor()` 构造等价实例。
    #[new]
    fn new() -> Self {
        Self
    }

    /// 返回描述符的 Python 可读表示。
    fn __repr__(&self) -> &'static str {
        "GreedyBytesDescriptor()"
    }

    /// 支持 pickle：按无参构造重建等价描述符。
    fn __reduce__<'py>(&self, py: Python<'py>) -> (Py<PyAny>, Py<PyAny>) {
        let cls = py.get_type_bound::<Self>().into_any().unbind();
        let args = PyTuple::empty_bound(py).into_any().unbind();
        (cls, args)
    }
}

// ---------------------------------------------------------------------------
// BytesIntegerDescriptor
// ---------------------------------------------------------------------------

/// 任意字节长度整数描述符：对应 Python 侧的 `BytesInteger(length, signed, swapped)`。
///
/// Python 用户通过 `BytesInteger(3, signed=True)` 创建实例，
/// 编译器读取 `length` / `signed` / `swapped` 字段构建
/// [`crate::nodes::bytes_integer::BytesIntegerNode`]。
///
/// Int24ub/ul/sb/sl 在 Python wrapper 层别名到 `BytesInteger(3, ...)`。
///
/// # 字段
///
/// - `length`：字节长度（必须 > 0，运行时校验）
/// - `signed`：是否有符号（two's complement）
/// - `swapped`：是否小端（true = little endian）
#[pyclass(frozen, name = "BytesIntegerDescriptor", module = "neoconstruct")]
#[derive(Debug, Clone)]
pub struct BytesIntegerDescriptor {
    /// Python 可见属性：字节长度。
    #[pyo3(get)]
    pub length: usize,
    /// Python 可见属性：是否有符号。
    #[pyo3(get)]
    pub signed: bool,
    /// Python 可见属性：是否小端。
    #[pyo3(get)]
    pub swapped: bool,
}

#[pymethods]
impl BytesIntegerDescriptor {
    /// 创建一个 `BytesInteger` 描述符。
    ///
    /// Python 用法：
    /// - `BytesInteger(4)` → 4 字节无符号大端
    /// - `BytesInteger(3, signed=True)` → 3 字节有符号大端（= Int24sb）
    /// - `BytesInteger(16, swapped=True)` → 16 字节无符号小端（slow-path）
    ///
    /// 不做参数校验（length > 0 等），校验在 Node parse/build 时进行
    /// （对齐 Python 在运行时抛 IntegerError 的行为）。
    #[new]
    #[pyo3(signature = (length, signed=false, swapped=false))]
    pub fn new(length: usize, signed: bool, swapped: bool) -> Self {
        Self {
            length,
            signed,
            swapped,
        }
    }

    /// 返回描述符的 Python 可读表示。
    fn __repr__(&self) -> String {
        format!(
            "BytesIntegerDescriptor(length={}, signed={}, swapped={})",
            self.length, self.signed, self.swapped
        )
    }

    /// 支持 pickle：按 `(length, signed, swapped)` 构造参数重建等价描述符。
    fn __reduce__<'py>(&self, py: Python<'py>) -> (Py<PyAny>, Py<PyAny>) {
        let cls = py.get_type_bound::<Self>().into_any().unbind();
        let length: Py<PyAny> = self.length.into_py(py);
        let signed: Py<PyAny> = self.signed.into_py(py);
        let swapped: Py<PyAny> = self.swapped.into_py(py);
        let args = PyTuple::new_bound(py, [length, signed, swapped])
            .into_any()
            .unbind();
        (cls, args)
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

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

    // ======================================================================
    // FormatFieldDescriptor
    // ======================================================================

    #[test]
    fn format_descriptor_new_stores_name_and_format() {
        let desc = FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big);
        assert_eq!(desc.name, "Int8ub");
        assert_eq!(desc.format, PythonFormat::UnsignedInt8Big);
        assert_eq!(desc.length, 1);
    }

    #[test]
    fn format_descriptor_length_matches_byte_length() {
        let cases = [
            ("Int8ub", PythonFormat::UnsignedInt8Big, 1usize),
            ("Int16ub", PythonFormat::UnsignedInt16Big, 2),
            ("Int32ub", PythonFormat::UnsignedInt32Big, 4),
            ("Int64ub", PythonFormat::UnsignedInt64Big, 8),
        ];
        for (name, fmt, expected_len) in cases {
            let desc = FormatFieldDescriptor::new(name, fmt);
            assert_eq!(desc.length, expected_len, "length mismatch for {}", name);
            assert_eq!(desc.length, fmt.byte_length());
        }
    }

    #[test]
    fn format_descriptor_all_16_singletons_have_correct_format() {
        let singletons: &[(&'static str, PythonFormat)] = &[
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
        assert_eq!(
            singletons.len(),
            16,
            "expected 16 integer format singletons"
        );
        for (name, fmt) in singletons {
            let desc = FormatFieldDescriptor::new(name, *fmt);
            assert_eq!(desc.name, *name);
            assert_eq!(desc.format, *fmt);
        }
    }

    #[test]
    fn format_descriptor_is_frozen_pyclass_on_python_heap() {
        // 验证 FormatFieldDescriptor 能通过 Py::new 创建到 Python 堆，
        // 且 .name 属性可从 Python 侧读取。
        with_py(|py| {
            let desc = FormatFieldDescriptor::new("Int8ub", PythonFormat::UnsignedInt8Big);
            let desc_py = Py::new(py, desc).expect("Py::new");
            let name = desc_py
                .bind(py)
                .getattr("name")
                .expect("getattr name")
                .extract::<String>()
                .expect("extract name");
            assert_eq!(name, "Int8ub");
        });
    }

    #[test]
    fn format_descriptor_repr_is_readable() {
        let desc = FormatFieldDescriptor::new("Int16ub", PythonFormat::UnsignedInt16Big);
        assert_eq!(desc.__repr__(), r#"FormatFieldDescriptor("Int16ub")"#);
    }

    // ======================================================================
    // BytesDescriptor
    // ======================================================================

    /// 构造一个 Python int 对象（用于 BytesDescriptor::new）。
    fn py_int(py: Python<'_>, n: i64) -> Py<PyAny> {
        n.into_py(py)
    }

    #[test]
    fn bytes_descriptor_new_stores_length() {
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 4));
            let n: i64 = desc.length.bind(py).extract().expect("extract int");
            assert_eq!(n, 4);
        });
    }

    #[test]
    fn bytes_descriptor_zero_length() {
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 0));
            let n: i64 = desc.length.bind(py).extract().expect("extract int");
            assert_eq!(n, 0);
        });
    }

    #[test]
    fn bytes_descriptor_large_length() {
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 65535));
            let n: i64 = desc.length.bind(py).extract().expect("extract int");
            assert_eq!(n, 65535);
        });
    }

    #[test]
    fn bytes_descriptor_length_accessible_from_python() {
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 7));
            let desc_py = Py::new(py, desc).expect("Py::new");
            let length: i64 = desc_py
                .bind(py)
                .getattr("length")
                .expect("getattr")
                .extract()
                .expect("extract");
            assert_eq!(length, 7);
        });
    }

    #[test]
    fn bytes_descriptor_repr_includes_length() {
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 4));
            let repr = desc.__repr__(py);
            assert!(repr.contains("4"), "repr should contain length 4: {}", repr);
            assert!(repr.contains("BytesDescriptor"), "got: {}", repr);
        });
    }

    #[test]
    fn bytes_descriptor_instantiable_from_python() {
        // 验证 BytesDescriptor 可通过 Python 调用 BytesDescriptor(4) 构造
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 4));
            let desc_py = Py::new(py, desc).expect("Py::new");
            let ty = desc_py.bind(py).get_type();
            let instance = ty.call((4,), None).expect("call BytesDescriptor(4)");
            let length: i64 = instance.getattr("length").unwrap().extract().unwrap();
            assert_eq!(length, 4);
        });
    }

    #[test]
    fn bytes_descriptor_expr_params_returns_length() {
        // _expr_params getter 应返回 {"length": <length 对象>}
        with_py(|py| {
            let desc = BytesDescriptor::new(py_int(py, 4));
            let desc_py = Py::new(py, desc).expect("Py::new");
            let params = desc_py
                .bind(py)
                .getattr("_expr_params")
                .expect("getattr _expr_params");
            let dict = params
                .downcast::<pyo3::types::PyDict>()
                .expect("should be dict");
            assert_eq!(dict.len(), 1);
            let length_val = dict.get_item("length").expect("get_item").expect("exists");
            let n: i64 = length_val.extract().expect("extract int");
            assert_eq!(n, 4);
        });
    }

    // ======================================================================
    // GreedyBytesDescriptor
    // ======================================================================

    #[test]
    fn greedy_bytes_descriptor_new_is_unit() {
        let _desc = GreedyBytesDescriptor;
        let _also = GreedyBytesDescriptor;
    }

    #[test]
    fn greedy_bytes_descriptor_repr() {
        let desc = GreedyBytesDescriptor;
        // repr 通过 #[pymethods] 定义，通过 Py 对象访问验证
        with_py(|py| {
            let desc_py = Py::new(py, desc).expect("Py::new");
            let r = desc_py.bind(py).repr().expect("repr").to_string();
            assert_eq!(r, "GreedyBytesDescriptor()");
        });
    }

    #[test]
    fn greedy_bytes_descriptor_on_python_heap() {
        with_py(|py| {
            let desc = GreedyBytesDescriptor::new();
            let desc_py = Py::new(py, desc).expect("Py::new");
            assert!(desc_py.bind(py).repr().is_ok());
        });
    }
}
