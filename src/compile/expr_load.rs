//! 层/职责：L5b 表达式程序加载——Python ExprOp 元组 → ExprOp，以及按站点读取表达式程序。

use crate::error::ConstructError;
use crate::expr::{ExprOp, ExprProgram};
use crate::value_gate::{compile_int, compile_str};
use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple};

use super::sites;

/// 将 Python 侧的 ExprOp 元组列表解析为 `Vec<ExprOp>`。
///
/// `parse_expr_ops_from_py` 入口沿用的既有参数错误文案（兼容锁定）。
pub(crate) fn legacy_op_error_text(op: &str, e: &crate::expr::OpParseError) -> String {
    use crate::expr::OpParseError;
    match (op, e) {
        ("getint", OpParseError::MissingArg { msg, .. }) => {
            format!("getint missing index: {}", msg)
        }
        ("getint", OpParseError::NotInt { msg, .. }) => {
            format!("getint index must be int: {}", msg)
        }
        ("const", OpParseError::MissingArg { msg, .. }) => format!("const missing value: {}", msg),
        ("const", OpParseError::NotInt { msg, .. }) => format!("const value must be int: {}", msg),
        (_, other) => other.default_message(),
    }
}
/// Python 侧编译器（`_compile_expr_tree`）将表达式树翻译为后序遍历的元组列表，
/// 通过 FFI 传入 Rust。本函数将每个元组转换为对应的 [`ExprOp`] 枚举变体。
///
/// # 元组格式
///
/// 每个元组为 `(op_name, optional_arg)`：
/// - `("getint", idx)` → [`ExprOp::GetInt`]（idx 是字段索引）
/// - `("const", value)` → [`ExprOp::Const`]（value 是 i64）
/// - `("add",)` / `("sub",)` / ... → 对应的二元/一元运算 [`ExprOp`]
///
/// # 错误
///
/// [`ConstructError::Compilation`]：ops_list 不是列表、元素不是元组、
/// op_name 不在已知列表中、或参数类型不匹配。
pub(crate) fn parse_expr_ops_from_py(
    ops_list: &Bound<'_, PyAny>,
) -> Result<Vec<ExprOp>, ConstructError> {
    let list = ops_list
        .downcast::<PyList>()
        .map_err(|_| ConstructError::Compilation {
            message: format!(
                "expression ops must be a list, got {}",
                ops_list
                    .get_type()
                    .name()
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            ),
        })?;

    let mut ops = Vec::with_capacity(list.len());
    for item in list.iter() {
        let tuple = item
            .downcast::<PyTuple>()
            .map_err(|_| ConstructError::Compilation {
                message: format!(
                    "each ExprOp must be a tuple, got {}",
                    item.get_type()
                        .name()
                        .map(|n| n.to_string())
                        .unwrap_or_default()
                ),
            })?;
        let __v_op_name = tuple.get_item(0).map_err(|e| ConstructError::Compilation {
            message: format!("ExprOp tuple missing op name: {}", e),
        })?;
        let op_name: String =
            compile_str(&__v_op_name).map_err(|e| ConstructError::Compilation {
                message: format!("ExprOp op name must be a string: {}", e),
            })?;
        // 参数错误文本保持本入口**既有口径**（逐字）：`getint missing index: …` / `getint index must be int: …` /
        // `const missing value: …` / `const value must be int: …`；其它 op 用 parse_op 默认文案。
        let op = crate::expr::parse_op(&op_name, tuple)
            .map_err(|e| ConstructError::Compilation {
                message: legacy_op_error_text(&op_name, &e),
            })?
            .ok_or_else(|| ConstructError::Compilation {
                message: format!("unknown ExprOp: {}", op_name),
            })?;
        ops.push(op);
    }
    Ok(ops)
}
/// 辅助：从 desc.attr_name 取 int 常量包装为单 op Const ExprProgram，
/// 或取该描述符 `attr` 站点的程序。
pub(crate) fn compile_int_or_expr_program(
    desc: &Bound<'_, PyAny>,
    attr: &str,
    field_index: usize,
) -> Result<ExprProgram, ConstructError> {
    let val_obj = desc
        .getattr(attr)
        .map_err(|e| ConstructError::Compilation {
            message: format!("Descriptor missing '{}': {}", attr, e),
        })?;
    if let Ok(v) = compile_int(&val_obj) {
        Ok(ExprProgram::new(vec![ExprOp::Const(v)]))
    } else if let Some(prog) = sites::current_site_program(desc, attr)? {
        // 按站点程序直取（消费描述符身份 + site_id）。
        Ok(prog)
    } else {
        Err(ConstructError::Compilation {
            message: format!(
                "ProcessRotateLeft field has non-constant {} but no expression program was provided (field index {})",
                attr, field_index
            ),
        })
    }
}
/// 取描述符 `key` 站点的程序（ProcessXor pad 用）。
pub(crate) fn compile_expr_program_from_desc(
    desc: &Bound<'_, PyAny>,
    key: &str,
    field_index: usize,
) -> Result<ExprProgram, ConstructError> {
    // 按站点程序直取（消费描述符身份 + site_id；ProcessXor 的 pad 站点 site_id="pad"）。
    if let Some(prog) = sites::current_site_program(desc, key)? {
        return Ok(prog);
    }
    Err(ConstructError::Compilation {
        message: format!(
            "ProcessXor field has non-constant {} but no expression program was provided (field index {})",
            key, field_index
        ),
    })
}
