//! 层/职责：L4b 构造器规格注册表（BL-07a 基础设施）——`ConstructorSpec`/`ConstructorId`
//! 纯数据叶子模块。
//!
//! 唯一事实源：参数名 / 槽位名 / 站点只在 Rust 一处声明；Python 描述符类只携带常量
//! `__constructor_id__`，经 `constructor_spec(id)` 读取派生视图。BL-07a 只定义与暴露，
//! **不改**编译分派（`compile/mod.rs` 仍走旧 match）、不改 `{param: ops}` 程序格式（BL-08）。

/// 构造器 ID：`"<family>.<snake_name>"`。不是公开 ABI；发布后改名/复用须走兼容评审。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConstructorId(pub &'static str);

impl ConstructorId {
    #[inline]
    pub fn as_str(&self) -> &'static str {
        self.0
    }

    /// `"<family>."` 前缀是否与 `family` 一致（`init_check` 第 5 项）。
    pub fn family_prefix_ok(&self, family: Family) -> bool {
        self.0
            .split_once('.')
            .map(|(p, _)| p == family.prefix())
            .unwrap_or(false)
    }
}

/// 构造器族（与 `ConstructorId` 前缀一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Primitive,
    Strings,
    Arrays,
    Streams,
    Wrappers,
    Lookup,
    Conditional,
    Adapter,
    Struct,
    ReadOnly,
}

impl Family {
    /// ID 前缀（小写 snake）。
    pub const fn prefix(self) -> &'static str {
        match self {
            Family::Primitive => "primitive",
            Family::Strings => "strings",
            Family::Arrays => "arrays",
            Family::Streams => "streams",
            Family::Wrappers => "wrappers",
            Family::Lookup => "lookup",
            Family::Conditional => "conditional",
            Family::Adapter => "adapter",
            Family::Struct => "struct",
            Family::ReadOnly => "readonly",
        }
    }
}

/// 参数形态。
///
/// - `Static`：静态参数（留在描述符实例属性，builder 直接读；L3 归一化后传入）。
/// - `StaticOrExprSite { int_literal_is_expr }`：同一参数既可为静态常量也可为表达式站点。
///   **bool 永远是静态**；仅 `type(v) is int` 的精确 int 才算整数常量：
///   `int_literal_is_expr = false` → 精确 int 常量为静态（Bytes.length / Array.count …）；
///   `int_literal_is_expr = true` → 精确 int 也编为单条 Const 程序进站点（func/value/start/end/cond）。
/// - `Child`：子构造器槽位（对应 [`ChildSlotSpec`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Static,
    StaticOrExprSite { int_literal_is_expr: bool },
    Child,
}

/// 参数规格。`required = false` 表示可选/有默认（默认值由 Python 门面写入实例属性，Rust 不复制）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamKind,
    pub required: bool,
}

/// 站点期望类型 == BL-08 `SiteType`（同一枚举）：Int / Bool / Bytes / Object / Any；
/// BL-07 声明，BL-08 填实并校验（不参与 BL-07 编译校验）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprTypeRef {
    Int,
    Bool,
    Bytes,
    /// 任意 Python 对象（如 Const 值 / 原始字段值）。
    Object,
    Any,
}

impl ExprTypeRef {
    pub const fn as_str(self) -> &'static str {
        match self {
            ExprTypeRef::Int => "int",
            ExprTypeRef::Bool => "bool",
            ExprTypeRef::Bytes => "bytes",
            ExprTypeRef::Object => "object",
            ExprTypeRef::Any => "any",
        }
    }
}

/// 表达式站点元数据（`site_id` 在 spec 内唯一；程序仍按 `{param: ops}` 传递，BL-08 改为按站点键控）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExprSiteSpec {
    pub site_id: &'static str,
    pub param: &'static str,
    pub expected_type: ExprTypeRef,
}

/// 子槽位形状。`ListOfPairs`：`Switch.cases: [(key, subcon)]` 取第二项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildShape {
    Single,
    List,
    ListOfPairs,
}

impl ChildShape {
    pub const fn as_str(self) -> &'static str {
        match self {
            ChildShape::Single => "single",
            ChildShape::List => "list",
            ChildShape::ListOfPairs => "list_of_pairs",
        }
    }
}

/// 子构造器槽位（描述符属性名 + 形状）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildSlotSpec {
    pub attr: &'static str,
    pub shape: ChildShape,
}

/// 循环虚拟槽位（BL-07 v4）：循环构造器在每轮迭代绑定的只读虚拟槽，不是用户字段参数。
/// BL-07 只声明；BL-08 消费为 `GetLoop` 操作数与 RAII 绑定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopSlot {
    /// `Index()`：当前迭代下标。
    Index,
    /// `Element()`：当前元素（RepeatUntil）。
    Element,
}

impl LoopSlot {
    pub const fn as_str(self) -> &'static str {
        match self {
            LoopSlot::Index => "index",
            LoopSlot::Element => "element",
        }
    }
}

/// 构造器规格（纯数据；值策略不在此声明——唯一声明是 builder 返回的 `BuiltNode.meta.value`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConstructorSpec {
    pub id: ConstructorId,
    pub family: Family,
    pub params: &'static [ParamSpec],
    pub expr_sites: &'static [ExprSiteSpec],
    pub children: &'static [ChildSlotSpec],
    /// 循环虚拟槽位：通常为空；仅 `Family::Arrays` 允许非空（RepeatUntil = `[Index, Element]`），
    /// 且必须至少有一个 `ExprSiteSpec`（循环终止/条件站点）。
    pub loop_slots: &'static [LoopSlot],
}
