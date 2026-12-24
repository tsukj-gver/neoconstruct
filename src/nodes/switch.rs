//! 层/职责：L6b 值策略/控制节点 —— 多分支条件。
//! SwitchNode：多分支条件节点（i64 / PyObject 双路径匹配）。
//!
//! Python 参考：`construct/construct/core.py` `Switch`（L4002-4058）。
//!
//! ## 行为概述
//!
//! `Switch(keyfunc, cases, default=Pass)` 求值 keyfunc，根据结果在 cases dict 中
//! 匹配，命中则委托对应 subcon 的 parse/build；未命中走 default。
//!
//! ## 双路径匹配
//!
//! - i64 路径（[`SwitchKey::ConstInt`] / [`SwitchKey::IntExpr`]）：i64 key，
//!   Rust 内 `==` 匹配（零 FFI）；keyfunc 支持 int/bool 常量与字段名表达式
//!   （含算术，如 `n + 1`）
//! - PyObject 路径（[`SwitchKey::Object`] / [`SwitchKey::ConstObj`]）：PyObject key，经 L7 `__eq__` 匹配
//!   （每比较 1 FFI，N=cases 数）；保留变体，当前编译路径仅产出 i64 路径
//! - keyfunc 不接收 Python callable/lambda
//!
//! ## sizeof 实现
//!
//! `sizeof` 拆分 `match_sub_int`（无需 py token）和 `match_sub_py`（需 py）。
//! `sizeof` 仅调 `match_sub_int`，避免无谓获取 GIL。

use crate::call_user::{call_user_with, CallSite};
use crate::context::Context;
use crate::error::ConstructError;
use crate::expr::{eval_expr_any_with_locals, eval_expr_int, ExprProgram};
use crate::path::Path;
use crate::stream::{BuildStream, ParseStream};
use crate::value_gate::{exact_eq, exact_int, is_exact_lookup_key};
use pyo3::prelude::*;

use super::{Construct, Node, PyTraverseError, PyVisit};

// ---------------------------------------------------------------------------
// SwitchKey
// ---------------------------------------------------------------------------

/// Switch 的 keyfunc 来源。
///
/// 编译期从用户面 keyfunc 分类：
/// - `ConstInt(k)`：常量 int key（罕见，主要用于调试）
/// - `IntExpr(prog)`：字段名 int 表达式（`n` 是 int 字段，含算术如 `n + 1`）→ i64 路径（零 FFI）
/// - `Object(prog)`：对象字段键（`GetField` 程序；BL-08b-2）→ PyObject 路径（经 L7 `__eq__`）；
///   保留变体，当前编译路径仅产出 ConstInt / IntExpr
///
/// keyfunc 不接收 Python callable/lambda。
///
/// 注：`FieldName` 未实现 `Clone`，因此不 derive `Clone`，与 `IfThenElseNode`
/// 等持有非 Clone 字段的类型保持一致。
#[derive(Debug)]
pub enum SwitchKey {
    /// 常量 int key（编译期已知）。
    ConstInt(i64),
    /// 单字段 int 表达式（i64 匹配路径）。
    /// 运行时求值 ExprProgram 得 i64 → Rust 内 i64 == 匹配 cases（零 FFI）。
    IntExpr(ExprProgram),
    /// BL-08b-2：对象字段键（`GetField(idx)` 程序；字段根 SiteType 为 Bytes/Object）→ PyObject 路径。
    /// 运行时经 `eval_expr_any_with_locals` 取对象 → cases 匹配。
    Object(ExprProgram),
    /// BL-08b-2：常量对象键（精确 str/bytes、Enum 成员、其它非 callable 常量）。
    ConstObj(Py<PyAny>),
}

// ---------------------------------------------------------------------------
// SwitchCase
// ---------------------------------------------------------------------------

/// 单个 case 项：Python key + 预编译的 subcon。
///
/// 编译期从 Python dict `{key: subcon}` 展开。每个 case 同时缓存：
/// - `key_py`：Python 侧 key（int/str/bytes），用于 PyObject `__eq__`
/// - `key_int`：若 key 是 int，额外存 i64 用于零 FFI 快速匹配（i64 快速路径）
#[derive(Debug)]
pub struct SwitchCase {
    /// Python 侧 key（**原始对象身份**，BL-08b-2 起 Enum 成员/自定义对象不再折叠为 `.value`）。
    key_py: Py<PyAny>,
    /// 若 key 是精确 int，缓存其 i64 值（i64 快速匹配用）；否则 None。
    key_int: Option<i64>,
    /// 非精确内置键（Enum 成员 / 自定义对象）：比较经 L7（`ValueNormalize` 回调点，用户 `__eq__` 可执行任意代码）。
    needs_user_eq: bool,
    /// 该 key 对应的子树。
    subcon: Box<Node>,
}

