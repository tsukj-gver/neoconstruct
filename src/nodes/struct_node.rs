//! 层/职责：L6b 复合节点 —— Struct 字段循环、值策略（`ValueKind`/`InitDefault`）、实例写入。
//! StructNode：字段序列根节点。
//!
//! ## 行为概述
//!
//! StructNode 是 StructMixin 子类执行树的根节点：按顺序解析/构建一组命名字段。
//!
//! - **parse（借用实例 `__dict__`）**：Rust 内完整构造用户类实例——
//!   [`crate::instance::create_class`] 创建空实例（实例自带空 `__dict__`）→
//!   `instance.getattr("__dict__")` 借用实例的 dict → 逐字段解析并直接 `set_item`
//!   写入实例 dict（不经过 `tp_setattro`，天然绕过 frozen 拦截）→ 可选调用
//!   `__post_init__`。返回最终的用户类实例（不是 dict），消除 Python 侧
//!   `cls(**dict)` O(N²) 开销，且无需 `force_setattr` 整体替换。
//! - **build**：逐字段从 Python 对象 `getattr` 取值，递归子节点构建，写入 stream。
//! - **sizeof**：累加所有字段 sizeof；任一字段返回 Err 则整体返回 Err。
//!
//! ## 实例 dict 的来源
//!
//! parse 借用实例自带的 `__dict__`（而非新建独立 dict 后整体替换）：
//! 语义不变（parse 返回用户类实例、兼容 frozen dataclass、绕过自定义
//! `__setattr__`），并消除中间 dict 创建与 `force_setattr` 固定开销
//! （合计 ~62-98ns/parse）。
//!
//! ## 路径追踪（成功路径零成本）
//!
//! 成功路径**不**调用 `path.push_field`/`path.pop`（消除每字段 `String` 堆分配）。
//! 子节点返回 `Err` 时，通过 [`ConstructError::push_path_segment`] 将当前字段名
//! 插入错误路径，重建完整路径（仅错误路径开销，对齐 pydantic-core 的
//! `validation_state.rs` 设计）。
//!
//! ## 关于 Context 的嵌套
//!
//! parse 路径中 StructNode 自行管理 dict：先创建实例，inject 实例 `__dict__`
//! 到 ctx（uses_expr=true 时），随后 `set_field_at` 同时写 dict 与
//! expr_values_buf。无表达式的 Struct 不读写 ctx（直接操作实例 dict）。
//!
//! build 方向不变：有表达式时 `new_root` 创建独立 dict 作为表达式求值的临时存储。

use crate::call_user::{call_user_with, CallSite};
use crate::context::Context;
use crate::error::invariant;
use crate::error::ConstructError;
use crate::expr::ExprProgram;
use crate::instance::{
    create_class, dict_via_generic_getdict, intern_pystring, set_item_knownhash,
};
use crate::lifecycle::WeakClass;
use crate::path::Path;
use crate::stream::{BuildStream, ParseStream};
use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyString, PyType};

use super::{Construct, Node, PyTraverseError, PyVisit};
use std::sync::Arc;

/// 编译期缓存的字段名：包含 interned PyString（C API 快速比较）、Rust 侧 String、
/// 以及 interned key 的 PyObject_Hash 缓存值。
///
/// - `py_name`：interned `Py<PyString>`，parse 时作为 dict key（避免每次创建 str
///   + 计算 hash）、build 时作为 `getattr` 参数（interned 可命中 method cache）。
/// - `rust_name`：Rust 侧字符串副本，用于 path 追踪与错误信息。
/// - `cached_hash`：编译期一次性 `PyObject_Hash` 计算并缓存的 hash 值。interned
///   PyString 的 hash 在其生命周期内不变（CPython 强约束），用于
///   `_PyDict_SetItem_KnownHash` 跳过运行期 hash 重算。
#[derive(Debug)]
pub struct FieldName {
    /// 缓存的 interned Python 字符串引用。
    py_name: Py<PyString>,
    /// Rust 侧字段名（用于 path、错误信息）。
    rust_name: String,
    /// 编译期缓存的 PyObject_Hash 结果。
    ///
    /// interned PyString 的 hash 在其生命周期内不变（CPython 强约束：
    /// interned 字符串不可变 + hash 字段 once-cached）。`FieldName::new` 构造时
    /// 一次性 `PyObject_Hash` 计算并缓存，供 [`set_item_knownhash`] 使用。
    cached_hash: ffi::Py_hash_t,
}

impl FieldName {
    /// 创建字段名。`py` 用于创建 interned PyString + 一次性计算 hash。
    ///
    /// # 参数
    ///
    /// - `py`：GIL token。
    /// - `name`：字段名字符串。
    ///
    /// # Panic
    ///
    /// `PyObject_Hash` 返回 -1 时 panic（构造期错误，比运行期退化更明确——
    /// 避免缓存 -1 hash 传给 `_PyDict_SetItem_KnownHash` 触发 dict 内部
    /// hash 冲突路径性能退化）。interned PyString 理论上 hash 不会失败
    /// （CPython 内部 hash 算法对任意 Unicode 字符串均有效），此 panic
    /// 仅在 OOM 等极端场景触发。
    pub fn new(py: Python<'_>, name: impl Into<String>) -> Self {
        let rust_name = name.into();
        let py_name = intern_pystring(py, &rust_name);
        // SAFETY: py_name 是有效的 PyString 指针，PyObject_Hash 是 CPython Stable ABI。
        // interned PyString hash 在其生命周期内不变（CPython 强约束）。
        let cached_hash = unsafe { ffi::PyObject_Hash(py_name.as_ptr()) };
        // PyObject_Hash 返回 -1 表示失败（异常已挂起）。
        // interned PyString 理论不会失败，但若发生则 panic（构造期错误）。
        if cached_hash == -1 {
            let err = PyErr::fetch(py);
            panic!(
                "FieldName::new: PyObject_Hash failed for interned string {:?}: {:?}",
                rust_name, err
            );
        }
        Self {
            py_name,
            rust_name,
            cached_hash,
        }
    }

    /// 返回 interned Python 字符串引用（`Py<PyString>`，拥有所有权）。
    pub fn py_name(&self) -> &Py<PyString> {
        &self.py_name
    }

    /// 返回 Rust 侧字段名（用于 path 追踪与错误信息）。
    pub fn rust_name(&self) -> &str {
        &self.rust_name
    }

    /// 返回编译期缓存的 PyObject_Hash 值（供 [`set_item_knownhash`] 使用）。
    ///
    /// interned PyString hash 在其生命周期内不变，多次调用返回相同值。
    pub fn cached_hash(&self) -> ffi::Py_hash_t {
        self.cached_hash
    }
}

/// 字段模式：RW（读写）、RO（只读）、WO（只写）。
///
/// - `Rw`：读写——build 从实例取值，parse 存入实例。
/// - `Ro`：只读——build 自动计算（不从实例取值），parse 存入实例。
/// - `Wo`：只写——build 从实例取值，parse 不存入实例（丢弃）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldMode {
    /// 读写：build 从实例取值，parse 存入实例。
    Rw,
    /// 只读：build 自动计算（不从实例取值），parse 存入实例。
    Ro,
    /// 只写：build 从实例取值，parse 不存入实例（丢弃）。
    Wo,
}

/// 字段 build 值来源分类（编译期封闭枚举，静态 match 分派，无 trait 抽象）。
///
/// 分类由各构造器 builder 按字段 subcon **根节点**在返回的 `NodeMeta` 中声明，
/// build 循环统一走"resolve → 有效值 → ctx 回写 → node.build"：
///
/// - resolve 只做**缺省补值**（Const 补常量 / Default 求值 / Control 补哑值
///   None）与**显式值尊重**（透传），节点保留"值校验与编码"
///   （ConstNode 的相等校验、Checksum 的重算、Seek 的移针等）。
/// - ctx 回写**有效值**（resolve 产出的值，而非实例原始 None），使后继
///   表达式消费者读到节点实际使用的值。
///
/// 各变体的 resolve 语义：
///
/// | 变体 | resolve 值来源 |
/// |------|---------------|
/// | `Instance` | 实例属性；None → `BuildValueMissing`（错误时机＝值使用点 build） |
/// | `Const` | 实例属性；None → 补编译期常量（就地 Bound 替换） |
/// | `Default` | 实例属性；None → 求值表达式 |
/// | `Rebuild` | 忽略实例值，求值表达式 |
/// | `Computed` | 求值表达式；build no-op（不写不校验） |
/// | `Tell` | `stream.tell()`；build no-op |
/// | `Void` | 哑值 None（Padding/Pass：节点自身写 pattern 字节/空） |
/// | `Control` | 透传显式实例值/parse 产出值；缺省（None 或属性不存在）产哑值 None——实例值不参与字节编码，Peek no-op / Seek 移针 / Checksum 重算 / Probe 打印由节点自理 |
/// | `Conditional` | 条件根（IfThenElse/Switch/Select）：实例值（含 None 与属性不存在）一律透传给节点 build——分支自治（Pass 分支不写字节；实值分支收到 None 由分支节点自然报错） |
/// | `Index` | `ctx.index()`（build 期循环状态，无实例值语义） |
#[derive(Debug)]
pub enum ValueKind {
    /// 值必须来自实例。build 时 None → `BuildValueMissing`。
    ///
    /// `expr_derived`：subcon 树内含表达式消费者（该字段的表达式程序非空）
    /// → 实例化默认值降为 Optional（缺值错误后移到 build——值使用点）。
    Instance {
        /// subcon 树内是否含表达式消费者。
        expr_derived: bool,
    },
    /// Const：编译期持有 Python 常量对象；实例值 None → 补值；ctx 写有效值。
    Const(Py<PyAny>),
    /// Default：实例值 None → 求值；非 None → 用显式值；ctx 写有效值。
    Default(Arc<ExprProgram>),
    /// Rebuild：忽略实例值，求值；ctx 写求值值；inner.build(求值值)。
    Rebuild(Arc<ExprProgram>),
    /// Computed：求值 → ctx；build no-op（不写不校验）。
    Computed(Arc<ExprProgram>),
    /// Tell：ctx 写 stream.tell()；build no-op。
    Tell,
    /// Padding/Pass：ctx 写 None；节点自身写 pattern 字节/空。
    Void,
    /// 低频控制与流操作（StopIf/Check/Terminated/Element/Peek/Seek/Checksum/Probe）：
    /// resolve 产透传值（显式实例值/parse 产出值透传，缺省产哑值 None——
    /// 属性不存在等同缺省），build 值语义由节点自理（实例值不参与字节编码）。
    Control,
    /// 条件根（IfThenElse/Switch/Select）：resolve 对 None（含属性不存在）不报错，
    /// 透传给节点 build——分支自治（Pass 分支不写字节；实值分支而值为 None 由
    /// 分支节点自然报错，防"改了条件没给值"的不一致静默）。None ≡ 缺席，
    /// 来源无关（parse 产出/显式传 None/属性不存在同语义）；ctx 写该透传值
    /// （与 parse 对称）。
    Conditional,
    /// Index：resolve 产 ctx.index()。
    Index,
}

impl ValueKind {
    /// 按分类推导实例化默认值（I 点，单一事实源＝本分类）。
    ///
    /// 规则：
    /// - `Const(v)`：v 为不可变标量（int/bytes/str/bool/float）→ `Value(v)`；
    ///   可变对象 → `Optional`（防 dataclass 共享可变默认值）。
    /// - `Default`/`Rebuild`/`Computed` 且程序可常量折叠（ops == [Const(c)]）
    ///   → `Value(c)`；其余 → `Optional`。
    /// - `Tell`/`Void`/`Control`/`Conditional`/`Index` → `Optional`
    ///   （实例化可省——条件根 None 透传分支自治，值可由分支语义决定）。
    /// - `Instance{expr_derived: false}` → `Required`（必填 positional）。
    /// - `Instance{expr_derived: true}` → `Optional`（缺值错误后移到 build）。
    pub fn init_default(&self, py: Python<'_>) -> InitDefault {
        match self {
            ValueKind::Const(v) => {
                if is_immutable_scalar(v.bind(py)) {
                    InitDefault::Value(v.clone_ref(py))
                } else {
                    InitDefault::Optional
                }
            }
            ValueKind::Default(p) | ValueKind::Rebuild(p) | ValueKind::Computed(p) => {
                if let [crate::expr::ExprOp::Const(c)] = p.ops() {
                    InitDefault::Value((*c).into_py(py))
                } else {
                    InitDefault::Optional
                }
            }
            ValueKind::Tell
            | ValueKind::Void
            | ValueKind::Control
            | ValueKind::Conditional
            | ValueKind::Index => InitDefault::Optional,
            ValueKind::Instance { expr_derived } => {
                if *expr_derived {
                    InitDefault::Optional
                } else {
                    InitDefault::Required
                }
            }
        }
    }
}

