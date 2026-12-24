//! 层/职责：L6c 表达式 VM —— 指令集 `ExprOp` 与栈式求值器。
//! 表达式系统 VM 核心：指令集、程序结构与栈式求值器。
//!
//! ## 概述
//!
//! 表达式（如 `Bytes(count + 1)` 中的 `count + 1`）在 `__init_subclass__`
//! 编译期被翻译为扁平的 [`ExprOp`] 指令序列（后序遍历），运行时由
//! [`eval_expr_int`] 在 Rust 内部栈式执行——除 [`ExprOp::GetInt`] 必须从
//! `Context` 持有的 `PyDict` 取值外，全程零 FFI。
//!
//! ## 栈语义
//!
//! VM 栈统一为 `i64`，覆盖长度、计数、偏移量等整数场景。指令序列的栈效果：
//!
//! | 指令类别 | 栈效果 |
//! |---------|--------|
//! | `GetInt` / `Const` | push 1（栈深 +1） |
//! | 二元运算（`Add` 等） | pop 2, push 1（栈深 -1） |
//! | 一元运算（`Neg` / `Not`） | pop 1, push 1（栈深 ±0） |
//!
//! 编译期通过 [`compute_max_stack`] 预计算最大栈深度，运行时 [`ExprProgram::max_stack`]
//! 用于 `Vec::with_capacity` 预分配，避免扩容。
//!
//! ## 整数溢出
//!
//! 算术/移位运算采用 **checked** 语义：数学结果超出 i64 表示范围（或移位量
//! ≥ 64）时返回 [`ConstructError::ExprOverflow`]（消息含 "overflow" 语义词），
//! **绝不静默回绕**。Python int 是任意精度永不溢出，回绕会产生符号翻转
//! 错值（协议字段缩放/校验和计算最危险的缺陷形态），显式失败优于静默错值。

use crate::context::Context;
use crate::error::ConstructError;
use pyo3::prelude::*;
use pyo3::types::PyString;

/// 表达式 VM 指令。编译期由 FieldRef/ExprRef 树后序遍历产生。
///
/// 运行时由 [`eval_expr_int`] 在 Rust 内部栈式执行，零 FFI（GetInt 除外，
/// 需从 `Context` 持有的 `PyDict` 取值）。
///
/// VM 栈统一为 `i64`，覆盖长度、计数、偏移量等整数场景。非整数引用
/// （如 Switch 的字符串 key）走单独路径（直接从 `Context` 取 Python 对象）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprOp {
    /// 从 context 取整数字段值，压入栈顶。
    ///
    /// 参数是字段在当前 StructNode 的 `expr_values_buf` 中的索引（编译期确定）。
    /// 执行：`ctx.get_int_at(idx, py)` → `stack.push(i64)`。
    GetInt(usize),

    /// 压入编译期常量整数。
    Const(i64),

    // --- 算术运算（二元，弹出栈顶两个 a/b，压入结果）---
    /// 栈顶弹出 b、a，压入 `a + b`（[`i64::checked_add`]，溢出返回
    /// [`ConstructError::ExprOverflow`]）。
    Add,
    /// 栈顶弹出 b、a，压入 `a - b`（[`i64::checked_sub`]，溢出报错）。
    Sub,
    /// 栈顶弹出 b、a，压入 `a * b`（[`i64::checked_mul`]，溢出报错）。
    Mul,
    /// 栈顶弹出 b、a，压入 `a // b`（向负无穷取整，对齐 Python `//` 语义；
    /// `b == 0` 返回 [`ConstructError::ExprDivByZero`]；`i64::MIN / -1`
    /// 溢出返回 [`ConstructError::ExprOverflow`]）。
    FloorDiv,
    /// 栈顶弹出 b、a，压入 `a % b`（结果符号与除数一致，对齐 Python `%` 语义；
    /// `b == 0` 返回 [`ConstructError::ExprDivByZero`]）。
    Mod,

    // --- 位运算（二元）---
    /// 栈顶弹出 b、a，压入 `a & b`。
    BitAnd,
    /// 栈顶弹出 b、a，压入 `a | b`。
    BitOr,
    /// 栈顶弹出 b、a，压入 `a ^ b`。
    BitXor,
    /// 栈顶弹出 b、a，压入 `a << b`（b < 0 报负移位错；b >= 64 或数学结果
    /// 超出 i64 返回 [`ConstructError::ExprOverflow`]）。
    Shl,
    /// 栈顶弹出 b、a，压入 `a >> b`（b < 0 报负移位错；b >= 64 返回
    /// [`ConstructError::ExprOverflow`]）。
    Shr,

    // --- 一元运算 ---
    /// 栈顶弹出 a，压入 `-a`（[`i64::checked_neg`]，`-(i64::MIN)` 溢出报错）。
    Neg,
    /// 栈顶弹出 a，压入 `!a`（按位取反）。
    Not,

    // --- 比较运算（二元，弹出 a/b，压入 0 或 1）---
    /// 栈顶弹出 b、a，压入 `(a == b) as i64`。
    Eq,
    /// 栈顶弹出 b、a，压入 `(a != b) as i64`。
    Ne,
    /// 栈顶弹出 b、a，压入 `(a < b) as i64`。
    Lt,
    /// 栈顶弹出 b、a，压入 `(a <= b) as i64`。
    Le,
    /// 栈顶弹出 b、a，压入 `(a > b) as i64`。
    Gt,
    /// 栈顶弹出 b、a，压入 `(a >= b) as i64`。
    Ge,

    // --- 读取/对象类 op（无 Py 载荷）---
    /// 读取节点级 locals 表第 i 项（名字经 L5b `resolve_context_name` 校验）。类型由 `locals[i].ty` 决定。
    /// 运行期需 `locals: Option<&LocalTable>`；缺失时返回防御性错误。
    GetLocal(u32),
    /// 读取宿主帧第 idx 字段的**对象值**（类型 Object）。经 `eval_expr_any` 栈式求值。
    GetField(usize),
    /// 循环虚拟槽位读取（0 = Index → L5b 改写为 `GetInt(index_idx)`，Int；1 = Element → 按元素根类型改写为
    /// `GetInt`（Int 元素）或 `GetField`（对象元素））。**不进入运行期程序**（编译期改写）；加载时防御性错误。
    GetLoop(u8),
    /// 一元：弹出任意类型，经 Python `bool()` 得 Bool（运行期经 L7 `call_user`）。
    ToBool,
}

impl ExprOp {
    /// op 的规范名称（与 Python 收集器发出的元组名一一对应；**唯一名称表**，解析与往返共用）。
    pub fn name(&self) -> &'static str {
        match self {
            ExprOp::GetInt(_) => "getint",
            ExprOp::Const(_) => "const",
            ExprOp::Add => "add",
            ExprOp::Sub => "sub",
            ExprOp::Mul => "mul",
            ExprOp::FloorDiv => "floordiv",
            ExprOp::Mod => "mod",
            ExprOp::BitAnd => "bitand",
            ExprOp::BitOr => "bitor",
            ExprOp::BitXor => "bitxor",
            ExprOp::Shl => "shl",
            ExprOp::Shr => "shr",
            ExprOp::Neg => "neg",
            ExprOp::Not => "not",
            ExprOp::Eq => "eq",
            ExprOp::Ne => "ne",
            ExprOp::Lt => "lt",
            ExprOp::Le => "le",
            ExprOp::Gt => "gt",
            ExprOp::Ge => "ge",
            ExprOp::GetLocal(_) => "getlocal",
            ExprOp::GetField(_) => "getfield",
            ExprOp::GetLoop(_) => "getloop",
            ExprOp::ToBool => "tobool",
        }
    }
}

/// op 参数解析错误（结构化；调用方按各自入口的文案格式化）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpParseError {
    /// 缺少参数（`what` 为 op 名）。
    MissingArg { what: &'static str, msg: String },
    /// 参数非精确 int。
    NotInt { what: &'static str, msg: String },
    /// 其它（如 getloop 槽位越界）。
    Other(String),
}

impl OpParseError {
    /// 默认文案（`parse_expr_ops`（Switch key 路径，非稳定）与测试用）。
    pub fn default_message(&self) -> String {
        match self {
            OpParseError::MissingArg { what, msg } => format!("{} missing argument: {}", what, msg),
            OpParseError::NotInt { what, msg } => format!("{} argument must be int: {}", what, msg),
            OpParseError::Other(m) => m.clone(),
        }
    }
}

/// 解析入口（一张 `match` 表）：`(op_name, optional_arg)` 元组 → [`ExprOp`]。
///
/// 注意：`ExprOp::name()` 与本函数是互为镜像的手写表（以全 op 名称往返测试保证一致性）。
///
/// 容器/元组形态错误由调用方报告；本函数只负责**名称表**与参数类型：
/// - `("getint", idx)` / `("getfield", idx)` → usize；
/// - `("const", v)` → i64；
/// - `("getlocal", name_idx)` → u32；
/// - `("getloop", 0|1)` → u8；
/// - 其余为无参数 op。未知名称 → `None`（调用方给出带 op 名的 CompilationError）。
pub fn parse_op(
    name: &str,
    tuple: &Bound<'_, pyo3::types::PyTuple>,
) -> Result<Option<ExprOp>, OpParseError> {
    use crate::value_gate::compile_int;
    let need_int = |what: &'static str| -> Result<i64, OpParseError> {
        let v = tuple.get_item(1).map_err(|e| OpParseError::MissingArg {
            what,
            msg: e.to_string(),
        })?;
        compile_int(&v).map_err(|e| OpParseError::NotInt {
            what,
            msg: e.to_string(),
        })
    };
    let op = match name {
        "getint" => ExprOp::GetInt(need_int("getint")? as usize),
        "getfield" => ExprOp::GetField(need_int("getfield")? as usize),
        "const" => ExprOp::Const(need_int("const")?),
        "getlocal" => ExprOp::GetLocal(need_int("getlocal")? as u32),
        "getloop" => {
            let v = need_int("getloop")?;
            if v != 0 && v != 1 {
                return Err(OpParseError::Other(format!(
                    "getloop slot must be 0 (Index) or 1 (Element), got {}",
                    v
                )));
            }
            ExprOp::GetLoop(v as u8)
        }
        "add" => ExprOp::Add,
        "sub" => ExprOp::Sub,
        "mul" => ExprOp::Mul,
        "floordiv" => ExprOp::FloorDiv,
        "mod" => ExprOp::Mod,
        "bitand" => ExprOp::BitAnd,
        "bitor" => ExprOp::BitOr,
        "bitxor" => ExprOp::BitXor,
        "shl" => ExprOp::Shl,
        "shr" => ExprOp::Shr,
        "neg" => ExprOp::Neg,
        "not" => ExprOp::Not,
        "eq" => ExprOp::Eq,
        "ne" => ExprOp::Ne,
        "lt" => ExprOp::Lt,
        "le" => ExprOp::Le,
        "gt" => ExprOp::Gt,
        "ge" => ExprOp::Ge,
        "tobool" => ExprOp::ToBool,
        _ => return Ok(None),
    };
    Ok(Some(op))
}

