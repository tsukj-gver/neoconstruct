//! 层/职责：L4b 族 builder——`wrappers` 族。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取/校验/错误文本保持既有对外文案；
//! 本族节点构造与子槽位递归均在本模块（递归经 `build_node_with_meta` 单一分派入口）；
//! 值由 `NodeMeta` 返回（Rebuild 的表达式从构建出的节点读取，仍是单一来源）。

use std::sync::Arc;

use crate::compile::expr_load::{compile_expr_program_from_desc, compile_int_or_expr_program};
use crate::compile::sites;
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

use super::shared::required_attr;
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

use crate::expr::ExprOp;
use crate::expr::ExprProgram;
use crate::nodes::aligned::AlignedNode;
use crate::nodes::bit_padding::BitPaddingNode;
use crate::nodes::hex::load_hex_display_classes;
use crate::nodes::hex::load_hexdump_display_classes;
use crate::nodes::hex::HexNode;
use crate::nodes::hex_dump::HexDumpNode;
use crate::nodes::padding::PaddingNode;
use crate::nodes::process_rotate_left::ProcessRotateLeftNode;
use crate::nodes::process_xor::ProcessXorNode;
use crate::nodes::process_xor::XorPad;
use crate::nodes::rebuild::RebuildNode;
use crate::nodes::Construct;
use crate::value_gate::compile_bytes;
use crate::value_gate::compile_int;
use pyo3::prelude::*;
use pyo3::types::PyString;
fn instance() -> NodeMeta {
    NodeMeta::from(ValueKind::Instance {
        expr_derived: false,
    })
}

fn control() -> NodeMeta {
    NodeMeta::from(ValueKind::Control)
}

/// 单子槽位包装器通用实现（缺 subcon 文本 = `"{owner} missing 'subcon' attribute: {e} (field index {i})"`）。
fn wrap_single(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
    owner: &str,
    bitwise: bool,
    f: impl FnOnce(Node) -> Node,
) -> Result<BuiltNode, ConstructError> {
    let inner_desc = required_attr(c, i.desc, owner, "subcon")?;
    let inner_node = (c.compile_child)(c, &inner_desc, bitwise)?.node;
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

/// `wrappers.subconstruct`：纯转发；错误文本前缀保持 "SubstructDescriptor"。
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
    let inner_node = (c.compile_child)(c, &inner_desc, false)?.node;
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
    let node = Node::Rebuild(build_rebuild_node(c, i.desc)?);
    let value = match &node {
        Node::Rebuild(r) => ValueKind::Rebuild(Arc::new(r.func().clone())),
        _ => unreachable!(),
    };
    Ok(BuiltNode {
        node,
        meta: NodeMeta::from(value).with_self_uses_expr(),
    })
}

/// `wrappers.pass`：无参数。值策略 `Void`。
pub fn build_pass(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::Pass(PassNode::new()),
        meta: NodeMeta::from(ValueKind::Void),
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
        meta: NodeMeta::from(ValueKind::Void),
    })
}