/// 实例化默认值三态（由 [`ValueKind::init_default`] 推导）。
///
/// - `Required`：必填 positional（`dataclasses.field()` 无参）。
/// - `Optional`：可省（`kw_only=True, default=None`）。
/// - `Value(v)`：携带默认值（`kw_only=True, default=v`）——用户显式
///   `default=` 参数永远优先于本派生（Python 侧保证）。
#[derive(Debug)]
pub enum InitDefault {
    /// 必填 positional 参数。
    Required,
    /// 可省（默认 None）。
    Optional,
    /// 携带默认值。
    Value(Py<PyAny>),
}

/// 判断 Python 对象是否为不可变标量（int/bytes/str/bool/float）。
///
/// bool 是 PyLong 的子类（PyBool），`is_instance_of::<PyLong>` 命中。
/// 可变对象（list/dict 等）与其他不可变容器（tuple 等）返回 false——
/// Const 携带此类值时实例化默认值退化为 Optional。
fn is_immutable_scalar(v: &Bound<'_, PyAny>) -> bool {
    v.is_instance_of::<pyo3::types::PyLong>()
        || v.is_instance_of::<pyo3::types::PyBytes>()
        || v.is_instance_of::<pyo3::types::PyString>()
        || v.is_instance_of::<pyo3::types::PyFloat>()
}

/// 全局 interned `"__dict__"`（所有 StructNode 共用；不作为节点字段，避免节点体积增长）。
fn dict_attr_name(py: Python<'_>) -> &pyo3::Bound<'_, pyo3::types::PyString> {
    static NAME: std::sync::OnceLock<Py<PyString>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| intern_pystring(py, "__dict__"))
        .bind(py)
}

/// StructNode 的单个字段：携带模式信息与值来源分类。
///
/// 携带 `mode`（RW/RO/WO，供 parse 存储分支）与 `kind`（[`ValueKind`]，
/// 供 build 循环统一 resolve）。FieldMode 职责收敛为"init 可见性 + parse
/// 存储"两维，不再参与 build 分派。
#[derive(Debug)]
pub struct StructField {
    /// 字段名（interned PyString + Rust String）。
    pub name: FieldName,
    /// 子节点。
    pub node: Node,
    /// 字段模式（RW/RO/WO；parse 存储 + init 可见性）。
    pub mode: FieldMode,
    /// build 值来源分类（编译期判定）。
    pub kind: ValueKind,
}

/// 按字段索引的 locals 表（`StructNode` 持有；`Box` 使节点不因本表变大——节点体积直接影响
/// `Vec<StructField>` 的逐字段缓存行为）。
#[derive(Debug)]
struct LocalsByField(Vec<Option<std::sync::Arc<crate::compile::sites::LocalTable>>>);

/// StructMixin 子类的根节点：按顺序解析/构建一组命名字段。
///
/// 对应 Python construct 的 `Struct`。
///
/// # parse 行为（借用实例 `__dict__`）
///
/// 1. [`create_class`]：`tp_new(cls, (), NULL)` 创建空实例（实例自带空 `__dict__`）。
/// 2. `instance.getattr(interned "__dict__")`：借用实例自带的 `__dict__`（非新建），
///    downcast 为 `PyDict`。slots 类此处失败 → 返回错误。
/// 3. 对每个 `StructField`：
///    - `field.node.parse(...)` —— 递归解析子节点
///    - 根据 `field.mode` 分支：
///      - `Rw`/`Ro`：写入实例 dict（dict 即实例的 `__dict__`）
///      - `Wo`：`drop(value)` —— 仅消费字节，不存入 dict
///    - 子节点 `Err` 时 `push_path_segment(rust_name)` 重建路径（仅错误路径）
/// 4. 若 `has_post_init`：调用 `instance.__post_init__()`（dict 填充之后）。
/// 5. 返回实例（无需 `force_setattr`——dict 本就是实例的 `__dict__`）。
///
/// `uses_expr` 控制 dict 填充方式：
/// - `false`：直接 `dict.set_item`（不经过 context）。
/// - `true`：`ctx.inject_fields(dict)` 让 Context 使用此 dict，
///   通过 `ctx.set_field_at` 同步写入 expr_values_buf（供 GetInt 按索引快速取值）。
///
/// `PyDict_SetItem` 直接操作 dict 的内部哈希表，不触发 `tp_setattro`（即不调用
/// `__setattr__`），因此天然绕过 frozen dataclass 的 `FrozenInstanceError` 拦截。
///
/// 成功路径**不维护 Path**（零 String 分配）。
///
/// parse **不要求消费全部输入**：多余字节被忽略（对齐 Python construct Struct 语义）。
///
/// # build 行为
///
/// 对每个 `StructField`，按 `field.kind`（[`ValueKind`]）统一 resolve
/// （缺省补值/显式值尊重/哑值）后 `node.build(value, ...)`；
/// `field.mode` 仅决定是否写 context（Wo 不写）与 parse 存储。
/// 详见 [`ValueKind`] 的语义表。
///
/// 子节点 `Err` 时 `push_path_segment(rust_name)` 重建路径（仅错误路径）。
///
/// # sizeof
///
/// 累加所有字段 sizeof；任一字段返回 Err（如 `GreedyBytes`）则整体返回 Err。
#[derive(Debug)]
pub struct StructNode {
    /// 有序字段列表（携带模式信息）。
    fields: Vec<StructField>,
    /// 用户类的**弱引用**（避免 `类 → CompiledSchema → Node → 类` 强环）。
    ///
    /// 类强持 `CompiledSchema`（`_construct_compiled`），计划节点不再回持强引用。
    /// parse 时 `upgrade` 为 owned 类引用再 `create_class`；类已回收时返回
    /// 结构化错误（不会悬空/panic）。类名快照用于错误消息。
    cls: WeakClass,
    /// 编译期检测：用户类是否定义了 `__post_init__`。
    has_post_init: bool,
    /// 该 Struct 是否需要表达式槽位值（build 时决定 frame 是否装投影 sink）。
    uses_expr: bool,
    /// 按字段索引的 locals 表（`GetLocal(i)` 名字；同字段多站点/包装器子节点共享同一 `Arc`；
    /// 由 StructNode 持有，不扩大热路径 `StructField`）。**空** = 无局部名表达式，parse/build 热路径
    /// 跳过每字段安装检查（常规 Struct 零成本）。
    locals_by_field: Option<Box<LocalsByField>>,
    /// 宿主字段名表（EnvFrame：与 `Context` 共享的 `Arc` 克隆，供 `CtxView` 按名投影）。
    /// EnvFrame 宿主字段名表：`Some` ⇔ `needs_frame`（含表达式或子树内有
    /// context 消费者）。装 Box 使 `StructNode`（内联在 `Node` 枚举里，每字段一份）不因
    /// 04a 变大——`Node` 体积直接影响 `Vec<StructField>` 的逐字段遍历缓存行为
    /// （无 frame 的 Struct 每字段 ≈ +1 ns 的回归曾由此引入）。分配只发生在
    /// needs_frame 的编译期，不在热路径。
    frame: Option<Box<crate::context::FrameNames>>,
}

impl StructNode {
    /// 创建一个 `StructNode`，包含给定的有序字段列表与用户类引用。
    ///
    /// # 参数
    ///
    /// - `py`：GIL token。
    /// - `fields`：有序字段列表（`StructField` 已含 interned PyString + mode）。
    /// - `cls`：用户类 Python 引用（`@dataclass` 装饰的 StructMixin 子类）。
    /// - `has_post_init`：编译期检测用户类是否定义了 `__post_init__`。
    /// - `uses_expr`：该 Struct 是否需要表达式槽位值；`needs_frame` 取同值（手工/测试构造简写）。
    #[cfg(test)]
    pub fn new(
        py: Python<'_>,
        fields: Vec<StructField>,
        cls: Py<PyType>,
        has_post_init: bool,
        uses_expr: bool,
    ) -> Self {
        Self::new_with_frame(py, fields, cls, has_post_init, uses_expr, uses_expr)
    }

    /// 编译产物构造：`needs_frame` 与 `uses_expr` 由字段元数据聚合得到，构造器不再扫描节点树。
    pub fn new_with_frame(
        py: Python<'_>,
        fields: Vec<StructField>,
        cls: Py<PyType>,
        has_post_init: bool,
        needs_frame: bool,
        uses_expr: bool,
    ) -> Self {
        // 节点只保存弱引用（GC 生命周期修复）：类 → _construct_compiled →
        // CompiledSchema → Node → 类的强环在此断开。
        let cls_weak = WeakClass::new_lossy(py, cls.bind(py));
        #[cfg(test)]
        {
            // 仅测试构建：既有 Rust 单测大量把 `type('Mock', (), {})` 临时类按值
            // 传入 `StructNode::new` 后不再保留强引用；节点只持弱引用会立刻失去类。
            // 这里保留一份强引用以兼容旧单测（不进入发布扩展，不影响 Python GC 回归）。
            std::mem::forget(cls);
        }
        // locals 表由 compile_schema 经 `with_locals` 附加（默认空）。
        let locals_by_field = None;
        let frame = needs_frame.then(|| {
            let names: crate::context::FrameNames = fields
                .iter()
                .map(|f| f.name.py_name().clone_ref(py))
                .collect::<Vec<_>>()
                .into();
            Box::new(names)
        });
        Self {
            fields,
            cls: cls_weak,
            has_post_init,
            uses_expr,
            locals_by_field,
            frame,
        }
    }

    /// 附加按字段索引的 locals 表（compile_schema 在 `new` 后调用；全 None 等价于空）。
    #[must_use]
    pub fn with_locals(
        mut self,
        locals_by_field: Vec<Option<std::sync::Arc<crate::compile::sites::LocalTable>>>,
    ) -> Self {
        self.locals_by_field = if locals_by_field.iter().all(Option::is_none) {
            None
        } else {
            Some(Box::new(LocalsByField(locals_by_field)))
        };
        self
    }

    /// 测试专用构造器：用给定的字段名（非 interned）与默认 mock 类创建 StructNode。
    ///
    /// 自动 intern 传入的字段名，并创建一个最小 Python `object` 子类作为 `cls`，
    /// `has_post_init = false`，`uses_expr = false`，所有字段 `mode = Rw`。
    /// 供单元测试无需手工构造 `Py<PyType>` 与 `FieldName`。
    ///
    /// # 参数
    ///
    /// - `py`：GIL token。
    /// - `fields`：`(字段名字符串, 子节点)` 列表。
    #[cfg(test)]
    pub fn new_for_test(py: Python<'_>, fields: Vec<(String, Node)>) -> Self {
        let struct_fields = fields
            .into_iter()
            .map(|(name, node)| {
                let kind = ValueKind::Instance {
                    expr_derived: false,
                };
                StructField {
                    name: FieldName::new(py, name),
                    node,
                    mode: FieldMode::Rw,
                    kind,
                }
            })
            .collect();
        let cls = py
            .eval_bound("type('MockStruct', (), {})", None, None)
            .expect("create mock class")
            .extract::<Py<PyType>>()
            .expect("extract Py<PyType>");
        Self::new(py, struct_fields, cls, false, false)
    }

    /// 返回字段数量。
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// 是否为空结构体（无字段）。
    ///
    /// 空结构体合法：parse(b'') → {}，build({}) → b''。
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// 返回字段列表的只读切片。
    pub fn fields(&self) -> &[StructField] {
        &self.fields
    }

    /// 返回用户类的弱引用句柄（测试/调试访问器；生产路径内部 upgrade）。
    ///
    /// 句柄的 `bind(py)`/`upgrade(py)` 见 [`WeakClass`]。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cls(&self) -> &WeakClass {
        &self.cls
    }

    /// EnvFrame 宿主字段名表的 `Arc` 克隆（调用方保证 `needs_frame`）。
    #[inline]
    fn frame_names(&self) -> crate::context::FrameNames {
        crate::context::FrameNames::clone(self.frame.as_deref().expect("needs_frame"))
    }
}

impl InitDefault {
    /// `_init_defaults` 私有协议标签（三态穷尽；值策略唯一来源）。
    pub(crate) fn tag(&self) -> &'static str {
        match self {
            InitDefault::Required => "required",
            InitDefault::Optional => "optional",
            InitDefault::Value(_) => "value",
        }
    }

    /// GC traverse：仅 `Value(Py<PyAny>)` 携带 owning Python 对象；其余为纯 Rust 数据。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        match self {
            InitDefault::Value(value) => visit.call(value),
            InitDefault::Required | InitDefault::Optional => Ok(()),
        }
    }
}