impl SwitchCase {
    /// 创建一个 `SwitchCase`，自动从 Python key 提取 i64 缓存（若可）。
    ///
    /// # 参数
    ///
    /// - `key_py`：Python 侧 key（int / str / bytes 等）
    /// - `subcon`：该 key 对应的子节点
    pub fn new(py: Python<'_>, key_py: Py<PyAny>, subcon: Node) -> Result<Self, ConstructError> {
        // BL-08b-2：case key **保留原始对象身份**（Enum 成员 / 自定义对象不再折叠）。
        // 精确内置标量 → C 级比较（精确 int 额外走 i64 快速路径）；非精确 → `needs_user_eq`，
        // 比较经 L7（用户 `__eq__` 可执行任意代码；Host/Control/User 原样传播）。
        // 不执行任何协议（不调 __index__/__int__）。
        let exact = is_exact_lookup_key(key_py.bind(py));
        let key_int: Option<i64> = if exact {
            exact_int(key_py.bind(py))
        } else {
            None
        };
        Ok(Self {
            key_py,
            key_int,
            needs_user_eq: !exact,
            subcon: Box::new(subcon),
        })
    }

    /// 返回 Python 侧 key 引用。
    pub fn key_py(&self) -> &Py<PyAny> {
        &self.key_py
    }

    /// 返回 i64 快速匹配值（若 key 是精确 int）。
    pub fn key_int(&self) -> Option<i64> {
        self.key_int
    }

    /// 是否为非精确键（比较经 L7 用户 `__eq__`）。
    pub fn needs_user_eq(&self) -> bool {
        self.needs_user_eq
    }

    /// i64 快速路径无法匹配、需要走对象慢路径的键：非精确键，或**精确但非 int** 的标量
    /// （bool/float/None：`key_int` 为 None；`1 == True`、`1 == 1.0` 按 Python 相等语义经 C 级比较命中）。
    pub fn needs_slow_path(&self) -> bool {
        self.needs_user_eq || self.key_int.is_none()
    }

    /// 返回子节点引用。
    pub fn subcon(&self) -> &Node {
        &self.subcon
    }
}

// ---------------------------------------------------------------------------
// SwitchNode
// ---------------------------------------------------------------------------

/// 多分支条件节点（对应 Python construct `Switch`，core.py L4002）。
///
/// # 三方法行为
///
/// 对齐 Python `Switch._parse` / `_build` / `_sizeof`（L4041-4058）：
/// - parse：求 key → 匹配 cases → 委托 subcon.parse（未命中走 default）
/// - build：对称
/// - sizeof：仅 [`SwitchKey::ConstInt`] 返回确定路径；其他返回 Err（无法在 sizeof 求值）
///
/// # 双路径匹配
///
/// 求出 key 后的匹配顺序（核心优化）：
/// 1. **i64 快速路径**：若 key 是 IntExpr 求值结果 i64，遍历 cases 的 `key_int`，
///    Rust 内 i64 == 匹配（零 FFI）
/// 2. **PyObject 慢路径**：快速路径未命中，或 key 是 Object/ConstObj(PyObject)，遍历 cases
///    用 `PyObject_RichCompare` 求 `__eq__`（每比较 1 FFI）
/// 3. **default 兜底**：全部未命中，委托 default subcon
///
/// # 已知限制（与 Python 不完全 parity）
///
/// - `default=Error` 不支持：Python 的 `Error` 构造器未实现
/// - keyfunc 不接收 Python callable/lambda
#[derive(Debug)]
pub struct SwitchNode {
    /// keyfunc 编译期分类。
    key: SwitchKey,
    /// 编译期从 Python dict 展开的 cases 列表。
    cases: Vec<SwitchCase>,
    /// 默认 subcon（编译期保证非空——Python `default=None` 时由 Python 侧替换为 Pass）。
    default: Box<Node>,
}

impl SwitchNode {
    /// 创建 `SwitchNode`，包含给定的 key、cases 与 default subcon。
    pub fn new(key: SwitchKey, cases: Vec<SwitchCase>, default: Node) -> Self {
        Self {
            key,
            cases,
            default: Box::new(default),
        }
    }

    /// 返回 keyfunc 分类引用。
    pub fn key(&self) -> &SwitchKey {
        &self.key
    }

