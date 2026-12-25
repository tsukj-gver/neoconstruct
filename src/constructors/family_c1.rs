//! 层/职责：L4b 族 builder——`primitive`（format_field/bytes/bytes_integer/bits_integer/
//! greedy_bytes/varint/zigzag）与 `strings` 族。
//!
//! 分派：`id_of_type → lookup → builder`。共享属性解析/站点读取复用 [`super::shared`]，
//! 错误文本/类别保持既有对外文案；参数名/必填/子槽位/站点的声明只在
//! [`crate::constructors::registry`] 的 spec 一处。

use pyo3::prelude::*;
use pyo3::types::PyInt;

use crate::compile::sites;
use crate::error::ConstructError;
use crate::nodes::bytes::BytesNode;
use crate::nodes::format_field::FormatFieldNode;
use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;

use super::shared::{
    param_attr, parse_bool_attr, parse_encoding_attr, parse_pad_attr, parse_term_attr,
    path_for_field, site_program, SiteMessages,
};
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

const BYTES_SITE_MSGS: SiteMessages = SiteMessages { what: "Bytes" };

use crate::expr::ExprOp;
use crate::expr::ExprProgram;
use crate::nodes::bits_integer::BitsIntegerNode;
use crate::nodes::bits_integer::MAX_BITS_INTEGER;
use crate::nodes::bytes::BytesLength;
use crate::nodes::strings::CStringNode;
use crate::nodes::strings::GreedyStringNode;
use crate::nodes::strings::NullStrippedNode;
use crate::nodes::strings::NullTerminatedNode;
use crate::nodes::strings::PaddedStringNode;
use crate::value_gate::compile_bool;
use crate::value_gate::compile_bytes;
use crate::value_gate::compile_int;
fn instance_meta() -> NodeMeta {
    NodeMeta::from(ValueKind::Instance {
        expr_derived: false,
    })
}

/// `primitive.greedy_bytes`：无参数（读到流结束）。
pub fn build_greedy_bytes(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::GreedyBytes(crate::nodes::greedy_bytes::GreedyBytesNode::new()),
        meta: instance_meta(),
    })
}

/// `primitive.bytes_integer`：pyclass 字段 `length` / `signed` / `swapped`（全静态）。
pub fn build_bytes_integer(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let b = i
        .desc
        // boundary-allow(R-d): pyclass 字段读取（ID 分派已保证类型；非类型分派）。
        .extract::<Py<crate::descriptors::BytesIntegerDescriptor>>()
        .map_err(|e| ConstructError::Compilation {
            message: format!("未知的字段描述符类型: {}", e),
        })?;
    let r = b.bind(c.py).get();
    Ok(BuiltNode {
        node: Node::BytesInteger(crate::nodes::bytes_integer::BytesIntegerNode::new(
            r.length, r.signed, r.swapped,
        )),
        meta: instance_meta(),
    })
}

/// `primitive.bits_integer`：`length` 仅常量（表达式 → Compilation）；复用既有 helper。
pub fn build_bits_integer(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = build_bits_integer_node(c.py, i.desc, c.field_index, path_for_field(c.field_index))?;
    Ok(BuiltNode {
        node: Node::BitsInteger(node),
        meta: instance_meta(),
    })
}

/// `primitive.varint`：无参数。
pub fn build_varint(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::VarInt(crate::nodes::varint::VarIntNode::new()),
        meta: instance_meta(),
    })
}

/// `primitive.zigzag`：无参数。
pub fn build_zigzag(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::ZigZag(crate::nodes::zigzag::ZigZagNode::new()),
        meta: instance_meta(),
    })
}

/// `strings.cstring`：encoding / term / include / consume / require（静态）。
pub fn build_cstring(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::CString(build_cstring_node(c.py, i.desc, c.field_index)?),
        meta: instance_meta(),
    })
}

/// `strings.greedy_string`：encoding（静态）。
pub fn build_greedy_string(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::GreedyString(build_greedy_string_node(c.py, i.desc, c.field_index)?),
        meta: instance_meta(),
    })
}

/// `strings.padded_string`：`length` 静态或站点 + encoding（静态）。
pub fn build_padded_string(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::PaddedString(build_padded_string_node(i.desc, c.field_index)?),
        meta: instance_meta(),
    })
}

/// `strings.pascal_string`：`lengthfield` 子槽位（递归编译，bitwise=false）+ encoding。
pub fn build_pascal_string(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let lf_desc = super::shared::required_attr(c, i.desc, "PascalStringDescriptor", "lengthfield")?;
    let lengthfield_node = (c.compile_child)(c, &lf_desc, false)?.node;
    let encoding = parse_encoding_attr(i.desc, c.field_index)?;
    Ok(BuiltNode {
        node: Node::PascalString(crate::nodes::strings::PascalStringNode::new(
            lengthfield_node,
            encoding,
        )),
        meta: instance_meta(),
    })
}