/// 编译后的表达式程序：指令序列 + 求值所需的最大栈深度。
///
/// 存储在 Node 中（如 BytesNode、ComputedNode、SwitchNode），parse/build 时
/// 传给 [`eval_expr_int`] 求值。
///
/// `max_stack` 在 [`ExprProgram::new`] 中通过 [`compute_max_stack`] 自动计算，
/// 用于运行时 `Vec::with_capacity` 预分配，避免扩容开销。
#[derive(Debug, Clone)]
pub struct ExprProgram {
    /// 指令序列（后序遍历产生）。
    ops: Vec<ExprOp>,
    /// 最大栈深度（编译期计算，用于 `Vec::with_capacity` 预分配）。低 [`MAX_STACK_BITS`] 位为栈深度
    /// （VM 栈上限 32 槽），最高位为 `object_ops` 标志（含 GetLocal/GetField/GetLoop/ToBool，构造期一次扫描
    /// 固化）：单字段、单机器字，求值入口各只读一次；程序内联在多个节点中，体积不变。
    max_stack: usize,
}

/// `max_stack` 低位的位宽（栈深度 ≤ 32 槽，31 位足够）。
const MAX_STACK_BITS: u32 = 31;
/// 栈深度掩码。
const MAX_STACK_MASK: usize = (1usize << MAX_STACK_BITS) - 1;
/// `object_ops` 标志位。
const OBJECT_OPS_BIT: usize = 1usize << (usize::BITS - 1);

impl ExprProgram {
    /// 从 `ExprOp` 列表构建，自动计算 `max_stack`。
    ///
    /// # 示例
    ///
    /// `count + 1` 编译为：
    /// ```rust,ignore
    /// ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Add])
    /// ```
    pub fn new(ops: Vec<ExprOp>) -> Self {
        let depth = compute_max_stack(&ops);
        debug_assert!(
            depth <= MAX_STACK_MASK,
            "expression max_stack {} exceeds the packed depth bits",
            depth
        );
        let object_ops = ops.iter().any(|op| {
            matches!(
                op,
                ExprOp::GetLocal(_) | ExprOp::GetField(_) | ExprOp::GetLoop(_) | ExprOp::ToBool
            )
        });
        Self {
            ops,
            max_stack: depth | if object_ops { OBJECT_OPS_BIT } else { 0 },
        }
    }

    /// 空表达式程序（常用于无表达式的兼容路径）。
    ///
    /// [`eval_expr_int`] 在空程序上返回错误（无值可求）。
    pub fn empty() -> Self {
        Self {
            ops: Vec::new(),
            max_stack: 0,
        }
    }

    /// 返回是否为空程序（无表达式）。
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// 返回指令序列的切片引用。
    pub fn ops(&self) -> &[ExprOp] {
        &self.ops
    }

    /// 返回预计算的最大栈深度。
    ///
    /// 由 [`compute_max_stack`] 在构造时计算，用于 `Vec::with_capacity` 预分配。
    pub fn max_stack(&self) -> usize {
        self.max_stack & MAX_STACK_MASK
    }

    /// 终止表达式快速求值（性能优化）。
    ///
    /// 为 RepeatUntilNode 热路径提供常见终止表达式模式的内联求值，避免
    /// [`eval_expr_int`] 的函数调用 + stack_buf 分配 + match dispatch 开销
    /// （N=10 小规模场景每迭代 ~10ns）。
    ///
    /// # 覆盖模式
    ///
    /// - **3-op 单字段比较**：`[GetInt(idx), Const(k), <cmp>]`
    ///   覆盖场景：`e > 5` / `e < 0` / `e == 0xFF` 等
    /// - **3-op 双字段比较**：`[GetInt(idx_a), GetInt(idx_b), <cmp>]`
    ///   覆盖场景：`e > threshold` / `e == expected` 等
    ///
    /// 其他模式（`(e & 0xFF) == 0` 5-op / `-e > -5` 4-op）走 [`eval_expr_int`] 通用路径。
    ///
    /// # 未覆盖形式（走慢路径，合理的性能权衡）
    ///
    /// 仅匹配 `[GetInt, Const/GetInt, cmp]` 这一固定指令顺序。翻转比较形式如
    /// `5 < e` / `threshold > e`（编译为 `[Const, GetInt, cmp]`）不命中本方法，
    /// 会回退到 [`eval_expr_int`] 通用路径。这是有意的：用户写 `e > 5` 是绝大多数
    /// 场景，翻转形式罕见，为它额外加分支反而拖慢热路径。
    ///
    /// # 返回
    ///
    /// - `Some(Ok(v))`：命中快速路径，v 为求值结果（0 或 1）
    /// - `Some(Err(e))`：命中快速路径但 GetInt 失败（如 ExprFieldMissing）
    /// - `None`：未命中快速路径模式，调用方应走 [`eval_expr_int`]
    #[inline]
    pub fn try_eval_simple_cmp(
        &self,
        ctx: &Context<'_>,
        py: Python<'_>,
    ) -> Option<Result<i64, ConstructError>> {
        let ops: &[ExprOp] = self.ops.as_slice();
        if ops.len() != 3 {
            return None;
        }
        // 单字段常量比较
        if let (ExprOp::GetInt(idx), ExprOp::Const(k), cmp) = (ops[0], ops[1], ops[2]) {
            let v = match ctx.get_int_at(idx, py) {
                Ok(v) => v,
                Err(e) => return Some(Err(e)),
            };
            let result = match cmp {
                ExprOp::Gt => v > k,
                ExprOp::Ge => v >= k,
                ExprOp::Lt => v < k,
                ExprOp::Le => v <= k,
                ExprOp::Eq => v == k,
                ExprOp::Ne => v != k,
                _ => return None,
            };
            return Some(Ok(result as i64));
        }
        // 双字段比较
        if let (ExprOp::GetInt(idx_a), ExprOp::GetInt(idx_b), cmp) = (ops[0], ops[1], ops[2]) {
            let a = match ctx.get_int_at(idx_a, py) {
                Ok(v) => v,
                Err(e) => return Some(Err(e)),
            };
            let b = match ctx.get_int_at(idx_b, py) {
                Ok(v) => v,
                Err(e) => return Some(Err(e)),
            };
            let result = match cmp {
                ExprOp::Gt => a > b,
                ExprOp::Ge => a >= b,
                ExprOp::Lt => a < b,
                ExprOp::Le => a <= b,
                ExprOp::Eq => a == b,
                ExprOp::Ne => a != b,
                _ => return None,
            };
            return Some(Ok(result as i64));
        }
        None
    }
}

/// 编译期计算表达式所需的最大栈深度。
///
/// 模拟执行指令序列，追踪栈高度峰值。规则：
/// - [`ExprOp::GetInt`] / [`ExprOp::Const`]：栈深 +1
/// - 二元运算（[`ExprOp::Add`] 等 16 个）：栈深 -1（`saturating_sub`，防御性）
/// - 一元运算（[`ExprOp::Neg`] / [`ExprOp::Not`]）：栈深 ±0
///
/// 返回追踪过程中的栈深度最大值。
fn compute_max_stack(ops: &[ExprOp]) -> usize {
    let mut depth: usize = 0;
    let mut max: usize = 0;
    for op in ops {
        match op {
            ExprOp::GetInt(_) | ExprOp::Const(_) => {
                depth += 1;
                if depth > max {
                    max = depth;
                }
            }
            // 二元运算：弹 2 压 1，净减 1
            ExprOp::Add
            | ExprOp::Sub
            | ExprOp::Mul
            | ExprOp::FloorDiv
            | ExprOp::Mod
            | ExprOp::BitAnd
            | ExprOp::BitOr
            | ExprOp::BitXor
            | ExprOp::Shl
            | ExprOp::Shr
            | ExprOp::Eq
            | ExprOp::Ne
            | ExprOp::Lt
            | ExprOp::Le
            | ExprOp::Gt
            | ExprOp::Ge => {
                depth = depth.saturating_sub(1);
            }
            // 一元运算：弹 1 压 1，净不变
            ExprOp::Neg | ExprOp::Not | ExprOp::ToBool => {}
            // 读取类 op：压 1
            ExprOp::GetLocal(_) | ExprOp::GetField(_) | ExprOp::GetLoop(_) => {
                depth += 1;
                if depth > max {
                    max = depth;
                }
            }
        }
    }
    max
}

/// 表达式 VM 栈槽位数（栈分配，避免每次求值的堆分配）。
///
/// 典型表达式的最大栈深度为 2-4（如 `a + b` 峰值 2，`(a+b)*(c+d)` 峰值 3）。
/// 32 个槽位覆盖任何合理的构造表达式。若 `max_stack` 超过此值，
/// [`eval_expr_int`] 返回错误（防御性，理论上编译期不会产生如此深的表达式）。
pub const VM_STACK_SLOTS: usize = 32;

/// 含对象 op（GetLocal/GetField/ToBool）的 Int 站点程序：走通用对象栈（读 ctx 字段级 locals），结果须为
/// 精确 int，否则 ExprType（与 GetInt 取到非整数字段同口径）。独立非内联，纯 i64 程序不经过此处。
#[inline(never)]
fn eval_expr_int_object_stack(
    program: &ExprProgram,
    ctx: &Context<'_>,
    py: Python<'_>,
) -> Result<i64, ConstructError> {
    let v = eval_expr_any_generic(program, ctx, py, None)?;
    crate::value_gate::exact_int(v.bind(py)).ok_or_else(|| ConstructError::ExprType {
        field: "<expression>".to_string(),
        expected: "integer (i64)".to_string(),
        path: String::new(),
    })
}

