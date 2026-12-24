//! 层/职责：L4b 试点族 builder（BL-07b）——`primitive.format_field` / `primitive.bytes` /
//! `arrays.array` 由 `ConstructorSpec` 驱动构造节点；分派 = `id_of_type → lookup → builder`。
//!
//! 等价性：参数读取、常量/站点判定、错误类别与被删除的旧分支（`compile/mod.rs` 旧
//! `extract` / `"ArrayDescriptor"` 臂）一致；错误文本按旧分支逐字保留（含旧分支的
//! 不一致之处：Bytes 的 dict/get 错误不带 field index、Array 的缺属性错误带
//! "ArrayDescriptor" 前缀）。Array 子构造器递归沿用旧语义 `bitwise=false`。其它族走旧路径（07c）。

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt};

use crate::compile::parse_expr_ops_from_py;
use crate::error::ConstructError;
use crate::expr::{ExprOp, ExprProgram};
use crate::nodes::array::{ArrayNode, CountSource};
use crate::nodes::bytes::BytesNode;
use crate::nodes::format_field::FormatFieldNode;
use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;
use crate::value_gate::{compile_bool, compile_int};

use super::spec::ConstructorSpec;
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

/// 站点错误文本（按旧分支逐字保留）。
pub struct SiteMessages {
    /// 无程序：`"{what} field has non-constant {param} but no expression program was provided (field index {i})"`。
    pub what: &'static str,
    /// 程序非 dict：Bytes 旧文本 `"expression program must be a dict"`；Array `"Array expression program must be a dict"`。
    pub dict_msg: &'static str,
    /// 取键失败：Bytes `"failed to get 'length' from expression programs: {e}"`；Array 带 `" (field index {i})"`。
    pub get_msg: fn(e: &PyErr, i: usize) -> String,
}

/// 读取 `Static` / `StaticOrExprSite` 参数的描述符属性。
/// - 必填缺失 → `Compilation("{owner} missing '{name}' attribute: {e} (field index {i})")`（旧 Array 文本）；
/// - 可选缺失 → `None`（调用方按默认值处理，不报错；旧 `getattr("discard").unwrap_or(false)` 语义）。
pub(super) fn required_attr<'a>(
    c: &Compiler<'a>,
    desc: &'a Bound<'a, PyAny>,
    owner: &str,
    name: &str,
) -> Result<Bound<'a, PyAny>, ConstructError> {
    let spec_owner = owner;
    let _ = spec_owner;
    match desc.getattr(name) {
        Ok(v) => Ok(v),
        Err(e) => Err(ConstructError::Compilation {
            message: format!(
                "{} missing '{}' attribute: {} (field index {})",
                owner, name, e, c.field_index
            ),
        }),
    }
}

fn param_attr<'a>(
    c: &Compiler<'a>,
    desc: &'a Bound<'a, PyAny>,
    spec: &ConstructorSpec,
    owner: &str,
    name: &str,
) -> Result<Option<Bound<'a, PyAny>>, ConstructError> {
    let p = spec
        .params
        .iter()
        .find(|p| p.name == name)
        .expect("param declared in spec");
    match desc.getattr(name) {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            if p.required {
                Err(ConstructError::Compilation {
                    message: format!(
                        "{} missing '{}' attribute: {} (field index {})",
                        owner, name, e, c.field_index
                    ),
                })
            } else {
                Ok(None)
            }
        }
    }
}

/// `StaticOrExprSite` 站点程序：从 `expr_programs[field_index][site.param]` 取 ExprOp 列表。
fn site_program(
    c: &Compiler<'_>,
    desc: &Bound<'_, PyAny>,
    spec: &ConstructorSpec,
    site_id: &str,
    msgs: &SiteMessages,
) -> Result<ExprProgram, ConstructError> {
    // BL-08b-1：按站点程序直取（消费描述符身份 + site_id）；无则走旧扁平路径（08c 删除）。
    if let Some(prog) = crate::compile::sites::current_site_program(desc, site_id) {
        return Ok(prog);
    }
    let py = c.py;
    let site = spec
        .expr_sites
        .iter()
        .find(|s| s.site_id == site_id)
        .expect("site declared in spec");
    let field_exprs = c
        .expr_programs
        .get(c.field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "{} field has non-constant {} but no expression program was provided (field index {})",
                msgs.what, site.param, c.field_index
            ),
        })?;
    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: msgs.dict_msg.to_string(),
            })?;
    let ops_list = field_exprs_dict
        .get_item(site.param)
        .map_err(|e| ConstructError::Compilation {
            message: (msgs.get_msg)(&e, c.field_index),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "{} field has non-constant {} but '{}' key missing in expression program (field index {})",
                msgs.what, site.param, site.param, c.field_index
            ),
        })?;
    let ops = parse_expr_ops_from_py(&ops_list)?;
    Ok(ExprProgram::new(ops))
}

const BYTES_SITE_MSGS: SiteMessages = SiteMessages {
    what: "Bytes",
    dict_msg: "expression program must be a dict",
    get_msg: |e: &PyErr, _i: usize| {
        format!("failed to get 'length' from expression programs: {}", e)
    },
};