/// `wrappers.aligned`：modulus（静态或站点）+ subcon + pattern。
pub fn build_aligned(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::Aligned(build_aligned_node(c, i.desc)?);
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
    let node = Node::Hex(build_hex_node(c, i.desc)?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}

pub fn build_hex_dump(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let node = Node::HexDump(build_hexdump_node(c, i.desc)?);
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
    let node = Node::ProcessXor(build_process_xor_node(c, i.desc)?);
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
    let node = Node::ProcessRotateLeft(build_process_rotate_left_node(c, i.desc)?);
    Ok(BuiltNode {
        node,
        meta: instance(),
    })
}

/// 从 `PaddingDescriptor` 构建 bit 域或字节域 Padding 节点。
///
/// `bitwise` 参数决定选择 [`BitPaddingNode`]（bit 域，pattern 严格 0x00/0x01）
/// 还是 [`PaddingNode`]（字节域，pattern 任意 0-255）。
///
/// 仅支持常量 length（Python int）。表达式 length（FieldRef/ExprRef）
/// 返回 `Compilation` 错误。
///
/// # 编译期校验
///
/// - 表达式 length → `Compilation`（"Padding expression length not supported"）
/// - length 为负 → `Compilation`（"length must be non-negative"）
/// - bit 域 pattern 非 {0x00, 0x01} → `Padding`（由 BitPaddingNode::new 触发）
pub(crate) fn build_padding_node(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    bitwise: bool,
) -> Result<Node, ConstructError> {
    let length_obj = desc
        .getattr("length")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PaddingDescriptor missing 'length' attribute: {} (field index {})",
                e, field_index
            ),
        })?;

    // 仅支持常量 length（Python int）。
    let length_i64: i64 = match compile_int(&length_obj) {
        Ok(v) => v,
        Err(_) => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "Padding expression length not supported \
                     (use a constant integer length) (field index {})",
                    field_index
                ),
            });
        }
    };

    // 编译期检测负 length
    if length_i64 < 0 {
        return Err(ConstructError::Compilation {
            message: format!(
                "Padding length {} must be non-negative (field index {})",
                length_i64, field_index
            ),
        });
    }

    let length = length_i64 as usize;

    // 提取 pattern（Python 侧 PaddingDescriptor.pattern 已是 int 0-255）。
    let __v_pattern = desc
        .getattr("pattern")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "PaddingDescriptor missing 'pattern' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let pattern: u8 =
        compile_int(&__v_pattern)
            .map(|v| v as u8)
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "PaddingDescriptor 'pattern' attribute must be int (field index {})",
                    field_index
                ),
            })?;

    let _ = py;
    if bitwise {
        // bit 域：BitPaddingNode::new 严格校验 pattern ∈ {0x00, 0x01}，
        // 非法 pattern 返回 Padding 错误。
        Ok(Node::BitPadding(BitPaddingNode::new(length, pattern)?))
    } else {
        // 字节域：PaddingNode 接受任意 pattern 字节
        Ok(Node::Padding(PaddingNode::new_const(length, pattern)))
    }
}
/// 从 `RebuildDescriptor` 构建 `RebuildNode`。
///
/// 对应 Python construct `Rebuild(subcon, func)`（core.py L2975）。
///
/// # 编译路径
///
/// 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
/// 2. 取该描述符 `func` 站点的程序 → ExprProgram。
///
/// # 嵌套表达式（v0.1.1 起）
///
/// subcon 支持含表达式的子描述符（递归收集）。
///
/// # 已知差异
///
/// Python Rebuild.func 可以是任意 callable lambda。neoconstruct 收窄为仅表达式
/// （FieldRef/ExprRef/int，与 RepeatUntil 同约束）。字段包装：RO 用 `rfield(Rebuild(...))`；
/// v0.1.1 起 `field(Rebuild(...))`（RW）也允许（隐式 default=None，build 用表达式值）。
pub(crate) fn build_rebuild_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<RebuildNode, ConstructError> {
    let field_index = c.field_index;
    // 1. 递归编译 subcon（沿用 field_index；与 BitwiseDescriptor 同模式）。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "RebuildDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(func) = sites::current_site_program(desc, "func")? {
        return Ok(RebuildNode::new(inner_node, func));
    }
    Err(ConstructError::Compilation {
        message: format!( "Rebuild field has no expression program (field index {}); 'func' expression is required. Note: Rebuild func must be an expression (FieldRef/ExprRef/int), Python callable (lambda) is not supported (same constraint as RepeatUntil).", field_index ),
    })
}
/// 从 `AlignedDescriptor` 构建 `AlignedNode`。
///
/// AlignedDescriptor 字段：modulus（int 或 FieldRef/ExprRef）+ subcon + pattern（bytes len 1）。
pub(crate) fn build_aligned_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<AlignedNode, ConstructError> {
    let field_index = c.field_index;
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

    // 2. 编译 modulus（int 常量或表达式）。
    //    与 BytesDescriptor length / SeekDescriptor at 同模式：
    //    int 常量也包装为单条 Const ExprProgram。
    let modulus_obj = desc
        .getattr("modulus")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor missing 'modulus' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let modulus_site = sites::current_site_program(desc, "modulus")?;
    let modulus_program: ExprProgram = match compile_int(&modulus_obj) {
        Ok(n) => {
            // modulus < 2 编译期拒绝（PaddingError 等价）。
            if n < 2 {
                return Err(ConstructError::Compilation {
                    message: format!(
                        "Aligned modulus must be >= 2, got {} (field index {})",
                        n, field_index
                    ),
                });
            }
            // 常量包装为 Const ExprProgram（运行期 eval ~5ns）。
            ExprProgram::new(vec![ExprOp::Const(n)])
        }
        // 表达式：站点程序优先（编译期校验错误经 `?` 传播，不被 guard 吞掉）。
        Err(_) if modulus_site.is_some() => modulus_site.unwrap(),
        Err(_) => {
            return Err(ConstructError::Compilation {
                message: format!( "AlignedDescriptor has non-constant modulus but no expression program was provided (field index {})", field_index ),
            });
        }
    };

    // 3. pattern：默认 0x00。Python 限定 isinstance(bytes) and len==1。
    let pattern_obj = desc
        .getattr("pattern")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor missing 'pattern' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    // 期望 1 字节 bytes。
    let pattern_bytes_vec: Vec<u8> =
        compile_bytes(&pattern_obj).map_err(|_| ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor 'pattern' must be 1-byte bytes (field index {})",
                field_index
            ),
        })?;
    let pattern_bytes: &[u8] = &pattern_bytes_vec;
    if pattern_bytes.len() != 1 {
        // pattern len != 1 编译期 PaddingError。
        return Err(ConstructError::Compilation {
            message: format!(
                "AlignedDescriptor 'pattern' must be exactly 1 byte, got {} bytes (field index {})",
                pattern_bytes.len(),
                field_index
            ),
        });
    }
    let pattern = pattern_bytes[0];

    Ok(AlignedNode::new(inner_node, modulus_program, pattern))
}
/// 从 `HexDescriptor` 构建 `HexNode`。
///
/// HexDescriptor 字段：subcon。display_classes 与 fmtstr 在编译期物化/预算。
/// fmtstr 编译期 intern 为 `Py<PyString>`，parse 时直接借用。
pub(crate) fn build_hex_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<HexNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "HexDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

    // 2. 编译期物化 3 个 Hex 显示类。
    let classes = load_hex_display_classes(py)?;

    // 3. fmtstr 编译期预算（若 inner sizeof 静态可计算）。
    //    编译期 intern 为 Py<PyString>，parse 时直接借用（消除每次 PyString::new）。
    //    使用 placeholder ctx 调 sizeof（无表达式时可成功）。
    let placeholder_ctx = crate::context::Context::placeholder(py);
    let fmtstr: Option<Py<PyString>> = match inner_node.sizeof(py, &placeholder_ctx) {
        Ok(size) => {
            let fmt_str = format!("0{}X", 2 * size);
            Some(PyString::new_bound(py, &fmt_str).into_py(py))
        }
        Err(_) => None, // inner sizeof 不可静态计算 → 运行期 fallback
    };

    Ok(HexNode::new(inner_node, classes, fmtstr))
}
/// 从 `HexDumpDescriptor` 构建 `HexDumpNode`。
///
/// HexDumpDescriptor 字段：subcon。display_classes 在编译期物化（2 个 HexDump 显示类）。
pub(crate) fn build_hexdump_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<HexDumpNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    // 1. 递归编译 subcon。
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "HexDumpDescriptor missing 'subcon' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

    // 2. 编译期物化 2 个 HexDump 显示类。
    let classes = load_hexdump_display_classes(py)?;

    Ok(HexDumpNode::new(inner_node, classes))
}
/// 从 `ProcessXorDescriptor` 构建 `ProcessXorNode`。
pub(crate) fn build_process_xor_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<ProcessXorNode, ConstructError> {
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProcessXorDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
    // padfunc：int/bytes 物化；FieldRef/ExprRef 走 ExprProgram。
    let padfunc = desc
        .getattr("padfunc")
        .map_err(|e| ConstructError::Compilation {
            message: format!("ProcessXorDescriptor missing 'padfunc': {}", e),
        })?;
    let pad = if let Ok(v) = compile_int(&padfunc) {
        XorPad::Int(v as u8)
    } else if let Ok(b) = compile_bytes(&padfunc) {
        if b.len() == 1 {
            XorPad::Int(b[0])
        } else {
            XorPad::Bytes(b.to_vec())
        }
    } else {
        let prog = compile_expr_program_from_desc(desc, "pad", field_index)?;
        XorPad::Expr(prog)
    };
    Ok(ProcessXorNode::new(inner_node, pad))
}
/// 从 `ProcessRotateLeftDescriptor` 构建 `ProcessRotateLeftNode`。
pub(crate) fn build_process_rotate_left_node(
    c: &mut Compiler<'_>,
    desc: &Bound<'_, PyAny>,
) -> Result<ProcessRotateLeftNode, ConstructError> {
    let field_index = c.field_index;
    let subcon_desc = desc
        .getattr("subcon")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "ProcessRotateLeftDescriptor missing 'subcon': {} (field {})",
                e, field_index
            ),
        })?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
    // amount/group：int 包装为单 op Const ExprProgram；FieldRef/ExprRef 走 ExprProgram。
    let amount_prog = compile_int_or_expr_program(desc, "amount", field_index)?;
    let group_prog = compile_int_or_expr_program(desc, "group", field_index)?;
    Ok(ProcessRotateLeftNode::new(
        inner_node,
        amount_prog,
        group_prog,
    ))
}
