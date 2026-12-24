//! 表达式指令的单一元数据表：名称、元数、栈效应、编译期类型规则与对象栈求值。
//!
//! 运行期指令在 [`OP_TABLE`] 中按名称升序排列；`GetLoop` 只在编译期程序里出现，
//! 由 [`OP_TABLE_COMPILE_ONLY`] 暴露名称，L5b 改写后不进入运行期程序。

// pyo3 0.22 #[pyfunction] 宏展开生成 PyErr.into() 冗余转换（同 constructors/mod.rs、schema.rs）。
#![allow(clippy::useless_conversion)]

use pyo3::prelude::*;

use crate::compile::sites::{LocalTable, SiteType};
use crate::context::Context;
use crate::error::ConstructError;
use crate::expr::ExprOp;

/// 栈操作数元数（不是 op 参数元组的参数个数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arity {
    Nullary,
    Unary,
    Binary,
}

impl Arity {
    /// 从栈弹出的操作数个数。
    pub fn operands(self) -> usize {
        match self {
            Arity::Nullary => 0,
            Arity::Unary => 1,
            Arity::Binary => 2,
        }
    }

    /// Python `op_table()` 使用的稳定字符串编码。
    pub fn as_str(self) -> &'static str {
        match self {
            Arity::Nullary => "nullary",
            Arity::Unary => "unary",
            Arity::Binary => "binary",
        }
    }
}

/// op 参数元组的形态（`parse_op` 解出参数后交给 `OpSpec.build`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpArg {
    /// 无参数元组，如 `("add",)`。
    None,
    /// 一个整数参数，如 `("getint", idx)` / `("const", value)`。
    Int,
    /// 循环槽位：0 = Index，1 = Element。
    LoopSlot,
}

/// 编译期类型环境。
///
/// - `fields`：宿主已编译字段的根类型（按字段索引），`GetInt(idx)` 按它给出读取类型；
///   缺失按 `Int`（`program_result_type` 等无字段上下文的走查）。
/// - `locals`：`GetLocal(i)` 的类型，顺序与运行期 `LocalTable` 一致。
/// - `loop_element`：`GetLoop(Element)` 的类型。加载期改写前元素根类型尚未确定，按
///   `Any` 放行；结果类型推导按 `Object`。
pub struct TypeEnv<'a> {
    pub fields: &'a [SiteType],
    pub locals: &'a [SiteType],
    pub loop_element: SiteType,
}

/// 对象栈求值上下文。
pub struct EvalCtx<'a, 'py> {
    pub py: Python<'py>,
    pub ctx: &'a Context<'py>,
    pub locals: Option<&'a LocalTable>,
}

/// 对象栈：求值过程中持有的 Python 值（owned 引用）。
pub struct EvalStack {
    values: Vec<Py<PyAny>>,
}

impl EvalStack {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            values: Vec::with_capacity(capacity),
        }
    }

    pub fn push(&mut self, value: Py<PyAny>) {
        self.values.push(value);
    }

    /// 弹出一个值；空栈是程序性错误。
    pub fn pop(&mut self) -> Result<Py<PyAny>, ConstructError> {
        self.values
            .pop()
            .ok_or_else(|| ConstructError::ExprStackUnderflow {
                path: String::new(),
            })
    }
}