impl FieldName {
    /// GC traverse：访问 interned 字段名 PyString（owning 强引用）。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self {
            py_name,
            rust_name: _,
            cached_hash: _,
        } = self;
        visit.call(py_name)
    }
}

impl ValueKind {
    /// GC traverse：仅 `Const(Py<PyAny>)` 携带 owning Python 对象；其余为纯 Rust 数据。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        match self {
            ValueKind::Const(value) => visit.call(value),
            _ => Ok(()),
        }
    }
}

impl StructNode {
    /// GC traverse：访问全部字段（字段名、子节点、ValueKind::Const 值）、弱类引用持有的 weakref 对象，
    /// 以及按字段索引的 locals 表（`"__dict__"` 为全局 interned，不属节点）。
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self {
            fields,
            cls,
            has_post_init: _,
            uses_expr: _,
            locals_by_field,
            frame,
        } = self;
        if let Some(names) = frame {
            for name in names.iter() {
                visit.call(name)?;
            }
        }
        for field in fields {
            field.name.visit_py(visit)?;
            field.node.visit_py(visit)?;
            field.kind.visit_py(visit)?;
        }
        for locals in locals_by_field.iter().flat_map(|l| l.0.iter()).flatten() {
            locals.visit_py(visit)?;
        }
        cls.visit_py(visit)
    }
}

/// 单个字段的 locals 安装 guard：`enter` 安装给定表（None 亦安装，使无表字段不沿用前一字段的表），
/// Drop 时清空——任何出口（break/`?`/Err/正常）都不残留。无局部名表的结构（`active == false`）安装与 Drop 均为空操作。
struct FieldLocalsGuard<'a, 'py> {
    ctx: &'a mut Context<'py>,
    active: bool,
}

impl<'a, 'py> FieldLocalsGuard<'a, 'py> {
    #[inline]
    fn enter(
        ctx: &'a mut Context<'py>,
        active: bool,
        locals: Option<std::sync::Arc<crate::compile::sites::LocalTable>>,
    ) -> Self {
        if active {
            ctx.set_field_locals(locals);
        }
        Self { ctx, active }
    }
}

impl<'a, 'py> std::ops::Deref for FieldLocalsGuard<'a, 'py> {
    type Target = Context<'py>;
    fn deref(&self) -> &Context<'py> {
        self.ctx
    }
}

impl<'a, 'py> std::ops::DerefMut for FieldLocalsGuard<'a, 'py> {
    fn deref_mut(&mut self) -> &mut Context<'py> {
        self.ctx
    }
}

impl Drop for FieldLocalsGuard<'_, '_> {
    #[inline]
    fn drop(&mut self) {
        if self.active {
            self.ctx.set_field_locals(None);
        }
    }
}

/// build 方向读取实例属性（回调点 `AttributeRead`）。
///
/// - 成功 → 属性值（`Bound`）；
/// - Python `AttributeError`（含用户 property 抛出的 AttributeError）≡ 缺值 →
///   **返回 `None` 单例**（调用方按值来源决定缺省补值：Instance → BuildValueMissing、
///   Const/Default → 补常量/求值、Control/Conditional → 透传 None）；
/// - 其余普通异常 → [`ConstructError::User`]（Generic，带 `__cause__`/`call_site`/path）；
/// - `KeyboardInterrupt` / `SystemExit` 等 BaseException → Host 直通；
/// - `ExplicitError` / `CancelParsing` 子类 → Control 保真。
///
/// 经 L7 唯一边界 `call_user_with(AttributeRead)`（AttributeRead 是显式回调站点，
/// 不得在节点内直调 getattr 绕过）；成功路径返回 `Bound`（无 `Option` 嵌套）。
#[inline]
fn read_instance_attr<'py>(
    py: Python<'py>,
    obj: &Bound<'py, PyAny>,
    name: &Py<PyString>,
    path: &Path,
) -> Result<Bound<'py, PyAny>, ConstructError> {
    let name_bound = name.bind(py);
    match call_user_with(
        py,
        CallSite::AttributeRead,
        path,
        || obj.getattr(name_bound),
        |e, p| ConstructError::Generic {
            message: format!("reading attribute '{}' failed for build: {}", name_bound, e),
            path: p.to_string(),
        },
    ) {
        Ok(v) => Ok(v),
        // 用户 property / __getattribute__ 抛出的 AttributeError ≡ 缺值（统一语义）。
        Err(ConstructError::User { cause, .. })
            if cause.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) =>
        {
            Ok(py.None().into_bound(py))
        }
        Err(e) => Err(e),
    }
}