/// `strings.null_terminated`：`subcon` 子槽位 + term / include / consume / require（静态）。
pub fn build_null_terminated(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let inner_desc = super::shared::required_attr(c, i.desc, "NullTerminatedDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, false)?.node;
    let node = build_null_terminated_node_with(c.py, i.desc, c.field_index, inner_node)?;
    Ok(BuiltNode {
        node: Node::NullTerminated(node),
        meta: instance_meta(),
    })
}

/// `strings.null_stripped`：`subcon` 子槽位 + pad（静态）。
pub fn build_null_stripped(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let inner_desc = super::shared::required_attr(c, i.desc, "NullStrippedDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, false)?.node;
    let node = build_null_stripped_node_with(c.py, i.desc, c.field_index, inner_node)?;
    Ok(BuiltNode {
        node: Node::NullStripped(node),
        meta: instance_meta(),
    })
}

/// 从 `CStringDescriptor` 构建 [`CStringNode`]。
///
/// 编译路径：
/// 1. 解析 `encoding` → [`Encoding`]（编译期一次）。
/// 2. 解析 `term`（None → encoding 默认 term）。
/// 3. 解析 `include` / `require`（默认 false / true）。
///
/// `consume` 参数当前被 Rust [`CStringNode`] 忽略（与 Python ``CString`` 实际行为一致）。
pub(crate) fn build_cstring_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<CStringNode, ConstructError> {
    let encoding = parse_encoding_attr(desc, field_index)?;
    let term = parse_term_attr(desc, encoding, field_index)?;
    let include = parse_bool_attr(desc, "include", false, field_index)?;
    let require = parse_bool_attr(desc, "require", true, field_index)?;
    let _ = py;
    Ok(CStringNode::with_options(encoding, term, include, require))
}
/// 从 `GreedyStringDescriptor` 构建 [`GreedyStringNode`]。
pub(crate) fn build_greedy_string_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<GreedyStringNode, ConstructError> {
    let encoding = parse_encoding_attr(desc, field_index)?;
    let _ = py;
    Ok(GreedyStringNode::new(encoding))
}
/// 从 `PaddedStringDescriptor` 构建 [`PaddedStringNode`]。
///
/// 编译路径（参照 [`build_node_with_meta`] 的 BytesDescriptor 分支）：
/// 1. 解析 `encoding` → [`Encoding`]。
/// 2. 解析 `length`：
///    - Python int 常量 → [`BytesLength::Const`]（校验非负）。
///    - 非常量（FieldRef/ExprRef）→ 取该描述符 `length` 站点的程序 → [`BytesLength::Expr`]。
pub(crate) fn build_padded_string_node(
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<PaddedStringNode, ConstructError> {
    let encoding = parse_encoding_attr(desc, field_index)?;

    // 解析 length（与 BytesDescriptor 同模式）。
    let length_obj = desc
        .getattr("length")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PaddedStringDescriptor missing 'length' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    let length = if let Ok(n) = compile_int(&length_obj) {
        // 常量路径（校验非负）。
        if n < 0 {
            return Err(ConstructError::Compilation {
                message: format!(
                    "PaddedString length {} must be non-negative (field index {})",
                    n, field_index
                ),
            });
        }
        BytesLength::Const(n as usize)
    } else if let Some(program) = sites::current_site_program(desc, "length")? {
        // 按站点程序（消费描述符身份 + site_id）直取。
        BytesLength::Expr(program)
    } else {
        return Err(ConstructError::Compilation {
            message: format!( "PaddedString field has non-constant length but no expression program was provided (field index {})", field_index ),
        });
    };

    Ok(PaddedStringNode::new(length, encoding))
}
/// [`build_null_terminated_node`] 的后半段（inner 已由调用方编译）。
pub(crate) fn build_null_terminated_node_with(
    _py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    inner_node: Node,
) -> Result<NullTerminatedNode, ConstructError> {
    // term：Python 侧默认 b"\x00"（已在 Descriptor __init__ 保证），此处直接读取。
    // 不调用 parse_term_attr(encoding, ...)：NullTerminated 不依赖 encoding 单元，
    // term 是独立的字节串（与 CString 不同，后者默认 term 由 encoding 决定）。
    let term_obj = desc
        .getattr("term")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "NullTerminatedDescriptor missing 'term' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let term: Vec<u8> = if term_obj.is_none() {
        vec![0u8]
    } else {
        compile_bytes(&term_obj).map_err(|_| ConstructError::Compilation {
            message: format!(
                "NullTerminatedDescriptor 'term' attribute must be bytes or None (field index {})",
                field_index
            ),
        })?
    };

    let include = parse_bool_attr(desc, "include", false, field_index)?;
    let consume = parse_bool_attr(desc, "consume", true, field_index)?;
    let require = parse_bool_attr(desc, "require", true, field_index)?;

    Ok(NullTerminatedNode::with_options(
        inner_node, term, include, consume, require,
    ))
}
/// [`build_null_stripped_node`] 的后半段（inner 已由调用方编译）。
pub(crate) fn build_null_stripped_node_with(
    _py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    inner_node: Node,
) -> Result<NullStrippedNode, ConstructError> {
    let pad = parse_pad_attr(desc, field_index)?;
    Ok(NullStrippedNode::with_pad(inner_node, pad))
}
/// 从 `BitsIntegerDescriptor` 构建 `BitsIntegerNode`，编译期完成所有 length 校验。
///
/// 仅支持常量 length（Python int）。表达式 length（FieldRef/ExprRef）
/// 返回 `Compilation` 错误。
///
/// # 编译期校验（fail-fast，比 Python 提前暴露）
///
/// - 表达式 length → `Compilation`（"BitsInteger expression length not supported"）
/// - length 为负 → `Compilation`（"length must be non-negative"，避免 usize 回绕）
/// - length > MAX_BITS_INTEGER (64) → `Compilation`（"exceeds 64-bit limit"）
///
/// `path` 参数已并入编译期错误信息：
/// 编译期错误本来没有 path（Compilation 无 path 字段），但 message 中可包含
/// field_index 与 path_for_field 上下文，便于在上层 `with_field_context`
/// 附加父字段名后定位。
pub(crate) fn build_bits_integer_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    path: String,
) -> Result<BitsIntegerNode, ConstructError> {
    let length_obj = desc
        .getattr("length")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "BitsIntegerDescriptor missing 'length' attribute: {} (field index {}, path {})",
                e, field_index, path
            ),
        })?;

    // 仅支持常量 length（Python int）。
    // 尝试 extract 为 i64。失败表示是表达式（FieldRef/ExprRef）或其他非 int 类型。
    let length_i64: i64 = match compile_int(&length_obj) {
        Ok(v) => v,
        Err(_) => {
            // 检查是否是表达式（FieldRef/ExprRef/其他描述符）。即使是其他类型，
            // 也不支持，统一返回 Compilation。
            return Err(ConstructError::Compilation {
                message: format!(
                    "BitsInteger expression length not supported \
                     (use a constant integer length) (field index {}, path {})",
                    field_index, path
                ),
            });
        }
    };

    // 编译期检测负 length（避免 i64 负数 as usize 回绕为巨大值）
    if length_i64 < 0 {
        return Err(ConstructError::Compilation {
            message: format!(
                "BitsInteger length {} must be non-negative (field index {}, path {})",
                length_i64, field_index, path
            ),
        });
    }

    let length = length_i64 as usize;

    // length > 64 提前暴露（避免运行时报错）
    if length > MAX_BITS_INTEGER {
        return Err(ConstructError::Compilation {
            message: format!(
                "BitsInteger length {} exceeds 64-bit limit (max {}) (field index {}, path {})",
                length, MAX_BITS_INTEGER, field_index, path
            ),
        });
    }

    let __v_signed = desc
        .getattr("signed")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "BitsIntegerDescriptor missing 'signed' attribute: {} (field index {}, path {})",
                e, field_index, path
            ),
        })?;
    let signed: bool = compile_bool(&__v_signed).map_err(|_| ConstructError::Compilation {
        message: format!(
            "BitsIntegerDescriptor 'signed' attribute must be bool (field index {}, path {})",
            field_index, path
        ),
    })?;

    let __v_swapped = desc
        .getattr("swapped")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "BitsIntegerDescriptor missing 'swapped' attribute: {} (field index {}, path {})",
                e, field_index, path
            ),
        })?;
    let swapped: bool = compile_bool(&__v_swapped).map_err(|_| ConstructError::Compilation {
        message: format!(
            "BitsIntegerDescriptor 'swapped' attribute must be bool (field index {}, path {})",
            field_index, path
        ),
    })?;

    let _ = py; // py 保留供未来扩展使用（例如从 Python 对象提取表达式程序）
    Ok(BitsIntegerNode::new(length, signed, swapped))
}

/// `primitive.format_field`：无表达式参数；`format` 为 pyclass 字段（静态）。
pub(crate) fn build_format_field(
    c: &mut Compiler<'_>,
    input: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    // ID 分派已保证类型（ID 由 FormatFieldDescriptor 类型对象持有）；extract 失败仍映射为
    // 未知描述符错误。
    let fmt = input
        .desc
        // boundary-allow(R-d): pyclass 字段读取（ID 分派已保证类型；非类型分派）。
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
/// `primitive.bytes`：`length` 静态（精确非负 int）或站点；负 int → Const 程序（运行期按长度
/// 校验并抛出 FieldLengthError）；越界 int → Compilation。
pub(crate) fn build_bytes(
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
