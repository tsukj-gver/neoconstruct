//! 层/职责：L4b 族 builder——BL-07c-2 迁移 `arrays` 其余族与 `streams` 族。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取/校验/错误文本与被删除的旧 `build_*_node`
//! 逐字一致（函数体由旧 helper 原样迁入；递归子槽位改经 `Compiler.compile_child(.., false)`，
//! 与旧 `build_node_from_descriptor(.., false)` 同语义）。`RepeatUntil` 的 `loop_slots`
//! 仅在 spec 声明/`init_check` 校验（BL-08 消费）；循环行为、程序格式、op 均不变。

use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::compile::{build_seek_or_pointer_offset, parse_expr_ops_from_py};
use crate::error::ConstructError;
use crate::expr::{ExprOp, ExprProgram};
use crate::nodes::greedy_range::GreedyRangeNode;
use crate::nodes::pointer::{PointerNode, PointerOffset};
use crate::nodes::prefixed::PrefixedNode;
use crate::nodes::prefixed_array::PrefixedArrayNode;
use crate::nodes::repeat_until::RepeatUntilNode;
use crate::nodes::seek::{SeekNode, SeekOffset};
use crate::nodes::stop_if::{StopIfCondition, StopIfNode};
use crate::nodes::struct_node::ValueKind;
use crate::nodes::Node;
use crate::stream::Whence;
use crate::value_gate::{compile_bool, compile_int, compile_vec, exact_int};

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

/// `arrays.greedy_range`：subcon 子槽位 + discard（静态可选，默认 false）。
pub fn build_greedy_range(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let subcon_desc = required_attr(c, i.desc, "GreedyRangeDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?;
    // 2. discard 标志（默认 false）。
    let discard: bool = i
        .desc
        .getattr("discard")
        .and_then(|d| compile_bool(&d))
        .unwrap_or(false);
    Ok(BuiltNode {
        node: Node::GreedyRange(GreedyRangeNode::new(inner_node, discard)),
        meta: instance(),
    })
}

/// `arrays.prefixed_array`：countfield + subcon 双子槽位（均递归编译，bitwise=false）。
pub fn build_prefixed_array(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let countfield_desc = required_attr(c, i.desc, "PrefixedArrayDescriptor", "countfield")?;
    let countfield_node = (c.compile_child)(c, &countfield_desc, false)?;
    let subcon_desc = required_attr(c, i.desc, "PrefixedArrayDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?;
    Ok(BuiltNode {
        node: Node::PrefixedArray(PrefixedArrayNode::new(countfield_node, inner_node)),
        meta: instance(),
    })
}

/// `arrays.index`：无参数（运行期读 ctx.index()）。值策略 `Index`。
pub fn build_index(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::Index(crate::nodes::index::IndexNode::new()),
        meta: NodeMeta {
            value: ValueKind::Index,
        },
    })
}

/// `arrays.element`：无参数。值策略 `Control`。
pub fn build_element(
    _c: &mut Compiler<'_>,
    _i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    Ok(BuiltNode {
        node: Node::Element(crate::nodes::element::ElementNode::new()),
        meta: control(),
    })
}