    /// 返回 cases 切片。
    pub fn cases(&self) -> &[SwitchCase] {
        &self.cases
    }

    /// 返回 default subcon 引用。
    pub fn default(&self) -> &Node {
        &self.default
    }

    /// BL-04a：子树内是否有按名/整体读取 context 的消费者（结构与 `has_expressions` 同）。
    pub fn has_context_consumer(&self) -> bool {
        // BL-04a：key 引用字段，或任一 case/default 子树内有消费者。
        !matches!(self.key, SwitchKey::ConstInt(_) | SwitchKey::ConstObj(_))
            || self.cases.iter().any(|c| c.subcon.has_context_consumer())
            || self.default.has_context_consumer()
    }

    /// has_expressions：IntExpr 与 Object 都引用 Struct 字段，返回 true。
    /// ConstInt 不引用字段，返回 false。
    pub fn has_expressions(&self) -> bool {
        // BL-04a：所有 case 与 default 子树的表达式/按名消费者都需要宿主 sink。
        !matches!(self.key, SwitchKey::ConstInt(_) | SwitchKey::ConstObj(_))
            || self.cases.iter().any(|c| c.subcon.has_expressions())
            || self.default.has_expressions()
    }

    /// 求值 keyfunc，返回 (i64 快速匹配值, PyObject 慢匹配值)。
    ///
    /// - [`SwitchKey::ConstInt`] → `(Some(k), None)` —— 仅走快速路径
    /// - [`SwitchKey::IntExpr`] → `(Some(求值结果), None)` —— 仅走快速路径
    /// - [`SwitchKey::Object`] / [`SwitchKey::ConstObj`] → `(None, Some(PyObject))` —— 仅走慢路径
    ///
    /// IntExpr 求值失败（字段缺失）错误向上传播（与 Computed 同路径）。
    /// Object 键程序求值失败（字段缺失）错误向上传播。
    fn eval_key(
        &self,
        ctx: &Context<'_>,
        py: Python<'_>,
    ) -> Result<(Option<i64>, Option<Py<PyAny>>), ConstructError> {
        match &self.key {
            SwitchKey::ConstInt(k) => Ok((Some(*k), None)),
            SwitchKey::IntExpr(prog) => {
                // 复用 ExprProgram 通用求值（GetInt 单 op 是 try_eval_simple_cmp
                // 未覆盖的模式；直接走 eval_expr_int）。
                let v = eval_expr_int(prog, ctx, py)?;
                Ok((Some(v), None))
            }
            SwitchKey::Object(prog) => {
                // BL-08b-2：对象字段键（GetField 程序）→ 对象栈求值。
                let val = eval_expr_any_with_locals(prog, ctx, py, None)?;
                Ok((None, Some(val)))
            }
            SwitchKey::ConstObj(obj) => Ok((None, Some(obj.clone_ref(py)))),
        }
    }

    /// i64 快速路径：i64 匹配 cases，返回命中 subcon 引用。
    ///
    /// 不需要 py token（纯 Rust i64 == 比较），可在 sizeof 接口调用。
    fn match_sub_int(&self, key_int: i64) -> &Node {
        for case in &self.cases {
            if let Some(ck) = case.key_int {
                if ck == key_int {
                    return &case.subcon;
                }
            }
        }
        &self.default
    }

    /// 选择分支：i64 快速路径优先；快速路径落到 default 且存在非精确 case（Enum 成员/自定义对象，
    /// BL-08b-2 保留对象身份）时，再用 i64 的 PyLong 走 L7 慢路径（`1 == Kind.A` 等）。
    fn select_sub<'a>(
        &'a self,
        key_int: Option<i64>,
        key_py: Option<&Py<PyAny>>,
        py: Python<'_>,
        path: &Path,
    ) -> Result<&'a Node, ConstructError> {
        match (key_int, key_py) {
            (Some(k), _) => {
                let fast = self.match_sub_int(k);
                if std::ptr::eq(fast, self.default.as_ref())
                    && self.cases.iter().any(|c| c.needs_slow_path())
                {
                    let k_obj: Py<PyAny> = k.into_py(py).into_any();
                    return self.match_sub_py(&k_obj, py, path);
                }
                Ok(fast)
            }
            (None, Some(kp)) => self.match_sub_py(kp, py, path),
            // eval_key 的返回保证二者恰一为 Some，不会到达此分支
            (None, None) => Ok(&self.default),
        }
    }

    /// PyObject 慢路径：PyObject `__eq__` 匹配 cases。
    ///
    /// 需要 py token（用户 `__eq__` 经 L7 边界，可能失败）。
    fn match_sub_py<'a>(
        &'a self,
        key_py: &Py<PyAny>,
        py: Python<'_>,
        path: &Path,
    ) -> Result<&'a Node, ConstructError> {
        for case in &self.cases {
            if py_eq(key_py, &case.key_py, py, path)? {
                return Ok(&case.subcon);
            }
        }
        Ok(&self.default)
    }
}

