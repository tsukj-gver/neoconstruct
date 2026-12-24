//! BL-08 §2.2（v5.1）：根节点 → 站点类型 `site_type()`，**穷尽 match，无通配**（新增 Node 变体时编译器强制登记）。
//!
//! 独立文件 + `#[inline(never)]`：避免把大函数并入 `nodes/mod.rs` 的热 `build/parse` 分派代码单元
//!（08a 复测发现每字段 build +~1.5 ns 的布局/内联副作用）。
//!
//! - `Int`：整型 FormatField、BitsInteger、BytesInteger、VarInt、ZigZag、Index、Tell、Enum（**精确 int** 键）、
//!   `Const(v)` 且 `type(v) is int`、`Computed(prog)` 且程序结果类型 Int。
//! - `Bool`：仅 `Const(v)` 且 `type(v) is bool`（Check/StopIf/Probe/Element 为控制节点，非值源 → Object，v5.1）。
//! - `Bytes`：Bytes、GreedyBytes、CString/GreedyString/PaddedString/PascalString/NullTerminated/NullStripped、Terminated、
//!   `Const(v)` 且 `type(v) is bytes`。
//! - `Object`：其余（Float* FormatField、Struct/StructRef、容器、条件、适配、显示类型等；Seek 无 inner → Object）。
//! - 单子转发：Subconstruct/Rebuild/Default/Aligned/Bitwise/Bytewise/Transform/ProcessXor/ProcessRotateLeft/Prefixed/Pointer/
//!   Checksum(按 checksumfield)。

use pyo3::prelude::*;
use pyo3::PyTypeInfo;

use crate::constructors::spec::ExprTypeRef as T;
use crate::nodes::format_field::PythonFormat;
use crate::nodes::Node;
use crate::value_gate::{exact_bool, is_exact_int};

#[inline(never)]
pub fn site_type(node: &Node, py: Python<'_>) -> T {
    match node {
        Node::FormatField(f) => match f.format() {
            PythonFormat::Float16Big
            | PythonFormat::Float16Little
            | PythonFormat::Float32Big
            | PythonFormat::Float32Little
            | PythonFormat::Float64Big
            | PythonFormat::Float64Little => T::Object,
            _ => T::Int,
        },
        Node::BitsInteger(_)
        | Node::BytesInteger(_)
        | Node::VarInt(_)
        | Node::ZigZag(_)
        | Node::Index(_)
        | Node::Tell(_) => T::Int,
        Node::Enum(e) => {
            // int 枚举：decmapping 非空且全部键为**精确 int**（排除 bool / int 子类）。
            let dm = e.decmapping().bind(py);
            if !dm.is_empty() && dm.iter().all(|(k, _)| is_exact_int(&k)) {
                T::Int
            } else {
                T::Object
            }
        }
        Node::Const(c) => {
            // 精确 bool 先于 int（Python bool 是 int 子类）。
            let v = c.value().bind(py);
            if exact_bool(v).is_some() {
                T::Bool
            } else if is_exact_int(v) {
                T::Int
            } else if v
                .get_type()
                .is(&pyo3::types::PyBytes::type_object_bound(py))
            {
                // v5.1：仅**精确 bytes**（类型对象身份）→ Bytes；bytes 子类 / bytearray / memoryview → Object。
                T::Bytes
            } else {
                T::Object
            }
        }
        Node::Computed(c) => {
            crate::compile::sites::program_result_type(c.expr().ops()).unwrap_or(T::Any)
        }
        Node::Bytes(_)
        | Node::GreedyBytes(_)
        | Node::CString(_)
        | Node::GreedyString(_)
        | Node::PaddedString(_)
        | Node::PascalString(_)
        | Node::NullTerminated(_)
        | Node::NullStripped(_)
        | Node::Terminated(_) => T::Bytes,
        Node::Subconstruct(n) => site_type(n.inner(), py),
        Node::Rebuild(n) => site_type(n.inner(), py),
        Node::Default(d) => site_type(d.inner(), py),
        Node::Aligned(n) => site_type(n.inner(), py),
        Node::Bitwise(n) => site_type(n.inner(), py),
        Node::Bytewise(n) => site_type(n.inner(), py),
        Node::Transform(n) => site_type(n.inner(), py),
        Node::ProcessXor(n) => site_type(n.inner(), py),
        Node::ProcessRotateLeft(n) => site_type(n.inner(), py),
        Node::Prefixed(p) => site_type(p.subcon(), py),
        Node::Pointer(p) => site_type(p.subcon(), py),
        Node::Checksum(c) => site_type(c.checksumfield(), py),
        // Object：其余全部（含控制节点 Check/StopIf/Probe/Element、无 inner 的 Seek）。
        Node::Struct(_)
        | Node::StructRef(_)
        | Node::BitPadding(_)
        | Node::Padding(_)
        | Node::Array(_)
        | Node::GreedyRange(_)
        | Node::PrefixedArray(_)
        | Node::RepeatUntil(_)
        | Node::StopIf(_)
        | Node::Element(_)
        | Node::Peek(_)
        | Node::RawCopy(_)
        | Node::Pass(_)
        | Node::AdapterCallback(_)
        | Node::IfThenElse(_)
        | Node::Switch(_)
        | Node::Select(_)
        | Node::FocusedSeq(_)
        | Node::Seek(_)
        | Node::Check(_)
        | Node::Hex(_)
        | Node::HexDump(_)
        | Node::Probe(_)
        | Node::FlagsEnum(_)
        | Node::Mapping(_)
        | Node::OneOf(_)
        | Node::NoneOf(_)
        | Node::Union(_)
        | Node::Sequence(_)
        | Node::NamedTuple(_) => T::Object,
    }
}

