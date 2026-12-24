//! 层/职责：L4b 族 builder——BL-07c-1 迁移 `primitive` 其余族与 `strings` 族。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取复用 `compile` 模块既有的属性解析
//! helper（`parse_*_attr` / `build_*_node`），错误文本/类别与被删除的旧分支逐字一致；
//! 参数名/必填/子槽位/站点的声明只在 [`crate::constructors::registry`] 的 spec 一处。

use pyo3::prelude::*;

use crate::compile::{
    build_bits_integer_node, build_cstring_node, build_greedy_string_node,
    build_null_stripped_node_with, build_null_terminated_node_with, build_padded_string_node,
    parse_encoding_attr, path_for_field,
};
use crate::error::ConstructError;
use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;

use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

fn instance_meta() -> NodeMeta {
    NodeMeta {
        value: ValueKind::Instance {
            expr_derived: false,
        },
    }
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

/// `primitive.bits_integer`：`length` 仅常量（表达式 → Compilation，旧文本）；复用旧 helper。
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
        node: Node::PaddedString(build_padded_string_node(
            c.py,
            i.desc,
            c.field_index,
            c.expr_programs,
        )?),
        meta: instance_meta(),
    })
}

/// `strings.pascal_string`：`lengthfield` 子槽位（递归编译，bitwise=false）+ encoding。
pub fn build_pascal_string(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let lf_desc = super::pilot::required_attr(c, i.desc, "PascalStringDescriptor", "lengthfield")?;
    let lengthfield_node = (c.compile_child)(c, &lf_desc, false)?;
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
    let inner_desc = super::pilot::required_attr(c, i.desc, "NullTerminatedDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, false)?;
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
    let inner_desc = super::pilot::required_attr(c, i.desc, "NullStrippedDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, false)?;
    let node = build_null_stripped_node_with(c.py, i.desc, c.field_index, inner_node)?;
    Ok(BuiltNode {
        node: Node::NullStripped(node),
        meta: instance_meta(),
    })
}