// ---------------------------------------------------------------------------
// py_eq：PyObject __eq__ 比较（经 L7 边界）
// ---------------------------------------------------------------------------

/// PyObject `__eq__` 比较（经 L7 边界 `EqualityCompare`：用户 `__eq__` 可执行任意代码）。
///
/// 历史实现对 `__eq__` 异常 `PyErr_Clear` 并视为不匹配——会把 KeyboardInterrupt /
/// ExplicitError 子类 / 用户 `__eq__` 的真实错误一并吞掉。现按 DEC-06 经 L7 分类：
/// 普通异常 → User，BaseException → Host，控制流 → Control，原样传播。
fn py_eq(
    a: &Py<PyAny>,
    b: &Py<PyAny>,
    py: Python<'_>,
    path: &Path,
) -> Result<bool, ConstructError> {
    // 仅当**两侧都精确**内置标量时 C 级比较（不执行用户代码）；否则对**原始对象**经 L7 调用
    // `a == b`（用户 `__eq__`/Enum 比较；Host/Control/User 原样传播）。BL-08b-2：不再对字段值
    // 做 normalize/`__index__` 折叠（plain Enum 成员键、自定义 `__index__` 键按身份/相等语义比较）。
    if is_exact_lookup_key(a.bind(py)) && is_exact_lookup_key(b.bind(py)) {
        return Ok(exact_eq(py, a.bind(py), b.bind(py)).unwrap_or(false));
    }
    call_user_with(
        py,
        CallSite::ValueNormalize,
        path,
        || a.bind(py).eq(b.bind(py)),
        |e, p| ConstructError::Generic {
            message: format!("Switch key comparison failed: {}", e),
            path: p.to_string(),
        },
    )
}

// ---------------------------------------------------------------------------
// Construct impl
// ---------------------------------------------------------------------------

impl SwitchKey {
    /// GC traverse：ConstObj 持有 Py 对象；整数/表达式 key 无 Py。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        match self {
            SwitchKey::ConstInt(_) | SwitchKey::IntExpr(_) | SwitchKey::Object(_) => Ok(()),
            SwitchKey::ConstObj(obj) => visit.call(obj),
        }
    }
}

impl SwitchCase {
    /// GC traverse：访问 Python key 对象（可回指用户类）与 case 子节点。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self {
            key_py,
            key_int: _,
            needs_user_eq: _,
            subcon,
        } = self;
        visit.call(key_py)?;
        subcon.visit_py(visit)
    }
}

impl SwitchNode {
    /// GC traverse：访问 key、全部 case（key + 子节点）与 default 子树。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self {
            key,
            cases,
            default,
        } = self;
        key.visit_py(visit)?;
        for case in cases {
            case.visit_py(visit)?;
        }
        default.visit_py(visit)
    }
}