/// 在 Rust 内部栈式求值表达式，零 FFI（[`ExprOp::GetInt`] 除外，需从 PyDict 取值）。
///
/// VM 栈使用栈分配的固定数组（[`VM_STACK_SLOTS`] 个 `i64` 槽位），避免每次求值
/// 的堆分配（`Vec::with_capacity`）。对于典型表达式（峰值栈深 2-4），这消除
/// 了 ~20-50ns/parse 的分配开销。
///
/// # 参数
///
/// - `program`：编译后的表达式程序（[`ExprProgram`]）
/// - `ctx`：当前上下文（持有 `PyDict` 和 `expr_values_buf`），通过
///   [`Context::get_int_at`] 按索引取字段值
/// - `py`：GIL token
///
/// # 返回
///
/// 求值结果（`i64`）。求值结束后栈应恰好剩一个值（编译期保证）。
///
/// # 错误
///
/// - [`ConstructError::ExprType`]：`GetInt` 取到的值无法转换为 `i64`
/// - [`ConstructError::ExprFieldMissing`]：`GetInt` 引用的槽位为 null（未设置）
/// - [`ConstructError::ExprContext`]：`ctx.expr_values_buf` 未初始化（placeholder），无法求值
/// - [`ConstructError::ExprDivByZero`]：`FloorDiv` / `Mod` 除数为 0
/// - [`ConstructError::ExprOverflow`]：算术/移位结果超出 i64 范围（含移位量 ≥ 64）
/// - [`ConstructError::ExprStackUnderflow`]：栈下溢（指令序列不合法，编译期保证不会发生）
/// - [`ConstructError::ExprContext`]：传入空程序，或 `max_stack` 超过 [`VM_STACK_SLOTS`]（编译期保证不发生）；
///   负移位量（`Shl`/`Shr` 的移位数 < 0）。以上均为 Program 类（DEC-09：不参与候选重试）
pub fn eval_expr_int(
    program: &ExprProgram,
    ctx: &Context<'_>,
    py: Python<'_>,
) -> Result<i64, ConstructError> {
    if program.is_empty() {
        return Err(ConstructError::ExprContext {
            message: "eval_expr_int: empty expression program".to_string(),
            path: String::new(),
        });
    }

    if program.has_object_ops() {
        return eval_expr_int_object_stack(program, ctx, py);
    }

    // 防御性检查：max_stack 超过栈缓冲区大小则返回错误。
    // 理论上不会触发（构造表达式栈深极小），但避免 release 模式越界写入（UB）。
    if program.max_stack() > VM_STACK_SLOTS {
        return Err(ConstructError::ExprContext {
            message: format!(
                "expression max_stack {} exceeds VM_STACK_SLOTS {}",
                program.max_stack(),
                VM_STACK_SLOTS
            ),
            path: String::new(),
        });
    }

    // 栈分配的 VM 栈：32 个 i64 槽位，零堆分配。
    let mut stack_buf = [0i64; VM_STACK_SLOTS];
    let mut stack_len = 0usize;

    for op in program.ops() {
        match op {
            ExprOp::GetInt(idx) => {
                let val = ctx.get_int_at(*idx, py)?;
                stack_buf[stack_len] = val;
                stack_len += 1;
            }
            ExprOp::Const(v) => {
                stack_buf[stack_len] = *v;
                stack_len += 1;
            }
            // 二元算术
            // checked 语义：i64 溢出显式报错（Python int 任意精度永不溢出，
            // 静默回绕会产生符号翻转错值——协议字段缩放/校验和计算最危险
            // 的缺陷形态）。消息统一含 "overflow" 语义词。
            ExprOp::Add => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                match a.checked_add(b) {
                    Some(v) => push_fixed(&mut stack_buf, &mut stack_len, v),
                    None => {
                        return Err(ConstructError::ExprOverflow {
                            message: format!("integer overflow: {} + {} does not fit in i64", a, b),
                            path: String::new(),
                        })
                    }
                }
            }
            ExprOp::Sub => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                match a.checked_sub(b) {
                    Some(v) => push_fixed(&mut stack_buf, &mut stack_len, v),
                    None => {
                        return Err(ConstructError::ExprOverflow {
                            message: format!("integer overflow: {} - {} does not fit in i64", a, b),
                            path: String::new(),
                        })
                    }
                }
            }
            ExprOp::Mul => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                match a.checked_mul(b) {
                    Some(v) => push_fixed(&mut stack_buf, &mut stack_len, v),
                    None => {
                        return Err(ConstructError::ExprOverflow {
                            message: format!("integer overflow: {} * {} does not fit in i64", a, b),
                            path: String::new(),
                        })
                    }
                }
            }
            ExprOp::FloorDiv => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                if b == 0 {
                    return Err(ConstructError::ExprDivByZero {
                        message: "expression division by zero".to_string(),
                        path: String::new(),
                    });
                }
                // i64::MIN / -1 数学结果 +2^63 超出 i64 范围（Python 任意精度
                // 合法），显式报错而非回绕。
                if a == i64::MIN && b == -1 {
                    return Err(ConstructError::ExprOverflow {
                        message: format!("integer overflow: {} // {} does not fit in i64", a, b),
                        path: String::new(),
                    });
                }
                // Python `//` 语义：向负无穷取整（floor division）。
                // div_euclid 不匹配（欧几里得余数恒非负，Python 余数符号同除数）。
                // 用 wrapping_* 实现真 floor division，永不 panic。
                push_fixed(&mut stack_buf, &mut stack_len, floor_div(a, b));
            }
            ExprOp::Mod => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                if b == 0 {
                    return Err(ConstructError::ExprDivByZero {
                        message: "expression modulo by zero".to_string(),
                        path: String::new(),
                    });
                }
                // Python `%` 语义：结果符号与除数一致（floor modulo）。
                push_fixed(&mut stack_buf, &mut stack_len, floor_rem(a, b));
            }
            // 位运算
            ExprOp::BitAnd => binop_fixed(&mut stack_buf, &mut stack_len, |a, b| a & b)?,
            ExprOp::BitOr => binop_fixed(&mut stack_buf, &mut stack_len, |a, b| a | b)?,
            ExprOp::BitXor => binop_fixed(&mut stack_buf, &mut stack_len, |a, b| a ^ b)?,
            // Python `a << b` 当 b < 0 时抛 ValueError，此处对齐行为；
            // b >= 64 是移位量越界（Python 任意精度合法，i64 VM 掩码移位量
            // 会静默错值），显式报错；值超界（如 1 << 63 > i64::MAX）显式报错。
            ExprOp::Shl => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                if b < 0 {
                    return Err(ConstructError::ExprContext {
                        message: format!("negative shift count: {}", b),
                        path: String::new(),
                    });
                }
                if b >= i64::BITS as i64 {
                    return Err(ConstructError::ExprOverflow {
                        message: format!(
                            "shift overflow: shift amount {} out of range 0..{}",
                            b,
                            i64::BITS - 1
                        ),
                        path: String::new(),
                    });
                }
                // 数学结果 a * 2^b 必须落在 [i64::MIN, i64::MAX]：
                // 正侧 a <= i64::MAX >> b；负侧 a >= i64::MIN >> b（算术右移）。
                if a > (i64::MAX >> b) || a < (i64::MIN >> b) {
                    return Err(ConstructError::ExprOverflow {
                        message: format!("integer overflow: {} << {} does not fit in i64", a, b),
                        path: String::new(),
                    });
                }
                push_fixed(&mut stack_buf, &mut stack_len, a.wrapping_shl(b as u32));
            }
            ExprOp::Shr => {
                let (a, b) = pop2_fixed(&stack_buf, &mut stack_len)?;
                if b < 0 {
                    return Err(ConstructError::ExprContext {
                        message: format!("negative shift count: {}", b),
                        path: String::new(),
                    });
                }
                if b >= i64::BITS as i64 {
                    return Err(ConstructError::ExprOverflow {
                        message: format!(
                            "shift overflow: shift amount {} out of range 0..{}",
                            b,
                            i64::BITS - 1
                        ),
                        path: String::new(),
                    });
                }
                // 算术右移收缩值域，0 <= b < 64 时永不溢出。
                push_fixed(&mut stack_buf, &mut stack_len, a.wrapping_shr(b as u32));
            }
            // 一元
            ExprOp::Neg => {
                if stack_len == 0 {
                    return Err(ConstructError::ExprStackUnderflow {
                        path: String::new(),
                    });
                }
                let i = stack_len - 1;
                match stack_buf[i].checked_neg() {
                    Some(v) => stack_buf[i] = v,
                    // -(i64::MIN) 数学结果 +2^63 超界（Python 合法），显式报错。
                    None => {
                        return Err(ConstructError::ExprOverflow {
                            message: format!(
                                "integer overflow: -{} does not fit in i64",
                                stack_buf[i]
                            ),
                            path: String::new(),
                        })
                    }
                }
            }
            ExprOp::Not => {
                if stack_len == 0 {
                    return Err(ConstructError::ExprStackUnderflow {
                        path: String::new(),
                    });
                }
                let i = stack_len - 1;
                stack_buf[i] = !stack_buf[i];
            }
            // 比较
            ExprOp::Eq => cmp_fixed(&mut stack_buf, &mut stack_len, |a, b| a == b)?,
            ExprOp::Ne => cmp_fixed(&mut stack_buf, &mut stack_len, |a, b| a != b)?,
            ExprOp::Lt => cmp_fixed(&mut stack_buf, &mut stack_len, |a, b| a < b)?,
            ExprOp::Le => cmp_fixed(&mut stack_buf, &mut stack_len, |a, b| a <= b)?,
            ExprOp::Gt => cmp_fixed(&mut stack_buf, &mut stack_len, |a, b| a > b)?,
            ExprOp::Ge => cmp_fixed(&mut stack_buf, &mut stack_len, |a, b| a >= b)?,
            // i64 VM 不处理对象 op：含 GetLocal/GetField/ToBool 的程序在入口改走对象栈；GetLoop 在编译期
            // 改写、不进入运行期程序。到达此处即为程序性错误（防御）。
            ExprOp::GetLocal(_) | ExprOp::GetField(_) | ExprOp::GetLoop(_) | ExprOp::ToBool => {
                return Err(ConstructError::Generic {
                    message: format!(
                        "expression op '{}' cannot run on the i64 VM (object ops go through the object stack; GetLoop is compile-only)",
                        op.name()
                    ),
                    path: String::new(),
                });
            }
        }
    }

    if stack_len == 0 {
        return Err(ConstructError::ExprStackUnderflow {
            path: String::new(),
        });
    }
    stack_len -= 1;
    Ok(stack_buf[stack_len])
}

/// 求值表达式为布尔值（Check 节点用）。
///
/// 与 [`eval_expr_int`] 同栈式求值，仅将最终 i64 转为 bool
/// （非零即真，对齐 Python `if not passed` 语义）。
///
/// # 错误
///
/// 同 [`eval_expr_int`]（向上传播 ExprContext / ExprFieldMissing / ExprDivByZero 等）。
pub fn eval_expr_bool(
    program: &ExprProgram,
    ctx: &Context<'_>,
    py: Python<'_>,
) -> Result<bool, ConstructError> {
    // 含对象 op（ToBool 等）的程序走对象栈；纯 i64 程序保持快速 VM。
    if program.has_object_ops() {
        let v = eval_expr_any_with_locals(program, ctx, py, None)?;
        let path = crate::path::Path::new();
        return crate::call_user::call_user_with(
            py,
            crate::call_user::CallSite::ValueNormalize,
            &path,
            || v.bind(py).is_truthy(),
            |e, p| ConstructError::Generic {
                message: format!("bool() failed: {}", e),
                path: p.to_string(),
            },
        );
    }
    let v = eval_expr_int(program, ctx, py)?;
    Ok(v != 0)
}