/// BL-08b-2：**字段值类型**（用于 `GetInt`→`GetField` 改写判定）。与 [`site_type`] 的区别：Peek 转发到
/// inner 的值类型（RawCopy/Hex/HexDump 按实际返回 Object）；`Element` 字段的值类型由 RepeatUntil 的
/// inner 决定（公开用法为 int 元素），按 Int 处理（GetLoop/Object 元素类型为 08b-2 后续项）。
#[inline(never)]
pub fn field_root_value_type(node: &Node, py: Python<'_>) -> T {
    match node {
        // Peek 返回 inner 的值（回退流位置但值透传）→ 按 inner 值类型。
        Node::Peek(n) => field_root_value_type(n.inner(), py),
        // RawCopy parse 返回 dict、Hex/HexDump 返回显示对象：按**实际结果** Object（不转发 inner）。
        Node::RawCopy(_) | Node::Hex(_) | Node::HexDump(_) => T::Object,
        Node::Element(_) | Node::Index(_) => T::Int,
        // Pass 不产出值（条件分支缺省）：与任意分支类型相容 → Any。
        Node::Pass(_) => T::Any,
        // 条件节点的值类型 = 各分支值类型的公共类型（全部相同才确定，否则 Object）。
        Node::IfThenElse(n) => unify(
            field_root_value_type(n.then_sub(), py),
            field_root_value_type(n.else_sub(), py),
        ),
        Node::Switch(n) => {
            let mut ty = field_root_value_type(n.default(), py);
            for c in n.cases() {
                ty = unify(ty, field_root_value_type(c.subcon(), py));
            }
            ty
        }
        Node::Select(n) => {
            let mut ty: Option<T> = None;
            for s in n.subcons() {
                ty = Some(match ty {
                    None => field_root_value_type(s, py),
                    Some(prev) => unify(prev, field_root_value_type(s, py)),
                });
            }
            ty.unwrap_or(T::Object)
        }
        other => site_type(other, py),
    }
}

/// 分支值类型的公共类型：相同 → 该类型；否则 Object（Any 与任意类型 → 另一侧）。
fn unify(a: T, b: T) -> T {
    match (a, b) {
        (x, y) if x == y => x,
        (T::Any, y) => y,
        (x, T::Any) => x,
        _ => T::Object,
    }
}

impl Node {
    /// 见 [`field_root_value_type`]。
    #[inline(never)]
    pub fn field_root_value_type(&self, py: Python<'_>) -> crate::constructors::spec::ExprTypeRef {
        field_root_value_type(self, py)
    }

    /// 见 [`site_type`]。
    #[inline(never)]
    pub fn site_type(&self, py: Python<'_>) -> crate::constructors::spec::ExprTypeRef {
        site_type(self, py)
    }
}