pub type TypeResultFn = fn(&ExprOp, &TypeEnv<'_>, &[SiteType]) -> Option<SiteType>;
pub type EvalFn = fn(&ExprOp, &mut EvalStack, &EvalCtx<'_, '_>) -> Result<(), ConstructError>;

/// 一条指令的全部元数据。
pub struct OpSpec {
    /// 稳定字符串编码（Python 收集器发射的元组名）。
    pub name: &'static str,
    pub arity: Arity,
    /// 对栈深度的净效果（`+1` 压入、`0` 弹一压一、`-1` 弹二压一）。
    pub stack_effect: i8,
    /// 参数元组形态。
    pub arg: OpArg,
    /// 编译期类型规则：取操作数类型，返回结果类型；`None` 表示类型拒绝或下标越界。
    pub result: TypeResultFn,
    /// 对象栈求值（Py 值，含 `GetLocal` / `ToBool` 等对象 op）。
    pub eval: EvalFn,
    /// 从解析出的整数参数构建指令（无参数 op 忽略参数）。
    pub build: fn(i64) -> ExprOp,
}

fn result_int(_op: &ExprOp, _env: &TypeEnv<'_>, _operands: &[SiteType]) -> Option<SiteType> {
    Some(SiteType::Int)
}

fn result_get_int(op: &ExprOp, env: &TypeEnv<'_>, _operands: &[SiteType]) -> Option<SiteType> {
    let ExprOp::GetInt(idx) = *op else {
        return None;
    };
    Some(match env.fields.get(idx).copied() {
        Some(t @ (SiteType::Bytes | SiteType::Object)) => t,
        _ => SiteType::Int,
    })
}

fn result_get_field(_op: &ExprOp, _env: &TypeEnv<'_>, _operands: &[SiteType]) -> Option<SiteType> {
    Some(SiteType::Object)
}

fn result_get_local(op: &ExprOp, env: &TypeEnv<'_>, _operands: &[SiteType]) -> Option<SiteType> {
    let ExprOp::GetLocal(i) = *op else {
        return None;
    };
    env.locals.get(i as usize).copied()
}

fn result_get_loop(op: &ExprOp, env: &TypeEnv<'_>, _operands: &[SiteType]) -> Option<SiteType> {
    let ExprOp::GetLoop(slot) = *op else {
        return None;
    };
    match slot {
        0 => Some(SiteType::Int),
        1 => Some(env.loop_element),
        _ => None,
    }
}

fn result_to_bool(_op: &ExprOp, _env: &TypeEnv<'_>, _operands: &[SiteType]) -> Option<SiteType> {
    Some(SiteType::Bool)
}

fn result_unary_int(_op: &ExprOp, _env: &TypeEnv<'_>, operands: &[SiteType]) -> Option<SiteType> {
    matches!(operands.first(), Some(SiteType::Int | SiteType::Any)).then_some(SiteType::Int)
}

fn result_binary_int(_op: &ExprOp, _env: &TypeEnv<'_>, operands: &[SiteType]) -> Option<SiteType> {
    operands
        .iter()
        .all(|t| matches!(t, SiteType::Int | SiteType::Any))
        .then_some(SiteType::Int)
}

fn build_get_int(v: i64) -> ExprOp {
    ExprOp::GetInt(v as usize)
}

fn build_const(v: i64) -> ExprOp {
    ExprOp::Const(v)
}

fn build_get_field(v: i64) -> ExprOp {
    ExprOp::GetField(v as usize)
}

fn build_get_local(v: i64) -> ExprOp {
    ExprOp::GetLocal(v as u32)
}

fn build_get_loop(v: i64) -> ExprOp {
    ExprOp::GetLoop(v as u8)
}

fn pop_int(stack: &mut EvalStack, py: Python<'_>) -> Result<i64, ConstructError> {
    let value = stack.pop()?;
    crate::value_gate::exact_int(value.bind(py)).ok_or_else(|| ConstructError::Generic {
        message: "object value cannot participate in arithmetic".to_string(),
        path: String::new(),
    })
}

fn eval_get_int(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let ExprOp::GetInt(idx) = *op else {
        return Err(invariant_op(op));
    };
    stack.push(cx.ctx.get_field_at(idx, cx.py)?.unbind());
    Ok(())
}

fn eval_get_field(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let ExprOp::GetField(idx) = *op else {
        return Err(invariant_op(op));
    };
    stack.push(cx.ctx.get_field_at(idx, cx.py)?.unbind());
    Ok(())
}

fn eval_const(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let ExprOp::Const(v) = *op else {
        return Err(invariant_op(op));
    };
    stack.push(v.into_py(cx.py).into_any());
    Ok(())
}

fn eval_get_local(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let ExprOp::GetLocal(i) = *op else {
        return Err(invariant_op(op));
    };
    let table = cx
        .locals
        .or_else(|| cx.ctx.field_locals().map(|a| a.as_ref()));
    let entry = table
        .and_then(|t| t.get(i))
        .ok_or_else(|| ConstructError::Generic {
            message: format!("GetLocal({}) index out of range or no locals table", i),
            path: String::new(),
        })?;
    let name = entry.name.clone_ref(cx.py);
    match cx
        .ctx
        .get_resolved(&crate::expr::ResolvedRef::Local(name), cx.py)
    {
        Some(v) => {
            stack.push(v.unbind());
            Ok(())
        }
        None => Err(ConstructError::ExprFieldMissing {
            field: entry
                .name
                .bind(cx.py)
                .to_cow()
                .map(|c| c.to_string())
                .unwrap_or_default(),
            path: String::new(),
        }),
    }
}

fn eval_get_loop(
    op: &ExprOp,
    _stack: &mut EvalStack,
    _cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let ExprOp::GetLoop(slot) = *op else {
        return Err(invariant_op(op));
    };
    Err(ConstructError::Generic {
        message: format!("GetLoop({}) must be rewritten at compile time", slot),
        path: String::new(),
    })
}

fn eval_to_bool(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    if !matches!(op, ExprOp::ToBool) {
        return Err(invariant_op(op));
    }
    let value = stack.pop()?;
    let path = crate::path::Path::new();
    let truthy = crate::call_user::call_user_with(
        cx.py,
        crate::call_user::CallSite::ValueNormalize,
        &path,
        || value.bind(cx.py).is_truthy(),
        |e, p| ConstructError::Generic {
            message: format!("ToBool: bool() failed: {}", e),
            path: p.to_string(),
        },
    )?;
    stack.push(truthy.into_py(cx.py).into_any());
    Ok(())
}

fn eval_unary_int(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let a = pop_int(stack, cx.py)?;
    let result = crate::expr::apply_unary_int(*op, a)?;
    stack.push(result.into_py(cx.py).into_any());
    Ok(())
}

fn eval_binary_int(
    op: &ExprOp,
    stack: &mut EvalStack,
    cx: &EvalCtx<'_, '_>,
) -> Result<(), ConstructError> {
    let b = pop_int(stack, cx.py)?;
    let a = pop_int(stack, cx.py)?;
    let result = crate::expr::apply_binary_int(*op, a, b)?;
    stack.push(result.into_py(cx.py).into_any());
    Ok(())
}

/// `eval` 收到与自身表项不一致的指令只可能是表接线错误；按 Invariant 失败而不是 panic。
fn invariant_op(op: &ExprOp) -> ConstructError {
    ConstructError::Generic {
        message: format!("expression op {:?} dispatched to the wrong table entry", op),
        path: String::new(),
    }
}

// 宏只服务于同一张表的重复行；显式 `build` 闭包保持每个变体可见。
macro_rules! binary_spec {
    ($spec:ident, $name:literal, $variant:ident) => {
        static $spec: OpSpec = OpSpec {
            name: $name,
            arity: Arity::Binary,
            stack_effect: -1,
            arg: OpArg::None,
            result: result_binary_int,
            eval: eval_binary_int,
            build: |_| ExprOp::$variant,
        };
    };
}

macro_rules! unary_spec {
    ($spec:ident, $name:literal, $variant:ident) => {
        static $spec: OpSpec = OpSpec {
            name: $name,
            arity: Arity::Unary,
            stack_effect: 0,
            arg: OpArg::None,
            result: result_unary_int,
            eval: eval_unary_int,
            build: |_| ExprOp::$variant,
        };
    };
}

binary_spec!(ADD_SPEC, "add", Add);
binary_spec!(BITAND_SPEC, "bitand", BitAnd);
binary_spec!(BITOR_SPEC, "bitor", BitOr);
binary_spec!(BITXOR_SPEC, "bitxor", BitXor);
binary_spec!(EQ_SPEC, "eq", Eq);
binary_spec!(FLOORDIV_SPEC, "floordiv", FloorDiv);
binary_spec!(GE_SPEC, "ge", Ge);
binary_spec!(GT_SPEC, "gt", Gt);
binary_spec!(LE_SPEC, "le", Le);
binary_spec!(LT_SPEC, "lt", Lt);
binary_spec!(MOD_SPEC, "mod", Mod);
binary_spec!(MUL_SPEC, "mul", Mul);
binary_spec!(NE_SPEC, "ne", Ne);
binary_spec!(SHL_SPEC, "shl", Shl);
binary_spec!(SHR_SPEC, "shr", Shr);
binary_spec!(SUB_SPEC, "sub", Sub);
unary_spec!(NEG_SPEC, "neg", Neg);
unary_spec!(NOT_SPEC, "not", Not);

static CONST_SPEC: OpSpec = OpSpec {
    name: "const",
    arity: Arity::Nullary,
    stack_effect: 1,
    arg: OpArg::Int,
    result: result_int,
    eval: eval_const,
    build: build_const,
};

static GETFIELD_SPEC: OpSpec = OpSpec {
    name: "getfield",
    arity: Arity::Nullary,
    stack_effect: 1,
    arg: OpArg::Int,
    result: result_get_field,
    eval: eval_get_field,
    build: build_get_field,
};

static GETINT_SPEC: OpSpec = OpSpec {
    name: "getint",
    arity: Arity::Nullary,
    stack_effect: 1,
    arg: OpArg::Int,
    result: result_get_int,
    eval: eval_get_int,
    build: build_get_int,
};

static GETLOCAL_SPEC: OpSpec = OpSpec {
    name: "getlocal",
    arity: Arity::Nullary,
    stack_effect: 1,
    arg: OpArg::Int,
    result: result_get_local,
    eval: eval_get_local,
    build: build_get_local,
};

static TOBOOL_SPEC: OpSpec = OpSpec {
    name: "tobool",
    arity: Arity::Unary,
    stack_effect: 0,
    arg: OpArg::None,
    result: result_to_bool,
    eval: eval_to_bool,
    build: |_| ExprOp::ToBool,
};

/// 只进入编译期程序、由 L5b 改写的指令名（当前只有 `GetLoop`）。
pub static OP_TABLE_COMPILE_ONLY: &[&str] = &[GETLOOP_NAME];

const GETLOOP_NAME: &str = "getloop";

static GETLOOP_SPEC: OpSpec = OpSpec {
    name: GETLOOP_NAME,
    arity: Arity::Nullary,
    stack_effect: 1,
    arg: OpArg::LoopSlot,
    result: result_get_loop,
    eval: eval_get_loop,
    build: build_get_loop,
};

/// 运行期 op 表，按 `name` 升序（`op_by_name` 二分查找）。
pub static OP_TABLE: &[&OpSpec] = &[
    &ADD_SPEC,
    &BITAND_SPEC,
    &BITOR_SPEC,
    &BITXOR_SPEC,
    &CONST_SPEC,
    &EQ_SPEC,
    &FLOORDIV_SPEC,
    &GE_SPEC,
    &GETFIELD_SPEC,
    &GETINT_SPEC,
    &GETLOCAL_SPEC,
    &GT_SPEC,
    &LE_SPEC,
    &LT_SPEC,
    &MOD_SPEC,
    &MUL_SPEC,
    &NE_SPEC,
    &NEG_SPEC,
    &NOT_SPEC,
    &SHL_SPEC,
    &SHR_SPEC,
    &SUB_SPEC,
    &TOBOOL_SPEC,
];

/// 按规范名称查运行期 op（不含 compile-only 指令）。
pub fn op_by_name(name: &str) -> Option<&'static OpSpec> {
    OP_TABLE
        .binary_search_by(|spec| spec.name.cmp(name))
        .ok()
        .map(|i| OP_TABLE[i])
}

