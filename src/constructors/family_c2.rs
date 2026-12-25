//! 层/职责：L4b 族 builder——`arrays` 其余族与 `streams` 族。
//!
//! 分派：`id_of_type → lookup → builder`。参数读取/校验/错误文本保持既有对外文案；
//! 递归子槽位经 `Compiler.compile_child(.., false)`。`RepeatUntil` 的 `loop_slots`
//! 仅在 spec 声明/`init_check` 校验（循环语义消费）。

use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::compile::sites;
use crate::error::ConstructError;
use crate::expr::{ExprOp, ExprProgram};
use crate::nodes::array::{ArrayNode, CountSource};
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

use super::shared::{param_attr, required_attr, site_program, SiteMessages};
use super::{BuiltNode, Compiler, DescriptorInput, NodeMeta};

const ARRAY_SITE_MSGS: SiteMessages = SiteMessages { what: "Array" };

fn instance() -> NodeMeta {
    NodeMeta::from(ValueKind::Instance {
        expr_derived: false,
    })
}

fn control() -> NodeMeta {
    NodeMeta::from(ValueKind::Control)
}

/// `arrays.greedy_range`：subcon 子槽位 + discard（静态可选，默认 false）。
pub fn build_greedy_range(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let subcon_desc = required_attr(c, i.desc, "GreedyRangeDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    let countfield_node = (c.compile_child)(c, &countfield_desc, false)?.node;
    let subcon_desc = required_attr(c, i.desc, "PrefixedArrayDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
        meta: NodeMeta::from(ValueKind::Index),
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
/// 终止表达式按站点程序直取；Element/Index 字段索引由 Python 侧 `set_compiled_expr_params`
/// 注入该描述符自身的 `_expr_params`；`loop_slots = [Index, Element]` 仅声明。
pub fn build_repeat_until(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let py = c.py;
    let field_index = c.field_index;
    let subcon_desc = required_attr(c, i.desc, "RepeatUntilDescriptor", "subcon")?;
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;

    // 绑定元数据（terminator/element_field_idx/index_field_indices）由该 RepeatUntil 自身的 `_expr_params`
    // 提供（Python `set_compiled_expr_params` 注入）：同字段多个 RU / Sequence / 嵌套时各循环互不串扰。
    let field_exprs_dict = i
        .desc
        .getattr("_expr_params") // boundary-allow(R-a): RepeatUntilDescriptor 的编译器注入绑定元数据（包内描述符 slot；非用户协议）
        .ok()
        .and_then(|p| p.downcast_into::<PyDict>().ok())
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil is missing its compiled binding metadata (field index {}); \
                 terminator expression is required",
                field_index
            ),
        })?;
    // 终止表达式按站点程序（消费描述符身份 + site_id）直取。
    let terminator = crate::compile::sites::current_site_program(i.desc, "terminator")?
        .ok_or_else(|| ConstructError::Compilation {
            message: format!(
                "RepeatUntil field has no expression program (field index {}); \
                 terminator expression is required",
                field_index
            ),
        })?;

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

    // GetLoop 编译期改写（循环绑定 = 本循环的 Element/Index 字段）。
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
    if let Some(prog) = crate::compile::sites::current_site_program(i.desc, "cond")? {
        // 按站点程序直取（消费描述符身份 + site_id）。
        return Ok(BuiltNode {
            node: Node::StopIf(StopIfNode::new(StopIfCondition::Expr(prog))),
            meta: control(),
        });
    }
    // 站点程序缺失即为编译错误（收集器对非常量 condfunc 必定输出站点程序）。
    Err(ConstructError::Compilation {
        message: format!(
            "StopIf field has non-constant condfunc but no expression program was provided \
             (field index {})",
            field_index
        ),
    })
}

/// `streams.seek`：at（静态或站点）+ whence。值策略 `Control`。
pub fn build_seek(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let field_index = c.field_index;
    let (const_at, expr_at) = build_seek_or_pointer_offset(i.desc, "at", field_index)?;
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

/// `streams.pointer`：offset（静态或站点）+ relativeOffset + subcon 子槽位。值策略 `Instance`。
pub fn build_pointer(
    c: &mut Compiler<'_>,
    i: &DescriptorInput<'_, '_>,
) -> Result<BuiltNode, ConstructError> {
    let field_index = c.field_index;
    let (const_off, expr_off) = build_seek_or_pointer_offset(i.desc, "offset", field_index)?;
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
    let subcon_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    let lengthfield_node = (c.compile_child)(c, &lengthfield_desc, false)?.node;
    let subcon_desc = required_attr(c, i.desc, "PrefixedDescriptor", "subcon")?;
    let subcon_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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

/// 从 Python 描述符读取 `at` / `offset` 参数并构建对应的 Seek/Pointer offset 变体。
///
/// 共用辅助函数（SeekDescriptor.at 和 PointerDescriptor.offset 同模式）。
///
/// # 参数
///
/// - `desc`：Python 描述符。
/// - `param_name`：参数名（"at" / "offset"）。
/// - `field_index`：字段索引。
///
/// # 路径
///
/// - Python int 常量 → `SeekOffset::Const` / `PointerOffset::Const`
/// - FieldRef/ExprRef → 取该描述符 `param_name` 站点的程序
pub(crate) fn build_seek_or_pointer_offset(
    desc: &Bound<'_, PyAny>,
    param_name: &str,
    field_index: usize,
) -> Result<(Option<i64>, Option<ExprProgram>), ConstructError> {
    let value_obj = desc
        .getattr(param_name)
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "descriptor missing '{}' attribute: {} (field index {})",
                param_name, e, field_index
            ),
        })?;

    // 尝试 extract 为 i64（常量路径）。失败表示是表达式：取站点程序（其编译期校验错误
    // 必须传播，不得被吞掉）。
    let site_program = sites::current_site_program(desc, param_name)?;
    match compile_int(&value_obj) {
        Ok(n) => Ok((Some(n), None)),
        Err(_) if site_program.is_some() => Ok((None, site_program)),
        Err(_) => Err(ConstructError::Compilation {
            message: format!(
                "field has non-constant {} but no expression program was provided (field index {})",
                param_name, field_index
            ),
        }),
    }
}

/// `arrays.array`：`subcon` 子槽位（递归编译，沿用 field_index）+ `count` 静态/站点 + `discard`。
pub(crate) fn build_array(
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
    // Array 不是位域包装器：子构造器递归使用 bitwise=false。
    let inner_node = (c.compile_child)(c, &subcon_desc, false)?.node;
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
    // 缺失或非 bool 均视为 false。
    let discard: bool = param_attr(c, input.desc, spec, "ArrayDescriptor", "discard")?
        .and_then(|d| compile_bool(&d).ok())
        .unwrap_or(false);
    Ok(BuiltNode {
        node: Node::Array(ArrayNode::new(inner_node, count, discard)),
        meta: instance(),
    })
}