/// `arrays.repeat_until`：subcon 子槽位 + terminator 站点 + discard。
///
/// 终止表达式/Element 字段索引/Index 字段索引仍由 Python 侧 `set_compiled_expr_params` 预编译并
/// 经 `expr_programs[field_index]` 的既有键（`terminator` / `element_field_idx` /
/// `index_field_indices`）传入——BL-08 前不改程序格式；`loop_slots = [Index, Element]` 仅声明。
pub fn build_repeat_until(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = required_attr(c, i.desc, "RepeatUntilDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?;

    let field_exprs = c
        .expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil field has no expression program (field index {}); \
                 terminator expression is required",
                field_index
            ),
        })?;
    let flat_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "RepeatUntil expression program must be a dict".to_string(),
            })?;
    // BL-08b-2：绑定元数据（terminator/element_field_idx/index_field_indices）按**该 RepeatUntil 自身**的
    // `_expr_params` 读取（Python `set_compiled_expr_params` 注入），不读字段级扁平字典——同字段多个 RU /
    // Sequence / 嵌套时扁平字典只保留最后一个循环的绑定。测试桩无自身元数据时回退扁平字典。
    let own_params = i
        .desc
        .getattr("_expr_params")
        .ok()
        .and_then(|p| p.downcast_into::<PyDict>().ok())
        .filter(|d| d.contains("element_field_idx").unwrap_or(false));
    let field_exprs_dict = own_params.unwrap_or_else(|| flat_dict.clone());

    // 2a. 取终止表达式 ExprOp 列表（必填）。
    let ops_obj = field_exprs_dict
        .get_item("terminator")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'terminator' from RepeatUntil expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil missing 'terminator' in expression programs (field index {})",
                field_index
            ),
        })?;
    // BL-08b-1：终止表达式优先按站点程序（消费描述符身份 + site_id）直取；元数据键仍由旧扁平字典提供（08c 删除）。
    let terminator = crate::compile::sites::current_site_program(i.desc, "terminator")
        .unwrap_or_else(|| {
            ExprProgram::new(
                parse_expr_ops_from_py(&ops_obj).expect("terminator ops parsed by site table"),
            )
        });
    let _ = &ops_obj;

    // 2b. 取 Element 字段索引（必填）。
    let element_field_idx_obj = field_exprs_dict
        .get_item("element_field_idx")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'element_field_idx' from RepeatUntil expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil missing 'element_field_idx' in expression programs (field index {})",
                field_index
            ),
        })?;
    let element_field_idx: usize = compile_int(&element_field_idx_obj)
        .map(|v| v as usize)
        .map_err(|_| ConstructError::Compilation {
            message: format!(
                "RepeatUntil 'element_field_idx' must be int (field index {})",
                field_index
            ),
        })?;

    // 2c. 取 Index 字段索引列表（可选，默认空 Vec）。
    let index_field_indices: Vec<usize> = match field_exprs_dict
        .get_item("index_field_indices")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'index_field_indices' from RepeatUntil expression programs: {} (field index {})",
                e, field_index
            ),
        })? {
        Some(obj) => {
            if obj.is_none() {
                Vec::new()
            } else {
                compile_vec(&obj, |it| exact_int(it).map(|v| v as usize)).map_err(|_| {
                    ConstructError::Compilation {
                        message: format!(
                            "RepeatUntil 'index_field_indices' must be list of int (field index {})",
                            field_index
                        ),
                    }
                })?
            }
        }
        None => Vec::new(),
    };

    // 3. 取 Element 字段名（intern PyString）。
    let element_field_name_str =
        c.field_names
            .get(element_field_idx)
            .ok_or_else(|| ConstructError::Compilation {
                message: format!(
                    "RepeatUntil element_field_idx {} out of range (field_names len {})",
                    element_field_idx,
                    c.field_names.len()
                ),
            })?;
    let element_field_name = crate::instance::intern_pystring(py, element_field_name_str);

    // BL-08b-2 §2.4：GetLoop 编译期改写（LoopScope 绑定 = 本循环的 Element/Index 字段）。
    //   GetLoop(0)（Index）→ GetInt(绑定的 Index 字段)；GetLoop(1)（Element）→ inner 根值类型为
    //   Int/Bool/Any 时 GetInt(element_field_idx)（可算术），否则 GetField(element_field_idx)（对象读取，
    //   仅作终值或经 ToBool；对象参与算术在下方类型走查拒绝）。改写后程序不含 GetLoop（VM 无循环感知）。
    let elem_ty = inner_node.field_root_value_type(py);
    let mut rewritten: Vec<ExprOp> = Vec::with_capacity(terminator.ops().len());
    for op in terminator.ops() {
        match *op {
            ExprOp::GetLoop(1) => rewritten.push(if matches!(
                elem_ty,
                crate::constructors::spec::ExprTypeRef::Int
                    | crate::constructors::spec::ExprTypeRef::Bool
                    | crate::constructors::spec::ExprTypeRef::Any
            ) {
                ExprOp::GetInt(element_field_idx)
            } else {
                ExprOp::GetField(element_field_idx)
            }),
            ExprOp::GetLoop(0) => rewritten.push(ExprOp::GetInt(*index_field_indices.first().ok_or_else(|| {
                ConstructError::Compilation {
                    message: format!(
                        "RepeatUntil terminator uses Index but no Index field (rfield(Index())) is bound to this loop (field index {})",
                        field_index
                    ),
                }
            })?)),
            other => rewritten.push(other),
        }
    }
    crate::compile::sites::check_program_types(&rewritten, field_index, &[]).map_err(|e| {
        ConstructError::Compilation {
            message: format!(
                "RepeatUntil terminator (field index {}): {}",
                field_index, e
            ),
        }
    })?;
    let terminator = ExprProgram::new(rewritten);

    // 4. discard 标志（默认 false）。
    let discard: bool = i
        .desc
        .getattr("discard")
        .and_then(|d| compile_bool(&d))
        .unwrap_or(false);

    Ok(BuiltNode {
        node: Node::RepeatUntil(RepeatUntilNode::new(
            inner_node,
            terminator,
            element_field_idx,
            element_field_name,
            index_field_indices,
            discard,
        )),
        meta: instance(),
    })
}

