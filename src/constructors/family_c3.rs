//! 层/职责：L4b 族 builder——BL-07c-3 迁移 `wrappers` 族。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取/校验/错误文本与被删除的旧臂逐字一致：
//! 复杂族复用 `compile` 模块既有 helper（`build_*_node`，函数体不变；其内部递归仍经
//! `build_node_from_descriptor` 单一分派入口，bitwise 按旧值）；简单包装器（Bitwise/Bytewise/
//! BitsSwapped/ByteSwapped/Subconstruct/Peek/RawCopy/Pass）的臂体原样迁入并改经
//! `Compiler.compile_child(.., <旧 bitwise>)`。值策略 `NodeMeta` 与旧 `ValueKind::classify` 口径一致
//!（Rebuild 的表达式从构建出的节点读取，仍是单一来源）。

use std::sync::Arc;

use crate::compile::{
    build_aligned_node, build_hex_node, build_hexdump_node, build_padding_node,
    build_process_rotate_left_node, build_process_xor_node, build_rebuild_node,
};
use crate::error::ConstructError;
use crate::nodes::bitwise::BitwiseNode;
use crate::nodes::bytewise::BytewiseNode;
use crate::nodes::pass::PassNode;
use crate::nodes::peek::PeekNode;
use crate::nodes::raw_copy::RawCopyNode;
use crate::nodes::struct_node::ValueKind;
use crate::nodes::subconstruct::SubconstructNode;
use crate::nodes::transform::{ByteTransform, TransformNode};
use crate::nodes::Node;

use super::pilot::required_attr;
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

fn instance() -> NodeMeta {
    NodeMeta {
        value: ValueKind::Instance {
            expr_derived: false,
        },
    }
}

fn control() -> NodeMeta {
    NodeMeta {
        value: ValueKind::Control,
    }
}

/// 单子槽位包装器通用实现（旧臂体：缺 subcon 文本 = `"{owner} missing 'subcon' attribute: {e} (field index {i})"`）。
fn wrap_single(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
    owner: &str,
    bitwise: bool,
    f: impl FnOnce(Node) -> Node,
) -> Result<BuiltNode, ConstructError> {
    let inner_desc = required_attr(c, i.desc, owner, "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, bitwise)?;
    Ok(BuiltNode {
        node: f(inner_node),
        meta: instance(),
    })
}

/// `wrappers.bitwise`：subcon 子槽位；递归 bitwise=true。
pub fn build_bitwise(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    wrap_single(c, i, "BitwiseDescriptor", true, |n| {
        Node::Bitwise(BitwiseNode::new(n))
    })
}

/// `wrappers.bytewise`：subcon 子槽位；递归 bitwise=false。
pub fn build_bytewise(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    wrap_single(c, i, "BytewiseDescriptor", false, |n| {
        Node::Bytewise(BytewiseNode::new(n))
    })
}

/// `wrappers.bits_swapped` / `wrappers.byte_swapped`：Transform(BitSwap / ByteSwap)。
pub fn build_bits_swapped(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    wrap_single(c, i, "BitsSwappedDescriptor", false, |n| {
        Node::Transform(TransformNode::new(n, ByteTransform::BitSwap))
    })
}

pub fn build_byte_swapped(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    wrap_single(c, i, "ByteSwappedDescriptor", false, |n| {
        Node::Transform(TransformNode::new(n, ByteTransform::ByteSwap))
    })
}

/// `wrappers.subconstruct`：纯转发（旧错误文本前缀为 "SubstructDescriptor"，保留）。
pub fn build_subconstruct(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    wrap_single(c, i, "SubstructDescriptor", false, |n| {
        Node::Subconstruct(SubconstructNode::new(n))
    })
}

/// `wrappers.peek`：seek 回退。值策略 `Control`。
pub fn build_peek(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let inner_desc = required_attr(c, i.desc, "PeekDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, false)?;
    Ok(BuiltNode {
        node: Node::Peek(PeekNode::new(inner_node)),
        meta: control(),
    })
}

/// `wrappers.raw_copy`：子槽位透传。
pub fn build_raw_copy(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    wrap_single(c, i, "RawCopyDescriptor", false, |n| {
        Node::RawCopy(RawCopyNode::new(n))
    })
}

/// `wrappers.rebuild`：subcon + func 站点；值策略 `Rebuild(expr)`（从构建出的节点读取）。
pub fn build_rebuild(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::Rebuild(build_rebuild_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
    )?);
    let value = match &node {
        Node::Rebuild(r) => ValueKind::Rebuild(Arc::new(r.func().clone())),
        _ => unreachable!(),
    };
    Ok(BuiltNode {
        node,
        meta: NodeMeta { value },
    })
}

/// `wrappers.pass`：无参数。值策略 `Void`。
pub fn build_pass(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::Pass(PassNode::new()),
        meta: NodeMeta {
            value: ValueKind::Void,
        },
    })
}

/// `wrappers.padding`：length/pattern 静态；按当前 bitwise 上下文选 BitPaddingNode / PaddingNode。
pub fn build_padding(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = build_padding_node(c.py, i.desc, c.field_index, c.bitwise)?;
    Ok(BuiltNode {
        node,
        meta: NodeMeta {
            value: ValueKind::Void,
        },
    })
}

/// `wrappers.aligned`：modulus（静态或站点）+ subcon + pattern。
pub fn build_aligned(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::Aligned(build_aligned_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
    )?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}

/// `wrappers.hex` / `wrappers.hex_dump`：显示包装器（子槽位透传）。
pub fn build_hex(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::Hex(build_hex_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
    )?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}

pub fn build_hex_dump(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::HexDump(build_hexdump_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
    )?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}

/// `wrappers.process_xor`：subcon + padfunc（int / bytes 静态或站点 `pad`）。
pub fn build_process_xor(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::ProcessXor(build_process_xor_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
    )?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}

/// `wrappers.process_rotate_left`：subcon + amount / group（静态 int → Const 程序，否则站点）。
pub fn build_process_rotate_left(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::ProcessRotateLeft(build_process_rotate_left_node(
        c.py,
        i.desc,
        c.field_index,
        c.expr_programs,
        c.field_names,
    )?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}