/// 按规范名称查 compile-only 指令的元数据。
///
/// 当前只有 `GetLoop`；新增第二个 compile-only op 时要按名返回对应 spec（并同步
/// `OP_TABLE_COMPILE_ONLY` 与测试），不能继续复用 `GETLOOP_SPEC`。
pub fn compile_only_by_name(name: &str) -> Option<&'static OpSpec> {
    if !OP_TABLE_COMPILE_ONLY.contains(&name) || name != GETLOOP_SPEC.name {
        return None;
    }
    Some(&GETLOOP_SPEC)
}

/// 导出表达式 op 表（`name` / `arity`）与 compile-only 指令名称。
///
/// Python `_ops` 模块以此构建只读视图，不维护第二份名称表。
#[pyfunction]
pub fn op_table(py: Python<'_>) -> PyResult<Py<pyo3::types::PyDict>> {
    let table = pyo3::types::PyDict::new_bound(py);
    let ops: Vec<(&'static str, &'static str)> = OP_TABLE
        .iter()
        .map(|spec| (spec.name, spec.arity.as_str()))
        .collect();
    table.set_item("ops", ops)?;
    table.set_item("compile_only", OP_TABLE_COMPILE_ONLY.to_vec())?;
    Ok(table.unbind())
}

impl ExprOp {
    /// op 的规范名称（唯一名称来源是 op 表）。
    pub fn name(&self) -> &'static str {
        self.spec().name
    }

    /// op 的元数据；匹配穷尽所有变体（`GetLoop` 取 compile-only 表项）。
    pub fn spec(&self) -> &'static OpSpec {
        match self {
            ExprOp::GetInt(_) => &GETINT_SPEC,
            ExprOp::Const(_) => &CONST_SPEC,
            ExprOp::Add => &ADD_SPEC,
            ExprOp::Sub => &SUB_SPEC,
            ExprOp::Mul => &MUL_SPEC,
            ExprOp::FloorDiv => &FLOORDIV_SPEC,
            ExprOp::Mod => &MOD_SPEC,
            ExprOp::BitAnd => &BITAND_SPEC,
            ExprOp::BitOr => &BITOR_SPEC,
            ExprOp::BitXor => &BITXOR_SPEC,
            ExprOp::Shl => &SHL_SPEC,
            ExprOp::Shr => &SHR_SPEC,
            ExprOp::Neg => &NEG_SPEC,
            ExprOp::Not => &NOT_SPEC,
            ExprOp::Eq => &EQ_SPEC,
            ExprOp::Ne => &NE_SPEC,
            ExprOp::Lt => &LT_SPEC,
            ExprOp::Le => &LE_SPEC,
            ExprOp::Gt => &GT_SPEC,
            ExprOp::Ge => &GE_SPEC,
            ExprOp::GetLocal(_) => &GETLOCAL_SPEC,
            ExprOp::GetField(_) => &GETFIELD_SPEC,
            ExprOp::GetLoop(_) => &GETLOOP_SPEC,
            ExprOp::ToBool => &TOBOOL_SPEC,
        }
    }
}

/// 用表元数据走查一段指令的栈类型；成功返回唯一栈顶类型。
///
/// 返回的错误不含站点后缀，调用方按站点包装。字段索引/只写等站点级前提由加载入口
/// 先行检查；`GetLocal` 下标越界与对象参与算术在这里按表规则拒绝。
pub fn walk_types(ops: &[ExprOp], env: &TypeEnv<'_>) -> Result<SiteType, String> {
    let mut stack: Vec<SiteType> = Vec::new();
    for op in ops {
        let spec = op.spec();
        let operands = spec.arity.operands();
        if stack.len() < operands {
            return Err(match spec.arity {
                Arity::Nullary => format!("{}: stack underflow", spec.name),
                Arity::Unary if matches!(op, ExprOp::ToBool) => "ToBool: stack underflow".into(),
                Arity::Unary => "unary op: stack underflow".into(),
                Arity::Binary => "binary op: stack underflow".into(),
            });
        }
        let start = stack.len() - operands;
        let result = (spec.result)(op, env, &stack[start..]);
        let Some(result) = result else {
            return Err(type_rule_error(op, env, &stack[start..]));
        };
        stack.truncate(start);
        stack.push(result);
    }
    if stack.len() != 1 {
        return Err(format!(
            "expression leaves {} values on the stack (expected 1)",
            stack.len()
        ));
    }
    Ok(stack[0])
}