/// 求值表达式为任意 Python 对象（ProcessXor XorPad::Expr 路径用）。
///
/// 与 [`eval_expr_int`] 同栈式求值，但最终值通过 `PyObject_*` API 取出原始 PyObject
/// 而非 i64。用于需要返回 bytes / str / 任意 Python 对象的场景（如 ProcessXor 的
/// padfunc 表达式求值可能返回 int 或 bytes）。
///
/// # 实现说明
///
/// 内部仍走 i64 栈式 VM，但 `GetInt` 时直接从 ctx 取 PyObject 引用（同时维持
/// i64 缓存以支持后续算术）。最终 `pop` 时返回 PyObject（若栈顶是 GetInt 取出的
/// 原始字段，则返回该字段 PyObject；若栈顶是 Const 计算结果，则返回 i64 PyLong）。
///
/// # 限制
///
/// - 不支持纯 Const 程序返回 bytes/str（Const 是 i64，仅能返回 PyLong）
/// - 仅支持"单字段引用"或"i64 算术"两种模式（与 Switch FieldRef 同脉络）
///
/// # 错误
///
/// 同 [`eval_expr_int`]。
pub fn eval_expr_any(
    program: &ExprProgram,
    ctx: &Context<'_>,
    py: Python<'_>,
) -> Result<Py<PyAny>, ConstructError> {
    if program.is_empty() {
        return Err(ConstructError::ExprContext {
            message: "eval_expr_any: empty expression program".to_string(),
            path: String::new(),
        });
    }

    if program.max_stack() > VM_STACK_SLOTS {
        return Err(ConstructError::ExprContext {
            message: format!(
                "expression max_stack {} exceeds VM_STACK_SLOTS {}",
                program.max_stack(),
                VM_STACK_SLOTS
            ),
            path: String::new(),
        });
    }

    // 简化策略：先求 i64 结果，若程序是"单 GetInt"模式则返回原始 PyObject
    // （覆盖 ProcessXor padfunc = pad_field 的常见用例）。
    // 其他模式 fallback 到 i64 → PyLong。
    let ops = program.ops();
    if ops.len() == 1 {
        if let ExprOp::GetInt(idx) = ops[0] {
            // 单字段引用：返回原始 PyObject（可能是 bytes / str / int / 任意类型）。
            let val = ctx.get_field_at(idx, py)?;
            return Ok(val.unbind());
        }
    }

    eval_expr_any_with_locals(program, ctx, py, None)
}

/// 通用对象栈求值（含 `GetField`/`GetLocal`/`ToBool` 的程序必经此路径；纯 i64 程序
/// 仍走 [`eval_expr_int`] 快速路径以保持性能）。
///
/// - `GetInt(idx)` / `GetField(idx)`：从 ctx 读字段**对象**；`GetLocal(i)`：读节点级 locals 表
///   （`locals` 为 None 或越界 → `Generic`（Invariant 类，仅程序性错误可达））；
/// - `Const(v)` → PyLong；`ToBool` → Python `bool()` 经 L7（`ValueNormalize` 回调点）；
/// - 算术/比较/一元：两侧须为精确 int（L5b 已拒绝对象参与算术；运行期防御）。
/// - `GetLoop` 不进入运行期程序（L5b 改写），此处防御性报错。
pub fn eval_expr_any_with_locals(
    program: &ExprProgram,
    ctx: &Context<'_>,
    py: Python<'_>,
    locals: Option<&crate::compile::sites::LocalTable>,
) -> Result<Py<PyAny>, ConstructError> {
    // 快速路径（仅纯 i64 程序）：单 GetInt 直取字段对象；其余走 i64 VM。语义与通用对象栈一致
    //（见 `eval_expr_any_fast_path_matches_generic_semantics`）；含对象 op 的程序一律走通用路径。
    if !program.has_object_ops() {
        let ops = program.ops();
        if let [ExprOp::GetInt(idx)] = ops {
            return Ok(ctx.get_field_at(*idx, py)?.unbind());
        }
        if program.is_empty() {
            return Err(ConstructError::ExprContext {
                message: "eval_expr_any: empty expression program".to_string(),
                path: String::new(),
            });
        }
        let v = eval_expr_int(program, ctx, py)?;
        return Ok(v.into_py(py));
    }
    eval_expr_any_generic(program, ctx, py, locals)
}

/// 通用对象栈求值（不经快速路径；测试/等价性对照用）。
fn eval_expr_any_generic(
    program: &ExprProgram,
    ctx: &Context<'_>,
    py: Python<'_>,
    locals: Option<&crate::compile::sites::LocalTable>,
) -> Result<Py<PyAny>, ConstructError> {
    if program.is_empty() {
        return Err(ConstructError::ExprContext {
            message: "eval_expr_any: empty expression program".to_string(),
            path: String::new(),
        });
    }
    let mut stack: Vec<Py<PyAny>> = Vec::with_capacity(program.max_stack().min(VM_STACK_SLOTS));
    let int_of = |v: &Py<PyAny>| -> Result<i64, ConstructError> {
        crate::value_gate::exact_int(v.bind(py)).ok_or_else(|| ConstructError::Generic {
            message: "object value cannot participate in arithmetic".to_string(),
            path: String::new(),
        })
    };
    for op in program.ops() {
        match op {
            ExprOp::GetInt(idx) => stack.push(ctx.get_field_at(*idx, py)?.unbind()),
            ExprOp::GetField(idx) => stack.push(ctx.get_field_at(*idx, py)?.unbind()),
            ExprOp::GetLocal(i) => {
                // 真正读取局部值——`entries[i].name` → `ctx.get_resolved(ResolvedRef::Local(name))`
                // （沿包装器 locals 栈自顶向下取首个命中，与 Probe.into/Checksum.bytesfunc 同一路径）。
                let table: Option<&crate::compile::sites::LocalTable> =
                    locals.or_else(|| ctx.field_locals().map(|a| a.as_ref()));
                let entry =
                    table
                        .and_then(|t| t.get(*i))
                        .ok_or_else(|| ConstructError::Generic {
                            message: format!(
                                "GetLocal({}) index out of range or no locals table",
                                i
                            ),
                            path: String::new(),
                        })?;
                let name = entry.name.clone_ref(py);
                match ctx.get_resolved(&crate::expr::ResolvedRef::Local(name), py) {
                    Some(v) => stack.push(v.unbind()),
                    None => {
                        return Err(ConstructError::ExprFieldMissing {
                            field: entry
                                .name
                                .bind(py)
                                .to_cow()
                                .map(|c| c.to_string())
                                .unwrap_or_default(),
                            path: String::new(),
                        })
                    }
                }
            }
            ExprOp::Const(v) => stack.push(v.into_py(py).into_any()),
            ExprOp::ToBool => {
                let v = stack
                    .pop()
                    .ok_or_else(|| ConstructError::ExprStackUnderflow {
                        path: String::new(),
                    })?;
                let path = crate::path::Path::new();
                let b = crate::call_user::call_user_with(
                    py,
                    crate::call_user::CallSite::ValueNormalize,
                    &path,
                    || v.bind(py).is_truthy(),
                    |e, p| ConstructError::Generic {
                        message: format!("ToBool: bool() failed: {}", e),
                        path: p.to_string(),
                    },
                )?;
                stack.push(b.into_py(py).into_any());
            }
            ExprOp::GetLoop(s) => {
                return Err(ConstructError::Generic {
                    message: format!(
                        "GetLoop({}) must be rewritten at compile time (BL-08 L5b)",
                        s
                    ),
                    path: String::new(),
                });
            }
            ExprOp::Neg | ExprOp::Not => {
                let a = stack
                    .pop()
                    .ok_or_else(|| ConstructError::ExprStackUnderflow {
                        path: String::new(),
                    })?;
                let a = int_of(&a)?;
                let r = if matches!(op, ExprOp::Neg) {
                    a.checked_neg()
                } else {
                    Some(!a)
                }
                .ok_or_else(|| ConstructError::ExprOverflow {
                    message: String::new(),
                    path: String::new(),
                })?;
                stack.push(r.into_py(py).into_any());
            }
            bin => {
                let b = stack
                    .pop()
                    .ok_or_else(|| ConstructError::ExprStackUnderflow {
                        path: String::new(),
                    })?;
                let a = stack
                    .pop()
                    .ok_or_else(|| ConstructError::ExprStackUnderflow {
                        path: String::new(),
                    })?;
                let (a, b) = (int_of(&a)?, int_of(&b)?);
                let r = match bin {
                    ExprOp::Add => a.checked_add(b),
                    ExprOp::Sub => a.checked_sub(b),
                    ExprOp::Mul => a.checked_mul(b),
                    ExprOp::FloorDiv => {
                        if b == 0 {
                            return Err(ConstructError::ExprDivByZero {
                                message: String::new(),
                                path: String::new(),
                            });
                        }
                        a.checked_div(b)
                    }
                    ExprOp::Mod => {
                        if b == 0 {
                            return Err(ConstructError::ExprDivByZero {
                                message: String::new(),
                                path: String::new(),
                            });
                        }
                        a.checked_rem(b)
                    }
                    ExprOp::BitAnd => Some(a & b),
                    ExprOp::BitOr => Some(a | b),
                    ExprOp::BitXor => Some(a ^ b),
                    ExprOp::Shl => (0..64)
                        .contains(&b)
                        .then(|| a.checked_shl(b as u32))
                        .flatten(),
                    ExprOp::Shr => (0..64)
                        .contains(&b)
                        .then(|| a.checked_shr(b as u32))
                        .flatten(),
                    ExprOp::Eq => Some((a == b) as i64),
                    ExprOp::Ne => Some((a != b) as i64),
                    ExprOp::Lt => Some((a < b) as i64),
                    ExprOp::Le => Some((a <= b) as i64),
                    ExprOp::Gt => Some((a > b) as i64),
                    ExprOp::Ge => Some((a >= b) as i64),
                    _ => unreachable!("object ops handled above"),
                }
                .ok_or_else(|| ConstructError::ExprOverflow {
                    message: String::new(),
                    path: String::new(),
                })?;
                stack.push(r.into_py(py).into_any());
            }
        }
    }
    stack
        .pop()
        .ok_or_else(|| ConstructError::ExprStackUnderflow {
            path: String::new(),
        })
}

impl ExprProgram {
    /// 是否含对象读取类 op（GetLocal/GetField/GetLoop/ToBool）：含则不能走 i64 快速 VM，
    /// 须经 [`eval_expr_any_with_locals`] 的对象栈求值。
    pub fn has_object_ops(&self) -> bool {
        self.max_stack & OBJECT_OPS_BIT != 0
    }
}

/// 压入一个值到固定大小 VM 栈顶。
///
/// 调用方需保证 `len < VM_STACK_SLOTS`（由 [`eval_expr_int`] 入口的
/// `max_stack` 检查间接保证）。
#[inline]
fn push_fixed(stack: &mut [i64; VM_STACK_SLOTS], len: &mut usize, val: i64) {
    stack[*len] = val;
    *len += 1;
}

