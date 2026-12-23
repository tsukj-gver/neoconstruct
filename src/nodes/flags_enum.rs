//! 层/职责：L6b 值策略/控制节点 —— 标志位枚举。
//! FlagsEnumNode：标志位枚举节点。
//!
//! Python 参考：`construct/construct/core.py` `FlagsEnum`（L2018-2109）。
//!
//! ## 行为概述
//!
//! `FlagsEnum(subcon, *merge, **flags)` 把 subcon 返回的整数映射为多个 bool 标志。
//!
//! - parse：inner.parse(int) → 遍历 flags 构造 PyDict（每项 `name: (obj & value) == value`）。
//!   返回该 dict——**全键形态且无内部标记键**（用户值不携带任何下划线
//!   内部键，parse 全键 dict 与 build 部分键 dict 形态对称，`dict(**flags)`
//!   展开与直接比较均可用）
//! - build：按 obj 类型分支：
//!   - int → inner.build(obj)
//!   - str → split("|") 后查 encmapping 累加 OR（key 缺失 → MappingError）
//!   - dict → 遍历 items，name 不以 "_" 开头且 value truthy 时累加 OR
//!     （下划线键跳过——parse 产出不含内部键，该规则仅为用户 dict 的
//!     宽容处理保留）
//! - sizeof：转发 inner.sizeof
//!
//! ## 编译期物化
//!
//! `flags` 编译期物化为 `Vec<(Py<PyString>, i64)>`（name + value），减少 PyDict 遍历
//! 开销（Rust 端直接遍历 Vec）。`encmapping` 同 EnumNode（str→int）。

use crate::context::Context;
use crate::error::invariant;
use crate::error::ConstructError;
use crate::nodes::Node;
use crate::path::Path;
use crate::stream::{BuildStream, ParseStream};
use crate::value_gate::{
    as_exact_dict, dict_lookup, exact_int, exact_str, exact_truthy, normalize,
    normalize_int_or_none, repr_user, NormalizeError, NormalizeKind,
};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString};

use super::common::obj_type_name;
use super::{Construct, PyTraverseError, PyVisit};

/// encmapping 的值在声明期已是精确 int；否则是声明期不变量破坏。
fn flag_value(py: Python<'_>, v: &Py<PyAny>, path: &Path) -> Result<i64, ConstructError> {
    exact_int(v.bind(py)).ok_or_else(|| ConstructError::Generic {
        message: "FlagsEnum encmapping value not int".to_string(),
        path: path.to_string(),
    })
}

/// 标志位枚举节点：subcon 整数 → dict（每 flag 一 bool）。
///
/// 对应 Python construct `FlagsEnum(subcon, *merge, **flags)`（core.py L2018）。
/// 详见模块级注释。
#[derive(Debug)]
pub struct FlagsEnumNode {
    /// 被包装的子树根。
    inner: Box<Node>,
    /// flags 列表：编译期物化为 Rust Vec（避免运行时 PyDict 遍历）。
    /// (label_name, raw_value)。name 是 Py<PyString>（用于 parse 构造 dict key）。
    flags: Vec<(Py<PyString>, i64)>,
    /// 编码映射：label(str) → value(int)。用于 build 的 str/dict 分支。
    encmapping: Py<PyDict>,
}

impl FlagsEnumNode {
    /// 创建 `FlagsEnumNode`。
    pub fn new(inner: Node, flags: Vec<(Py<PyString>, i64)>, encmapping: Py<PyDict>) -> Self {
        Self {
            inner: Box::new(inner),
            flags,
            encmapping,
        }
    }

    /// 返回内部子树根节点的引用。
    pub fn inner(&self) -> &Node {
        &self.inner
    }

    /// 返回 flags 列表切片。
    pub fn flags(&self) -> &[(Py<PyString>, i64)] {
        &self.flags
    }
}

impl FlagsEnumNode {
    /// GC traverse：访问 inner 子树、flags 名称 PyString 列表与 encmapping。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self {
            inner,
            flags,
            encmapping,
        } = self;
        inner.visit_py(visit)?;
        for (name, _) in flags {
            visit.call(name)?;
        }
        visit.call(encmapping)
    }
}