const ARRAY_SITE_MSGS: SiteMessages = SiteMessages {
    what: "Array",
    dict_msg: "Array expression program must be a dict",
    get_msg: |e: &PyErr, i: usize| {
        format!(
            "failed to get 'count' from Array expression programs: {} (field index {})",
            e, i
        )
    },
};

fn instance_meta() -> NodeMeta {
    // expr_derived 由 Compiler 在 builder 返回后按站点程序是否非空回填。
    NodeMeta {
        value: ValueKind::Instance {
            expr_derived: false,
        },
    }
}

/// `primitive.format_field`：无表达式参数；`format` 为 pyclass 字段（静态）。
pub fn build_format_field(
    c: &mut Compiler<'_>,
    input: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    // 旧分支：`desc.extract::<Py<FormatFieldDescriptor>>()` 失败即落到未知描述符错误；
    // ID 分派已保证类型（ID 由 FormatFieldDescriptor 类型对象持有），extract 不会失败。
    let fmt = input
        .desc
        .extract::<Py<crate::descriptors::FormatFieldDescriptor>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("未知的字段描述符类型: {}", e),
        })?;
    let format = fmt.bind(c.py).get().format;
    Ok(BuiltNode {
        node: Node::FormatField(FormatFieldNode::new(format)),
        meta: instance_meta(),
    })
}

/// `primitive.bytes`：`length` 静态（精确非负 int）或站点；负 int → Const 程序（保留运行期
/// FieldLengthError 旧行为）；越界 int → Compilation。
pub fn build_bytes(
    c: &mut Compiler<'_>,
    input: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let entry = super::registry::lookup("primitive.bytes").expect("registered");
    let spec = &entry.spec;
    let length_obj =
        param_attr(c, input.desc, spec, "BytesDescriptor", "length")?.expect("required");
    if let Some(n) = compile_int(&length_obj)
        .ok()
        .filter(|v| *v >= 0)
        .map(|v| v as usize)
    {
        return Ok(BuiltNode {
            node: Node::Bytes(BytesNode::new_const(n)),
            meta: instance_meta(),
        });
    }
    if length_obj.is_instance_of::<PyInt>() {
        if let Ok(n) = compile_int(&length_obj) {
            if n < 0 {
                let program = ExprProgram::new(vec![ExprOp::Const(n)]);
                return Ok(BuiltNode {
                    node: Node::Bytes(BytesNode::new_expr(program)),
                    meta: instance_meta(),
                });
            }
        }
        return Err(ConstructError::Compilation {
            message: format!(
                "Bytes length {} is out of range: constant length must be a \
                 non-negative integer that fits in usize (0..={}) (field index {})",
                length_obj,
                usize::MAX,
                c.field_index
            ),
        });
    }
    let program = site_program(c, input.desc, spec, "length", &BYTES_SITE_MSGS)?;
    Ok(BuiltNode {
        node: Node::Bytes(BytesNode::new_expr(program)),
        meta: instance_meta(),
    })
}

/// `arrays.array`：`subcon` 子槽位（递归编译，沿用 field_index）+ `count` 静态/站点 + `discard`。
pub fn build_array(
    c: &mut Compiler<'_>,
    input: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let entry = super::registry::lookup("arrays.array").expect("registered");
    let spec = &entry.spec;
    let _ = spec
        .children
        .iter()
        .find(|s| s.attr == "subcon")
        .expect("child slot declared");
    let subcon_desc =
        param_attr(c, input.desc, spec, "ArrayDescriptor", "subcon")?.expect("required");
    // 旧 build_array_node 递归 bitwise=false（Array 不是位域包装器）；保持旧语义。
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?;
    let count_obj = param_attr(c, input.desc, spec, "ArrayDescriptor", "count")?.expect("required");
    let count = if let Ok(n) = compile_int(&count_obj) {
        if n < 0 {
            return Err(ConstructError::Compilation {
                message: format!(
                    "Array count {} must be non-negative (field index {})",
                    n, c.field_index
                ),
            });
        }
        CountSource::Const(n as usize)
    } else {
        CountSource::Expr(site_program(
            c,
            input.desc,
            spec,
            "count",
            &ARRAY_SITE_MSGS,
        )?)
    };
    // 旧语义：`getattr("discard").and_then(compile_bool).unwrap_or(false)`——缺失或非 bool 均为 false。
    let discard: bool = param_attr(c, input.desc, spec, "ArrayDescriptor", "discard")?
        .and_then(|d| compile_bool(&d).ok())
        .unwrap_or(false);
    Ok(BuiltNode {
        node: Node::Array(ArrayNode::new(inner_node, count, discard)),
        meta: instance_meta(),
    })
}

/// 编译器按 spec 填充 `expr_derived`（站点程序非空 ⇔ 实例化默认值降为 Optional）。
pub fn finish_meta(mut built: BuiltNode, expr_derived: bool) -> BuiltNode {
    if let ValueKind::Instance { expr_derived: e } = &mut built.meta.value {
        *e = expr_derived;
    }
    built
}