impl Construct for StructNode {
    fn parse<'py>(
        &self,
        py: Python<'py>,
        stream: &mut ParseStream<'_>,
        ctx: &mut Context<'py>,
        path: &mut Path,
    ) -> Result<Py<PyAny>, ConstructError> {
        // 步骤 1：先把弱类引用 upgrade 为 owned 类引用（调用期间保活），再创建实例
        // （tp_new，实例自带空 __dict__）。
        // 若类已被回收（只剩计划引用，极罕见），返回结构化错误而非悬空指针/panic。
        let cls =
            self.cls
                .upgrade_bound(py)
                .ok_or_else(|| ConstructError::UnresolvedReference {
                    message: format!(
                        "class '{}' referenced by this schema is no longer alive \
                     (weak reference was cleared)",
                        self.cls.name()
                    ),
                })?;
        // 错误路径：实例创建失败时无 dict 需清理，Rust RAII 保证安全。
        // 实例创建可能执行用户代码（__new__ / __init_subclass__），经 L7 边界。
        let instance = call_user_with(
            py,
            CallSite::InstanceCreate,
            path,
            || create_class(&cls),
            |e, p| ConstructError::Generic {
                message: format!("failed to create instance via tp_new: {}", e),
                path: p.to_string(),
            },
        )?;

        // 步骤 2：获取实例的 __dict__（借用实例自带的空 dict，非新建）。
        // 直接调 PyObject_GenericGetDict，绕过 pyo3
        // getattr 包装（MRO + 描述符 dispatch + Bound 构造 + downcast）。
        // GenericGetDict 是 CPython Stable ABI（since 3.10），正确处理 Python 3.13
        // managed dict + lazy materialize。
        //
        // 退化路径：GenericGetDict 失败（NULL / 非 PyDict / slots class）
        // 时 fallback 到 getattr 路径，保留明确错误信息。
        let dict_bound = match dict_via_generic_getdict(py, &instance) {
            Ok(d) => d,
            Err(_) => {
                // Fallback：保留 getattr 路径（slots class / __dict__ override /
                // GenericGetDict 抛 Python 异常等异常场景）。用户类可重写
                // __getattribute__，经 L7 边界（AttributeRead）。
                call_user_with(
                    py,
                    CallSite::AttributeRead,
                    path,
                    || instance.getattr(dict_attr_name(py)),
                    |e, p| ConstructError::Generic {
                        message: format!(
                            "failed to get __dict__ from instance: {}. \
                             该类可能使用了 __slots__ 或 @dataclass(slots=True)，\
                             不支持 slots dataclass。",
                            e
                        ),
                        path: p.to_string(),
                    },
                )?
                .downcast_into::<PyDict>()
                .map_err(|_| ConstructError::Generic {
                    message: "instance __dict__ is not a dict (possible __slots__ class)".into(),
                    path: path.to_string(),
                })?
            }
        };

        // 步骤 3：根据 needs_frame 选择填充路径（一个 Struct 一个 EnvFrame，
        // 实例 __dict__ 是单向投影 sink；无 frame 的纯原子 Struct 保持零开销直写 dict）。
        if self.frame.is_some() {
            // 有 frame：owned 槽位为唯一权威，set_field_at 同步投影到实例 dict。
            ctx.begin_frame(self.frame_names(), dict_bound.clone());

            let has_locals = self.locals_by_field.is_some();
            for (idx, field) in self.fields.iter().enumerate() {
                // 进入字段即安装本字段的 locals 表（含 None）；guard 在任何出口（break/`?`/Err/正常）Drop 时清空，
                // Context 不会带着上一字段的 locals 进入下一字段或返回。
                let mut _field_locals = FieldLocalsGuard::enter(
                    ctx,
                    has_locals,
                    has_locals
                        .then(|| self.locals_by_field.as_ref().unwrap().0[idx].clone())
                        .flatten(),
                );
                let ctx: &mut Context<'py> = &mut *_field_locals.ctx;
                let value = match field.node.parse(py, stream, ctx, path) {
                    Ok(v) => v,
                    // StopField 捕获：StopIf 在 Struct 字段中触发时，
                    // 停止后续字段，正常返回当前实例（已解析字段在 dict 中，
                    // 未解析字段不写入——对齐 Python Struct._parse 的 except StopFieldError）。
                    Err(ConstructError::StopField { .. }) => break,
                    Err(mut e) => {
                        e.push_path_segment(field.name.rust_name());
                        return Err(e);
                    }
                };
                match field.mode {
                    FieldMode::Rw | FieldMode::Ro => {
                        // 写入 ctx 的 fields（即实例 dict）+ expr_values_buf。
                        // 用 KnownHash 跳过 hash 重算。
                        ctx.set_field_at_knownhash(
                            idx,
                            field.name.py_name(),
                            value.bind(py),
                            field.name.cached_hash(),
                            py,
                        )
                        .map_err(invariant)?;
                    }
                    FieldMode::Wo => {
                        // WO：仅消费字节，不写入 dict/context。
                        // expr_values_buf[idx] 保持 null（GetInt 引用 WO 字段为编译期错误）。
                        drop(value);
                    }
                }
            }
            // dict 已在 ctx.fields 中，随 ctx 存活，无需 take_fields。
        } else {
            // 无表达式路径：直接操作 dict（不经过 ctx）。
            // PyDict_SetItem 不触发 __setattr__，天然绕过 frozen dataclass 拦截。
            // 用 _PyDict_SetItem_KnownHash 跳过
            // interned key 的运行期 hash 重算。FieldName::new 已缓存 PyObject_Hash。
            let has_locals = self.locals_by_field.is_some();
            for (idx, field) in self.fields.iter().enumerate() {
                // 进入字段即安装本字段的 locals 表（含 None）；guard 在任何出口（break/`?`/Err/正常）Drop 时清空，
                // Context 不会带着上一字段的 locals 进入下一字段或返回。
                let mut _field_locals = FieldLocalsGuard::enter(
                    ctx,
                    has_locals,
                    has_locals
                        .then(|| self.locals_by_field.as_ref().unwrap().0[idx].clone())
                        .flatten(),
                );
                let ctx: &mut Context<'py> = &mut *_field_locals.ctx;
                let value = match field.node.parse(py, stream, ctx, path) {
                    Ok(v) => v,
                    // StopField 捕获：停止后续字段。
                    Err(ConstructError::StopField { .. }) => break,
                    Err(mut e) => {
                        e.push_path_segment(field.name.rust_name());
                        return Err(e);
                    }
                };
                match field.mode {
                    FieldMode::Rw | FieldMode::Ro => {
                        set_item_knownhash(
                            py,
                            &dict_bound,
                            field.name.py_name().bind(py),
                            value.bind(py),
                            field.name.cached_hash(),
                        )
                        .map_err(invariant)?;
                    }
                    FieldMode::Wo => {
                        drop(value);
                    }
                }
            }
        }

        // 步骤 4：可选 __post_init__（在 dict 填充之后）。
        // 经 L7 唯一边界（DEC-06）：Explicit/Cancel 子类保真（Explicit 向上传播、
        // CancelParsing 由 schema.rs 顶层捕获返回 None）、BaseException 直通、
        // 普通异常包装为 User（Generic，带 __cause__/call_site 与当前 path）。
        if self.has_post_init {
            call_user_with(
                py,
                CallSite::PostInit,
                path,
                || instance.call_method0("__post_init__"),
                |e, p| ConstructError::Generic {
                    message: format!("__post_init__ raised: {}", e),
                    path: p.to_string(),
                },
            )?;
        }

        // 步骤 5：返回实例（无需 force_setattr——dict 本就是实例的 __dict__）。
        Ok(instance.unbind())
    }

    fn build(
        &self,
        py: Python<'_>,
        obj: &Bound<'_, PyAny>,
        stream: &mut BuildStream,
        ctx: &mut Context<'_>,
        path: &mut Path,
    ) -> Result<(), ConstructError> {
        // 有表达式时：初始化 expr_values_buf（栈分配内联数组，零堆开销），供子节点表达式求值使用。
        // build 侧同样以 owned 槽位为唯一权威，scratch dict 为投影
        // （有表达式时 schema 已 new_root；仅 Adapter 等消费者时在此新建独立 frame）。
        if self.frame.is_some() {
            if self.uses_expr {
                ctx.rebegin_frame(self.frame_names()).map_err(invariant)?;
            } else {
                // 仅 Adapter 等消费者、无按名 dict 读取者：无投影 sink，零 PyDict。
                ctx.begin_frame_sinkless(self.frame_names());
            }
        }
        let has_locals = self.locals_by_field.is_some();
        for (idx, field) in self.fields.iter().enumerate() {
            // 值解析（属性读取/表达式求值）与 build 都在本字段 locals 安装之后、同一闭包内进行；
            // 任何出口（Ok/StopField/Err/`?` 早退）统一清空后再进入下一字段。
            // 进入字段即安装本字段的 locals 表（含 None）；guard 在任何出口（break/`?`/Err/正常）Drop 时清空，
            // Context 不会带着上一字段的 locals 进入下一字段或返回。
            let mut _field_locals = FieldLocalsGuard::enter(
                ctx,
                has_locals,
                has_locals
                    .then(|| self.locals_by_field.as_ref().unwrap().0[idx].clone())
                    .flatten(),
            );
            let ctx = &mut *_field_locals.ctx;
            // resolve：按值来源分类统一求值（缺省补值/显式值尊重/哑值），
            // 产出 Bound PyObject（就地替换，无 owned Py 中转）。
            let value: Bound<'_, PyAny> = match &field.kind {
                ValueKind::Instance { .. } => {
                    // 值必须来自实例：getattr → None 或 AttributeError ≡ 缺值
                    // （错误时机＝build，报 BuildValueMissing 含字段+path）；
                    // 其余 getattr 错误经 L7 call_user（AttributeRead）分类传播
                    // （Host/Control 保真，普通异常为 User 带 __cause__）。
                    // 属性不存在（AttributeError）或值为 None 均为缺值。
                    match read_instance_attr(py, obj, field.name.py_name(), path)? {
                        v if !v.is_none() => v,
                        _ => {
                            let mut err = ConstructError::BuildValueMissing {
                                field: field.name.rust_name().to_string(),
                                path: path.to_string(),
                            };
                            err.push_path_segment(field.name.rust_name());
                            return Err(err);
                        }
                    }
                }
                ValueKind::Const(c) => {
                    // RW/RO 均取实例属性（校验留给节点）；None → 就地补编译期常量。
                    // 属性不存在 ≡ 缺省（RO 面 init=False 的从零实例无该属性）
                    // → 同样补常量（resolve 缺省补值语义对属性缺失的统一）。
                    match read_instance_attr(py, obj, field.name.py_name(), path)? {
                        v if !v.is_none() => v,
                        _ => c.bind(py).to_owned().into_any(),
                    }
                }
                ValueKind::Default(p) => {
                    // None → 求值；非 None → 用显式值。属性不存在 ≡ 缺省
                    // （RO 面 init=False 的从零实例无该属性）→ 求值表达式。
                    match read_instance_attr(py, obj, field.name.py_name(), path)? {
                        v if !v.is_none() => v,
                        _ => {
                            let n = crate::expr::eval_expr_int(p, ctx, py)?;
                            n.into_py(py).into_bound(py)
                        }
                    }
                }
                ValueKind::Rebuild(p) => {
                    // 忽略实例值，求值。
                    let n = crate::expr::eval_expr_int(p, ctx, py)?;
                    n.into_py(py).into_bound(py)
                }
                ValueKind::Computed(p) => {
                    // 求值 → ctx；node.build 是 no-op（不写不校验）。
                    let n = crate::expr::eval_expr_int(p, ctx, py)?;
                    n.into_py(py).into_bound(py)
                }
                ValueKind::Tell => stream.tell().into_py(py).into_bound(py),
                ValueKind::Void => py.None().into_bound(py),
                ValueKind::Control | ValueKind::Conditional => {
                    // 透传实例值；缺省（None 或 AttributeError，RO 面 init=False
                    // 实例可能无属性——属性缺失 ≡ 缺省）产哑值 None 透传；其余
                    // getattr 错误包装为 Generic（与 Instance/Const/Default 同判据，
                    // 错误判据单源收敛）。
                    // - Control：实例值不参与字节编码（Peek no-op / Seek 移针 /
                    //   Checksum 重算），ctx 写透传值使后继表达式读到有效值。
                    // - Conditional（条件根 IfThenElse/Switch/Select）：None 透传
                    //   给节点 build，分支自治——Pass 分支不写字节；实值分支收到
                    //   None 由分支节点自然报错（防"改了条件没给值"的静默不一致）。
                    //   ctx 写透传值（含 None），与 parse 对称。
                    read_instance_attr(py, obj, field.name.py_name(), path)?
                }
                ValueKind::Index => ctx.index().into_py(py).into_bound(py),
            };
            // ctx 写有效值（供后续表达式引用）。仅 RW/RO 写入——WO 字段
            // 编译期已禁止表达式引用（_check_wo_reference），不写 ctx。
            if self.frame.is_some() && !matches!(field.mode, FieldMode::Wo) {
                ctx.set_field_at(idx, field.name.py_name(), &value, py)
                    .map_err(invariant)?;
            }
            // 成功路径不 push/pop；子节点 Err 时重建路径。
            match field.node.build(py, &value, stream, ctx, path) {
                Ok(()) => {}
                // StopField 捕获：StopIf 在 build 方向
                // 同样停止后续字段（对齐 Python Struct._build 的 except StopFieldError）。
                Err(ConstructError::StopField { .. }) => break,
                Err(mut e) => {
                    e.push_path_segment(field.name.rust_name());
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn sizeof(&self, py: Python<'_>, ctx: &Context<'_>) -> Result<usize, ConstructError> {
        let mut total = 0usize;
        for field in &self.fields {
            total = total
                .checked_add(field.node.sizeof(py, ctx)?)
                .ok_or_else(|| ConstructError::Generic {
                    message: "struct size overflowed usize".to_string(),
                    path: String::new(),
                })?;
        }
        Ok(total)
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::bytes::BytesNode;
    use crate::nodes::format_field::{FormatFieldNode, PythonFormat};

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

    /// 构造 Int8ub 节点的便捷函数。
    fn u8_node() -> Node {
        Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt8Big))
    }

    /// 构造 Int16ub 节点的便捷函数。
    fn u16_node() -> Node {
        Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt16Big))
    }

    fn instance_kind() -> ValueKind {
        ValueKind::Instance {
            expr_derived: false,
        }
    }

    /// 构造 Rw StructField 的便捷函数（测试专用）。
    fn rw_field(py: Python<'_>, name: &str, node: Node, kind: ValueKind) -> StructField {
        StructField {
            name: FieldName::new(py, name),
            node,
            mode: FieldMode::Rw,
            kind,
        }
    }

    /// 字段级 locals 表的安装契约：每个字段安装自己的表（无表字段不得沿用前一字段的表），
    /// 结构结束/出错后 Context 的字段 locals 清空。
    #[test]
    fn field_locals_installed_per_field_and_cleared_after_struct() {
        use crate::compile::sites::{LocalEntry, LocalTable};
        use crate::expr::{ExprOp, ExprProgram};
        use crate::nodes::computed::ComputedNode;
        with_py(|py| {
            let table: std::sync::Arc<LocalTable> = std::sync::Arc::new(LocalTable {
                entries: vec![LocalEntry {
                    name: pyo3::types::PyString::new_bound(py, "n").unbind(),
                    ty: crate::constructors::spec::ExprTypeRef::Any,
                }]
                .into(),
            });
            // 字段 0 有表；字段 1 无表但其程序读 GetLocal(0)——不得误读字段 0 的表。
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u16_node()),
                    (
                        "b".to_string(),
                        Node::Computed(ComputedNode::new(ExprProgram::new(vec![
                            ExprOp::GetLocal(0),
                        ]))),
                    ),
                ],
            )
            .with_locals(vec![Some(table.clone()), None]);
            let mut stream = ParseStream::new(b"\x00\x01");
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("field without locals table must not see the previous field's table");
            assert!(err.to_string().contains("no locals table"), "{}", err);
            assert!(ctx.field_locals().is_none(), "cleared on error");

            // 成功路径：结构结束后同样清空。
            let node = StructNode::new_for_test(
                py,
                vec![("a".to_string(), u16_node()), ("b".to_string(), u16_node())],
            )
            .with_locals(vec![Some(table.clone()), None]);
            let mut stream = ParseStream::new(b"\x00\x01\x00\x02");
            let mut ctx = Context::new_root(py).expect("ctx");
            node.parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            assert!(ctx.field_locals().is_none(), "cleared after struct");

            // LocalTable 的 GC traverse 由 Python 端动态类回收测试覆盖（类 → CompiledSchema → StructNode
            // → LocalTable 的环必须可遍历，weakref 才会在 gc.collect() 后失效）。
        });
    }

    /// 字段 locals 安装 guard 的清空契约：StopField 中断、build 值缺失早退、正常结束三类出口后，
    /// Context 的字段 locals 都为 None（不会把字段 0 的表带给后续复用）。
    #[test]
    fn field_locals_cleared_on_stop_field_build_early_exit_and_success() {
        use crate::compile::sites::{LocalEntry, LocalTable};
        with_py(|py| {
            let table: std::sync::Arc<LocalTable> = std::sync::Arc::new(LocalTable {
                entries: vec![LocalEntry {
                    name: pyo3::types::PyString::new_bound(py, "n").unbind(),
                    ty: crate::constructors::spec::ExprTypeRef::Any,
                }]
                .into(),
            });
            let locals = vec![Some(table.clone()), None, None];

            // parse：字段 0 有表，字段 1 StopIf(Always) 中断。
            let node = StructNode::new(
                py,
                vec![
                    rw_field(py, "a", u16_node(), instance_kind()),
                    stop_field(py, "stop", stop_if_always_node(), ValueKind::Control),
                    rw_field(py, "b", u16_node(), instance_kind()),
                ],
                mock_cls(py),
                false,
                false,
            )
            .with_locals(locals.clone());
            let mut stream = ParseStream::new(b"\x00\x01\x00\x02\x00\x03");
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.parse(py, &mut stream, &mut ctx, &mut path)
                .expect("stop field is not an error");
            assert!(
                ctx.field_locals().is_none(),
                "cleared after StopField break"
            );

            // build：字段 1 从实例读值缺失 → BuildValueMissing 早退（发生在字段 0 安装表之后）。
            let node = StructNode::new(
                py,
                vec![
                    rw_field(py, "a", u16_node(), instance_kind()),
                    rw_field(py, "b", u16_node(), instance_kind()),
                    rw_field(py, "c", u16_node(), instance_kind()),
                ],
                mock_cls(py),
                false,
                false,
            )
            .with_locals(locals.clone());
            let obj = py
                .eval_bound("type('O', (), {'a': 1})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("missing attribute b");
            assert!(
                matches!(err, ConstructError::BuildValueMissing { .. }),
                "{}",
                err
            );
            assert!(
                ctx.field_locals().is_none(),
                "cleared after build early exit: {}",
                err
            );

            // build 正常结束。
            let obj = py
                .eval_bound("type('O', (), {'a': 1, 'b': 2, 'c': 3})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0, 1, 0, 2, 0, 3]);
            assert!(ctx.field_locals().is_none(), "cleared after build");
        });
    }

    // ======================================================================
    // 空结构体
    // ======================================================================

    #[test]
    fn empty_struct_parse_empty_bytes_returns_empty_instance() {
        with_py(|py| {
            let node = StructNode::new_for_test(py, Vec::new());
            let mut stream = ParseStream::new(b"");
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // 返回的是用户类实例
            assert!(
                result
                    .bind(py)
                    .is_instance(&node.cls().bind(py))
                    .expect("is_instance"),
                "result should be an instance of the user class"
            );
            // 实例的 __dict__ 应为空
            let d_binding = result
                .bind(py)
                .getattr("__dict__")
                .expect("getattr __dict__");
            let d = d_binding.downcast::<PyDict>().expect("is dict");
            assert_eq!(d.len(), 0);
            assert_eq!(stream.tell(), 0);
        });
    }

    #[test]
    fn empty_struct_parse_ignores_extra_bytes() {
        // 对齐 Python construct Struct：不要求消费全部输入。
        with_py(|py| {
            let node = StructNode::new_for_test(py, Vec::new());
            let mut stream = ParseStream::new(b"abc");
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let d_binding = result
                .bind(py)
                .getattr("__dict__")
                .expect("getattr __dict__");
            let d = d_binding.downcast::<PyDict>().expect("is dict");
            assert_eq!(d.len(), 0);
            // 多余字节未被消费
            assert_eq!(stream.tell(), 0);
            assert!(!stream.is_at_end());
        });
    }

    #[test]
    fn empty_struct_build_empty_dict_returns_empty_bytes() {
        with_py(|py| {
            let node = StructNode::new_for_test(py, Vec::new());
            let obj = py.eval_bound("{}", None, None).expect("empty dict");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert!(stream.as_bytes().is_empty());
        });
    }

    // ======================================================================
    // 单字段结构体
    // ======================================================================

    #[test]
    fn single_field_parse_returns_instance_with_value() {
        with_py(|py| {
            let node = StructNode::new_for_test(py, vec![("x".to_string(), u8_node())]);
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // 验证属性可读
            let x: i64 = result
                .bind(py)
                .getattr("x")
                .expect("getattr x")
                .extract()
                .expect("extract i64");
            assert_eq!(x, 0x42);
        });
    }

    #[test]
    fn single_field_build_writes_bytes() {
        with_py(|py| {
            let node = StructNode::new_for_test(py, vec![("x".to_string(), u8_node())]);
            // 用简单 Python 对象 {x: 42}
            let obj = py
                .eval_bound("type('O', (), {'x': 42})()", None, None)
                .expect("create obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[42]);
        });
    }

    #[test]
    fn single_field_round_trip_preserves_value() {
        with_py(|py| {
            let node = StructNode::new_for_test(py, vec![("x".to_string(), u8_node())]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();

            // build
            let obj = py
                .eval_bound("type('O', (), {'x': 200})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.into_bytes();

            // parse
            let mut pstream = ParseStream::new(&bytes);
            let result = node
                .parse(py, &mut pstream, &mut ctx, &mut path)
                .expect("parse");
            let x: i64 = result
                .bind(py)
                .getattr("x")
                .expect("getattr x")
                .extract()
                .expect("extract");
            assert_eq!(x, 200);
        });
    }

    // ======================================================================
    // 多字段结构体
    // ======================================================================

    #[test]
    fn multi_field_parse_returns_instance_with_all_values() {
        // Int8ub + Int16ub + Bytes(2)
        with_py(|py| {
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u8_node()),
                    ("b".to_string(), u16_node()),
                    ("c".to_string(), Node::Bytes(BytesNode::new_const(2))),
                ],
            );
            // a=0x01, b=0x0203, c=0x0405
            let mut stream = ParseStream::new(&[0x01, 0x02, 0x03, 0x04, 0x05]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            let c_binding = inst.getattr("c").unwrap();
            let c: &[u8] = c_binding.extract().unwrap();
            assert_eq!(a, 1);
            assert_eq!(b, 0x0203);
            assert_eq!(c, &[0x04, 0x05]);
            assert!(stream.is_at_end());
        });
    }

    #[test]
    fn multi_field_build_writes_all_fields_in_order() {
        with_py(|py| {
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u8_node()),
                    ("b".to_string(), u16_node()),
                    ("c".to_string(), Node::Bytes(BytesNode::new_const(2))),
                ],
            );
            let obj = py
                .eval_bound(
                    "type('O', (), {'a': 1, 'b': 0x0203, 'c': b'\\x04\\x05'})()",
                    None,
                    None,
                )
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x01, 0x02, 0x03, 0x04, 0x05]);
        });
    }

    #[test]
    fn multi_field_parse_does_not_consume_extra_bytes() {
        with_py(|py| {
            let node = StructNode::new_for_test(
                py,
                vec![("a".to_string(), u8_node()), ("b".to_string(), u8_node())],
            );
            // 只消费 2 字节，多余 3 字节忽略
            let mut stream = ParseStream::new(&[0x10, 0x20, 0x30, 0x40, 0x50]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0x10);
            assert_eq!(b, 0x20);
            assert_eq!(stream.tell(), 2);
            assert!(!stream.is_at_end());
        });
    }

    // ======================================================================
    // build 缺字段 → 错误
    // ======================================================================

    #[test]
    fn build_missing_field_returns_missing_value_error_with_field_name() {
        with_py(|py| {
            let node = StructNode::new_for_test(
                py,
                vec![("a".to_string(), u8_node()), ("b".to_string(), u8_node())],
            );
            // 对象只有 a，缺 b（AttributeError ≡ 缺值——错误判据单源收敛，
            // 报 BuildValueMissing 含字段+path）
            let obj = py
                .eval_bound("type('O', (), {'a': 1})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            match err {
                ConstructError::BuildValueMissing { field, path, .. } => {
                    assert_eq!(field, "b");
                    assert_eq!(path, "root.b");
                }
                other => panic!("expected BuildValueMissing, got {:?}", other),
            }
            // a 已写入，b 未写入
            assert_eq!(stream.as_bytes(), &[1]);
        });
    }

    // ======================================================================
    // 嵌套 StructNode（StructNode 内嵌 StructNode）
    // ======================================================================

    #[test]
    fn nested_struct_parse_returns_nested_instance() {
        with_py(|py| {
            // 外层 { len: Int8ub, inner: Struct { value: Int8ub } }
            // 内层 StructNode 同样构造内层实例
            let inner = Node::Struct(StructNode::new_for_test(
                py,
                vec![("value".to_string(), u8_node())],
            ));
            let outer = StructNode::new_for_test(
                py,
                vec![("len".to_string(), u8_node()), ("inner".to_string(), inner)],
            );
            let mut stream = ParseStream::new(&[0x03, 0x42]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = outer
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let len: i64 = inst.getattr("len").unwrap().extract().unwrap();
            assert_eq!(len, 3);
            // inner 是内层 mock 类的实例
            let inner_inst = inst.getattr("inner").unwrap();
            let value: i64 = inner_inst.getattr("value").unwrap().extract().unwrap();
            assert_eq!(value, 0x42);
        });
    }

    #[test]
    fn nested_struct_build_writes_from_nested_instance() {
        with_py(|py| {
            let inner = Node::Struct(StructNode::new_for_test(
                py,
                vec![("value".to_string(), u8_node())],
            ));
            let outer = StructNode::new_for_test(
                py,
                vec![("len".to_string(), u8_node()), ("inner".to_string(), inner)],
            );
            // 构造嵌套实例对象
            let obj = py
                .eval_bound(
                    "type('O', (), {'len': 3, 'inner': type('I',(),{'value':0x42})()})()",
                    None,
                    None,
                )
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            outer
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x03, 0x42]);
        });
    }

    #[test]
    fn nested_struct_round_trip() {
        with_py(|py| {
            let inner = Node::Struct(StructNode::new_for_test(
                py,
                vec![("value".to_string(), u8_node())],
            ));
            let outer = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u8_node()),
                    ("inner".to_string(), inner),
                    ("b".to_string(), u8_node()),
                ],
            );

            // build
            let obj = py
                .eval_bound(
                    "type('O', (), {'a': 0xAA, 'inner': type('I',(),{'value':0xBB})(), 'b': 0xCC})()",
                    None,
                    None,
                )
                .expect("obj");
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let mut stream = BuildStream::new();
            outer
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.into_bytes();
            assert_eq!(bytes, &[0xAA, 0xBB, 0xCC]);

            // parse 回来
            let mut pstream = ParseStream::new(&bytes);
            let result = outer
                .parse(py, &mut pstream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            assert_eq!(a, 0xAA);
            let inner_inst = inst.getattr("inner").unwrap();
            let value: i64 = inner_inst.getattr("value").unwrap().extract().unwrap();
            assert_eq!(value, 0xBB);
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(b, 0xCC);
        });
    }

    // ======================================================================
    // 错误 path 追踪
    // ======================================================================

    #[test]
    fn error_path_tracks_field_on_stream_error() {
        with_py(|py| {
            // { a: Int8ub, b: Int32ub }
            // b 读取时字节不足
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u8_node()),
                    (
                        "b".to_string(),
                        Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt32Big)),
                    ),
                ],
            );
            let mut stream = ParseStream::new(&[0x01]); // 只够 a，b 需 4 字节
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            match err {
                ConstructError::Stream { path, message } => {
                    assert!(path.contains(".b"), "path should contain '.b': {}", path);
                    assert!(message.contains("expected 4"), "got: {}", message);
                }
                other => panic!("expected Stream error, got {:?}", other),
            }
        });
    }

    #[test]
    fn error_path_tracks_nested_field() {
        with_py(|py| {
            // { a: Int8ub, inner: Struct { c: Int32ub } }
            let inner = Node::Struct(StructNode::new_for_test(
                py,
                vec![(
                    "c".to_string(),
                    Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt32Big)),
                )],
            ));
            let outer = StructNode::new_for_test(
                py,
                vec![("a".to_string(), u8_node()), ("inner".to_string(), inner)],
            );
            // 只够 a（1 字节），inner.c 需要 4 字节
            let mut stream = ParseStream::new(&[0x01]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = outer
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            match err {
                ConstructError::Stream { path, message } => {
                    // path 应为 "root.inner.c"
                    assert!(
                        path.contains("inner"),
                        "path should contain 'inner': {}",
                        path
                    );
                    assert!(path.contains("c"), "path should contain 'c': {}", path);
                    assert!(message.contains("expected 4"), "got: {}", message);
                }
                other => panic!("expected Stream error, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // sizeof
    // ======================================================================

    #[test]
    fn sizeof_empty_struct_is_zero() {
        with_py(|py| {
            let ctx = Context::new_root(py).expect("ctx");
            let node = StructNode::new_for_test(py, Vec::new());
            assert_eq!(node.sizeof(py, &ctx).unwrap(), 0);
        });
    }

    #[test]
    fn sizeof_sums_all_fields() {
        with_py(|py| {
            let ctx = Context::new_root(py).expect("ctx");
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u8_node()),                            // 1
                    ("b".to_string(), u16_node()),                           // 2
                    ("c".to_string(), Node::Bytes(BytesNode::new_const(4))), // 4
                ],
            );
            assert_eq!(node.sizeof(py, &ctx).unwrap(), 7);
        });
    }

    #[test]
    fn sizeof_with_greedy_bytes_returns_err() {
        with_py(|py| {
            use crate::nodes::greedy_bytes::GreedyBytesNode;
            let ctx = Context::new_root(py).expect("ctx");
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("a".to_string(), u8_node()),
                    ("b".to_string(), Node::GreedyBytes(GreedyBytesNode::new())),
                ],
            );
            assert!(node.sizeof(py, &ctx).is_err());
        });
    }

    // ======================================================================
    // StructNode 访问器
    // ======================================================================

    #[test]
    fn len_and_is_empty() {
        with_py(|py| {
            let empty = StructNode::new_for_test(py, Vec::new());
            assert!(empty.is_empty());
            assert_eq!(empty.len(), 0);

            let nonempty = StructNode::new_for_test(py, vec![("x".to_string(), u8_node())]);
            assert!(!nonempty.is_empty());
            assert_eq!(nonempty.len(), 1);
        });
    }

    #[test]
    fn fields_returns_slice() {
        with_py(|py| {
            let node = StructNode::new_for_test(
                py,
                vec![("a".to_string(), u8_node()), ("b".to_string(), u16_node())],
            );
            let fields = node.fields();
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].name.rust_name(), "a");
            assert_eq!(fields[1].name.rust_name(), "b");
        });
    }

    // ======================================================================
    // parse 返回用户类实例
    // ======================================================================

    #[test]
    fn parse_returns_instance_of_user_class() {
        // 核心断言：parse 返回用户类实例（不是 dict）。
        with_py(|py| {
            let node = StructNode::new_for_test(py, vec![("x".to_string(), u8_node())]);
            let mut stream = ParseStream::new(&[0x05]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            assert!(
                result
                    .bind(py)
                    .is_instance(&node.cls().bind(py))
                    .expect("is_instance"),
                "parse should return instance of user class"
            );
        });
    }

    #[test]
    fn parse_dict_keys_match_field_names() {
        // 验证写入 __dict__ 的 key 与编译期字段名一致。
        with_py(|py| {
            let node = StructNode::new_for_test(
                py,
                vec![
                    ("alpha".to_string(), u8_node()),
                    ("beta".to_string(), u8_node()),
                ],
            );
            let mut stream = ParseStream::new(&[0x01, 0x02]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let d_binding = result
                .bind(py)
                .getattr("__dict__")
                .expect("getattr __dict__");
            let d = d_binding.downcast::<PyDict>().expect("is dict");
            assert_eq!(d.len(), 2);
            assert!(d.contains("alpha").expect("contains alpha"));
            assert!(d.contains("beta").expect("contains beta"));
        });
    }

    #[test]
    fn parse_dict_keys_are_interned_identity() {
        // 验证 __dict__ 的 key 是 interned（与 field_name.py_name 同一对象）。
        with_py(|py| {
            let node = StructNode::new_for_test(py, vec![("count".to_string(), u8_node())]);
            // 提取 field_name 的 py_name 用于后续比较
            let expected_key = node.fields()[0].name.py_name().clone_ref(py);

            let mut stream = ParseStream::new(&[0x10]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let d_binding = result.bind(py).getattr("__dict__").expect("dict");
            let d = d_binding.downcast::<PyDict>().expect("is dict");
            let actual_key = d.keys().into_iter().next().expect("at least one key");
            // identity 比较（is）—— interned 应共享同一对象
            assert!(
                actual_key.is(&expected_key),
                "dict key should be identical to interned field name (same object)"
            );
        });
    }

    #[test]
    fn parse_invokes_post_init_when_flag_set() {
        // 验证 has_post_init 标志触发 __post_init__ 调用。
        with_py(|py| {
            // 定义带 __post_init__ 的类
            let code = concat!(
                "class WithPostInit:\n",
                "    def __post_init__(self):\n",
                "        self.post_init_called = True\n",
            );
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(code, Some(&globals), None)
                .expect("define class");
            let cls = globals
                .get_item("WithPostInit")
                .expect("get_item ok")
                .expect("class exists")
                .extract::<Py<PyType>>()
                .expect("extract Py<PyType>");

            let fields = vec![rw_field(py, "x", u8_node(), instance_kind())];
            let node = StructNode::new(py, fields, cls, true, false);
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // __post_init__ 应已写入 post_init_called 属性
            let called: bool = result
                .bind(py)
                .getattr("post_init_called")
                .expect("getattr post_init_called")
                .extract()
                .expect("extract bool");
            assert!(called, "__post_init__ should have been called");
            // 字段也已写入
            let x: i64 = result
                .bind(py)
                .getattr("x")
                .expect("getattr x")
                .extract()
                .expect("extract i64");
            assert_eq!(x, 0x42);
        });
    }

    #[test]
    fn parse_does_not_invoke_post_init_when_flag_clear() {
        with_py(|py| {
            let code = concat!("class WithoutPostInit:\n", "    pass\n",);
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(code, Some(&globals), None)
                .expect("define class");
            let cls = globals
                .get_item("WithoutPostInit")
                .expect("get_item ok")
                .expect("class exists")
                .extract::<Py<PyType>>()
                .expect("extract Py<PyType>");

            let fields = vec![rw_field(py, "x", u8_node(), instance_kind())];
            let node = StructNode::new(py, fields, cls, false, false);
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // 无 post_init_called 属性
            assert!(
                result.bind(py).getattr("post_init_called").is_err(),
                "no post_init_called attribute expected"
            );
        });
    }

    #[test]
    fn parse_frozen_dataclass_does_not_raise() {
        // 验证：frozen dataclass 可正常 parse。
        // PyDict_SetItem 直接操作 dict，不经过 tp_setattro（即不触发 __setattr__），
        // 天然绕过 frozen dataclass 的 FrozenInstanceError 拦截。
        with_py(|py| {
            let code = concat!(
                "from dataclasses import dataclass\n",
                "@dataclass(frozen=True)\n",
                "class Frozen:\n",
                "    x: int = 0\n",
                "    y: int = 0\n",
            );
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(code, Some(&globals), None)
                .expect("define Frozen");
            let cls = globals
                .get_item("Frozen")
                .expect("get_item ok")
                .expect("Frozen exists")
                .extract::<Py<PyType>>()
                .expect("extract");

            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "y", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, cls, false, false);
            let mut stream = ParseStream::new(&[0xAA, 0xBB]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse should succeed on frozen dataclass");
            let x: i64 = result
                .bind(py)
                .getattr("x")
                .expect("getattr x")
                .extract()
                .expect("extract");
            let y: i64 = result
                .bind(py)
                .getattr("y")
                .expect("getattr y")
                .extract()
                .expect("extract");
            assert_eq!(x, 0xAA);
            assert_eq!(y, 0xBB);
        });
    }

    #[test]
    fn parse_slots_class_returns_error_mentioning_dict_or_slots() {
        // slots 类无 __dict__，getattr("__dict__") 失败 → 返回错误。
        // 错误消息应提示 __dict__ 或 slots，便于用户定位问题。
        with_py(|py| {
            let code = "class WithSlots:\n    __slots__ = ('x',)\n";
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(code, Some(&globals), None)
                .expect("define WithSlots");
            let cls = globals
                .get_item("WithSlots")
                .expect("get_item ok")
                .expect("class exists")
                .extract::<Py<PyType>>()
                .expect("extract");

            let fields = vec![rw_field(py, "x", u8_node(), instance_kind())];
            let node = StructNode::new(py, fields, cls, false, false);
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("slots class should fail");
            match err {
                // 经 L7 边界：slots 类的 AttributeError 是用户协议普通异常 → User
                // （Generic 包装，带 __cause__/call_site=attribute_read）。
                ConstructError::User { error, .. }
                    if matches!(*error, ConstructError::Generic { .. }) =>
                {
                    let message = error.message().unwrap_or("");
                    assert!(
                        message.contains("__dict__") || message.contains("slots"),
                        "error should mention __dict__/slots: {}",
                        message
                    );
                }
                other => panic!(
                    "expected User(Generic) error for slots class, got {:?}",
                    other
                ),
            }
        });
    }

    // ======================================================================
    // FieldMode 分支测试
    // ======================================================================

    /// 构造 WO StructField 的便捷函数（测试专用）。
    fn wo_field(py: Python<'_>, name: &str, node: Node, kind: ValueKind) -> StructField {
        StructField {
            name: FieldName::new(py, name),
            node,
            mode: FieldMode::Wo,
            kind,
        }
    }

    /// 构造 RO StructField 的便捷函数（测试专用）。
    fn ro_field(py: Python<'_>, name: &str, node: Node, kind: ValueKind) -> StructField {
        StructField {
            name: FieldName::new(py, name),
            node,
            mode: FieldMode::Ro,
            kind,
        }
    }

    /// 创建 mock 类的便捷函数。
    fn mock_cls(py: Python<'_>) -> Py<PyType> {
        py.eval_bound("type('MockStruct', (), {})", None, None)
            .expect("create mock class")
            .extract::<Py<PyType>>()
            .expect("extract Py<PyType>")
    }

    #[test]
    fn wo_field_parse_consumes_bytes_but_not_stored_in_instance() {
        // WO 字段 parse 时消费字节，但不存入实例 dict。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                wo_field(py, "pad", u8_node(), instance_kind()),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0x01, 0xFF, 0x02]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0x01);
            assert_eq!(b, 0x02);
            // pad 字段不应存在于实例中
            assert!(
                inst.getattr("pad").is_err(),
                "WO field 'pad' should not be in instance"
            );
            // 所有 3 字节都被消费
            assert_eq!(stream.tell(), 3);
        });
    }

    #[test]
    fn wo_field_build_reads_from_instance_and_writes_bytes() {
        // WO 字段 build 时从实例 getattr 取值并写字节（与 RW 行为一致）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                wo_field(py, "pad", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let obj = py
                .eval_bound("type('O', (), {'a': 0x01, 'pad': 0xFF})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x01, 0xFF]);
        });
    }

    #[test]
    fn ro_instance_field_build_reads_instance_value() {
        // RO 字段携带 Instance 分类（如 FormatField 根）→ build 从实例取值
        // （FieldMode 退出 build 分派后的放宽：显式提供实例值即可 build）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "v", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let obj = py
                .eval_bound("type('O', (), {'a': 1, 'v': 0xFF})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x01, 0xFF]);
        });
    }

    #[test]
    fn ro_instance_field_without_attribute_reports_missing() {
        // RO + Instance 分类且从零实例无该属性 → 缺值（错误判据单源收敛：
        // AttributeError ≡ 缺值 → BuildValueMissing）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "v", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let obj = py
                .eval_bound("type('O', (), {'a': 1})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail");
            match err {
                ConstructError::BuildValueMissing { field, path, .. } => {
                    assert_eq!(field, "v");
                    assert!(
                        path.contains("v"),
                        "path should mention field 'v': {}",
                        path
                    );
                }
                other => panic!("expected BuildValueMissing, got {:?}", other),
            }
        });
    }

    #[test]
    fn ro_terminated_field_build_is_noop() {
        // Terminated 作为 RO 字段分类为 Control：resolve 缺省（属性不存在）
        // 产哑值 None，TerminatedNode.build 是 no-op（不写字节，不从 obj 取值）。
        with_py(|py| {
            let terminated_node = Node::Terminated(crate::nodes::terminated::TerminatedNode::new());
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "t", terminated_node, ValueKind::Control),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // obj 只有 RW 字段 'a'，无需为 RO Terminated 提供 't' 属性
            let obj = py
                .eval_bound("type('O', (), {'a': 0x42})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed");
            // 只写字段 a 的字节（Terminated 是 no-op）
            assert_eq!(stream.as_bytes(), &[0x42]);
        });
    }

    #[test]
    fn ro_default_field_build_uses_constant_value() {
        // Default(Byte, 0) 作为 RO 字段分类为 Default：属性不存在 ≡ 缺省
        // → resolve 求值 value 表达式（Const(0) → PyLong(0)），
        // 随后 DefaultNode.build 转发 inner。
        with_py(|py| {
            let inner = u8_node();
            let value = crate::expr::ExprProgram::new(vec![crate::expr::ExprOp::Const(0)]);
            let value_kind = ValueKind::Default(std::sync::Arc::new(value.clone()));
            let default_node =
                Node::Default(crate::nodes::default_node::DefaultNode::new(inner, value));
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "d", default_node, value_kind),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // obj 只有 RW 字段 'a'，Default 的值由 resolve 求值补齐
            let obj = py
                .eval_bound("type('O', (), {'a': 0x07})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed");
            // 字段 a=0x07，Default 值=0x00
            assert_eq!(stream.as_bytes(), &[0x07, 0x00]);
        });
    }

    #[test]
    fn ro_const_field_build_uses_constant_value() {
        // Const(5, Int8ub) 作为 RO 字段分类为 Const：属性不存在 ≡ 缺省
        // → resolve 就地补编译期常量 5，随后 ConstNode.build 收到
        // obj == value → inner.build(5)。
        // rfield(Const(...)) 场景：用户无需为该字段提供实例属性。
        with_py(|py| {
            let const_node = crate::nodes::const_node::ConstNode::new(u8_node(), 5i64.into_py(py));
            let value_kind = ValueKind::Const(const_node.value().clone_ref(py));
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "c", Node::Const(const_node), value_kind),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // obj 只有 RW 字段 'a'，Const 的值由 resolve 补齐
            let obj = py
                .eval_bound("type('O', (), {'a': 0x07})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed");
            // 字段 a=0x07，Const 值=0x05
            assert_eq!(stream.as_bytes(), &[0x07, 0x05]);
        });
    }

    #[test]
    fn ro_padding_field_build_writes_pattern() {
        // Padding(2) 作为 RO 字段分类为 Void：resolve 产哑值 None（占位），
        // PaddingNode.build 忽略 obj 写 pattern 字节。
        // rfield(Padding(...)) 是 README/docstring 宣称的用法。
        with_py(|py| {
            let padding_node = crate::nodes::padding::PaddingNode::new_const(2, 0x00);
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "p", Node::Padding(padding_node), ValueKind::Void),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let obj = py
                .eval_bound("type('O', (), {'a': 0x01, 'b': 0x02})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed");
            // a=0x01 + 2 字节 pad + b=0x02
            assert_eq!(stream.as_bytes(), &[0x01, 0x00, 0x00, 0x02]);
        });
    }

    #[test]
    fn ro_field_parse_stores_value_in_instance() {
        // RO 字段 parse 时正常解析并存入实例（与 RW 相同）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "c", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0x10, 0x20]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let c: i64 = inst.getattr("c").unwrap().extract().unwrap();
            assert_eq!(a, 0x10);
            assert_eq!(c, 0x20);
        });
    }

    // ======================================================================
    // Conditional 分类（条件根 IfThenElse/Switch/Select：None 透传）
    // ======================================================================

    /// 构造 `x > 0` 条件表达式程序（引用 field 0）。
    fn gt_zero_expr() -> crate::expr::ExprProgram {
        use crate::expr::{ExprOp, ExprProgram};
        ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(0), ExprOp::Gt])
    }

    /// 构造 If(x>0, Byte) 根节点（else=Pass）。
    fn if_gt_zero_node() -> Node {
        use crate::nodes::if_then_else::IfThenElseNode;
        use crate::nodes::pass::PassNode;
        use crate::nodes::stop_if::StopIfCondition;
        Node::IfThenElse(IfThenElseNode::new(
            StopIfCondition::Expr(gt_zero_expr()),
            u8_node(),
            Node::Pass(PassNode::new()),
        ))
    }

    #[test]
    fn conditional_init_default_is_optional() {
        // 条件根 init_default → Optional（实例化可省）。
        with_py(|py| {
            let kind = ValueKind::Conditional;
            assert!(matches!(kind.init_default(py), InitDefault::Optional));
        });
    }

    #[test]
    fn init_default_tag_and_value_kind_mapping() {
        with_py(|py| {
            assert_eq!(InitDefault::Required.tag(), "required");
            assert_eq!(InitDefault::Optional.tag(), "optional");
            assert_eq!(InitDefault::Value(1i64.into_py(py)).tag(), "value");

            let required = ValueKind::Instance {
                expr_derived: false,
            }
            .init_default(py);
            assert_eq!(required.tag(), "required");
            let optional = ValueKind::Instance { expr_derived: true }.init_default(py);
            assert_eq!(optional.tag(), "optional");
            assert_eq!(ValueKind::Tell.init_default(py).tag(), "optional");
            assert_eq!(ValueKind::Conditional.init_default(py).tag(), "optional");

            let const_default = ValueKind::Const(7i64.into_py(py)).init_default(py);
            assert_eq!(const_default.tag(), "value");
            match const_default {
                InitDefault::Value(v) => assert_eq!(v.bind(py).extract::<i64>().unwrap(), 7),
                other => panic!("expected Value, got {:?}", other),
            }
            let mutable = py.eval_bound("[1, 2]", None, None).unwrap().unbind();
            assert_eq!(ValueKind::Const(mutable).init_default(py).tag(), "optional");

            let folded =
                ValueKind::Computed(std::sync::Arc::new(crate::expr::ExprProgram::new(vec![
                    crate::expr::ExprOp::Const(9),
                ])))
                .init_default(py);
            assert_eq!(folded.tag(), "value");
            let runtime =
                ValueKind::Computed(std::sync::Arc::new(crate::expr::ExprProgram::new(vec![
                    crate::expr::ExprOp::GetInt(0),
                ])))
                .init_default(py);
            assert_eq!(runtime.tag(), "optional");
        });
    }

    #[test]
    fn conditional_field_build_none_pass_branch_writes_nothing() {
        // If(x>0, Byte) 根 → Conditional：obj 无 c 属性（≡ None 透传）、x=0
        // → cond 假 → Pass 分支不写字节（无 BuildValueMissing）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "c", if_gt_zero_node(), ValueKind::Conditional),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'x': 0})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed (Pass branch)");
            assert_eq!(stream.as_bytes(), &[0x00]);
        });
    }

    #[test]
    fn conditional_field_build_explicit_none_pass_branch_writes_nothing() {
        // 显式 c=None 与属性不存在同语义：cond 假 → Pass → 不写字节。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "c", if_gt_zero_node(), ValueKind::Conditional),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'x': 0, 'c': None})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed (Pass branch)");
            assert_eq!(stream.as_bytes(), &[0x00]);
        });
    }

    #[test]
    fn conditional_field_build_none_real_branch_natural_error() {
        // x=1 → then (Byte) 分支收到 None → 分支节点自然报错
        //（FormatFieldError，非 BuildValueMissing——分支自治）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "c", if_gt_zero_node(), ValueKind::Conditional),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'x': 1})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let err = node
                .build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect_err("real branch with None should fail");
            assert!(
                matches!(err, ConstructError::FormatField { .. }),
                "expected FormatFieldError from branch node, got {:?}",
                err
            );
        });
    }

    #[test]
    fn conditional_field_build_explicit_value_passes_through() {
        // 显式值透传：x=1, c=0x7F → b"\x01\x7f"。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "c", if_gt_zero_node(), ValueKind::Conditional),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'x': 1, 'c': 0x7F})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x01, 0x7F]);
        });
    }

    #[test]
    fn conditional_field_round_trip_preserves_values() {
        // parse → build 回环：cond 真分支值与 Pass 分支 None 均可回 build。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "c", if_gt_zero_node(), ValueKind::Conditional),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);

            // cond 真：c=0x7F
            let mut stream = ParseStream::new(&[0x01, 0x7F]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let inst = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let mut bstream = BuildStream::new();
            node.build(py, inst.bind(py), &mut bstream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(bstream.as_bytes(), &[0x01, 0x7F]);

            // cond 假：c=None（Pass parse 产 None）→ 回 build 不报错
            let mut stream2 = ParseStream::new(&[0x00]);
            let mut ctx2 = Context::new_root(py).expect("ctx");
            let inst2 = node
                .parse(py, &mut stream2, &mut ctx2, &mut path)
                .expect("parse");
            let c_val = inst2.bind(py).getattr("c").unwrap();
            assert!(c_val.is_none(), "Pass branch parse should store None");
            let mut bstream2 = BuildStream::new();
            node.build(py, inst2.bind(py), &mut bstream2, &mut ctx2, &mut path)
                .expect("build from parse product");
            assert_eq!(bstream2.as_bytes(), &[0x00]);
        });
    }

    #[test]
    fn uses_expr_true_injects_instance_dict_into_context() {
        // uses_expr=true 时，parse 先创建实例，借用实例 __dict__ 注入 ctx。
        // parse 后 ctx.fields() 为 Some（持有实例 __dict__ 的引用），不再 take。
        // 验证：实例属性正确 + ctx.fields() 为 Some + ctx dict 与实例 __dict__ 同一对象。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let mut stream = ParseStream::new(&[0x01, 0x02]);
            // 统一用 placeholder（生产路径 _parse_raw 也用 placeholder）
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            // 验证实例属性正确
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0x01);
            assert_eq!(b, 0x02);
            // inject 后 ctx.fields() 为 Some（不再 take_fields）
            let ctx_dict = ctx
                .fields()
                .expect("ctx should hold instance dict after inject_fields");
            assert_eq!(ctx_dict.len(), 2);
            // 验证 ctx 的 dict 就是实例的 __dict__（同一对象，借用语义）
            let inst_dict = inst.getattr("__dict__").unwrap();
            assert!(
                ctx_dict.as_ptr() == inst_dict.as_ptr(),
                "ctx dict should be the instance's __dict__ (same object)"
            );
        });
    }

    #[test]
    fn uses_expr_true_with_wo_field_skips_context_write() {
        // uses_expr=true + WO 字段：WO 不写入实例 dict（不 set_field_at）。
        // dict 被 inject 到 ctx，parse 后 ctx.fields() 为 Some（实例 __dict__），
        // 通过实例 __dict__ 验证 WO 字段不存在。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                wo_field(py, "pad", u8_node(), instance_kind()),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let mut stream = ParseStream::new(&[0x01, 0xFF, 0x02]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            // pad 不在实例中
            assert!(inst.getattr("pad").is_err());
            // 实例 __dict__ 只包含 RW 字段（a, b），不含 WO（pad）
            let inst_dict = inst.getattr("__dict__").unwrap();
            let dict = inst_dict.downcast::<PyDict>().unwrap();
            assert_eq!(dict.len(), 2);
            assert!(dict.contains("a").unwrap());
            assert!(dict.contains("b").unwrap());
            assert!(!dict.contains("pad").unwrap());
        });
    }

    #[test]
    fn uses_expr_true_build_writes_to_context() {
        // uses_expr=true 时，build 的 RW 字段写入 ctx dict。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'a': 0x01, 'b': 0x02})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[0x01, 0x02]);
            // ctx dict 应被填充
            let ctx_dict = ctx.fields().expect("ctx has dict");
            assert_eq!(ctx_dict.len(), 2);
        });
    }

    #[test]
    fn uses_expr_false_build_does_not_write_context() {
        // uses_expr=false 时，build 不写入 ctx（placeholder 为 no-op）。
        with_py(|py| {
            let fields = vec![rw_field(py, "a", u8_node(), instance_kind())];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let obj = py
                .eval_bound("type('O', (), {'a': 42})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[42]);
            // placeholder ctx 无 dict
            assert!(ctx.fields().is_none());
        });
    }

    #[test]
    fn wo_field_with_expressions_does_not_write_context_on_build() {
        // uses_expr=true + WO 字段 build：不写入 ctx dict。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                wo_field(py, "pad", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'a': 1, 'pad': 0xFF})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[1, 0xFF]);
            // ctx dict 只含 RW 字段（a），不含 WO（pad）
            let ctx_dict = ctx.fields().expect("ctx has dict");
            assert_eq!(ctx_dict.len(), 1);
            assert!(ctx_dict.contains("a").unwrap());
            assert!(!ctx_dict.contains("pad").unwrap());
        });
    }

    // ======================================================================
    // RO 字段 build（Tell/Computed）：ValueKind resolve 路径
    // ======================================================================

    /// 构造 Tell 节点的便捷函数。
    fn tell_node() -> Node {
        Node::Tell(crate::nodes::tell::TellNode::new())
    }

    /// 构造 Computed 节点的便捷函数。
    fn computed_node(expr: crate::expr::ExprProgram) -> Node {
        Node::Computed(crate::nodes::computed::ComputedNode::new(expr))
    }

    #[test]
    fn ro_tell_field_build_records_stream_position() {
        // RO Tell 字段 build：不在实例中取值，从 stream.tell() 计算。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "pos", tell_node(), ValueKind::Tell),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // 对象只有 RW 字段
            let obj = py
                .eval_bound("type('O', (), {'a': 0xAA, 'b': 0xBB})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            // 写入两个字节 a, b（Tell 不写字节）
            assert_eq!(stream.as_bytes(), &[0xAA, 0xBB]);
        });
    }

    #[test]
    fn ro_tell_field_build_writes_to_context_when_uses_expr() {
        // uses_expr=true + RO Tell：build 时位置写入 ctx dict（供后续表达式引用）。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "pos", tell_node(), ValueKind::Tell),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'a': 0x42})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            // ctx dict 应包含 a=0x42 和 pos=1（写完 a 字节后的位置）
            let ctx_dict = ctx.fields().expect("ctx has dict");
            assert_eq!(ctx_dict.len(), 2);
            let pos: i64 = ctx_dict
                .get_item("pos")
                .expect("get pos")
                .expect("pos exists")
                .extract()
                .expect("extract i64");
            assert_eq!(pos, 1);
        });
    }

    #[test]
    fn ro_computed_field_build_evaluates_expression() {
        // RO Computed 字段 build：求值表达式，不从实例取值。
        // Computed(a * 2) → [GetInt(0), Const(2), Mul]
        with_py(|py| {
            use crate::expr::{ExprOp, ExprProgram};
            let prog = ExprProgram::new(vec![ExprOp::GetInt(0), ExprOp::Const(2), ExprOp::Mul]);
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(
                    py,
                    "doubled",
                    computed_node(prog.clone()),
                    ValueKind::Computed(std::sync::Arc::new(prog)),
                ),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'a': 21})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[21]); // Computed 不写字节
            let ctx_dict = ctx.fields().expect("ctx has dict");
            let doubled: i64 = ctx_dict
                .get_item("doubled")
                .expect("get doubled")
                .expect("doubled exists")
                .extract()
                .expect("extract i64");
            assert_eq!(doubled, 42);
        });
    }

    #[test]
    fn ro_tell_and_computed_round_trip_build_parse() {
        // 完整往返：{ a: Int8ub, pos: Tell(), b: Int8ub }
        // build 不写字节给 RO 字段；parse 时 Tell 返回流位置。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "pos", tell_node(), ValueKind::Tell),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);

            // build
            let obj = py
                .eval_bound("type('O', (), {'a': 0x11, 'b': 0x22})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.into_bytes();
            assert_eq!(bytes, &[0x11, 0x22]);

            // parse
            let mut pstream = ParseStream::new(&bytes);
            let mut pctx = Context::placeholder(py);
            let mut ppath = Path::new();
            let result = node
                .parse(py, &mut pstream, &mut pctx, &mut ppath)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let pos: i64 = inst.getattr("pos").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0x11);
            assert_eq!(pos, 1); // 在读完 a 之后，pos = 1
            assert_eq!(b, 0x22);
        });
    }

    #[test]
    fn ro_computed_referencing_other_ro_field_build() {
        // 表达式引用前序 RO 字段（如 Computed(pos) 引用 Tell）。
        // 在 build 方向：Tell 先写入 ctx，然后 Computed 从 ctx 读取 pos。
        with_py(|py| {
            use crate::expr::{ExprOp, ExprProgram};
            // pos_at_b = pos (GetInt(1)，pos 是 field index 1)
            let prog = ExprProgram::new(vec![ExprOp::GetInt(1)]);
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "pos", tell_node(), ValueKind::Tell),
                ro_field(
                    py,
                    "pos_at_b",
                    computed_node(prog.clone()),
                    ValueKind::Computed(std::sync::Arc::new(prog)),
                ),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let obj = py
                .eval_bound("type('O', (), {'a': 7, 'b': 9})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[7, 9]);
            let ctx_dict = ctx.fields().expect("ctx has dict");
            // pos 应为 1（a 写完后），pos_at_b 应等于 pos=1
            let pos: i64 = ctx_dict
                .get_item("pos")
                .expect("get pos")
                .expect("exists")
                .extract()
                .expect("i64");
            let pos_at_b: i64 = ctx_dict
                .get_item("pos_at_b")
                .expect("get pos_at_b")
                .expect("exists")
                .extract()
                .expect("i64");
            assert_eq!(pos, 1);
            assert_eq!(pos_at_b, 1);
        });
    }

    #[test]
    fn ro_field_does_not_read_from_instance_on_build() {
        // RO 字段 build：不应从实例 getattr。
        // 即使实例没有该字段属性，build 也不应失败。
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                ro_field(py, "pos", tell_node(), ValueKind::Tell),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // 对象没有 'pos' 属性
            let obj = py
                .eval_bound("type('O', (), {'a': 5})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed without 'pos' attribute");
            assert_eq!(stream.as_bytes(), &[5]);
        });
    }

    // ======================================================================
    // StopField 捕获
    // ======================================================================

    /// 构造 StopIfNode（常量 Always）的便捷函数。
    fn stop_if_always_node() -> Node {
        Node::StopIf(crate::nodes::stop_if::StopIfNode::new(
            crate::nodes::stop_if::StopIfCondition::Always,
        ))
    }

    /// 构造 StopIfNode（常量 Never）的便捷函数。
    fn stop_if_never_node() -> Node {
        Node::StopIf(crate::nodes::stop_if::StopIfNode::new(
            crate::nodes::stop_if::StopIfCondition::Never,
        ))
    }

    /// 构造 RO 模式的 StopIf StructField（StopIf 作为 RO 字段，不从实例取值）。
    fn stop_field(py: Python<'_>, name: &str, stop_node: Node, kind: ValueKind) -> StructField {
        StructField {
            name: FieldName::new(py, name),
            node: stop_node,
            mode: FieldMode::Ro,
            kind,
        }
    }

    #[test]
    fn parse_stop_if_always_stops_subsequent_fields_no_expr_path() {
        // Struct 内：StopIf(Always) 触发 → 后续字段不解析
        // uses_expr=false 路径
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                // StopIf(Always) 作为 RO 字段（不从实例取值，build 时检查条件）
                stop_field(py, "stop", stop_if_always_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // 数据 2 字节，但只应解析 a（b 被跳过）
            let mut stream = ParseStream::new(&[0x10, 0x20]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse should succeed");
            let inst = result.bind(py);
            // a 已解析
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            assert_eq!(a, 0x10);
            // b 不应被解析（属性不存在）
            assert!(
                inst.getattr("b").is_err(),
                "b should not be parsed after StopIf"
            );
            // 流位置应只前进了 1 字节（a 解析，StopIf 不消耗字节）
            assert_eq!(stream.tell(), 1);
        });
    }

    #[test]
    fn parse_stop_if_always_stops_subsequent_fields_expr_path() {
        // 同上，uses_expr=true 路径
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                stop_field(py, "stop", stop_if_always_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            // uses_expr=true：触发 init_expr_values 路径
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let mut stream = ParseStream::new(&[0x10, 0x20]);
            let mut ctx = Context::new_root(py).expect("ctx");
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse should succeed");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            assert_eq!(a, 0x10);
            assert!(
                inst.getattr("b").is_err(),
                "b should not be parsed after StopIf"
            );
            assert_eq!(stream.tell(), 1);
        });
    }

    #[test]
    fn parse_stop_if_never_does_not_stop() {
        // StopIf(Never) 不停止，后续字段正常解析
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                stop_field(py, "stop", stop_if_never_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0x10, 0x20]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0x10);
            assert_eq!(b, 0x20);
            assert_eq!(stream.tell(), 2);
        });
    }

    #[test]
    fn parse_stop_if_at_first_field_stops_immediately() {
        // StopIf 作为第一个字段：实例 dict 为空
        with_py(|py| {
            let fields = vec![
                stop_field(py, "stop", stop_if_always_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0x99]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            // b 不应存在
            assert!(inst.getattr("b").is_err());
            // 流未消耗
            assert_eq!(stream.tell(), 0);
            // 实例 __dict__ 应为空
            let d = inst.getattr("__dict__").unwrap();
            let d = d.downcast::<PyDict>().unwrap();
            assert_eq!(d.len(), 0);
        });
    }

    #[test]
    fn build_stop_if_always_stops_subsequent_fields() {
        // build 方向：StopIf(Always) 停止后续字段写入
        // StopIf 作为 RO 字段，不从实例 getattr 'stop'
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                stop_field(py, "stop", stop_if_always_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            // 对象只有 a 和 b 属性（不需要 stop——StopIf 是 RO 字段）
            let obj = py
                .eval_bound("type('O', (), {'a': 1, 'b': 2})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build should succeed");
            // 只应写入 a（b 被 StopIf 跳过）
            assert_eq!(stream.as_bytes(), &[1]);
        });
    }

    #[test]
    fn build_stop_if_never_does_not_stop() {
        // build 方向：StopIf(Never) 不停止，后续字段正常 build
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                stop_field(py, "stop", stop_if_never_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let obj = py
                .eval_bound("type('O', (), {'a': 1, 'b': 2})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            assert_eq!(stream.as_bytes(), &[1, 2]);
        });
    }

    #[test]
    fn parse_round_trip_with_stop_if_never() {
        // round-trip：StopIf(Never) 不影响数据保存
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                stop_field(py, "stop", stop_if_never_node(), ValueKind::Control),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);

            // build
            let obj = py
                .eval_bound("type('O', (), {'a': 0xAA, 'b': 0xBB})()", None, None)
                .expect("obj");
            let mut stream = BuildStream::new();
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            node.build(py, &obj, &mut stream, &mut ctx, &mut path)
                .expect("build");
            let bytes = stream.into_bytes();
            assert_eq!(bytes, &[0xAA, 0xBB]);

            // parse 回来
            let mut pstream = ParseStream::new(&bytes);
            let mut pctx = Context::placeholder(py);
            let mut ppath = Path::new();
            let result = node
                .parse(py, &mut pstream, &mut pctx, &mut ppath)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0xAA);
            assert_eq!(b, 0xBB);
        });
    }

    #[test]
    fn parse_other_errors_still_propagate() {
        // 非 StopField 错误仍应正常向上传播（不被 StopField 捕获分支吞掉）
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                // 第二字段需要 4 字节但只有 1 字节 → Stream 错误
                rw_field(
                    py,
                    "b",
                    Node::FormatField(FormatFieldNode::new(PythonFormat::UnsignedInt32Big)),
                    instance_kind(),
                ),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0x10]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("should fail with Stream error");
            // 必须是 Stream 错误，不是被吞掉
            match err {
                ConstructError::Stream { .. } => {}
                other => panic!("expected Stream error, got {:?}", other),
            }
        });
    }

    // ======================================================================
    // FieldName cached_hash + GenericGetDict / KnownHash 路径
    // ======================================================================

    #[test]
    fn fieldname_cached_hash_is_correct() {
        // FieldName::new 缓存的 hash 应等于 Python PyObject_Hash 的返回值。
        with_py(|py| {
            let name = FieldName::new(py, "my_field");
            // 直接调 PyObject_Hash 重新计算（独立验证）。
            let expected = unsafe { pyo3::ffi::PyObject_Hash(name.py_name().as_ptr()) };
            assert_ne!(expected, -1, "PyObject_Hash should not fail");
            assert_eq!(
                name.cached_hash(),
                expected,
                "cached_hash should equal fresh hash"
            );
        });
    }

    #[test]
    fn fieldname_cached_hash_stable_across_instances() {
        // 同名 FieldName 的 cached_hash 应相同（interned string 共享 hash）。
        with_py(|py| {
            let a = FieldName::new(py, "alpha");
            let b = FieldName::new(py, "alpha");
            assert_eq!(a.cached_hash(), b.cached_hash());
        });
    }

    #[test]
    fn fieldname_cached_hash_distinct_for_distinct_names() {
        with_py(|py| {
            let a = FieldName::new(py, "alpha");
            let b = FieldName::new(py, "beta");
            assert_ne!(a.cached_hash(), b.cached_hash());
        });
    }

    #[test]
    fn fieldname_cached_hash_unicode_works() {
        // Unicode 字段名（含中日韩字符 + emoji）也能正确计算 hash。
        with_py(|py| {
            let name = FieldName::new(py, "字段αβγ✨");
            let expected = unsafe { pyo3::ffi::PyObject_Hash(name.py_name().as_ptr()) };
            assert_ne!(expected, -1, "Unicode hash should not fail");
            assert_eq!(name.cached_hash(), expected);
        });
    }

    /// KnownHash 写入路径验证：parse 后实例 dict 中的 (key, value) 通过
    /// Python attribute access 正常读取（写入正确性）。
    #[test]
    fn parse_o1b_knownhash_writes_dict_correctly_no_expr_path() {
        with_py(|py| {
            let fields = vec![
                rw_field(py, "x", u8_node(), instance_kind()),
                rw_field(py, "y", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0xAA, 0xBB]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let x: i64 = inst.getattr("x").unwrap().extract().unwrap();
            let y: i64 = inst.getattr("y").unwrap().extract().unwrap();
            assert_eq!(x, 0xAA);
            assert_eq!(y, 0xBB);
        });
    }

    /// KnownHash 写入路径验证：uses_expr 路径（set_field_at_knownhash）。
    #[test]
    fn parse_o1b_knownhash_writes_dict_correctly_expr_path() {
        with_py(|py| {
            let fields = vec![
                rw_field(py, "a", u8_node(), instance_kind()),
                rw_field(py, "b", u8_node(), instance_kind()),
            ];
            let node = StructNode::new(py, fields, mock_cls(py), false, true);
            let mut stream = ParseStream::new(&[0x11, 0x22]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            let a: i64 = inst.getattr("a").unwrap().extract().unwrap();
            let b: i64 = inst.getattr("b").unwrap().extract().unwrap();
            assert_eq!(a, 0x11);
            assert_eq!(b, 0x22);
        });
    }

    /// GenericGetDict 路径验证：parse 后通过 getattr("__dict__") 得到的 dict
    /// 与 GenericGetDict 路径返回的是同一对象（identity）。
    #[test]
    fn parse_o1a_generic_getdict_dict_is_instance_dict() {
        with_py(|py| {
            let fields = vec![rw_field(py, "x", u8_node(), instance_kind())];
            let node = StructNode::new(py, fields, mock_cls(py), false, false);
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let result = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect("parse");
            let inst = result.bind(py);
            // 验证 x 字段已写入
            let x: i64 = inst.getattr("x").unwrap().extract().unwrap();
            assert_eq!(x, 0x42);
            // 验证 dict 是 instance 的 __dict__（identity 比较）
            let dict_via_getattr = inst.getattr("__dict__").unwrap();
            let dict_via_ggd = crate::instance::dict_via_generic_getdict(py, inst).expect("ggd");
            assert!(
                dict_via_ggd.as_ptr() == dict_via_getattr.as_ptr(),
                "GenericGetDict and getattr should return the same dict object"
            );
        });
    }

    /// GenericGetDict + KnownHash 联合验证：slots class 仍走 fallback getattr 路径并返回明确错误。
    #[test]
    fn parse_o1a_slots_class_falls_back_to_getattr_error() {
        with_py(|py| {
            let code = "class WithSlots:\n    __slots__ = ('x',)\n";
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(code, Some(&globals), None).expect("define");
            let cls = globals
                .get_item("WithSlots")
                .expect("get_item ok")
                .expect("class exists")
                .extract::<Py<PyType>>()
                .expect("extract");
            let fields = vec![rw_field(py, "x", u8_node(), instance_kind())];
            let node = StructNode::new(py, fields, cls, false, false);
            let mut stream = ParseStream::new(&[0x42]);
            let mut ctx = Context::placeholder(py);
            let mut path = Path::new();
            let err = node
                .parse(py, &mut stream, &mut ctx, &mut path)
                .expect_err("slots class should fail");
            match err {
                // 经 L7 边界：slots 类的 AttributeError 是用户协议普通异常 → User
                // （Generic 包装，带 __cause__/call_site=attribute_read）。
                ConstructError::User { error, .. }
                    if matches!(*error, ConstructError::Generic { .. }) =>
                {
                    let message = error.message().unwrap_or("");
                    assert!(
                        message.contains("__dict__") || message.contains("slots"),
                        "error should mention __dict__/slots: {}",
                        message
                    );
                }
                other => panic!(
                    "expected User(Generic) error for slots class, got {:?}",
                    other
                ),
            }
        });
    }
}