/// `arrays.stop_if`：condfunc（bool 常量 → Always/Never；否则站点 `cond`）。值策略 `Control`。
pub fn build_stop_if(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let cond_obj = required_attr(c, i.desc, "StopIfDescriptor", "condfunc")?;
    if let Ok(b) = compile_bool(&cond_obj) {
        let cond = if b {
            StopIfCondition::Always
        } else {
            StopIfCondition::Never
        };
        return Ok(BuiltNode {
            node: Node::StopIf(StopIfNode::new(cond)),
            meta: control(),
        });
    }
    if let Some(prog) = crate::compile::sites::current_site_program(i.desc, "cond") {
        // BL-08b-1：按站点程序直取（消费描述符身份 + site_id）。
        return Ok(BuiltNode {
            node: Node::StopIf(StopIfNode::new(StopIfCondition::Expr(prog))),
            meta: control(),
        });
    }
    let field_exprs = c
        .expr_programs
        .get(field_index)
        .and_then(Option::as_ref)
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "StopIf field has non-constant condfunc but no expression program was provided \
                 (field index {})",
                field_index
            ),
        })?;
    let field_exprs_dict =
        field_exprs
            .bind(py)
            .downcast::<PyDict>()
            .map_err(|_| ConstructError::Compilation {
                message: "StopIf expression program must be a dict".to_string(),
            })?;
    let ops_list = field_exprs_dict
        .get_item("cond")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "failed to get 'cond' from StopIf expression programs: {} (field index {})",
                e, field_index
            ),
        })?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "StopIf field has non-constant condfunc but 'cond' key missing in expression \
                 program (field index {})",
                field_index
            ),
        })?;
    let ops = parse_expr_ops_from_py(&ops_list)?;
    Ok(BuiltNode {
        node: Node::StopIf(StopIfNode::new(StopIfCondition::Expr(ExprProgram::new(
            ops,
        )))),
        meta: control(),
    })
}

/// `streams.seek`：at（静态或站点）+ whence。值策略 `Control`。
pub fn build_seek(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let (const_at, expr_at) =
        build_seek_or_pointer_offset(py, i.desc, "at", field_index, c.expr_programs)?;
    let at = match (const_at, expr_at) {
        (Some(n), None) => SeekOffset::Const(n),
        (None, Some(prog)) => SeekOffset::Expr(prog),
        _ => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "SeekDescriptor 'at' resolution failed (field index {})",
                    field_index
                ),
            });
        }
    };
    let whence_obj = required_attr(c, i.desc, "SeekDescriptor", "whence")?;
    let whence_val: i64 = compile_int(&whence_obj).map_err(|_| ConstructError::Compilation {
        message: format!(
            "SeekDescriptor 'whence' attribute must be int 0/1/2 (field index {})",
            field_index
        ),
    })?;
    let whence = Whence::from_python_int(whence_val)?;
    Ok(BuiltNode {
        node: Node::Seek(SeekNode::new(at, whence)),
        meta: control(),
    })
}

/// `streams.pointer`：offset（静态或站点）+ relativeOffset + subcon 子槽位。值策略 `Instance`（旧 classify 未列入 Control）。
pub fn build_pointer(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let (const_off, expr_off) =
        build_seek_or_pointer_offset(py, i.desc, "offset", field_index, c.expr_programs)?;
    let offset = match (const_off, expr_off) {
        (Some(n), None) => PointerOffset::Const(n),
        (None, Some(prog)) => PointerOffset::Expr(prog),
        _ => {
            return Err(ConstructError::Compilation {
                message: format!(
                    "PointerDescriptor 'offset' resolution failed (field index {})",
                    field_index
                ),
            });
        }
    };
    let relative: bool = match i.desc.getattr("relativeOffset") {
        Ok(v) => compile_bool(&v).map_err(|_| ConstructError::Compilation {
            message: format!(
                "PointerDescriptor 'relativeOffset' attribute must be bool (field index {})",
                field_index
            ),
        })?,
        Err(_) => false,
    };
    let subcon_desc = required_attr(c, i.desc, "PointerDescriptor", "subcon")?;
    let subcon_node = (c.compile_child)(c, &subcon_desc, false)?;
    // stream 参数非 None → 编译期拒绝（已知限制：换流不支持）。
    if let Ok(stream_attr) = i.desc.getattr("stream") {
        if !stream_attr.is_none() {
            return Err(ConstructError::Compilation {
                message: format!(
                    "PointerDescriptor 'stream' parameter (stream switching) is not supported \
                     in neoconstruct (field index {}). Use the default stream (stream=None).",
                    field_index
                ),
            });
        }
    }
    Ok(BuiltNode {
        node: Node::Pointer(PointerNode::new(offset, relative, subcon_node)),
        meta: instance(),
    })
}

/// `streams.prefixed`：lengthfield + subcon 双子槽位 + includelength（静态可选）。
pub fn build_prefixed(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let field_index = c.field_index;
    let lengthfield_desc = required_attr(c, i.desc, "PrefixedDescriptor", "lengthfield")?;
    let lengthfield_node = (c.compile_child)(c, &lengthfield_desc, false)?;
    let subcon_desc = required_attr(c, i.desc, "PrefixedDescriptor", "subcon")?;
    let subcon_node = (c.compile_child)(c, &subcon_desc, false)?;
    let includelength: bool = match i.desc.getattr("includelength") {
        Ok(v) => compile_bool(&v).map_err(|_| ConstructError::Compilation {
            message: format!(
                "PrefixedDescriptor 'includelength' attribute must be bool (field index {})",
                field_index
            ),
        })?,
        Err(_) => false,
    };
    Ok(BuiltNode {
        node: Node::Prefixed(PrefixedNode::new(
            lengthfield_node,
            subcon_node,
            includelength,
        )),
        meta: instance(),
    })
}