impl Construct for SwitchNode {
    fn parse<'py>(
        &self,
        py: Python<'py>,
        stream: &mut ParseStream<'_>,
        ctx: &mut Context<'py>,
        path: &mut Path,
    ) -> Result<Py<PyAny>, ConstructError> {
        let (key_int, key_py) = self.eval_key(ctx, py)?;
        let sub = self.select_sub(key_int, key_py.as_ref(), py, path)?;
        sub.parse(py, stream, ctx, path)
    }

    fn build(
        &self,
        py: Python<'_>,
        obj: &Bound<'_, PyAny>,
        stream: &mut BuildStream,
        ctx: &mut Context<'_>,
        path: &mut Path,
    ) -> Result<(), ConstructError> {
        let (key_int, key_py) = self.eval_key(ctx, py)?;
        let sub = self.select_sub(key_int, key_py.as_ref(), py, path)?;
        sub.build(py, obj, stream, ctx, path)
    }

    fn sizeof(&self, py: Python<'_>, ctx: &Context<'_>) -> Result<usize, ConstructError> {
        // 对齐 Python L4051-4058：try evaluate(keyfunc) → match → sizeof；
        // except (KeyError, AttributeError) → SizeofError。
        //
        // sizeof 接口无 py token，无法求值表达式。处理：
        // - ConstInt(k) → match_sub_int → sizeof（确定路径）
        // - IntExpr / Object / ConstObj → 返回 Generic（SizeofError 等价）
        match &self.key {
            SwitchKey::ConstInt(k) => {
                let sub = self.match_sub_int(*k);
                sub.sizeof(py, ctx)
            }
            SwitchKey::IntExpr(_) | SwitchKey::Object(_) | SwitchKey::ConstObj(_) => {
                Err(ConstructError::Generic {
                    message: "Switch size is undefined when keyfunc is not a constant".to_string(),
                    path: String::new(),
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_user::ErrorCategory;
    use crate::expr::{ExprOp, ExprProgram};
    use crate::nodes::format_field::{FormatFieldNode, PythonFormat};
    use crate::nodes::pass::PassNode;
    use crate::nodes::Construct;

    fn ensure_python() {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(pyo3::prepare_freethreaded_python);
    }

    fn with_py<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        ensure_python();
        Python::with_gil(f)
    }

    fn fmt_node(fmt: PythonFormat) -> Node {
        Node::FormatField(FormatFieldNode::new(fmt))
    }

    /// 构造 IntExpr keyfunc：GetInt(idx)（单字段引用，求值结果即字段值）。
    fn int_expr_key(idx: usize) -> ExprProgram {
        ExprProgram::new(vec![ExprOp::GetInt(idx)])
    }

    /// 构造一个 SwitchCase（Python int key + FormatField subcon）。
    fn int_case(py: Python<'_>, key: i64, subcon: Node) -> SwitchCase {
        SwitchCase::new(py, key.into_py(py), subcon).expect("case")
    }

    /// 构造一个 SwitchCase（Python str key + FormatField subcon）。
    /// BL-08b-2：对象字段键（`GetField(0)`），配合 `ctx.init_expr_values(1)` + `set_field_at(0, "tag", …)`。
    fn object_key_field0() -> ExprProgram {
        ExprProgram::new(vec![crate::expr::ExprOp::GetField(0)])
    }

    fn str_case(py: Python<'_>, key: &str, subcon: Node) -> SwitchCase {
        SwitchCase::new(py, key.into_py(py), subcon).expect("case")
    }

    // ======================================================================
    // 构造器
    // ======================================================================

    #[test]
    fn new_stores_key_cases_default() {
        with_py(|py| {
            let cases = vec![int_case(py, 1, fmt_node(PythonFormat::UnsignedInt8Big))];
            let node = SwitchNode::new(SwitchKey::ConstInt(1), cases, Node::Pass(PassNode::new()));
            assert!(matches!(node.key(), SwitchKey::ConstInt(_)));
            assert_eq!(node.cases().len(), 1);
            assert!(matches!(node.default(), Node::Pass(_)));
        });
    }

    #[test]
    fn has_expressions_depends_on_key_kind() {
        with_py(|_py| {
            // ConstInt → false
            let node = SwitchNode::new(SwitchKey::ConstInt(1), vec![], Node::Pass(PassNode::new()));
            assert!(!node.has_expressions());

            // IntExpr → true
            let node = SwitchNode::new(
                SwitchKey::IntExpr(int_expr_key(0)),
                vec![],
                Node::Pass(PassNode::new()),
            );
            assert!(node.has_expressions());

            // Object（对象字段键）→ true
            let node = SwitchNode::new(
                SwitchKey::Object(object_key_field0()),
                vec![],
                Node::Pass(PassNode::new()),
            );
            assert!(node.has_expressions());
        });
    }

    #[test]
    fn switch_case_extracts_int_key_cache() {
        with_py(|py| {
            let case = int_case(py, 42, fmt_node(PythonFormat::UnsignedInt8Big));
            assert_eq!(case.key_int(), Some(42));
        });
    }

    #[test]
    fn switch_case_str_key_has_no_int_cache() {
        with_py(|py| {
            let case = str_case(py, "foo", fmt_node(PythonFormat::UnsignedInt8Big));
            assert_eq!(case.key_int(), None);
        });
    }

    // ======================================================================
    // cases = {} + default=Pass → 任意 key 走 default
    // ======================================================================

    #[test]
    fn parse_empty_cases_with_pass_default_returns_none() {
        with_py(|py| {
            let node =
                SwitchNode::new(SwitchKey::ConstInt(99), vec![], Node::Pass(PassNode::new()));
            let mut stream = ParseStream::new(&[]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            assert!(r.bind(py).is_none(), "Pass default returns None");
        });
    }

    // ======================================================================
    // IntExpr 快速匹配 / 未命中走 default
    // ======================================================================

    #[test]
    fn parse_int_expr_key_matches_case() {
        // keyfunc=n, n=2, cases={1:A, 2:B} → 匹配 B (Int16ub)
        with_py(|py| {
            use pyo3::types::PyString;
            let cases = vec![
                int_case(py, 1, fmt_node(PythonFormat::UnsignedInt8Big)),
                int_case(py, 2, fmt_node(PythonFormat::UnsignedInt16Big)),
            ];
            let node = SwitchNode::new(
                SwitchKey::IntExpr(int_expr_key(0)),
                cases,
                Node::Pass(PassNode::new()),
            );
            let mut stream = ParseStream::new(&[0xAA, 0xBB]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "n").unbind();
            let val = 2i64.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set");
            let mut path = Path::new();
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let v: i64 = r.bind(py).extract().expect("i64");
            assert_eq!(v, 0xAABB);
            assert_eq!(stream.tell(), 2);
        });
    }

    #[test]
    fn parse_int_expr_key_no_match_falls_to_default() {
        // keyfunc=n, n=99, cases={1:A, 2:B} → default (Pass)
        with_py(|py| {
            use pyo3::types::PyString;
            let cases = vec![
                int_case(py, 1, fmt_node(PythonFormat::UnsignedInt8Big)),
                int_case(py, 2, fmt_node(PythonFormat::UnsignedInt16Big)),
            ];
            let node = SwitchNode::new(
                SwitchKey::IntExpr(int_expr_key(0)),
                cases,
                Node::Pass(PassNode::new()),
            );
            let mut stream = ParseStream::new(&[]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "n").unbind();
            let val = 99i64.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set");
            let mut path = Path::new();
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            assert!(r.bind(py).is_none(), "default Pass returns None");
        });
    }

    // ======================================================================
    // IntExpr 字段缺失 → ExprFieldMissing
    // ======================================================================

    #[test]
    fn parse_int_expr_missing_field_returns_error() {
        with_py(|py| {
            let node = SwitchNode::new(
                SwitchKey::IntExpr(int_expr_key(0)),
                vec![],
                Node::Pass(PassNode::new()),
            );
            let mut stream = ParseStream::new(&[]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            // 不设置字段 → ExprFieldMissing
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("ExprFieldMissing");
            assert!(matches!(err, ConstructError::ExprFieldMissing { .. }));
        });
    }

    // ======================================================================
    // Object 慢路径匹配（BL-08b-2：原 FieldRef 变体已删除，由 Object/ConstObj 取代）
    // ======================================================================

    #[test]
    fn parse_field_ref_str_key_matches_case() {
        // keyfunc=tag, tag="foo", cases={"foo":A, "bar":B} → 匹配 A
        with_py(|py| {
            use pyo3::types::PyString;
            let cases = vec![
                str_case(py, "foo", fmt_node(PythonFormat::UnsignedInt8Big)),
                str_case(py, "bar", fmt_node(PythonFormat::UnsignedInt16Big)),
            ];
            let node = SwitchNode::new(
                SwitchKey::Object(object_key_field0()),
                cases,
                Node::Pass(PassNode::new()),
            );
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let tag_val = PyString::new_bound(py, "foo");
            ctx.set_field_at(0, &PyString::new_bound(py, "tag").unbind(), &tag_val, py)
                .expect("set tag");
            let mut path = Path::new();
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let v: i64 = r.bind(py).extract().expect("i64");
            assert_eq!(v, 0x42);
        });
    }

    #[test]
    fn parse_field_ref_no_match_falls_to_default() {
        // keyfunc=tag, tag="x", cases={"foo":A} → default
        with_py(|py| {
            use pyo3::types::PyString;
            let cases = vec![str_case(py, "foo", fmt_node(PythonFormat::UnsignedInt8Big))];
            let node = SwitchNode::new(
                SwitchKey::Object(object_key_field0()),
                cases,
                Node::Pass(PassNode::new()),
            );
            let mut stream = ParseStream::new(&[]);
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let tag_val = PyString::new_bound(py, "x");
            ctx.set_field_at(0, &PyString::new_bound(py, "tag").unbind(), &tag_val, py)
                .expect("set tag");
            let mut path = Path::new();
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            assert!(r.bind(py).is_none(), "default Pass returns None");
        });
    }

    // ======================================================================
    // ConstInt keyfunc
    // ======================================================================

    #[test]
    fn parse_const_int_key_matches_case() {
        with_py(|py| {
            let cases = vec![
                int_case(py, 1, fmt_node(PythonFormat::UnsignedInt8Big)),
                int_case(py, 2, fmt_node(PythonFormat::UnsignedInt16Big)),
            ];
            let node = SwitchNode::new(SwitchKey::ConstInt(2), cases, Node::Pass(PassNode::new()));
            let mut stream = ParseStream::new(&[0xAA, 0xBB]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let v: i64 = r.bind(py).extract().expect("i64");
            assert_eq!(v, 0xAABB);
        });
    }

    // ======================================================================
    // build 对称性
    // ======================================================================

    #[test]
    fn build_int_expr_key_matches_case() {
        with_py(|py| {
            use pyo3::types::PyString;
            let cases = vec![
                int_case(py, 1, fmt_node(PythonFormat::UnsignedInt8Big)),
                int_case(py, 2, fmt_node(PythonFormat::UnsignedInt16Big)),
            ];
            let node = SwitchNode::new(
                SwitchKey::IntExpr(int_expr_key(0)),
                cases,
                Node::Pass(PassNode::new()),
            );
            let obj = py.eval_bound("0x42", None, None).expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let key = PyString::new_bound(py, "n").unbind();
            let val = 2i64.into_py(py);
            ctx.set_field_at(0, &key, val.bind(py), py).expect("set");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x00, 0x42]);
        });
    }

    #[test]
    fn build_field_ref_str_key_matches_case() {
        with_py(|py| {
            use pyo3::types::PyString;
            let cases = vec![
                str_case(py, "foo", fmt_node(PythonFormat::UnsignedInt8Big)),
                str_case(py, "bar", fmt_node(PythonFormat::UnsignedInt16Big)),
            ];
            let node = SwitchNode::new(
                SwitchKey::Object(object_key_field0()),
                cases,
                Node::Pass(PassNode::new()),
            );
            let obj = py.eval_bound("0x42", None, None).expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            ctx.init_expr_values(1);
            let tag_val = PyString::new_bound(py, "foo");
            ctx.set_field_at(0, &PyString::new_bound(py, "tag").unbind(), &tag_val, py)
                .expect("set tag");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x42]);
        });
    }

    // ======================================================================
    // sizeof
    // ======================================================================

    #[test]
    fn sizeof_const_int_returns_matched_subcon_size() {
        // ConstInt(2) 路径 sizeof 调用 → match cases → 委托 sizeof
        with_py(|py| {
            let cases = vec![
                int_case(py, 1, fmt_node(PythonFormat::UnsignedInt8Big)),
                int_case(py, 2, fmt_node(PythonFormat::UnsignedInt32Big)),
            ];
            let node = SwitchNode::new(SwitchKey::ConstInt(2), cases, Node::Pass(PassNode::new()));
            let ctx = Context::placeholder(py);
            assert_eq!(node.sizeof(py, &ctx).expect("sizeof"), 4);
        });
    }

    #[test]
    fn sizeof_int_expr_returns_error() {
        // IntExpr 路径 sizeof 调用 → Generic（无法求值）
        with_py(|py| {
            let node = SwitchNode::new(
                SwitchKey::IntExpr(int_expr_key(0)),
                vec![],
                Node::Pass(PassNode::new()),
            );
            let ctx = Context::placeholder(py);
            let err = node.sizeof(py, &ctx).expect_err("sizeof");
            match err {
                ConstructError::Generic { message, .. } => {
                    assert!(message.contains("Switch"), "got: {}", message);
                }
                other => panic!("expected Generic, got {:?}", other),
            }
        });
    }

    #[test]
    fn sizeof_field_ref_returns_error() {
        with_py(|py| {
            let node = SwitchNode::new(
                SwitchKey::Object(object_key_field0()),
                vec![],
                Node::Pass(PassNode::new()),
            );
            let ctx = Context::placeholder(py);
            assert!(node.sizeof(py, &ctx).is_err());
        });
    }

    // ======================================================================
    // 慢路径比较（BL-03a）：Rust 不对非精确对象派发 __eq__；字段值经 normalize
    // ======================================================================

    #[test]
    fn parse_field_ref_non_exact_values_never_dispatch_user_eq() {
        with_py(|py| {
            let mk = |src: &str| {
                py.eval_bound(src, None, None)
                    .expect("create class")
                    .call0()
                    .expect("instantiate")
                    .unbind()
            };
            let make_node = |key: Py<PyAny>| {
                // case key 须为精确内置标量（声明期已归一化）；非精确在编译期拒绝。
                let case = SwitchCase::new(py, key, fmt_node(PythonFormat::UnsignedInt8Big))
                    .expect("exact case key");
                SwitchNode::new(
                    SwitchKey::Object(object_key_field0()),
                    vec![case],
                    Node::Pass(PassNode::new()),
                )
            };
            let mut stream = ParseStream::new(&[]);
            let mut ctx = Context::new_root(py).expect("ctx");
            use pyo3::types::PyString;
            let mut path = Path::new();

            // 非精确 case key（定义了会抛错的 __eq__/__index__）：编译期 CompilationError，
            // 不执行任何协议。
            let bad_obj = mk(
                "type('BadEq', (), {'__eq__': lambda self, o: (_ for _ in ()).throw(RuntimeError('boom'))})",
            );
            // BL-08b-2：非精确 case key 在编译期**接受**（保留对象身份，needs_user_eq），
            // 且构造期不得执行任何协议（__index__/__eq__ 不被调用；bad_obj 的 __eq__ 会抛）。
            let bad_case = SwitchCase::new(py, bad_obj, fmt_node(PythonFormat::UnsignedInt8Big))
                .expect("non-exact case key accepted at compile time (no protocol run)");
            assert!(bad_case.needs_user_eq() && bad_case.key_int().is_none());

            // BL-08b-2：字段值**不再**经 normalize/`__index__` 折叠——定义了会抛错的 `__index__` 的字段值
            // 与精确 case key 比较时按对象 `==`（不调用 __index__），未命中 → default（None）。
            let kbi_idx_val = mk(
                "type('KbiIdx', (), {'__index__': lambda self: (_ for _ in ()).throw(KeyboardInterrupt())})",
            );
            ctx.init_expr_values(1);
            ctx.set_field_at(
                0,
                &PyString::new_bound(py, "tag").unbind(),
                &kbi_idx_val.bind(py).clone(),
                py,
            )
            .expect("set tag");
            let case_key: Py<PyAny> = PyString::new_bound(py, "anything").into_any().unbind();
            let node = make_node(case_key);
            let r = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("no protocol on field value");
            assert!(r.bind(py).is_none(), "no match → default Pass");

            // 非精确 case key 的 `__eq__` 抛 KeyboardInterrupt → Host 直通（L7，不被吞）。
            let kbi_key = mk(
                "type('KbiEq', (), {'__eq__': lambda self, o: (_ for _ in ()).throw(KeyboardInterrupt()), '__hash__': object.__hash__})",
            );
            let node = make_node(kbi_key);
            let one = 1i64.into_py(py).into_bound(py);
            ctx.set_field_at(0, &PyString::new_bound(py, "tag").unbind(), &one, py)
                .expect("set tag");
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("KBI propagates");
            assert!(matches!(err, ConstructError::Host(_)));
            assert_eq!(err.category(), ErrorCategory::Host);
        });
    }

    // ======================================================================
    // Debug
    // ======================================================================

    #[test]
    fn debug_format_includes_switch_node() {
        with_py(|_py| {
            let node = SwitchNode::new(SwitchKey::ConstInt(1), vec![], Node::Pass(PassNode::new()));
            let s = format!("{:?}", node);
            assert!(s.contains("SwitchNode"), "got: {}", s);
        });
    }
}

#[cfg(test)]
mod case_key_tests {
    use super::*;

    #[test]
    fn case_key_non_exact_is_accepted_without_running_protocol() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            // BL-08b-2：定义会抛错的 __index__/__eq__ 的非精确键——编译期接受且不得被调用
            // （比较推迟到运行期经 L7）。
            let key = py
                .eval_bound(
                    "type('Evil', (), {'__index__': lambda s: (_ for _ in ()).throw(KeyboardInterrupt()), '__eq__': lambda s, o: (_ for _ in ()).throw(KeyboardInterrupt())})()",
                    None,
                    None,
                )
                .unwrap()
                .unbind();
            let case = SwitchCase::new(py, key, Node::Pass(crate::nodes::pass::PassNode::new()))
                .expect("non-exact key accepted (no protocol run at compile time)");
            assert!(case.needs_user_eq());
            // 精确 int 仍走快速路径。
            let k: Py<PyAny> = py.eval_bound("1", None, None).unwrap().unbind();
            let case =
                SwitchCase::new(py, k, Node::Pass(crate::nodes::pass::PassNode::new())).unwrap();
            assert_eq!(case.key_int, Some(1));
        });
    }
}