/// 从固定大小 VM 栈弹出栈顶两个元素 `(a, b)`。
///
/// 弹出顺序：栈顶是 rhs（`b`），其下是 lhs（`a`）。
/// `len < 2` 时返回 [`ConstructError::ExprStackUnderflow`]（原子检查，不部分消费）。
#[inline]
fn pop2_fixed(
    stack: &[i64; VM_STACK_SLOTS],
    len: &mut usize,
) -> Result<(i64, i64), ConstructError> {
    if *len < 2 {
        return Err(ConstructError::ExprStackUnderflow {
            path: String::new(),
        });
    }
    *len -= 2;
    let a = stack[*len];
    let b = stack[*len + 1];
    Ok((a, b))
}

/// Python 风格的向下取整除法（`//`），对齐 Python `int.__floordiv__`。
///
/// 使用 `wrapping_*` 算术，永不 panic。调用方已保证 `b != 0` 且
/// 非 `i64::MIN / -1`（该组合由调用方前置检查报 `ExprOverflow`）。
/// 向负无穷取整，区别于 Rust `/` 的向零取整。
///
/// 示例（与 Python 一致）：`floor_div(-7, 2) = -4`，`floor_div(7, -2) = -4`。
fn floor_div(a: i64, b: i64) -> i64 {
    debug_assert!(b != 0, "division by zero must be checked by caller");
    let q = a.wrapping_div(b);
    let r = a.wrapping_rem(b);
    if r != 0 && ((r < 0) != (b < 0)) {
        q.wrapping_sub(1)
    } else {
        q
    }
}

/// Python 风格的取模（`%`），对齐 Python `int.__mod__`。
///
/// 使用 `wrapping_*` 算术，永不 panic。结果符号与除数一致，
/// 区别于 Rust `%` 的结果符号与被除数一致。
///
/// 示例（与 Python 一致）：`floor_rem(-7, 2) = 1`，`floor_rem(7, -2) = -1`。
fn floor_rem(a: i64, b: i64) -> i64 {
    debug_assert!(b != 0, "modulo by zero must be checked by caller");
    let r = a.wrapping_rem(b);
    if r != 0 && ((r < 0) != (b < 0)) {
        r.wrapping_add(b)
    } else {
        r
    }
}

/// 二元运算辅助（固定数组版）：弹出 `(a, b)`，压入 `f(a, b)`。
///
/// 泛型 `F` 接收 `(i64, i64)` 返回 `i64`。栈下溢由 [`pop2_fixed`] 处理。
#[inline]
fn binop_fixed<F>(
    stack: &mut [i64; VM_STACK_SLOTS],
    len: &mut usize,
    f: F,
) -> Result<(), ConstructError>
where
    F: FnOnce(i64, i64) -> i64,
{
    let (a, b) = pop2_fixed(stack, len)?;
    stack[*len] = f(a, b);
    *len += 1;
    Ok(())
}