fn type_rule_error(op: &ExprOp, env: &TypeEnv<'_>, operands: &[SiteType]) -> String {
    match op {
        ExprOp::GetLocal(i) => {
            format!(
                "GetLocal({}) index out of range (locals={})",
                i,
                env.locals.len()
            )
        }
        ExprOp::GetLoop(slot) => {
            format!("GetLoop({}) slot must be 0 (Index) or 1 (Element)", slot)
        }
        _ => match operands
            .iter()
            .find(|t| !matches!(t, SiteType::Int | SiteType::Any))
        {
            Some(t) => format!(
                "object value cannot participate in arithmetic: {:?} operand",
                t
            ),
            None => format!("{} rejected operand types {:?}", op.name(), operands),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::sites::{LocalEntry, SiteType as T};
    use crate::expr::{eval_expr_any_with_locals, eval_expr_bool, eval_expr_int, ExprProgram};
    use pyo3::types::{PyList, PyString, PyTuple};

    type TableEntry = (&'static str, OpArg, fn(i64) -> ExprOp);

    fn all_variants() -> Vec<ExprOp> {
        vec![
            ExprOp::GetInt(0),
            ExprOp::Const(0),
            ExprOp::Add,
            ExprOp::Sub,
            ExprOp::Mul,
            ExprOp::FloorDiv,
            ExprOp::Mod,
            ExprOp::BitAnd,
            ExprOp::BitOr,
            ExprOp::BitXor,
            ExprOp::Shl,
            ExprOp::Shr,
            ExprOp::Neg,
            ExprOp::Not,
            ExprOp::Eq,
            ExprOp::Ne,
            ExprOp::Lt,
            ExprOp::Le,
            ExprOp::Gt,
            ExprOp::Ge,
            ExprOp::GetLocal(0),
            ExprOp::GetField(0),
            ExprOp::GetLoop(0),
            ExprOp::ToBool,
        ]
    }

    #[test]
    fn runtime_table_is_sorted_unique_and_resolvable() {
        let names: Vec<&str> = OP_TABLE.iter().map(|s| s.name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, names, "OP_TABLE must be sorted and unique");
        for spec in OP_TABLE {
            let found = op_by_name(spec.name).expect("name resolves");
            assert!(std::ptr::eq(found, *spec), "{}", spec.name);
        }
        assert!(op_by_name("getloop").is_none());
        assert!(op_by_name("bogus").is_none());
    }

    #[test]
    fn every_variant_has_a_spec_and_getloop_is_compile_only() {
        for op in all_variants() {
            let spec = op.spec();
            let in_runtime = OP_TABLE.iter().any(|s| std::ptr::eq(*s, spec));
            if matches!(op, ExprOp::GetLoop(_)) {
                assert!(!in_runtime);
                assert!(OP_TABLE_COMPILE_ONLY.contains(&spec.name));
                let found = compile_only_by_name(spec.name).expect("compile-only spec");
                assert!(std::ptr::eq(found, spec));
            } else {
                assert!(in_runtime, "{} missing from OP_TABLE", spec.name);
                assert!(!OP_TABLE_COMPILE_ONLY.contains(&spec.name));
                let found = op_by_name(spec.name).expect("runtime spec");
                assert!(std::ptr::eq(found, spec));
            }
        }
        let runtime_names: Vec<&str> = OP_TABLE.iter().map(|s| s.name).collect();
        let mut variant_names: Vec<&str> = all_variants()
            .iter()
            .filter(|op| !matches!(op, ExprOp::GetLoop(_)))
            .map(|op| op.name())
            .collect();
        variant_names.sort_unstable();
        assert_eq!(variant_names, runtime_names);
        assert_eq!(OP_TABLE_COMPILE_ONLY, &["getloop"][..]);
    }

    #[test]
    fn stack_effects_match_arity_and_compute_max_stack() {
        for spec in OP_TABLE {
            let expected_effect = match spec.arity {
                Arity::Nullary => 1,
                Arity::Unary => 0,
                Arity::Binary => -1,
            };
            assert_eq!(spec.stack_effect, expected_effect, "{}", spec.name);
            let op = (spec.build)(0);
            let (program, expected_depth) = match spec.arity {
                Arity::Nullary => (vec![op], 1),
                Arity::Unary => (vec![ExprOp::Const(1), op], 1),
                Arity::Binary => (vec![ExprOp::Const(1), ExprOp::Const(2), op], 2),
            };
            assert_eq!(
                crate::expr::compute_max_stack(&program),
                expected_depth,
                "{}",
                spec.name
            );
        }
        assert_eq!(crate::expr::compute_max_stack(&[ExprOp::GetLoop(0)]), 1);
        assert_eq!(ExprOp::GetLoop(0).spec().stack_effect, 1);
    }

    #[test]
    fn names_roundtrip_for_every_table_entry() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let mut entries: Vec<TableEntry> =
                OP_TABLE.iter().map(|s| (s.name, s.arg, s.build)).collect();
            entries.push((GETLOOP_SPEC.name, GETLOOP_SPEC.arg, GETLOOP_SPEC.build));
            for (name, arg, build) in entries {
                let arg_value = match arg {
                    OpArg::None => 0,
                    OpArg::Int => 5,
                    OpArg::LoopSlot => 1,
                };
                let code = match arg {
                    OpArg::None => format!("[('{}',)]", name),
                    _ => format!("[('{}', {})]", name, arg_value),
                };
                let list = py.eval_bound(&code, None, None).unwrap();
                let tuple = list
                    .downcast::<PyList>()
                    .unwrap()
                    .get_item(0)
                    .unwrap()
                    .downcast_into::<PyTuple>()
                    .unwrap();
                assert_eq!(
                    crate::expr::parse_op(name, &tuple).unwrap(),
                    Some(build(arg_value)),
                    "{}",
                    name
                );
            }
            assert_eq!(
                crate::expr::parse_op(
                    "getloop",
                    &PyTuple::new_bound(
                        py,
                        [
                            PyString::new_bound(py, "getloop").into_any(),
                            2i64.into_py(py).into_bound(py)
                        ]
                    )
                )
                .unwrap_err()
                .default_message(),
                "getloop slot must be 0 (Index) or 1 (Element), got 2"
            );
        });
    }

    #[test]
    fn walk_types_applies_table_rules() {
        let env = TypeEnv {
            fields: &[T::Bytes, T::Int],
            locals: &[T::Int, T::Bytes, T::Object],
            loop_element: T::Any,
        };
        let ok = |ops: &[ExprOp]| walk_types(ops, &env).unwrap();
        let err = |ops: &[ExprOp]| walk_types(ops, &env).unwrap_err();

        assert_eq!(ok(&[ExprOp::Const(1)]), T::Int);
        // GetInt 读取字段根类型；Bytes 字段参与算术在编译期拒绝。
        assert_eq!(
            ok(&[ExprOp::GetInt(1), ExprOp::GetLocal(0), ExprOp::Add]),
            T::Int
        );
        assert_eq!(
            err(&[ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Add]),
            "object value cannot participate in arithmetic: Bytes operand"
        );
        // GetField / GetLocal(Object) 仅终值或 ToBool。
        assert_eq!(ok(&[ExprOp::GetField(0)]), T::Object);
        assert_eq!(
            err(&[ExprOp::GetField(0), ExprOp::Const(1), ExprOp::Add]),
            "object value cannot participate in arithmetic: Object operand"
        );
        assert_eq!(ok(&[ExprOp::GetField(0), ExprOp::ToBool]), T::Bool);
        assert_eq!(
            ok(&[ExprOp::GetLocal(0), ExprOp::Const(1), ExprOp::Add]),
            T::Int
        );
        assert_eq!(ok(&[ExprOp::GetLocal(1)]), T::Bytes);
        assert_eq!(
            err(&[ExprOp::GetLocal(1), ExprOp::Neg]),
            "object value cannot participate in arithmetic: Bytes operand"
        );
        assert_eq!(
            err(&[ExprOp::GetLocal(2), ExprOp::Const(1), ExprOp::Add]),
            "object value cannot participate in arithmetic: Object operand"
        );
        assert_eq!(ok(&[ExprOp::GetLocal(0), ExprOp::ToBool]), T::Bool);
        assert_eq!(
            err(&[ExprOp::GetLocal(3), ExprOp::ToBool]),
            "GetLocal(3) index out of range (locals=3)"
        );
        // GetLoop：加载期 Element 按 Any 放行；结果类型推导按 Object（见 program_result_type）。
        assert_eq!(ok(&[ExprOp::GetLoop(0)]), T::Int);
        assert_eq!(ok(&[ExprOp::GetLoop(1)]), T::Any);
        assert_eq!(
            err(&[ExprOp::GetLoop(2)]),
            "GetLoop(2) slot must be 0 (Index) or 1 (Element)"
        );
        // 栈下溢与最终栈深校验。
        assert_eq!(err(&[ExprOp::Add]), "binary op: stack underflow");
        assert_eq!(err(&[ExprOp::Neg]), "unary op: stack underflow");
        assert_eq!(err(&[ExprOp::ToBool]), "ToBool: stack underflow");
        assert!(err(&[ExprOp::Const(1), ExprOp::Const(2)]).contains("leaves 2 values"));

        let object_env = TypeEnv {
            loop_element: T::Object,
            ..env
        };
        assert_eq!(
            walk_types(&[ExprOp::GetLoop(1)], &object_env),
            Ok(T::Object)
        );
        assert!(crate::compile::sites::program_result_type(&[ExprOp::GetLoop(2)]).is_none());
        assert_eq!(
            crate::compile::sites::program_result_type(&[ExprOp::GetLoop(1)]),
            Some(T::Object)
        );
        // Computed 的 site_type 推导同样按表：合法结果不变；对象参与算术的非法程序不再被推成
        // Int（返回 None，由调用方退化为 Any）。这类程序在 load_site_program 已被拒绝，不影响
        // 正常可加载程序。
        assert_eq!(
            crate::compile::sites::program_result_type(&[
                ExprOp::GetInt(0),
                ExprOp::Const(1),
                ExprOp::Add
            ]),
            Some(T::Int)
        );
        assert_eq!(
            crate::compile::sites::program_result_type(&[ExprOp::GetField(0), ExprOp::ToBool]),
            Some(T::Bool)
        );
        assert_eq!(
            crate::compile::sites::program_result_type(&[ExprOp::Const(1)]),
            Some(T::Int)
        );
        assert_eq!(
            crate::compile::sites::program_result_type(&[
                ExprOp::GetField(0),
                ExprOp::Const(1),
                ExprOp::Add
            ]),
            None
        );
        assert_eq!(
            crate::compile::sites::program_result_type(&[
                ExprOp::GetLocal(0),
                ExprOp::Const(1),
                ExprOp::Add
            ]),
            None
        );
    }

    fn make_ctx<'py>(py: Python<'py>, entries: &[(&str, i64)]) -> Context<'py> {
        let mut ctx = Context::new_root(py).expect("new_root");
        ctx.init_expr_values(entries.len());
        for (idx, (name, value)) in entries.iter().enumerate() {
            let key = PyString::new_bound(py, name).unbind();
            let val = (*value).into_py(py);
            ctx.set_field_at(idx, &key, val.bind(py), py)
                .expect("set_field_at");
        }
        ctx
    }

    fn eval_spec(
        program: &[ExprOp],
        ctx: &Context<'_>,
        py: Python<'_>,
        locals: Option<&LocalTable>,
    ) -> Result<Py<PyAny>, ConstructError> {
        let mut stack = EvalStack::with_capacity(16);
        let cx = EvalCtx { py, ctx, locals };
        for op in program {
            (op.spec().eval)(op, &mut stack, &cx)?;
        }
        stack.pop()
    }

    #[test]
    fn vm_matches_spec_eval_for_every_op() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let mut ctx = make_ctx(py, &[("a", 7)]);
            let table = std::sync::Arc::new(LocalTable {
                entries: vec![LocalEntry {
                    name: PyString::new_bound(py, "x").unbind(),
                    ty: T::Int,
                }]
                .into(),
            });
            let mut scope = ctx.push_locals(py).unwrap();
            scope
                .set_local(
                    &PyString::new_bound(py, "x"),
                    &7i64.into_py(py).into_bound(py),
                )
                .unwrap();
            scope.set_field_locals(Some(table.clone()));
            let scoped: &Context<'_> = &scope;

            for spec in OP_TABLE {
                match spec.arity {
                    Arity::Binary => {
                        let program = vec![ExprOp::Const(7), ExprOp::Const(3), (spec.build)(0)];
                        let vm = eval_expr_int(&ExprProgram::new(program.clone()), scoped, py)
                            .unwrap_or_else(|e| panic!("{} vm: {}", spec.name, e));
                        let via = eval_spec(&program, scoped, py, None)
                            .unwrap_or_else(|e| panic!("{} table: {}", spec.name, e));
                        assert_eq!(via.bind(py).extract::<i64>().unwrap(), vm, "{}", spec.name);
                    }
                    Arity::Unary if spec.name == "tobool" => {
                        for (input, expected) in [(0i64, false), (5, true)] {
                            let program = vec![ExprOp::Const(input), ExprOp::ToBool];
                            let via = eval_spec(&program, scoped, py, None).unwrap();
                            assert_eq!(via.bind(py).extract::<bool>().unwrap(), expected);
                            let vm =
                                eval_expr_bool(&ExprProgram::new(program), scoped, py).unwrap();
                            assert_eq!(vm, expected);
                        }
                    }
                    Arity::Unary => {
                        let program = vec![ExprOp::Const(5), (spec.build)(0)];
                        let vm = eval_expr_int(&ExprProgram::new(program.clone()), scoped, py)
                            .unwrap_or_else(|e| panic!("{} vm: {}", spec.name, e));
                        let via = eval_spec(&program, scoped, py, None).unwrap();
                        assert_eq!(via.bind(py).extract::<i64>().unwrap(), vm, "{}", spec.name);
                    }
                    Arity::Nullary => {}
                }
            }

            // 读取类 op：字段 / 局部 / 循环。
            let getint = vec![ExprOp::GetInt(0)];
            assert_eq!(
                eval_expr_int(&ExprProgram::new(getint.clone()), scoped, py).unwrap(),
                7
            );
            assert_eq!(
                eval_spec(&getint, scoped, py, None)
                    .unwrap()
                    .bind(py)
                    .extract::<i64>()
                    .unwrap(),
                7
            );
            let getfield = vec![ExprOp::GetField(0)];
            assert_eq!(
                eval_expr_any_with_locals(&ExprProgram::new(getfield.clone()), scoped, py, None,)
                    .unwrap()
                    .bind(py)
                    .extract::<i64>()
                    .unwrap(),
                7
            );
            assert_eq!(
                eval_spec(&getfield, scoped, py, None)
                    .unwrap()
                    .bind(py)
                    .extract::<i64>()
                    .unwrap(),
                7
            );
            let getlocal = vec![ExprOp::GetLocal(0), ExprOp::Const(1), ExprOp::Add];
            let via = eval_spec(&getlocal, scoped, py, Some(&table)).unwrap();
            assert_eq!(via.bind(py).extract::<i64>().unwrap(), 8);
            assert_eq!(
                eval_expr_int(&ExprProgram::new(getlocal.clone()), scoped, py).unwrap(),
                8
            );
            // 运行期 GetLocal 越界 / 无表（Invariant）。
            let empty_table = LocalTable {
                entries: Vec::new().into(),
            };
            let e = eval_spec(&[ExprOp::GetLocal(0)], scoped, py, Some(&empty_table)).unwrap_err();
            assert!(
                matches!(e, ConstructError::Generic { .. })
                    && e.to_string().contains("out of range"),
                "{}",
                e
            );
            let plain = make_ctx(py, &[]);
            let e = eval_spec(&[ExprOp::GetLocal(0)], &plain, py, None).unwrap_err();
            assert!(e.to_string().contains("no locals table"), "{}", e);
            // GetLoop 未改写到运行期：Generic。
            let e = eval_spec(&[ExprOp::GetLoop(0)], scoped, py, None).unwrap_err();
            assert!(
                matches!(e, ConstructError::Generic { .. })
                    && e.to_string().contains("rewritten at compile time"),
                "{}",
                e
            );
            scope.set_field_locals(None);
            drop(scope);
        });
    }

    #[test]
    fn vm_and_table_report_the_same_error_category() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let ctx = make_ctx(py, &[]);
            let cases: Vec<(ExprOp, i64, i64, &str)> = vec![
                (ExprOp::Add, i64::MAX, 1, "overflow"),
                (ExprOp::Sub, i64::MIN, 1, "overflow"),
                (ExprOp::Mul, i64::MAX, 2, "overflow"),
                (ExprOp::FloorDiv, 1, 0, "divzero"),
                (ExprOp::FloorDiv, i64::MIN, -1, "overflow"),
                (ExprOp::Mod, 1, 0, "divzero"),
                (ExprOp::Shl, 1, -1, "context"),
                (ExprOp::Shl, 1, 64, "overflow"),
                (ExprOp::Shl, 1, 63, "overflow"),
                (ExprOp::Shr, 1, -1, "context"),
                (ExprOp::Shr, 1, 64, "overflow"),
            ];
            for (op, a, b, kind) in cases {
                let program = vec![ExprOp::Const(a), ExprOp::Const(b), op];
                let vm = eval_expr_int(&ExprProgram::new(program.clone()), &ctx, py)
                    .expect_err("vm overflow/divzero/shift must fail");
                let via = eval_spec(&program, &ctx, py, None)
                    .expect_err("table overflow/divzero/shift must fail");
                assert_eq!(
                    std::mem::discriminant(&vm),
                    std::mem::discriminant(&via),
                    "{:?} ({})",
                    op,
                    kind
                );
                match kind {
                    "overflow" => {
                        assert!(matches!(vm, ConstructError::ExprOverflow { .. }));
                        assert!(matches!(via, ConstructError::ExprOverflow { .. }));
                    }
                    "divzero" => {
                        assert!(matches!(vm, ConstructError::ExprDivByZero { .. }));
                        assert!(matches!(via, ConstructError::ExprDivByZero { .. }));
                    }
                    "context" => {
                        assert!(matches!(vm, ConstructError::ExprContext { .. }));
                        assert!(matches!(via, ConstructError::ExprContext { .. }));
                    }
                    _ => unreachable!(),
                }
            }
            let neg = vec![ExprOp::Const(i64::MIN), ExprOp::Neg];
            let vm = eval_expr_int(&ExprProgram::new(neg.clone()), &ctx, py).unwrap_err();
            let via = eval_spec(&neg, &ctx, py, None).unwrap_err();
            assert_eq!(std::mem::discriminant(&vm), std::mem::discriminant(&via));
            assert!(matches!(vm, ConstructError::ExprOverflow { .. }));
            assert!(matches!(via, ConstructError::ExprOverflow { .. }));
            // 对象参与算术：VM 的对象栈路径与表求值同类别。
            let bytes = pyo3::types::PyBytes::new_bound(py, b"x").into_any();
            let mut obj_ctx = make_ctx(py, &[]);
            obj_ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "a").unbind();
            obj_ctx
                .set_field_at(0, &key, &bytes, py)
                .expect("set bytes");
            let program = vec![ExprOp::GetField(0), ExprOp::Const(1), ExprOp::Add];
            let vm =
                eval_expr_any_with_locals(&ExprProgram::new(program.clone()), &obj_ctx, py, None)
                    .unwrap_err();
            let via = eval_spec(&program, &obj_ctx, py, None).unwrap_err();
            assert!(matches!(vm, ConstructError::Generic { .. }));
            assert!(matches!(via, ConstructError::Generic { .. }));
            assert!(vm.to_string().contains("object value cannot participate"));
            assert!(via.to_string().contains("object value cannot participate"));
        });
    }

    #[test]
    fn three_op_compare_fast_path_matches_object_stack() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let ctx = make_ctx(py, &[("a", 7), ("b", 3)]);
            for cmp in [
                ExprOp::Eq,
                ExprOp::Ne,
                ExprOp::Lt,
                ExprOp::Le,
                ExprOp::Gt,
                ExprOp::Ge,
            ] {
                for program in [
                    vec![ExprOp::GetInt(0), ExprOp::Const(3), cmp],
                    vec![ExprOp::GetInt(0), ExprOp::GetInt(1), cmp],
                ] {
                    let vm = eval_expr_int(&ExprProgram::new(program.clone()), &ctx, py).unwrap();
                    let via = eval_spec(&program, &ctx, py, None)
                        .unwrap()
                        .bind(py)
                        .extract::<i64>()
                        .unwrap();
                    assert_eq!(vm, via, "{:?} / {:?}", cmp, program);
                }
            }
            // 3-op 非比较程序（如 a + b）不命中比较快速形状，仍由通用 VM 求值。
            let add = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Add]);
            assert_eq!(eval_expr_int(&add, &ctx, py).unwrap(), 10);
        });
    }

    fn error_tag(e: &ConstructError) -> &'static str {
        match e {
            ConstructError::ExprOverflow { .. } => "overflow",
            ConstructError::ExprDivByZero { .. } => "divzero",
            ConstructError::ExprContext { .. } => "context",
            ConstructError::ExprFieldMissing { .. } => "field_missing",
            ConstructError::ExprType { .. } => "type",
            ConstructError::Generic { .. } => "generic",
            ConstructError::User { .. } => "user",
            _ => "other",
        }
    }

    /// 对象栈（GetLocal / GetField 作为操作数）与 i64 VM 在相同数值输入上的结果/错误类别
    /// 必须一致：负数 floor 整除/取余、最小整数边界、移位、溢出、除零/取模零。
    #[test]
    fn object_stack_arithmetic_matches_i64_vm_matrix() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let mut ctx = make_ctx(py, &[("a", 0)]);
            let table = std::sync::Arc::new(LocalTable {
                entries: vec![LocalEntry {
                    name: PyString::new_bound(py, "x").unbind(),
                    ty: T::Int,
                }]
                .into(),
            });
            let mut scope = ctx.push_locals(py).unwrap();
            scope.set_field_locals(Some(table.clone()));
            let field_key = PyString::new_bound(py, "a").unbind();
            let local_key = PyString::new_bound(py, "x");

            let binary_values: &[(ExprOp, i64, i64, i64)] = &[
                (ExprOp::Add, 5, 3, 8),
                (ExprOp::Add, -7, 2, -5),
                (ExprOp::Sub, 5, 3, 2),
                (ExprOp::Sub, -7, 2, -9),
                (ExprOp::Mul, 5, 3, 15),
                (ExprOp::Mul, -7, 3, -21),
                (ExprOp::FloorDiv, -7, 2, -4),
                (ExprOp::FloorDiv, 7, -2, -4),
                (ExprOp::FloorDiv, -7, -2, 3),
                (ExprOp::FloorDiv, 7, 2, 3),
                (ExprOp::Mod, -7, 2, 1),
                (ExprOp::Mod, 7, -2, -1),
                (ExprOp::Mod, -7, -2, -1),
                (ExprOp::Mod, i64::MIN, -1, 0),
                (ExprOp::Mod, i64::MIN, 2, 0),
                (ExprOp::BitAnd, -7, 2, 0),
                (ExprOp::BitOr, -7, 2, -5),
                (ExprOp::BitXor, -7, 2, -5),
                (ExprOp::Shl, 3, 2, 12),
                (ExprOp::Shl, -1, 63, i64::MIN),
                (ExprOp::Shr, -8, 1, -4),
                (ExprOp::Shr, 7, 1, 3),
                (ExprOp::Shr, -1, 63, -1),
                (ExprOp::Eq, -7, 2, 0),
                (ExprOp::Eq, 2, 2, 1),
                (ExprOp::Ne, -7, 2, 1),
                (ExprOp::Lt, -7, 2, 1),
                (ExprOp::Le, 2, 2, 1),
                (ExprOp::Gt, 2, -7, 1),
                (ExprOp::Ge, -7, 2, 0),
            ];
            for &(op, a, b, expected) in binary_values {
                let av = a.into_py(py);
                scope.set_field_at(0, &field_key, av.bind(py), py).unwrap();
                scope.set_local(&local_key, av.bind(py)).unwrap();
                let vm = eval_expr_int(
                    &ExprProgram::new(vec![ExprOp::Const(a), ExprOp::Const(b), op]),
                    &scope,
                    py,
                )
                .unwrap_or_else(|e| panic!("vm {:?} {} {}: {}", op, a, b, e));
                assert_eq!(vm, expected, "vm {:?} {} {}", op, a, b);
                for lhs in [ExprOp::GetLocal(0), ExprOp::GetField(0)] {
                    let program = vec![lhs, ExprOp::Const(b), op];
                    let obj = eval_expr_any_with_locals(
                        &ExprProgram::new(program.clone()),
                        &scope,
                        py,
                        Some(&table),
                    )
                    .unwrap_or_else(|e| panic!("object {:?} {:?} {} {}: {}", lhs, op, a, b, e));
                    assert_eq!(
                        obj.bind(py).extract::<i64>().unwrap(),
                        expected,
                        "object {:?} {:?} {} {}",
                        lhs,
                        op,
                        a,
                        b
                    );
                    let via = eval_spec(&program, &scope, py, Some(&table))
                        .unwrap_or_else(|e| panic!("table {:?} {:?} {} {}: {}", lhs, op, a, b, e));
                    assert_eq!(
                        via.bind(py).extract::<i64>().unwrap(),
                        expected,
                        "table {:?} {:?} {} {}",
                        lhs,
                        op,
                        a,
                        b
                    );
                }
            }

            let binary_errors: &[(ExprOp, i64, i64, &str, &str)] = &[
                (ExprOp::Add, i64::MAX, 1, "overflow", "overflow"),
                (ExprOp::Add, i64::MIN, -1, "overflow", "overflow"),
                (ExprOp::Sub, i64::MIN, 1, "overflow", "overflow"),
                (ExprOp::Sub, i64::MAX, -1, "overflow", "overflow"),
                (ExprOp::Mul, i64::MAX, 2, "overflow", "overflow"),
                (ExprOp::Mul, i64::MIN, -1, "overflow", "overflow"),
                (ExprOp::Mul, i64::MAX, i64::MAX, "overflow", "overflow"),
                (ExprOp::FloorDiv, 1, 0, "divzero", "division by zero"),
                (ExprOp::FloorDiv, 0, 0, "divzero", "division by zero"),
                (ExprOp::FloorDiv, i64::MIN, -1, "overflow", "overflow"),
                (ExprOp::Mod, 1, 0, "divzero", "modulo by zero"),
                (ExprOp::Mod, 0, 0, "divzero", "modulo by zero"),
                (ExprOp::Shl, 1, -1, "context", "negative shift count"),
                (ExprOp::Shl, -1, -1, "context", "negative shift count"),
                (ExprOp::Shl, 1, 63, "overflow", "overflow"),
                (ExprOp::Shl, 2, 63, "overflow", "overflow"),
                (ExprOp::Shl, 1, 64, "overflow", "overflow"),
                (ExprOp::Shl, 0, 64, "overflow", "overflow"),
                (ExprOp::Shr, 1, -1, "context", "negative shift count"),
                (ExprOp::Shr, 1, 64, "overflow", "overflow"),
                (ExprOp::Shr, -1, 64, "overflow", "overflow"),
            ];
            for &(op, a, b, tag, keyword) in binary_errors {
                let av = a.into_py(py);
                scope.set_field_at(0, &field_key, av.bind(py), py).unwrap();
                scope.set_local(&local_key, av.bind(py)).unwrap();
                let vm = eval_expr_int(
                    &ExprProgram::new(vec![ExprOp::Const(a), ExprOp::Const(b), op]),
                    &scope,
                    py,
                )
                .expect_err("vm must reject");
                assert_eq!(error_tag(&vm), tag, "vm {:?} {} {}", op, a, b);
                assert!(vm.to_string().contains(keyword), "{}", vm);
                for lhs in [ExprOp::GetLocal(0), ExprOp::GetField(0)] {
                    let program = vec![lhs, ExprOp::Const(b), op];
                    let obj = eval_expr_any_with_locals(
                        &ExprProgram::new(program.clone()),
                        &scope,
                        py,
                        Some(&table),
                    )
                    .expect_err("object stack must reject");
                    let via = eval_spec(&program, &scope, py, Some(&table))
                        .expect_err("table must reject");
                    assert_eq!(
                        error_tag(&obj),
                        tag,
                        "object {:?} {:?} {} {}",
                        lhs,
                        op,
                        a,
                        b
                    );
                    assert_eq!(error_tag(&via), tag, "table {:?} {:?} {} {}", lhs, op, a, b);
                    assert!(obj.to_string().contains(keyword), "{}", obj);
                    assert!(via.to_string().contains(keyword), "{}", via);
                    assert_eq!(std::mem::discriminant(&vm), std::mem::discriminant(&obj));
                    assert_eq!(std::mem::discriminant(&vm), std::mem::discriminant(&via));
                }
            }

            let unary_values: &[(ExprOp, i64, i64)] = &[
                (ExprOp::Neg, 5, -5),
                (ExprOp::Neg, -5, 5),
                (ExprOp::Neg, 0, 0),
                (ExprOp::Neg, i64::MAX, -i64::MAX),
                (ExprOp::Not, 5, !5),
                (ExprOp::Not, 0, -1),
                (ExprOp::Not, -1, 0),
                (ExprOp::Not, i64::MAX, !i64::MAX),
            ];
            for &(op, a, expected) in unary_values {
                let av = a.into_py(py);
                scope.set_field_at(0, &field_key, av.bind(py), py).unwrap();
                scope.set_local(&local_key, av.bind(py)).unwrap();
                let vm = eval_expr_int(&ExprProgram::new(vec![ExprOp::Const(a), op]), &scope, py)
                    .unwrap();
                assert_eq!(vm, expected, "vm {:?} {}", op, a);
                for lhs in [ExprOp::GetLocal(0), ExprOp::GetField(0)] {
                    let program = vec![lhs, op];
                    let obj = eval_expr_any_with_locals(
                        &ExprProgram::new(program.clone()),
                        &scope,
                        py,
                        Some(&table),
                    )
                    .unwrap();
                    assert_eq!(
                        obj.bind(py).extract::<i64>().unwrap(),
                        expected,
                        "object {:?} {:?} {}",
                        lhs,
                        op,
                        a
                    );
                    let via = eval_spec(&program, &scope, py, Some(&table)).unwrap();
                    assert_eq!(
                        via.bind(py).extract::<i64>().unwrap(),
                        expected,
                        "table {:?} {:?} {}",
                        lhs,
                        op,
                        a
                    );
                }
            }

            let av = i64::MIN.into_py(py);
            scope.set_field_at(0, &field_key, av.bind(py), py).unwrap();
            scope.set_local(&local_key, av.bind(py)).unwrap();
            let vm = eval_expr_int(
                &ExprProgram::new(vec![ExprOp::Const(i64::MIN), ExprOp::Neg]),
                &scope,
                py,
            )
            .unwrap_err();
            assert!(matches!(vm, ConstructError::ExprOverflow { .. }));
            for lhs in [ExprOp::GetLocal(0), ExprOp::GetField(0)] {
                let program = vec![lhs, ExprOp::Neg];
                let obj = eval_expr_any_with_locals(
                    &ExprProgram::new(program.clone()),
                    &scope,
                    py,
                    Some(&table),
                )
                .unwrap_err();
                let via = eval_spec(&program, &scope, py, Some(&table)).unwrap_err();
                assert!(matches!(obj, ConstructError::ExprOverflow { .. }));
                assert!(matches!(via, ConstructError::ExprOverflow { .. }));
                assert_eq!(std::mem::discriminant(&vm), std::mem::discriminant(&obj));
                assert_eq!(std::mem::discriminant(&vm), std::mem::discriminant(&via));
            }

            scope.set_field_locals(None);
            drop(scope);
        });
    }

    /// 对象读取 op 的运行期防御/类别：局部名越界/缺表/缺名字、字段越界、ToBool 值/__bool__ 异常、
    /// 对象参与算术与 Int 消费者拒绝布尔/对象结果。
    #[test]
    fn object_stack_read_ops_edge_cases() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let mut ctx = make_ctx(py, &[("a", 5)]);
            let key = PyString::new_bound(py, "a").unbind();
            let x_name = PyString::new_bound(py, "x").unbind();
            let one_entry = LocalTable {
                entries: vec![LocalEntry {
                    name: x_name,
                    ty: T::Int,
                }]
                .into(),
            };
            let mut scope = ctx.push_locals(py).unwrap();

            // GetLocal 越界（有表但下标超出）与无表。
            let e = eval_expr_any_with_locals(
                &ExprProgram::new(vec![ExprOp::GetLocal(1)]),
                &scope,
                py,
                Some(&one_entry),
            )
            .unwrap_err();
            assert_eq!(error_tag(&e), "generic");
            assert!(e.to_string().contains("out of range"), "{}", e);
            let e_via =
                eval_spec(&[ExprOp::GetLocal(1)], &scope, py, Some(&one_entry)).unwrap_err();
            assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&e_via));
            let e = eval_expr_any_with_locals(
                &ExprProgram::new(vec![ExprOp::GetLocal(0)]),
                &scope,
                py,
                None,
            )
            .unwrap_err();
            assert_eq!(error_tag(&e), "generic");
            assert!(e.to_string().contains("no locals table"), "{}", e);

            // 表内有名字、但 ctx 当前没有局部作用域 → ExprFieldMissing（不静默取错值）。
            let e = eval_expr_any_with_locals(
                &ExprProgram::new(vec![ExprOp::GetLocal(0)]),
                &scope,
                py,
                Some(&one_entry),
            )
            .unwrap_err();
            assert_eq!(error_tag(&e), "field_missing");
            let e_via =
                eval_spec(&[ExprOp::GetLocal(0)], &scope, py, Some(&one_entry)).unwrap_err();
            assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&e_via));

            // GetField 越界 → ExprFieldMissing。
            let e = eval_expr_any_with_locals(
                &ExprProgram::new(vec![ExprOp::GetField(9)]),
                &scope,
                py,
                None,
            )
            .unwrap_err();
            assert_eq!(error_tag(&e), "field_missing");
            let e_via = eval_spec(&[ExprOp::GetField(9)], &scope, py, None).unwrap_err();
            assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&e_via));

            // ToBool：任意对象 truthy 值。
            let values: Vec<(Py<PyAny>, bool)> = vec![
                (0i64.into_py(py), false),
                (5i64.into_py(py), true),
                (
                    pyo3::types::PyBytes::new_bound(py, b"").into_any().unbind(),
                    false,
                ),
                (
                    pyo3::types::PyBytes::new_bound(py, b"x")
                        .into_any()
                        .unbind(),
                    true,
                ),
            ];
            for (value, expected) in values {
                scope.set_field_at(0, &key, value.bind(py), py).unwrap();
                let prog = ExprProgram::new(vec![ExprOp::GetField(0), ExprOp::ToBool]);
                let via = eval_expr_any_with_locals(&prog, &scope, py, None).unwrap();
                assert_eq!(via.bind(py).extract::<bool>().unwrap(), expected);
                assert_eq!(eval_expr_bool(&prog, &scope, py).unwrap(), expected);
                assert_eq!(
                    eval_spec(prog.ops(), &scope, py, None)
                        .unwrap()
                        .bind(py)
                        .extract::<bool>()
                        .unwrap(),
                    expected
                );
            }
            // ToBool 作为 Int 站点结果：布尔不是精确 int → ExprType。
            let prog = ExprProgram::new(vec![ExprOp::GetField(0), ExprOp::ToBool]);
            assert_eq!(
                error_tag(&eval_expr_int(&prog, &scope, py).unwrap_err()),
                "type"
            );

            // __bool__ 抛错经 L7 ValueNormalize 包装为 Generic。
            let locals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(
                "class BadBool:\n    def __bool__(self):\n        raise ValueError('boom')\nresult = BadBool()",
                None,
                Some(&locals),
            )
            .unwrap();
            let bad = locals.get_item("result").unwrap().unwrap();
            scope.set_field_at(0, &key, &bad, py).unwrap();
            let e = eval_expr_any_with_locals(&prog, &scope, py, None).unwrap_err();
            let e_via = eval_spec(prog.ops(), &scope, py, None).unwrap_err();
            assert_eq!(error_tag(&e), "user");
            assert!(e.to_string().contains("ToBool: bool() failed"), "{}", e);
            assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&e_via));

            // 对象（bytes）参与算术：对象栈与 eval_expr_int 的对象路径同为 Generic。
            let bytes_value = pyo3::types::PyBytes::new_bound(py, b"x").into_any();
            scope.set_field_at(0, &key, &bytes_value, py).unwrap();
            let arith = ExprProgram::new(vec![ExprOp::GetField(0), ExprOp::Const(1), ExprOp::Add]);
            let e = eval_expr_any_with_locals(&arith, &scope, py, None).unwrap_err();
            let e_vm = eval_expr_int(&arith, &scope, py).unwrap_err();
            let e_via = eval_spec(arith.ops(), &scope, py, None).unwrap_err();
            assert_eq!(error_tag(&e), "generic");
            assert!(e.to_string().contains("object value cannot participate"));
            assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&e_vm));
            assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&e_via));

            // 纯 VM GetInt 读取非整数仍是 ExprType（i64 消费者自身要求）。
            let getint = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Add]);
            assert_eq!(
                error_tag(&eval_expr_int(&getint, &scope, py).unwrap_err()),
                "type"
            );

            scope.set_field_locals(None);
            drop(scope);
        });
    }
}