impl Construct for FlagsEnumNode {
    fn parse<'py>(
        &self,
        py: Python<'py>,
        stream: &mut ParseStream<'_>,
        ctx: &mut Context<'py>,
        path: &mut Path,
    ) -> Result<Py<PyAny>, ConstructError> {
        let obj = self.inner.parse(py, stream, ctx, path)?;
        let int_val: i64 = normalize_int_or_none(py, obj.bind(py), path)?
            .and_then(|v| exact_int(v.bind(py)))
            .ok_or_else(|| ConstructError::Generic {
                message: format!(
                    "FlagsEnum inner must return int, got {}",
                    obj_type_name(obj.bind(py))
                ),
                path: path.to_string(),
            })?;
        let result = PyDict::new_bound(py);
        // 全键形态、无内部标记键：parse 产出的用户值与 build 接受的 dict
        // 形态对称（部分键 dict），内部实现细节不泄漏到值。
        for (name, value) in &self.flags {
            let set = (int_val & value) == *value;
            result.set_item(name.bind(py), set).map_err(invariant)?;
        }
        Ok(result.into_py(py))
    }

    fn build(
        &self,
        py: Python<'_>,
        obj: &Bound<'_, PyAny>,
        stream: &mut BuildStream,
        ctx: &mut Context<'_>,
        path: &mut Path,
    ) -> Result<(), ConstructError> {
        // BL-03a：只对精确内置值做 C 级处理；非精确值交 normalize（Int / Mapping /
        // EnumValue），协议代码在 Python 内执行，异常按 Host/Control/User 传播。
        let int_val: i64 = if let Some(n) =
            normalize_int_or_none(py, obj, path)?.and_then(|v| exact_int(v.bind(py)))
        {
            n
        } else if let Some(s) = exact_str(obj) {
            // str → split("|") 后查 encmapping OR（键为精确 str，表为精确 dict）。
            let s = s.to_string();
            let mut acc: i64 = 0;
            for name in s.split('|') {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let name_py = PyString::new_bound(py, trimmed);
                match dict_lookup(py, &self.encmapping, &name_py)? {
                    Some(v) => acc |= flag_value(py, &v, path)?,
                    None => {
                        return Err(ConstructError::Mapping {
                            message: format!(
                                "building failed, unknown label: {}",
                                repr_user(py, obj, path)?
                            ),
                            path: path.to_string(),
                        })
                    }
                }
            }
            acc
        } else {
            // dict（精确，或 normalize(Mapping) 拷贝为精确 dict）。
            let dict_obj: Py<PyAny> = match normalize(py, NormalizeKind::Mapping, obj, path) {
                Ok(d) => d,
                Err(NormalizeError::Classified(e)) => return Err(e),
                Err(NormalizeError::Mismatch(_)) => {
                    return Err(ConstructError::Mapping {
                        message: format!(
                            "building failed, FlagsEnum build expects int/str/dict, got {}",
                            obj_type_name(obj)
                        ),
                        path: path.to_string(),
                    })
                }
            };
            let d = as_exact_dict(dict_obj.bind(py))?;
            let mut acc: i64 = 0;
            for (k, v) in d.iter() {
                let Some(name_str) = exact_str(&k).map(|s| s.to_string()) else {
                    continue; // 非 str key 跳过（对齐 Python 隐式行为）。
                };
                if name_str.starts_with('_') {
                    continue;
                }
                // 真值：精确内置 C 级；非精确值 normalize(EnumValue)。
                let truthy = exact_truthy(py, &v, path).map_err(|e| {
                    e.or_else(|e| ConstructError::Mapping {
                        message: format!(
                            "building failed, flag truthiness check: {}",
                            e.mismatch_reason()
                        ),
                        path: path.to_string(),
                    })
                })?;
                if truthy {
                    match dict_lookup(py, &self.encmapping, &k)? {
                        Some(val) => acc |= flag_value(py, &val, path)?,
                        None => {
                            return Err(ConstructError::Mapping {
                                message: format!(
                                    "building failed, unknown label: {}",
                                    repr_user(py, &k, path)?
                                ),
                                path: path.to_string(),
                            })
                        }
                    }
                }
            }
            acc
        };
        let int_obj = int_val.into_py(py);
        self.inner.build(py, int_obj.bind(py), stream, ctx, path)
    }

    fn sizeof(&self, py: Python<'_>, ctx: &Context<'_>) -> Result<usize, ConstructError> {
        self.inner.sizeof(py, ctx)
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::format_field::{FormatFieldNode, PythonFormat};
    use crate::nodes::Construct;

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

    /// 构造 FlagsEnumNode 测试 fixture：inner=Byte, flags={one:1, two:2, four:4, eight:8}。
    fn make_flags_enum_node(py: Python<'_>) -> FlagsEnumNode {
        let flags = vec![
            (PyString::new_bound(py, "one").unbind(), 1),
            (PyString::new_bound(py, "two").unbind(), 2),
            (PyString::new_bound(py, "four").unbind(), 4),
            (PyString::new_bound(py, "eight").unbind(), 8),
        ];
        let encmapping = PyDict::new_bound(py);
        encmapping.set_item("one", 1).unwrap();
        encmapping.set_item("two", 2).unwrap();
        encmapping.set_item("four", 4).unwrap();
        encmapping.set_item("eight", 8).unwrap();
        let inner = Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big));
        FlagsEnumNode::new(inner, flags, encmapping.unbind())
    }

    #[test]
    fn parse_returns_flag_dict() {
        // FE-1: FlagsEnum(Byte, one=1, two=2, four=4, eight=8).parse(b'\x03')
        //      → dict{one=True, two=True, four=False, eight=False}（全键形态，
        //      无内部标记键）
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let mut stream = ParseStream::new(&[0x03]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let d = result.bind(py).downcast::<PyDict>().expect("dict");
            assert!(d
                .get_item("one")
                .unwrap()
                .unwrap()
                .extract::<bool>()
                .unwrap());
            assert!(d
                .get_item("two")
                .unwrap()
                .unwrap()
                .extract::<bool>()
                .unwrap());
            assert!(!d
                .get_item("four")
                .unwrap()
                .unwrap()
                .extract::<bool>()
                .unwrap());
            assert!(!d
                .get_item("eight")
                .unwrap()
                .unwrap()
                .extract::<bool>()
                .unwrap());
            // 用户值不携带任何下划线内部键（parse/build 形态对称）。
            assert!(
                d.get_item("_flagsenum").unwrap().is_none(),
                "parse result must not contain internal marker key"
            );
        });
    }

    #[test]
    fn build_from_dict() {
        // FE-2: build(dict(one=True, two=True)) → b'\x03'
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let obj = py
                .eval_bound("dict(one=True, two=True)", None, None)
                .expect("dict");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x03]);
        });
    }

    #[test]
    fn build_from_pipe_string() {
        // FE-3: build('one|two') → b'\x03'
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let obj = py.eval_bound("'one|two'", None, None).expect("str");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x03]);
        });
    }

    #[test]
    fn build_from_int() {
        // FE-4: build(3) → b'\x03'
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let obj = py.eval_bound("3", None, None).expect("int");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x03]);
        });
    }

    #[test]
    fn build_dict_with_underscore_key_skipped() {
        // FE-5: build(dict(one=True, _flagsenum=True)) → b'\x01'（_flagsenum 跳过）
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let obj = py
                .eval_bound("dict(one=True, _flagsenum=True)", None, None)
                .expect("dict");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x01]);
        });
    }

    #[test]
    fn build_unknown_label_raises_mapping_error() {
        // FE-6: build('unknown') → MappingError
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let obj = py.eval_bound("'unknown'", None, None).expect("str");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            assert!(matches!(err, ConstructError::Mapping { .. }));
        });
    }

    #[test]
    fn sizeof_forwards_to_inner() {
        // FE-9（隐式）
        with_py(|py| {
            let node = make_flags_enum_node(py);
            let ctx = Context::placeholder(py);
            assert_eq!(node.sizeof(py, &ctx).unwrap(), 1);
        });
    }
}