/// 比较运算辅助（固定数组版）：弹出 `(a, b)`，压入 `f(a, b) as i64`（0 或 1）。
///
/// 泛型 `F` 接收 `(i64, i64)` 返回 `bool`，结果被 cast 为 `i64`（true→1, false→0）。
#[inline]
fn cmp_fixed<F>(
    stack: &mut [i64; VM_STACK_SLOTS],
    len: &mut usize,
    f: F,
) -> Result<(), ConstructError>
where
    F: FnOnce(i64, i64) -> bool,
{
    let (a, b) = pop2_fixed(stack, len)?;
    stack[*len] = if f(a, b) { 1 } else { 0 };
    *len += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::PyString;

    // ======================================================================
    // Python 测试辅助
    // ======================================================================

    /// 在测试运行前手动初始化 Python 解释器（幂等）。
    ///
    /// 参见 `context::tests::ensure_python_initialized` 的说明。
    fn ensure_python_initialized() {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(pyo3::prepare_freethreaded_python);
    }

    /// 在已初始化的 Python 解释器上执行闭包。
    fn with_python<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        ensure_python_initialized();
        Python::with_gil(f)
    }

    /// 构造一个含若干整数字段的 `Context`，用于表达式求值测试。
    ///
    /// 使用 `init_expr_values` + `set_field_at`（按索引缓冲的 expr_values API）。
    /// 返回的 `Context` 为 `new_root`，持有填充好的 `PyDict` 和 `expr_values`。
    fn make_context<'py>(py: Python<'py>, entries: &[(&str, i64)]) -> Context<'py> {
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

    // ======================================================================
    // ExprProgram / compute_max_stack
    // ======================================================================

    #[test]
    fn empty_program_is_empty() {
        let prog = ExprProgram::empty();
        assert!(prog.is_empty());
        assert_eq!(prog.max_stack(), 0);
        assert_eq!(prog.ops().len(), 0);
    }

    #[test]
    fn new_with_single_const_has_max_stack_1() {
        let prog = ExprProgram::new(vec![ExprOp::Const(42)]);
        assert!(!prog.is_empty());
        assert_eq!(prog.max_stack(), 1);
        assert_eq!(prog.ops().len(), 1);
    }

    #[test]
    fn new_with_single_getint_has_max_stack_1() {
        let prog = ExprProgram::new(vec![ExprOp::GetInt(0)]);
        assert_eq!(prog.max_stack(), 1);
    }

    #[test]
    fn new_with_binary_op_has_max_stack_2() {
        // [GetInt(0), GetInt(1), Add] → 深度 1, 2, 1，峰值 2
        let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Add]);
        assert_eq!(prog.max_stack(), 2);
    }

    #[test]
    fn new_with_chained_addition() {
        // count + flag + 1 → [GetInt(0), GetInt(1), Add, Const(1), Add]
        // 深度：1, 2, 1, 2, 1，峰值 2
        let prog = ExprProgram::new(vec![
            ExprOp::GetInt(0),
            ExprOp::GetInt(1),
            ExprOp::Add,
            ExprOp::Const(1),
            ExprOp::Add,
        ]);
        assert_eq!(prog.max_stack(), 2);
    }

    #[test]
    fn new_with_nested_expression() {
        // (a + b) * (c + d) → [G(0), G(1), Add, G(2), G(3), Add, Mul]
        // 深度：1, 2, 1, 2, 3, 2, 1，峰值 3
        let prog = ExprProgram::new(vec![
            ExprOp::GetInt(0),
            ExprOp::GetInt(1),
            ExprOp::Add,
            ExprOp::GetInt(2),
            ExprOp::GetInt(3),
            ExprOp::Add,
            ExprOp::Mul,
        ]);
        assert_eq!(prog.max_stack(), 3);
    }

    #[test]
    fn new_with_unary_ops_preserves_depth() {
        // [G(0), Neg] → 深度 1, 1，峰值 1
        let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Neg]);
        assert_eq!(prog.max_stack(), 1);

        // [G(0), Not, Neg, Not] → 深度 1, 1, 1, 1，峰值 1
        let prog2 = ExprProgram::new(vec![
            ExprOp::GetInt(0),
            ExprOp::Not,
            ExprOp::Neg,
            ExprOp::Not,
        ]);
        assert_eq!(prog2.max_stack(), 1);
    }

    #[test]
    fn new_with_comparison_ops() {
        // [G(0), Const(0), Gt] → 深度 1, 2, 1，峰值 2
        let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(0), ExprOp::Gt]);
        assert_eq!(prog.max_stack(), 2);
    }

    #[test]
    fn compute_max_stack_empty_returns_zero() {
        assert_eq!(compute_max_stack(&[]), 0);
    }

    #[test]
    fn compute_max_stack_all_pushes() {
        let ops = vec![ExprOp::Const(1), ExprOp::Const(2), ExprOp::Const(3)];
        assert_eq!(compute_max_stack(&ops), 3);
    }

    #[test]
    fn ops_returns_slice_reference() {
        let prog = ExprProgram::new(vec![ExprOp::Const(1), ExprOp::Const(2)]);
        assert_eq!(prog.ops(), &[ExprOp::Const(1), ExprOp::Const(2)]);
    }

    #[test]
    fn clone_preserves_ops_and_max_stack() {
        let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Add]);
        let cloned = prog.clone();
        assert_eq!(cloned.ops(), prog.ops());
        assert_eq!(cloned.max_stack(), prog.max_stack());
    }

    // ======================================================================
    // eval_expr_int：常量与字段引用
    // ======================================================================

    #[test]
    fn eval_const_returns_value() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let prog = ExprProgram::new(vec![ExprOp::Const(42)]);
            let result = eval_expr_int(&prog, &ctx, py).expect("const");
            assert_eq!(result, 42);
        });
    }

    #[test]
    fn eval_const_negative() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let prog = ExprProgram::new(vec![ExprOp::Const(-100)]);
            let result = eval_expr_int(&prog, &ctx, py).expect("neg const");
            assert_eq!(result, -100);
        });
    }

    #[test]
    fn eval_getint_returns_field_value() {
        with_python(|py| {
            let ctx = make_context(py, &[("count", 7)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0)]);
            let result = eval_expr_int(&prog, &ctx, py).expect("getint");
            assert_eq!(result, 7);
        });
    }

    #[test]
    fn eval_getint_multiple_fields() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 10), ("b", 20), ("c", 30)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(2)]);
            let result = eval_expr_int(&prog, &ctx, py).expect("getint idx 2");
            assert_eq!(result, 30);
        });
    }

    // ======================================================================
    // eval_expr_int：算术运算
    // ======================================================================

    #[test]
    fn eval_add_two_fields() {
        with_python(|py| {
            let ctx = make_context(py, &[("count", 3), ("flag", 5)]);
            // count + flag
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Add]);
            let result = eval_expr_int(&prog, &ctx, py).expect("add");
            assert_eq!(result, 8);
        });
    }

    #[test]
    fn eval_count_times_two() {
        with_python(|py| {
            let ctx = make_context(py, &[("count", 6)]);
            // count * 2
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(2), ExprOp::Mul]);
            let result = eval_expr_int(&prog, &ctx, py).expect("mul");
            assert_eq!(result, 12);
        });
    }

    #[test]
    fn eval_chained_addition_count_plus_flag_plus_one() {
        with_python(|py| {
            let ctx = make_context(py, &[("count", 3), ("flag", 5)]);
            // count + flag + 1 → [G(0), G(1), Add, Const(1), Add]
            let prog = ExprProgram::new(vec![
                ExprOp::GetInt(0),
                ExprOp::GetInt(1),
                ExprOp::Add,
                ExprOp::Const(1),
                ExprOp::Add,
            ]);
            let result = eval_expr_int(&prog, &ctx, py).expect("chained add");
            assert_eq!(result, 9);
        });
    }

    #[test]
    fn eval_sub() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 10), ("b", 3)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Sub]);
            let result = eval_expr_int(&prog, &ctx, py).expect("sub");
            assert_eq!(result, 7);
        });
    }

    #[test]
    fn eval_floor_div() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 17), ("b", 5)]);
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::FloorDiv]);
            let result = eval_expr_int(&prog, &ctx, py).expect("floordiv");
            assert_eq!(result, 3);
        });
    }

    #[test]
    fn eval_mod() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 17), ("b", 5)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Mod]);
            let result = eval_expr_int(&prog, &ctx, py).expect("mod");
            assert_eq!(result, 2);
        });
    }

    #[test]
    fn eval_floor_div_negative_dividend() {
        // Python: -7 // 2 = -4（向负无穷取整，不是 truncating 的 -3）
        with_python(|py| {
            let ctx = make_context(py, &[("a", -7), ("b", 2)]);
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::FloorDiv]);
            let result = eval_expr_int(&prog, &ctx, py).expect("floordiv neg dividend");
            assert_eq!(result, -4);
        });
    }

    #[test]
    fn eval_mod_negative_dividend() {
        // Python: -7 % 2 = 1（结果符号与除数一致）
        with_python(|py| {
            let ctx = make_context(py, &[("a", -7), ("b", 2)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Mod]);
            let result = eval_expr_int(&prog, &ctx, py).expect("mod neg dividend");
            assert_eq!(result, 1);
        });
    }

    #[test]
    fn eval_floor_div_negative_divisor() {
        // Python: 7 // -2 = -4（向负无穷取整，不是 truncating 的 -3）
        with_python(|py| {
            let ctx = make_context(py, &[("a", 7), ("b", -2)]);
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::FloorDiv]);
            let result = eval_expr_int(&prog, &ctx, py).expect("floordiv neg divisor");
            assert_eq!(result, -4);
        });
    }

    #[test]
    fn eval_floor_div_both_negative() {
        // Python: -7 // -1 = 7（负负得正，无取整差异）
        with_python(|py| {
            let ctx = make_context(py, &[("a", -7), ("b", -1)]);
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::FloorDiv]);
            let result = eval_expr_int(&prog, &ctx, py).expect("floordiv both neg");
            assert_eq!(result, 7);
        });
    }

    #[test]
    fn eval_mod_negative_divisor() {
        // Python: 7 % -2 = -1（结果符号与除数一致）
        with_python(|py| {
            let ctx = make_context(py, &[("a", 7), ("b", -2)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Mod]);
            let result = eval_expr_int(&prog, &ctx, py).expect("mod neg divisor");
            assert_eq!(result, -1);
        });
    }

    #[test]
    fn eval_floor_div_i64_min_div_minus_one_overflows() {
        // i64::MIN / -1 数学结果 +2^63 超出 i64 范围（Python 任意精度合法）。
        // checked 语义：显式 ExprOverflow（消息含 overflow），不静默回绕。
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let prog_div = ExprProgram::new(vec![
                ExprOp::Const(i64::MIN),
                ExprOp::Const(-1),
                ExprOp::FloorDiv,
            ]);
            let err = eval_expr_int(&prog_div, &ctx, py).expect_err("min div -1 overflows");
            match err {
                ConstructError::ExprOverflow { message, .. } => {
                    assert!(message.contains("overflow"), "message: {}", message);
                }
                other => panic!("expected ExprOverflow, got {:?}", other),
            }

            // i64::MIN % -1 数学结果为 0（合法，不报错）。
            let prog_mod = ExprProgram::new(vec![
                ExprOp::Const(i64::MIN),
                ExprOp::Const(-1),
                ExprOp::Mod,
            ]);
            let result_mod = eval_expr_int(&prog_mod, &ctx, py).expect("min mod -1");
            assert_eq!(result_mod, 0);
        });
    }

    #[test]
    fn eval_add_sub_mul_overflow_returns_expr_overflow() {
        // i64::MAX + 1 / i64::MIN - 1 / i64::MAX * i64::MAX → ExprOverflow。
        with_python(|py| {
            let ctx = Context::placeholder(py);
            for (a, b, op) in [
                (i64::MAX, 1i64, ExprOp::Add),
                (i64::MIN, 1i64, ExprOp::Sub),
                (i64::MAX, i64::MAX, ExprOp::Mul),
            ] {
                let prog = ExprProgram::new(vec![ExprOp::Const(a), ExprOp::Const(b), op]);
                let err = eval_expr_int(&prog, &ctx, py).expect_err("should overflow");
                assert!(
                    matches!(err, ConstructError::ExprOverflow { .. }),
                    "op {:?} should overflow, got {:?}",
                    op,
                    err
                );
            }
        });
    }

    #[test]
    fn eval_neg_i64_min_overflows() {
        // -(i64::MIN) 数学结果 +2^63 超界 → ExprOverflow。
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let prog = ExprProgram::new(vec![ExprOp::Const(i64::MIN), ExprOp::Neg]);
            let err = eval_expr_int(&prog, &ctx, py).expect_err("neg min overflows");
            assert!(matches!(err, ConstructError::ExprOverflow { .. }));
        });
    }

    #[test]
    fn eval_shift_amount_and_value_overflow_return_expr_overflow() {
        // 1 << 63（值超界）/ 1 << 64（移位量越界）/ -1 >> 64（移位量越界）
        // → ExprOverflow；-1 << 63（数学结果恰为 i64::MIN）合法。
        with_python(|py| {
            let ctx = Context::placeholder(py);
            for (a, b, op) in [
                (1i64, 63i64, ExprOp::Shl),
                (1i64, 64i64, ExprOp::Shl),
                (-1i64, 64i64, ExprOp::Shr),
                (2i64, 63i64, ExprOp::Shl),
            ] {
                let prog = ExprProgram::new(vec![ExprOp::Const(a), ExprOp::Const(b), op]);
                let err = eval_expr_int(&prog, &ctx, py).expect_err("should overflow");
                assert!(
                    matches!(err, ConstructError::ExprOverflow { .. }),
                    "{} {:?} {} should overflow, got {:?}",
                    a,
                    op,
                    b,
                    err
                );
            }
            // -1 << 63 == i64::MIN（合法边界，不报错）。
            let prog_ok = ExprProgram::new(vec![ExprOp::Const(-1), ExprOp::Const(63), ExprOp::Shl]);
            let v = eval_expr_int(&prog_ok, &ctx, py).expect("legal boundary shift");
            assert_eq!(v, i64::MIN);
        });
    }

    #[test]
    fn eval_nested_arithmetic() {
        // (a + b) * c → [G(0), G(1), Add, G(2), Mul]
        with_python(|py| {
            let ctx = make_context(py, &[("a", 2), ("b", 3), ("c", 4)]);
            let prog = ExprProgram::new(vec![
                ExprOp::GetInt(0),
                ExprOp::GetInt(1),
                ExprOp::Add,
                ExprOp::GetInt(2),
                ExprOp::Mul,
            ]);
            let result = eval_expr_int(&prog, &ctx, py).expect("nested");
            assert_eq!(result, 20); // (2+3)*4 = 20
        });
    }

    // ======================================================================
    // eval_expr_int：一元运算
    // ======================================================================

    #[test]
    fn eval_neg() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 42)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Neg]);
            let result = eval_expr_int(&prog, &ctx, py).expect("neg");
            assert_eq!(result, -42);
        });
    }

    #[test]
    fn eval_neg_negative_to_positive() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", -42)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Neg]);
            let result = eval_expr_int(&prog, &ctx, py).expect("neg");
            assert_eq!(result, 42);
        });
    }

    #[test]
    fn eval_not_bitwise() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 0)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Not]);
            let result = eval_expr_int(&prog, &ctx, py).expect("not 0");
            assert_eq!(result, -1); // !0 = -1 in i64
        });
    }

    #[test]
    fn eval_not_all_ones() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", -1)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Not]);
            let result = eval_expr_int(&prog, &ctx, py).expect("not -1");
            assert_eq!(result, 0); // !(-1) = 0
        });
    }

    // ======================================================================
    // eval_expr_int：比较运算
    // ======================================================================

    #[test]
    fn eval_gt_true() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 5)]);
            // a > 0
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(0), ExprOp::Gt]);
            let result = eval_expr_int(&prog, &ctx, py).expect("gt");
            assert_eq!(result, 1);
        });
    }

    #[test]
    fn eval_gt_false() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 0)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Gt]);
            let result = eval_expr_int(&prog, &ctx, py).expect("gt false");
            assert_eq!(result, 0);
        });
    }

    #[test]
    fn eval_eq_true() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 5)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(5), ExprOp::Eq]);
            let result = eval_expr_int(&prog, &ctx, py).expect("eq");
            assert_eq!(result, 1);
        });
    }

    #[test]
    fn eval_ne_true() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 5)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(6), ExprOp::Ne]);
            let result = eval_expr_int(&prog, &ctx, py).expect("ne");
            assert_eq!(result, 1);
        });
    }

    #[test]
    fn eval_lt_le_ge() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 3)]);

            // a < 5 → 1
            let prog_lt = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(5), ExprOp::Lt]);
            assert_eq!(eval_expr_int(&prog_lt, &ctx, py).expect("lt"), 1);

            // a <= 3 → 1
            let prog_le = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(3), ExprOp::Le]);
            assert_eq!(eval_expr_int(&prog_le, &ctx, py).expect("le"), 1);

            // a >= 5 → 0
            let prog_ge = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(5), ExprOp::Ge]);
            assert_eq!(eval_expr_int(&prog_ge, &ctx, py).expect("ge"), 0);
        });
    }

    // ======================================================================
    // eval_expr_int：位运算
    // ======================================================================

    #[test]
    fn eval_bitand() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 0xAB)]);
            // a & 0xFF → 0xAB
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(0xFF), ExprOp::BitAnd]);
            let result = eval_expr_int(&prog, &ctx, py).expect("bitand");
            assert_eq!(result, 0xAB);
        });
    }

    #[test]
    fn eval_bitor() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 0xF0)]);
            // a | 0x0F → 0xFF
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(0x0F), ExprOp::BitOr]);
            let result = eval_expr_int(&prog, &ctx, py).expect("bitor");
            assert_eq!(result, 0xFF);
        });
    }

    #[test]
    fn eval_bitxor() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 0xFF)]);
            // a ^ 0x0F → 0xF0
            let prog =
                ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(0x0F), ExprOp::BitXor]);
            let result = eval_expr_int(&prog, &ctx, py).expect("bitxor");
            assert_eq!(result, 0xF0);
        });
    }

    #[test]
    fn eval_shl() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 1)]);
            // a << 4 → 16
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(4), ExprOp::Shl]);
            let result = eval_expr_int(&prog, &ctx, py).expect("shl");
            assert_eq!(result, 16);
        });
    }

    #[test]
    fn eval_shr() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 256)]);
            // a >> 4 → 16
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(4), ExprOp::Shr]);
            let result = eval_expr_int(&prog, &ctx, py).expect("shr");
            assert_eq!(result, 16);
        });
    }

    #[test]
    fn eval_shl_negative_shift_count_returns_error() {
        // Python `a << b` 当 b < 0 时抛 ValueError，此处对齐行为。
        with_python(|py| {
            let ctx = Context::placeholder(py);
            // 1 << -1 → error
            let prog = ExprProgram::new(vec![ExprOp::Const(1), ExprOp::Const(-1), ExprOp::Shl]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                // DEC-09：负移位是 Program 类（ExprContext），不再是 Generic（DataMismatch）。
                Err(ConstructError::ExprContext { message, .. }) => {
                    assert!(message.contains("negative shift count"), "got: {}", message);
                }
                other => panic!("expected ExprContext error, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_shr_negative_shift_count_returns_error() {
        // Python `a >> b` 当 b < 0 时抛 ValueError，此处对齐行为。
        with_python(|py| {
            let ctx = Context::placeholder(py);
            // 256 >> -1 → error
            let prog = ExprProgram::new(vec![ExprOp::Const(256), ExprOp::Const(-1), ExprOp::Shr]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                // DEC-09：负移位是 Program 类（ExprContext），不再是 Generic（DataMismatch）。
                Err(ConstructError::ExprContext { message, .. }) => {
                    assert!(message.contains("negative shift count"), "got: {}", message);
                }
                other => panic!("expected ExprContext error, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // eval_expr_int：错误路径
    // ======================================================================

    #[test]
    fn eval_empty_program_returns_error() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let prog = ExprProgram::empty();
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { .. }) => {}
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_floor_div_by_zero_returns_error() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            // 10 / 0
            let prog =
                ExprProgram::new(vec![ExprOp::Const(10), ExprOp::Const(0), ExprOp::FloorDiv]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprDivByZero { .. }) => {}
                other => panic!("expected ExprDivByZero, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_mod_by_zero_returns_error() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            // 10 % 0
            let prog = ExprProgram::new(vec![ExprOp::Const(10), ExprOp::Const(0), ExprOp::Mod]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprDivByZero { .. }) => {}
                other => panic!("expected ExprDivByZero, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_stack_underflow_on_binary_op_with_empty_stack() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            // [Add] with empty stack → stack underflow
            let prog = ExprProgram::new(vec![ExprOp::Add]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprStackUnderflow { .. }) => {}
                other => panic!("expected ExprStackUnderflow, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_stack_underflow_on_unary_op_with_empty_stack() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            // [Neg] with empty stack → stack underflow
            let prog = ExprProgram::new(vec![ExprOp::Neg]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprStackUnderflow { .. }) => {}
                other => panic!("expected ExprStackUnderflow, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_getint_on_placeholder_context_returns_expr_context_error() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0)]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { .. }) => {}
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_getint_missing_field_returns_expr_field_missing_error() {
        with_python(|py| {
            // init_expr_values(2)，但只 set_field_at(0, "a")。idx 1 为 null 槽位。
            let mut ctx = Context::new_root(py).expect("new_root");
            ctx.init_expr_values(2);
            let key = PyString::new_bound(py, "a").unbind();
            let val = 1i64.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set a");
            // idx 1 保持 null

            let prog = ExprProgram::new(vec![ExprOp::GetInt(1)]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprFieldMissing { field, .. }) => {
                    assert!(
                        field.contains("1"),
                        "field should contain index 1: {}",
                        field
                    );
                }
                other => panic!("expected ExprFieldMissing, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_getint_wrong_type_returns_expr_type_error() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            // 存入 str 值而非 int
            let str_val = PyString::new_bound(py, "hello").into_any();
            let key = PyString::new_bound(py, "name").unbind();
            ctx.set_field_at(0, &key, &str_val, py).expect("set str");
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0)]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprType {
                    field, expected, ..
                }) => {
                    assert!(
                        field.contains("0"),
                        "field should contain index 0: {}",
                        field
                    );
                    assert!(expected.contains("integer"));
                }
                other => panic!("expected ExprType, got {:?}", other),
            }
        });
    }

    #[test]
    fn eval_getint_index_out_of_bounds_returns_field_missing_error() {
        // expr_values 有 1 个槽位，GetInt(5) 越界 → ExprFieldMissing（null 槽位）
        with_python(|py| {
            let ctx = make_context(py, &[("count", 1)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(5)]);
            let result = eval_expr_int(&prog, &ctx, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprFieldMissing { field, .. }) => {
                    assert!(field.contains("5"), "field should contain idx 5: {}", field);
                }
                other => panic!("expected ExprFieldMissing, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // eval_expr_int：复杂表达式（模拟真实场景）
    // ======================================================================

    #[test]
    fn eval_bytes_length_expression() {
        // 模拟 Bytes(count) → 仅引用 count
        with_python(|py| {
            let ctx = make_context(py, &[("count", 42)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0)]);
            let result = eval_expr_int(&prog, &ctx, py).expect("bytes len");
            assert_eq!(result, 42);
        });
    }

    #[test]
    fn eval_bytes_count_plus_flag_expression() {
        // 模拟 Bytes(count + flag)
        with_python(|py| {
            let ctx = make_context(py, &[("count", 10), ("flag", 2)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::GetInt(1), ExprOp::Add]);
            let result = eval_expr_int(&prog, &ctx, py).expect("bytes len");
            assert_eq!(result, 12);
        });
    }

    #[test]
    fn eval_computed_end_minus_start() {
        // 模拟 Computed(end - start)
        with_python(|py| {
            let ctx = make_context(py, &[("start", 0), ("end", 4)]);
            let prog = ExprProgram::new(vec![
                ExprOp::GetInt(1), // end
                ExprOp::GetInt(0), // start
                ExprOp::Sub,
            ]);
            let result = eval_expr_int(&prog, &ctx, py).expect("computed");
            assert_eq!(result, 4);
        });
    }

    #[test]
    fn eval_switch_cond_expression() {
        // 模拟 Switch 条件: type_flag == 1
        with_python(|py| {
            let ctx = make_context(py, &[("type_flag", 1)]);
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Eq]);
            let result = eval_expr_int(&prog, &ctx, py).expect("switch cond");
            assert_eq!(result, 1);
        });
    }

    // ======================================================================
    // Context::get_int_at（Vec 化 API 集成测试）
    // ======================================================================

    #[test]
    fn get_int_at_returns_value() {
        with_python(|py| {
            let ctx = make_context(py, &[("count", 42)]);
            assert_eq!(ctx.get_int_at(0, py).expect("get int"), 42);
        });
    }

    #[test]
    fn get_int_at_multiple_fields() {
        with_python(|py| {
            let ctx = make_context(py, &[("a", 10), ("b", 20), ("c", 30)]);
            assert_eq!(ctx.get_int_at(0, py).expect("a"), 10);
            assert_eq!(ctx.get_int_at(1, py).expect("b"), 20);
            assert_eq!(ctx.get_int_at(2, py).expect("c"), 30);
        });
    }

    #[test]
    fn get_int_at_null_slot_returns_field_missing_error() {
        // init_expr_values(2) 但只设置 idx 0 → idx 1 为 null
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("new_root");
            ctx.init_expr_values(2);
            let key = PyString::new_bound(py, "a").unbind();
            let val = 1i64.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set a");

            let result = ctx.get_int_at(1, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprFieldMissing { field, .. }) => {
                    assert!(field.contains("1"), "field: {}", field);
                }
                other => panic!("expected ExprFieldMissing, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_on_placeholder_returns_expr_context_error() {
        with_python(|py| {
            let ctx = Context::placeholder(py);
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { message, .. }) => {
                    assert!(message.contains("not initialized"), "message: {}", message);
                }
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_wrong_type_returns_expr_type_error() {
        with_python(|py| {
            let mut ctx = Context::new_root(py).expect("root");
            ctx.init_expr_values(1);
            let str_val = PyString::new_bound(py, "hello").into_any();
            let key = PyString::new_bound(py, "name").unbind();
            ctx.set_field_at(0, &key, &str_val, py).expect("set str");
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprType { expected, .. }) => {
                    assert!(expected.contains("integer"));
                }
                other => panic!("expected ExprType, got {:?}", other),
            }
        });
    }

    #[test]
    fn get_int_at_negative_value() {
        with_python(|py| {
            let ctx = make_context(py, &[("offset", -100)]);
            assert_eq!(ctx.get_int_at(0, py).expect("get negative"), -100);
        });
    }

    #[test]
    fn get_int_at_i64_max() {
        with_python(|py| {
            let ctx = make_context(py, &[("max", i64::MAX)]);
            assert_eq!(ctx.get_int_at(0, py).expect("get max"), i64::MAX);
        });
    }

    #[test]
    fn get_int_at_minus_one_distinguished_from_error() {
        // PyLong_AsLongLong(-1) 返回 -1 但 PyErr_Occurred 为 null → 正常返回 -1
        with_python(|py| {
            let ctx = make_context(py, &[("val", -1)]);
            assert_eq!(ctx.get_int_at(0, py).expect("get -1"), -1);
        });
    }

    #[test]
    fn get_int_at_without_init_returns_expr_context_error() {
        // new_root 未调用 init_expr_values → expr_values = None
        with_python(|py| {
            let ctx = Context::new_root(py).expect("root");
            let result = ctx.get_int_at(0, py);
            assert!(result.is_err());
            match result {
                Err(ConstructError::ExprContext { message, .. }) => {
                    assert!(message.contains("not initialized"));
                }
                other => panic!("expected ExprContext, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // ExprOp 派生 trait
    // ======================================================================

    #[test]
    fn exprop_is_copy() {
        fn assert_copy<T: Copy>() {}
        assert_copy::<ExprOp>();
    }

    #[test]
    fn exprop_equality() {
        assert_eq!(ExprOp::Const(42), ExprOp::Const(42));
        assert_ne!(ExprOp::Const(42), ExprOp::Const(43));
        assert_eq!(ExprOp::Add, ExprOp::Add);
        assert_ne!(ExprOp::Add, ExprOp::Sub);
        assert_eq!(ExprOp::GetInt(0), ExprOp::GetInt(0));
        assert_ne!(ExprOp::GetInt(0), ExprOp::GetInt(1));
    }

    #[test]
    fn exprop_debug_format() {
        let op = ExprOp::Const(42);
        assert_eq!(format!("{:?}", op), "Const(42)");

        let op = ExprOp::GetInt(3);
        assert_eq!(format!("{:?}", op), "GetInt(3)");

        let op = ExprOp::Add;
        assert_eq!(format!("{:?}", op), "Add");
    }

    // ======================================================================
    // 测试辅助函数验证
    // ======================================================================

    #[test]
    fn make_context_helper_works() {
        // 验证测试辅助函数 make_context 正确填充 PyDict 和 expr_values
        with_python(|py| {
            let ctx = make_context(py, &[("a", 1), ("b", 2), ("c", 3)]);
            assert_eq!(ctx.fields().expect("fields").len(), 3);
            assert_eq!(ctx.get_int_at(0, py).expect("a"), 1);
            assert_eq!(ctx.get_int_at(1, py).expect("b"), 2);
            assert_eq!(ctx.get_int_at(2, py).expect("c"), 3);
        });
    }
}

/// 按名消费者的编译期解析结果（编译期解析规则）。
///
/// - `Frame(idx)`：宿主 Struct 字段槽位（与 `GetInt(idx)` 同源）；
/// - `Local(name)`：包装器局部命名成员（运行期沿 locals 栈自顶向下取首个命中）。
///
/// 由 `compile` 在编译期解析（缺失/歧义/前向/WO → `CompilationError`），
/// 运行期经 `Context::get_resolved` 读取。
#[derive(Debug)]
pub enum ResolvedRef {
    Frame(usize),
    Local(Py<PyString>),
}

/// 单一 op 名称表 / 编码往返 / 未知 op / VM 防御。
#[cfg(test)]
mod bl08_op_table_tests {
    use super::*;
    use pyo3::types::PyList;

    fn roundtrip(py: Python<'_>, code: &str) -> Result<Option<ExprOp>, OpParseError> {
        let list = py.eval_bound(code, None, None).unwrap();
        let list = list.downcast::<PyList>().unwrap();
        let tuple = list
            .get_item(0)
            .unwrap()
            .downcast_into::<pyo3::types::PyTuple>()
            .unwrap();
        let name: String = tuple.get_item(0).unwrap().extract().unwrap();
        parse_op(&name, &tuple)
    }

    #[test]
    fn names_cover_every_variant_and_roundtrip() {
        let all = [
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
        ];
        let names: Vec<&str> = all.iter().map(|o| o.name()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "op names must be unique");
        Python::with_gil(|py| {
            assert!(matches!(
                roundtrip(py, "[('getlocal', 7)]"),
                Ok(Some(ExprOp::GetLocal(7)))
            ));
            assert!(matches!(
                roundtrip(py, "[('getfield', 3)]"),
                Ok(Some(ExprOp::GetField(3)))
            ));
            assert!(matches!(
                roundtrip(py, "[('getloop', 1)]"),
                Ok(Some(ExprOp::GetLoop(1)))
            ));
            assert!(matches!(
                roundtrip(py, "[('tobool',)]"),
                Ok(Some(ExprOp::ToBool))
            ));
            assert!(matches!(roundtrip(py, "[('bogus', 1)]"), Ok(None)));
            assert!(roundtrip(py, "[('getloop', 2)]").is_err());
            assert!(roundtrip(py, "[('getint', 'x')]").is_err());
        });
    }

    /// 全 op 镜像一致性：对每个变体，`name()` 经 Python 元组 → `parse_op` 必须还原同一 op（参数取代表值）。
    #[test]
    fn every_op_name_roundtrips_through_parse_op() {
        let samples = [
            ExprOp::GetInt(5),
            ExprOp::Const(-3),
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
            ExprOp::GetLocal(9),
            ExprOp::GetField(4),
            ExprOp::GetLoop(0),
            ExprOp::GetLoop(1),
            ExprOp::ToBool,
        ];
        Python::with_gil(|py| {
            for op in samples {
                let code = match op {
                    ExprOp::GetInt(i) => format!("[('getint', {})]", i),
                    ExprOp::Const(v) => format!("[('const', {})]", v),
                    ExprOp::GetLocal(i) => format!("[('getlocal', {})]", i),
                    ExprOp::GetField(i) => format!("[('getfield', {})]", i),
                    ExprOp::GetLoop(s) => format!("[('getloop', {})]", s),
                    ref o => format!("[('{}',)]", o.name()),
                };
                assert_eq!(
                    roundtrip(py, &code).ok().flatten(),
                    Some(op),
                    "roundtrip failed for {}",
                    op.name()
                );
            }
        });
    }

    /// 快速路径与通用对象栈语义一致：单 GetInt 都返回字段原始对象；含对象 op 的程序必走通用路径。
    #[test]
    fn eval_expr_any_fast_path_matches_generic_semantics() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            ctx.set_field_at(
                0,
                &PyString::new_bound(py, "a").unbind(),
                &7i64.into_py(py).into_bound(py),
                py,
            )
            .unwrap();
            let single = ExprProgram::new(vec![ExprOp::GetInt(0)]);
            assert!(!single.has_object_ops());
            let fast = eval_expr_any(&single, &ctx, py).unwrap();
            let generic = eval_expr_any_generic(&single, &ctx, py, None).unwrap();
            assert!(fast.bind(py).eq(generic.bind(py)).unwrap());
            assert_eq!(fast.bind(py).extract::<i64>().unwrap(), 7);
            // 含对象 op 的程序走通用路径：字段为精确 int 时可参与算术（与 L5b 判定互补，运行期防御仅在非 int 时触发）。
            let obj = ExprProgram::new(vec![ExprOp::GetField(0), ExprOp::Const(1), ExprOp::Add]);
            assert!(obj.has_object_ops());
            assert_eq!(
                eval_expr_any(&obj, &ctx, py)
                    .unwrap()
                    .bind(py)
                    .extract::<i64>()
                    .unwrap(),
                8
            );
            let bytes_val = pyo3::types::PyBytes::new_bound(py, b"x").into_any();
            ctx.set_field_at(0, &PyString::new_bound(py, "a").unbind(), &bytes_val, py)
                .unwrap();
            let e = eval_expr_any(&obj, &ctx, py).unwrap_err();
            assert!(e.to_string().contains("cannot participate in arithmetic"));
        });
    }

    #[test]
    fn max_stack_counts_new_pushes_and_vm_is_defensive() {
        assert_eq!(
            compute_max_stack(&[
                ExprOp::GetLocal(0),
                ExprOp::GetField(1),
                ExprOp::ToBool,
                ExprOp::Add
            ]),
            2
        );
        assert_eq!(ExprProgram::new(vec![ExprOp::GetLoop(0)]).max_stack(), 1);
        // GetField 真实执行（对象栈，读 ctx 字段对象）；未改写的 GetLoop → 运行期防御性 Generic。
        Python::with_gil(|py| {
            let mut ctx = Context::new_root(py).expect("ctx");
            let prog = ExprProgram::new(vec![ExprOp::GetLoop(0)]);
            let e = eval_expr_any_with_locals(&prog, &ctx, py, None).unwrap_err();
            assert!(
                matches!(e, ConstructError::Generic { .. })
                    && e.to_string().contains("rewritten at compile time")
            );
            // GetLocal 真正读取局部值——locals 表条目名 → ctx locals 栈（与按名消费者同路径）。
            let prog = ExprProgram::new(vec![ExprOp::GetLocal(0)]);
            // 无 locals 表（None / 字段未安装）→ Invariant Generic。
            let e = eval_expr_any_with_locals(&prog, &ctx, py, None).unwrap_err();
            assert!(e.to_string().contains("no locals table"), "{}", e);
            let table = crate::compile::sites::LocalTable {
                entries: vec![crate::compile::sites::LocalEntry {
                    name: pyo3::types::PyString::new_bound(py, "x").unbind(),
                    ty: crate::constructors::spec::ExprTypeRef::Any,
                }]
                .into(),
            };
            // 表存在但 locals 栈中无该名字 → ExprFieldMissing（缺失不静默）。
            let e = eval_expr_any_with_locals(&prog, &ctx, py, Some(&table)).unwrap_err();
            assert!(
                matches!(e, ConstructError::ExprFieldMissing { .. }),
                "{}",
                e
            );
            // 推入局部作用域 {x: 7}（guard 存活期间求值）→ 读到 7；算术（精确 int）与 ToBool 可用；
            // 经 Context 字段级 locals（StructNode 安装）读取与显式传表等价。
            let mut scope = ctx.push_locals(py).unwrap();
            scope
                .set_local(
                    &PyString::new_bound(py, "x"),
                    &7i64.into_py(py).into_bound(py),
                )
                .unwrap();
            let ctx: &Context<'_> = &scope;
            let v = eval_expr_any_with_locals(&prog, ctx, py, Some(&table)).unwrap();
            assert_eq!(v.bind(py).extract::<i64>().unwrap(), 7);
            let add = ExprProgram::new(vec![ExprOp::GetLocal(0), ExprOp::Const(1), ExprOp::Add]);
            assert_eq!(
                eval_expr_any_with_locals(&add, ctx, py, Some(&table))
                    .unwrap()
                    .bind(py)
                    .extract::<i64>()
                    .unwrap(),
                8
            );
            let tb = ExprProgram::new(vec![ExprOp::GetLocal(0), ExprOp::ToBool]);
            assert!(eval_expr_any_with_locals(&tb, ctx, py, Some(&table))
                .unwrap()
                .bind(py)
                .extract::<bool>()
                .unwrap());
            scope.set_field_locals(Some(std::sync::Arc::new(table)));
            let v = eval_expr_any_with_locals(&prog, &scope, py, None).unwrap();
            assert_eq!(v.bind(py).extract::<i64>().unwrap(), 7);
            // Int 站点入口 eval_expr_int 对含 GetLocal 的程序走对象栈并要求精确 int。
            assert_eq!(eval_expr_int(&add, &scope, py).unwrap(), 8);
            let b = ExprProgram::new(vec![ExprOp::GetLocal(0), ExprOp::ToBool]);
            assert!(eval_expr_bool(&b, &scope, py).unwrap());
            scope.set_field_locals(None);
            drop(scope);
        });
    }
}

/// `ExprProgram` 布局与打包位契约：单机器字承载栈深度（低位）与 object_ops（最高位）。
#[cfg(test)]
mod expr_program_layout_tests {
    use super::*;

    #[test]
    fn program_is_vec_plus_one_word() {
        assert_eq!(
            std::mem::size_of::<ExprProgram>(),
            std::mem::size_of::<Vec<ExprOp>>() + std::mem::size_of::<usize>()
        );
        assert_eq!(std::mem::size_of::<crate::nodes::Node>(), 96);
    }

    #[test]
    fn depth_and_flag_are_packed_independently() {
        let pure = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(1), ExprOp::Add]);
        assert_eq!(pure.max_stack(), 2);
        assert!(!pure.has_object_ops());
        let obj = ExprProgram::new(vec![ExprOp::GetLocal(0), ExprOp::Const(1), ExprOp::Add]);
        assert_eq!(obj.max_stack(), 2);
        assert!(obj.has_object_ops());
        let deep = ExprProgram::new(vec![ExprOp::Const(1); 32]);
        assert_eq!(deep.max_stack(), 32);
        assert!(deep.max_stack() <= VM_STACK_SLOTS);
        assert!(ExprProgram::empty().max_stack() == 0 && !ExprProgram::empty().has_object_ops());
    }
}
