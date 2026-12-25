//! 层/职责：L4b 构造器注册表——静态只读注册表、`init_check`、测试 overlay。
//!
//! 生产路径无 mutable registry：`lookup(id)` 在排序静态切片上二分；`RegistryOverlay` 仅供
//! 测试（`lookup_with` / `all_with`），`current_overlay()` 默认 `None`（AC-DESC-11）。

use std::collections::HashMap;

use super::spec::{
    ChildShape, ChildSlotSpec, ConstructorId, ConstructorSpec, ExprSiteSpec, ExprTypeRef, Family,
    LoopSlot, ParamKind, ParamSpec,
};
use super::{BuiltNode, Compiler, DescriptorInput};
use crate::error::ConstructError;

/// 族 builder：从描述符输入构造节点 + 元数据。
pub type BuilderFn = for<'a, 'b> fn(
    &mut Compiler<'a>,
    &DescriptorInput<'a, 'b>,
) -> Result<BuiltNode, ConstructError>;

/// 注册表条目：规格 + builder。
pub struct ConstructorEntry {
    pub spec: ConstructorSpec,
    /// 族 builder。**生产条目必须为 `Some`**（`init_check` 强制）；
    /// `None` 仅允许出现在测试 overlay 的占位条目中。
    pub builder: Option<BuilderFn>,
}

const fn entry(
    id: &'static str,
    family: Family,
    params: &'static [ParamSpec],
    expr_sites: &'static [ExprSiteSpec],
    children: &'static [ChildSlotSpec],
    builder: BuilderFn,
) -> ConstructorEntry {
    entry_with_loop(id, family, params, expr_sites, children, &[], builder)
}

/// 带 `loop_slots` 的条目构造（生产可用；仅 Arrays 族可非空，见 RepeatUntil 的
/// `[LoopSlot::Index, LoopSlot::Element]`）。
const fn entry_with_loop(
    id: &'static str,
    family: Family,
    params: &'static [ParamSpec],
    expr_sites: &'static [ExprSiteSpec],
    children: &'static [ChildSlotSpec],
    loop_slots: &'static [LoopSlot],
    builder: BuilderFn,
) -> ConstructorEntry {
    ConstructorEntry {
        spec: ConstructorSpec {
            id: ConstructorId(id),
            family,
            params,
            expr_sites,
            children,
            loop_slots,
        },
        builder: Some(builder),
    }
}

// ---------------------------------------------------------------------------
// 已声明条目（按 ID 字典序排列供二分）
// ---------------------------------------------------------------------------

/// `primitive.format_field`：无表达式参数；`format` 为 pyclass 字段（静态）。
const FORMAT_FIELD: ConstructorEntry = entry(
    "primitive.format_field",
    Family::Primitive,
    &[ParamSpec {
        name: "format",
        kind: ParamKind::Static,
        required: true,
    }],
    &[],
    &[],
    super::family_c1::build_format_field,
);

/// `primitive.bytes`：`length` 静态或站点（精确 int 常量保持静态，`int_literal_is_expr=false`）。
const BYTES: ConstructorEntry = entry(
    "primitive.bytes",
    Family::Primitive,
    &[ParamSpec {
        name: "length",
        kind: ParamKind::StaticOrExprSite {
            int_literal_is_expr: false,
        },
        required: true,
    }],
    &[ExprSiteSpec {
        site_id: "length",
        param: "length",
        expected_type: ExprTypeRef::Int,
    }],
    &[],
    super::family_c1::build_bytes,
);

/// `arrays.array`：`count` 站点 + `subcon` 子槽位（Single）+ `discard` 静态可选。
const ARRAY: ConstructorEntry = entry(
    "arrays.array",
    Family::Arrays,
    &[
        ParamSpec {
            name: "count",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "discard",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[ExprSiteSpec {
        site_id: "count",
        param: "count",
        expected_type: ExprTypeRef::Int,
    }],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c2::build_array,
);

const fn no_params(id: &'static str, family: Family, builder: BuilderFn) -> ConstructorEntry {
    entry(id, family, &[], &[], &[], builder)
}

// ---------------------------------------------------------------------------
// primitive 其余族
// ---------------------------------------------------------------------------

/// `primitive.bits_integer`：`length` 仅常量（表达式 → Compilation，旧文本）；`signed`/`swapped` 静态。
const BITS_INTEGER: ConstructorEntry = entry(
    "primitive.bits_integer",
    Family::Primitive,
    &[
        ParamSpec {
            name: "length",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "signed",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "swapped",
            kind: ParamKind::Static,
            required: true,
        },
    ],
    &[],
    &[],
    super::family_c1::build_bits_integer,
);

/// `primitive.bytes_integer`：pyclass 字段 length / signed / swapped（全静态）。
const BYTES_INTEGER: ConstructorEntry = entry(
    "primitive.bytes_integer",
    Family::Primitive,
    &[
        ParamSpec {
            name: "length",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "signed",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "swapped",
            kind: ParamKind::Static,
            required: true,
        },
    ],
    &[],
    &[],
    super::family_c1::build_bytes_integer,
);

/// `primitive.greedy_bytes`：无参数。
const GREEDY_BYTES: ConstructorEntry = no_params(
    "primitive.greedy_bytes",
    Family::Primitive,
    super::family_c1::build_greedy_bytes,
);

/// `primitive.varint`：无参数。
const VARINT: ConstructorEntry = no_params(
    "primitive.varint",
    Family::Primitive,
    super::family_c1::build_varint,
);

/// `primitive.zigzag`：无参数。
const ZIGZAG: ConstructorEntry = no_params(
    "primitive.zigzag",
    Family::Primitive,
    super::family_c1::build_zigzag,
);

// ---------------------------------------------------------------------------
// strings 族
// ---------------------------------------------------------------------------

const STR_ENCODING: ParamSpec = ParamSpec {
    name: "encoding",
    kind: ParamKind::Static,
    required: true,
};

/// `strings.cstring`：encoding（必填）/ term / include / consume / require（静态可选）。
const CSTRING: ConstructorEntry = entry(
    "strings.cstring",
    Family::Strings,
    &[
        STR_ENCODING,
        ParamSpec {
            name: "term",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "include",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "consume",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "require",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[],
    super::family_c1::build_cstring,
);

/// `strings.greedy_string`：encoding。
const GREEDY_STRING: ConstructorEntry = entry(
    "strings.greedy_string",
    Family::Strings,
    &[STR_ENCODING],
    &[],
    &[],
    super::family_c1::build_greedy_string,
);

/// `strings.null_stripped`：subcon 子槽位 + pad（静态可选）。
const NULL_STRIPPED: ConstructorEntry = entry(
    "strings.null_stripped",
    Family::Strings,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "pad",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c1::build_null_stripped,
);

/// `strings.null_terminated`：subcon 子槽位 + term / include / consume / require（静态可选）。
const NULL_TERMINATED: ConstructorEntry = entry(
    "strings.null_terminated",
    Family::Strings,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "term",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "include",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "consume",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "require",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c1::build_null_terminated,
);

/// `strings.padded_string`：`length` 静态或站点（精确 int 常量静态）+ encoding。
const PADDED_STRING: ConstructorEntry = entry(
    "strings.padded_string",
    Family::Strings,
    &[
        ParamSpec {
            name: "length",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        STR_ENCODING,
    ],
    &[ExprSiteSpec {
        site_id: "length",
        param: "length",
        expected_type: ExprTypeRef::Int,
    }],
    &[],
    super::family_c1::build_padded_string,
);

/// `strings.pascal_string`：`lengthfield` 子槽位 + encoding。
const PASCAL_STRING: ConstructorEntry = entry(
    "strings.pascal_string",
    Family::Strings,
    &[
        ParamSpec {
            name: "lengthfield",
            kind: ParamKind::Child,
            required: true,
        },
        STR_ENCODING,
    ],
    &[],
    &[ChildSlotSpec {
        attr: "lengthfield",
        shape: ChildShape::Single,
    }],
    super::family_c1::build_pascal_string,
);

// ---------------------------------------------------------------------------
// arrays 其余族
// ---------------------------------------------------------------------------

/// `arrays.element`：无参数。
const ELEMENT: ConstructorEntry = no_params(
    "arrays.element",
    Family::Arrays,
    super::family_c2::build_element,
);

/// `arrays.greedy_range`：subcon 子槽位 + discard（静态可选）。
const GREEDY_RANGE: ConstructorEntry = entry(
    "arrays.greedy_range",
    Family::Arrays,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "discard",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c2::build_greedy_range,
);

/// `arrays.index`：无参数（循环虚拟槽位由宿主 RepeatUntil 声明）。
const INDEX: ConstructorEntry = no_params(
    "arrays.index",
    Family::Arrays,
    super::family_c2::build_index,
);

/// `arrays.prefixed_array`：countfield + subcon 双子槽位。
const PREFIXED_ARRAY: ConstructorEntry = entry(
    "arrays.prefixed_array",
    Family::Arrays,
    &[
        ParamSpec {
            name: "countfield",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
    ],
    &[],
    &[
        ChildSlotSpec {
            attr: "countfield",
            shape: ChildShape::Single,
        },
        ChildSlotSpec {
            attr: "subcon",
            shape: ChildShape::Single,
        },
    ],
    super::family_c2::build_prefixed_array,
);

/// `arrays.repeat_until`：subcon 子槽位 + terminator 站点（精确 int 也编为 Const 程序）+ discard；
/// `loop_slots = [Index, Element]`（仅声明，循环语义消费）。
const REPEAT_UNTIL: ConstructorEntry = entry_with_loop(
    "arrays.repeat_until",
    Family::Arrays,
    &[
        ParamSpec {
            name: "terminator",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "discard",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[ExprSiteSpec {
        site_id: "terminator",
        param: "terminator",
        expected_type: ExprTypeRef::Bool,
    }],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    &[LoopSlot::Index, LoopSlot::Element],
    super::family_c2::build_repeat_until,
);

/// `arrays.stop_if`：condfunc（bool 常量静态；否则站点 cond，精确 int 也编为 Const 程序）。
const STOP_IF: ConstructorEntry = entry(
    "arrays.stop_if",
    Family::Arrays,
    &[ParamSpec {
        name: "condfunc",
        kind: ParamKind::StaticOrExprSite {
            int_literal_is_expr: true,
        },
        required: true,
    }],
    &[ExprSiteSpec {
        site_id: "cond",
        param: "condfunc",
        expected_type: ExprTypeRef::Bool,
    }],
    &[],
    super::family_c2::build_stop_if,
);

// ---------------------------------------------------------------------------
// streams 族
// ---------------------------------------------------------------------------

/// `streams.pointer`：offset（静态或站点）+ relativeOffset + subcon 子槽位 + stream（静态，须 None）。
const POINTER: ConstructorEntry = entry(
    "streams.pointer",
    Family::Streams,
    &[
        ParamSpec {
            name: "offset",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "relativeOffset",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "stream",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[ExprSiteSpec {
        site_id: "offset",
        param: "offset",
        expected_type: ExprTypeRef::Int,
    }],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c2::build_pointer,
);

/// `streams.prefixed`：lengthfield + subcon 双子槽位 + includelength（静态可选）。
const PREFIXED: ConstructorEntry = entry(
    "streams.prefixed",
    Family::Streams,
    &[
        ParamSpec {
            name: "lengthfield",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "includelength",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[
        ChildSlotSpec {
            attr: "lengthfield",
            shape: ChildShape::Single,
        },
        ChildSlotSpec {
            attr: "subcon",
            shape: ChildShape::Single,
        },
    ],
    super::family_c2::build_prefixed,
);

/// `streams.seek`：at（静态或站点）+ whence（静态）。
const SEEK: ConstructorEntry = entry(
    "streams.seek",
    Family::Streams,
    &[
        ParamSpec {
            name: "at",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        ParamSpec {
            name: "whence",
            kind: ParamKind::Static,
            required: true,
        },
    ],
    &[ExprSiteSpec {
        site_id: "at",
        param: "at",
        expected_type: ExprTypeRef::Int,
    }],
    &[],
    super::family_c2::build_seek,
);

// ---------------------------------------------------------------------------
// wrappers 族
// ---------------------------------------------------------------------------

const SUBCON_CHILD: ParamSpec = ParamSpec {
    name: "subcon",
    kind: ParamKind::Child,
    required: true,
};
const SUBCON_SLOT: ChildSlotSpec = ChildSlotSpec {
    attr: "subcon",
    shape: ChildShape::Single,
};
const fn only_subcon(id: &'static str, builder: BuilderFn) -> ConstructorEntry {
    entry(
        id,
        Family::Wrappers,
        &[SUBCON_CHILD],
        &[],
        &[SUBCON_SLOT],
        builder,
    )
}

const BITWISE: ConstructorEntry = only_subcon("wrappers.bitwise", super::family_c3::build_bitwise);
const BITS_SWAPPED: ConstructorEntry = only_subcon(
    "wrappers.bits_swapped",
    super::family_c3::build_bits_swapped,
);
const BYTE_SWAPPED: ConstructorEntry = only_subcon(
    "wrappers.byte_swapped",
    super::family_c3::build_byte_swapped,
);
const BYTEWISE: ConstructorEntry =
    only_subcon("wrappers.bytewise", super::family_c3::build_bytewise);

/// `wrappers.hex` / `wrappers.hex_dump`：显示包装器。
const HEX: ConstructorEntry = only_subcon("wrappers.hex", super::family_c3::build_hex);
const HEX_DUMP: ConstructorEntry =
    only_subcon("wrappers.hex_dump", super::family_c3::build_hex_dump);

/// `wrappers.aligned`：modulus（静态或站点）+ subcon + pattern。
const ALIGNED: ConstructorEntry = entry(
    "wrappers.aligned",
    Family::Wrappers,
    &[
        ParamSpec {
            name: "modulus",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        SUBCON_CHILD,
        ParamSpec {
            name: "pattern",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[ExprSiteSpec {
        site_id: "modulus",
        param: "modulus",
        expected_type: ExprTypeRef::Int,
    }],
    &[SUBCON_SLOT],
    super::family_c3::build_aligned,
);

/// `wrappers.padding`：length 静态必填（表达式 length → Compilation，旧文本）；pattern 静态可选
///（Python 侧默认 `b"\x00"` → 0，实例总带属性）。
const PADDING: ConstructorEntry = entry(
    "wrappers.padding",
    Family::Wrappers,
    &[
        ParamSpec {
            name: "length",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "pattern",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[],
    super::family_c3::build_padding,
);

/// `wrappers.pass`：无参数。
const PASS: ConstructorEntry = no_params(
    "wrappers.pass",
    Family::Wrappers,
    super::family_c3::build_pass,
);

/// `wrappers.peek`：subcon。
const PEEK: ConstructorEntry = only_subcon("wrappers.peek", super::family_c3::build_peek);

/// `wrappers.process_rotate_left`：subcon + amount / group（int 常量静态：Python 侧不产出站点程序，
/// Rust builder 自行包 Const 程序；非 int → 站点，故 `int_literal_is_expr: false`）。
const PROCESS_ROTATE_LEFT: ConstructorEntry = entry(
    "wrappers.process_rotate_left",
    Family::Wrappers,
    &[
        ParamSpec {
            name: "amount",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        ParamSpec {
            name: "group",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        SUBCON_CHILD,
    ],
    &[
        ExprSiteSpec {
            site_id: "amount",
            param: "amount",
            expected_type: ExprTypeRef::Int,
        },
        ExprSiteSpec {
            site_id: "group",
            param: "group",
            expected_type: ExprTypeRef::Int,
        },
    ],
    &[SUBCON_SLOT],
    super::family_c3::build_process_rotate_left,
);

/// `wrappers.process_xor`：padfunc（int / bytes 静态或站点 `pad`）+ subcon。
const PROCESS_XOR: ConstructorEntry = entry(
    "wrappers.process_xor",
    Family::Wrappers,
    &[
        ParamSpec {
            name: "padfunc",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        SUBCON_CHILD,
    ],
    &[ExprSiteSpec {
        site_id: "pad",
        param: "padfunc",
        expected_type: ExprTypeRef::Any,
    }],
    &[SUBCON_SLOT],
    super::family_c3::build_process_xor,
);

/// `wrappers.raw_copy`：subcon。
const RAW_COPY: ConstructorEntry =
    only_subcon("wrappers.raw_copy", super::family_c3::build_raw_copy);

/// `wrappers.rebuild`：subcon + func 站点。
const REBUILD: ConstructorEntry = entry(
    "wrappers.rebuild",
    Family::Wrappers,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "func",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: true,
        },
    ],
    &[ExprSiteSpec {
        site_id: "func",
        param: "func",
        expected_type: ExprTypeRef::Any,
    }],
    &[SUBCON_SLOT],
    super::family_c3::build_rebuild,
);

/// `wrappers.subconstruct`：subcon。
const SUBCONSTRUCT: ConstructorEntry = only_subcon(
    "wrappers.subconstruct",
    super::family_c3::build_subconstruct,
);

// ---------------------------------------------------------------------------
// adapter / conditional / lookup / struct / readonly 族
// ---------------------------------------------------------------------------

/// `adapter.callback`：subcon 子槽位；`_decode` / `_encode` 为类方法（非参数）。
const ADAPTER: ConstructorEntry = entry(
    "adapter.callback",
    Family::Adapter,
    &[ParamSpec {
        name: "subcon",
        kind: ParamKind::Child,
        required: true,
    }],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_adapter,
);

/// `conditional.focused_seq`：parsebuildfrom（int 静态）+ subcons（列表子槽位）。
const FOCUSED_SEQ: ConstructorEntry = entry(
    "conditional.focused_seq",
    Family::Conditional,
    &[
        ParamSpec {
            name: "parsebuildfrom",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "subcons",
            kind: ParamKind::Child,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcons",
        shape: ChildShape::List,
    }],
    super::family_c4::build_focused_seq,
);

/// `conditional.if_then_else`：condfunc（bool 静态；否则站点 `cond`，非 bool int 也编程序）+ 两分支子槽位。
const IF_THEN_ELSE: ConstructorEntry = entry(
    "conditional.if_then_else",
    Family::Conditional,
    &[
        ParamSpec {
            name: "condfunc",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: true,
        },
        ParamSpec {
            name: "thensubcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "elsesubcon",
            kind: ParamKind::Child,
            required: true,
        },
    ],
    &[ExprSiteSpec {
        site_id: "cond",
        param: "condfunc",
        expected_type: ExprTypeRef::Bool,
    }],
    &[
        ChildSlotSpec {
            attr: "thensubcon",
            shape: ChildShape::Single,
        },
        ChildSlotSpec {
            attr: "elsesubcon",
            shape: ChildShape::Single,
        },
    ],
    super::family_c4::build_if_then_else,
);

/// `conditional.select`：subcons（列表子槽位）。
const SELECT: ConstructorEntry = entry(
    "conditional.select",
    Family::Conditional,
    &[ParamSpec {
        name: "subcons",
        kind: ParamKind::Child,
        required: true,
    }],
    &[],
    &[ChildSlotSpec {
        attr: "subcons",
        shape: ChildShape::List,
    }],
    super::family_c4::build_select,
);

/// `conditional.switch`：keyfunc（bool/int 静态；FieldRef/ExprRef → 站点 `key`）+ cases（`{key: subcon}`
/// 子槽位对列表）与 default（子槽位；Python 缺省 `None` → 旧 `build_switch_node` 落 Pass，故 required=false）。
const SWITCH: ConstructorEntry = entry(
    "conditional.switch",
    Family::Conditional,
    &[
        ParamSpec {
            name: "keyfunc",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        },
        ParamSpec {
            name: "cases",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "default",
            kind: ParamKind::Child,
            required: false,
        },
    ],
    &[ExprSiteSpec {
        site_id: "key",
        param: "keyfunc",
        expected_type: ExprTypeRef::Any,
    }],
    &[
        ChildSlotSpec {
            attr: "cases",
            shape: ChildShape::ListOfPairs,
        },
        ChildSlotSpec {
            attr: "default",
            shape: ChildShape::Single,
        }, // None → Pass（旧 build_switch_node）
    ],
    super::family_c4::build_switch,
);

/// `lookup.enum` / `lookup.flags_enum` / `lookup.mapping`：subcon + decmapping / encmapping（+ flags）。
/// FlagsEnum 的 `encmapping` 由 `flags` 派生（`dict(flags)`，非构造参数）→ required=false。
const ENUM: ConstructorEntry = entry(
    "lookup.enum",
    Family::Lookup,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "decmapping",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "encmapping",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_enum,
);

const FLAGS_ENUM: ConstructorEntry = entry(
    "lookup.flags_enum",
    Family::Lookup,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "flags",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "encmapping",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_flags_enum,
);

const MAPPING: ConstructorEntry = entry(
    "lookup.mapping",
    Family::Lookup,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "decmapping",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "encmapping",
            kind: ParamKind::Static,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_mapping,
);

/// `lookup.none_of` / `lookup.one_of`：subcon + invalids / valids（静态）。
const NONE_OF: ConstructorEntry = entry(
    "lookup.none_of",
    Family::Lookup,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "invalids",
            kind: ParamKind::Static,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_none_of,
);

const ONE_OF: ConstructorEntry = entry(
    "lookup.one_of",
    Family::Lookup,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "valids",
            kind: ParamKind::Static,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_one_of,
);

/// `struct.named_tuple`：tuplename / tuplefields（静态）+ subcon。
const NAMED_TUPLE: ConstructorEntry = entry(
    "struct.named_tuple",
    Family::Struct,
    &[
        ParamSpec {
            name: "tuplename",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "tuplefields",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_named_tuple,
);

/// `struct.sequence` / `struct.union`：subcons（列表子槽位；union 另有 parsefrom int 静态）。
const SEQUENCE: ConstructorEntry = entry(
    "struct.sequence",
    Family::Struct,
    &[ParamSpec {
        name: "subcons",
        kind: ParamKind::Child,
        required: true,
    }],
    &[],
    &[ChildSlotSpec {
        attr: "subcons",
        shape: ChildShape::List,
    }],
    super::family_c4::build_sequence,
);

const UNION: ConstructorEntry = entry(
    "struct.union",
    Family::Struct,
    &[
        ParamSpec {
            name: "parsefrom",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "subcons",
            kind: ParamKind::Child,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcons",
        shape: ChildShape::List,
    }],
    super::family_c4::build_union,
);

/// `readonly.check`：func 站点（程序键 `func`；int 常量也编 Const 程序）。
const CHECK: ConstructorEntry = entry(
    "readonly.check",
    Family::ReadOnly,
    &[ParamSpec {
        name: "func",
        kind: ParamKind::StaticOrExprSite {
            int_literal_is_expr: true,
        },
        required: true,
    }],
    &[ExprSiteSpec {
        site_id: "func",
        param: "func",
        expected_type: ExprTypeRef::Any,
    }],
    &[],
    super::family_c4::build_check,
);

/// `readonly.checksum`：checksumfield 子槽位 + hashfunc（静态必填）/ bytesfunc（静态可选；ContextBytes 模式）
/// 以及 start / end（静态可选；
/// 两者皆给时 Python 侧产出 `start`/`end` 程序）。值策略 `Control`。
const CHECKSUM: ConstructorEntry = entry(
    "readonly.checksum",
    Family::ReadOnly,
    &[
        ParamSpec {
            name: "checksumfield",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "hashfunc",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "bytesfunc",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "start",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: false,
        },
        ParamSpec {
            name: "end",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: false,
        },
    ],
    &[
        ExprSiteSpec {
            site_id: "start",
            param: "start",
            expected_type: ExprTypeRef::Int,
        },
        ExprSiteSpec {
            site_id: "end",
            param: "end",
            expected_type: ExprTypeRef::Int,
        },
    ],
    &[ChildSlotSpec {
        attr: "checksumfield",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_checksum,
);

/// `readonly.computed`：expr 站点（程序键 `func`；int 常量也编 Const 程序）。
const COMPUTED: ConstructorEntry = entry(
    "readonly.computed",
    Family::ReadOnly,
    &[ParamSpec {
        name: "expr",
        kind: ParamKind::StaticOrExprSite {
            int_literal_is_expr: true,
        },
        required: true,
    }],
    &[ExprSiteSpec {
        site_id: "func",
        param: "expr",
        expected_type: ExprTypeRef::Any,
    }],
    &[],
    super::family_c4::build_computed,
);

/// `readonly.const`：value（任意对象，静态）+ subcon 子槽位（Python 签名 `Const(value, subcon=None)`：
/// 缺省时 Python 侧按 bytes 长度自动推断 `Bytes(len)`，实例总带属性 → required=false）。
const CONST: ConstructorEntry = entry(
    "readonly.const",
    Family::ReadOnly,
    &[
        ParamSpec {
            name: "value",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: false,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_const,
);

/// `readonly.default`：subcon + value 站点（程序键 `value`；int 常量也编 Const 程序）。
const DEFAULT: ConstructorEntry = entry(
    "readonly.default",
    Family::ReadOnly,
    &[
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
        ParamSpec {
            name: "value",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: true,
        },
    ],
    &[ExprSiteSpec {
        site_id: "value",
        param: "value",
        expected_type: ExprTypeRef::Any,
    }],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_default,
);

/// `readonly.probe`：into（字段名或 None）/ lookahead（静态）；Python 签名 `Probe(into=None, lookahead=None)` → 均可选。
const PROBE: ConstructorEntry = entry(
    "readonly.probe",
    Family::ReadOnly,
    &[
        ParamSpec {
            name: "into",
            kind: ParamKind::Static,
            required: false,
        },
        ParamSpec {
            name: "lookahead",
            kind: ParamKind::Static,
            required: false,
        },
    ],
    &[],
    &[],
    super::family_c4::build_probe,
);

/// `readonly.tell` / `readonly.terminated`：无参数。
const TELL: ConstructorEntry = no_params(
    "readonly.tell",
    Family::ReadOnly,
    super::family_c4::build_tell,
);

const TERMINATED: ConstructorEntry = no_params(
    "readonly.terminated",
    Family::ReadOnly,
    super::family_c4::build_terminated,
);

/// `struct.renamed`：`Renamed(name, subcon)` 局部名包装器（name 静态 + subcon 子槽位）；
/// 仅作为 Union/Sequence/FocusedSeq 成员或字段包装使用，builder 透传 subcon 节点。
const RENAMED: ConstructorEntry = entry(
    "struct.renamed",
    Family::Struct,
    &[
        ParamSpec {
            name: "name",
            kind: ParamKind::Static,
            required: true,
        },
        ParamSpec {
            name: "subcon",
            kind: ParamKind::Child,
            required: true,
        },
    ],
    &[],
    &[ChildSlotSpec {
        attr: "subcon",
        shape: ChildShape::Single,
    }],
    super::family_c4::build_renamed,
);

/// 全量注册表（**必须**按 `ConstructorId.as_str()` 字典序排列，`lookup` 依赖此不变量）。
pub static REGISTRY: &[ConstructorEntry] = &[
    ADAPTER,
    ARRAY,
    ELEMENT,
    GREEDY_RANGE,
    INDEX,
    PREFIXED_ARRAY,
    REPEAT_UNTIL,
    STOP_IF,
    FOCUSED_SEQ,
    IF_THEN_ELSE,
    SELECT,
    SWITCH,
    ENUM,
    FLAGS_ENUM,
    MAPPING,
    NONE_OF,
    ONE_OF,
    BITS_INTEGER,
    BYTES,
    BYTES_INTEGER,
    FORMAT_FIELD,
    GREEDY_BYTES,
    VARINT,
    ZIGZAG,
    CHECK,
    CHECKSUM,
    COMPUTED,
    CONST,
    DEFAULT,
    PROBE,
    TELL,
    TERMINATED,
    POINTER,
    PREFIXED,
    SEEK,
    CSTRING,
    GREEDY_STRING,
    NULL_STRIPPED,
    NULL_TERMINATED,
    PADDED_STRING,
    PASCAL_STRING,
    NAMED_TUPLE,
    RENAMED,
    SEQUENCE,
    UNION,
    ALIGNED,
    BITS_SWAPPED,
    BITWISE,
    BYTE_SWAPPED,
    BYTEWISE,
    HEX,
    HEX_DUMP,
    PADDING,
    PASS,
    PEEK,
    PROCESS_ROTATE_LEFT,
    PROCESS_XOR,
    RAW_COPY,
    REBUILD,
    SUBCONSTRUCT,
];

/// 生产查找：排序切片二分。
pub fn lookup(id: &str) -> Option<&'static ConstructorEntry> {
    REGISTRY
        .binary_search_by(|e| e.spec.id.as_str().cmp(id))
        .ok()
        .map(|i| &REGISTRY[i])
}

/// 生产全量条目。
pub fn all() -> &'static [ConstructorEntry] {
    REGISTRY
}

/// 测试专用 overlay：注入最小构造器（不改生产 `all()`）。
pub type RegistryOverlay = HashMap<&'static str, ConstructorEntry>;

/// 带 overlay 查找（测试/覆盖入口）：先查 overlay，再查生产（`&'static` 协变缩短到 `'r`）。
pub fn lookup_with<'r>(
    overlay: Option<&'r RegistryOverlay>,
    id: &str,
) -> Option<&'r ConstructorEntry> {
    overlay.and_then(|o| o.get(id)).or_else(|| lookup(id))
}

/// 带 overlay 的全量条目（测试）：生产 + overlay 中新增的 ID（同 ID 以 overlay 为准）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn all_with<'r>(overlay: Option<&'r RegistryOverlay>) -> Vec<&'r ConstructorEntry> {
    let mut out: Vec<&'r ConstructorEntry> = REGISTRY.iter().collect();
    if let Some(o) = overlay {
        for (id, e) in o {
            match out.iter_mut().find(|x| x.spec.id.as_str() == *id) {
                Some(slot) => *slot = e,
                None => out.push(e),
            }
        }
    }
    out
}

/// 对任一条目集合做 `init_check`（生产 `all()` 与测试 `all_with(overlay)` 共用）。
pub fn check_entries<'a>(
    entries: impl IntoIterator<Item = &'a ConstructorEntry>,
) -> Result<(), String> {
    let entries: Vec<&ConstructorEntry> = entries.into_iter().collect();
    // 1. ID 唯一。
    let mut ids: Vec<&str> = entries.iter().map(|e| e.spec.id.as_str()).collect();
    ids.sort_unstable();
    if let Some(dup) = ids.windows(2).find(|w| w[0] == w[1]) {
        return Err(format!("duplicate constructor id '{}'", dup[0]));
    }
    for e in &entries {
        let s = &e.spec;
        let id = s.id.as_str();
        // 5. family 前缀。
        if !s.id.family_prefix_ok(s.family) {
            return Err(format!(
                "constructor id '{}' prefix does not match family '{}'",
                id,
                s.family.prefix()
            ));
        }
        // 2. 各自唯一。
        for (what, names) in [
            (
                "params.name",
                s.params.iter().map(|p| p.name).collect::<Vec<_>>(),
            ),
            (
                "expr_sites.site_id",
                s.expr_sites.iter().map(|x| x.site_id).collect::<Vec<_>>(),
            ),
            (
                "children.attr",
                s.children.iter().map(|c| c.attr).collect::<Vec<_>>(),
            ),
        ] {
            let mut sorted = names.clone();
            sorted.sort_unstable();
            if let Some(dup) = sorted.windows(2).find(|w| w[0] == w[1]) {
                return Err(format!(
                    "constructor '{}': duplicate {} '{}'",
                    id, what, dup[0]
                ));
            }
        }
        // 3. 站点↔参数：每个站点必须对应 StaticOrExprSite；Static/Child 不得有站点；反向不强制。
        for site in s.expr_sites {
            match s.params.iter().find(|p| p.name == site.param) {
                None => {
                    return Err(format!(
                        "constructor '{}': expr site '{}' references unknown param '{}'",
                        id, site.site_id, site.param
                    ))
                }
                Some(ParamSpec { kind: ParamKind::StaticOrExprSite { .. }, .. }) => {}
                Some(ParamSpec { kind, .. }) => {
                    return Err(format!(
                        "constructor '{}': expr site '{}' must map to a StaticOrExprSite param, got {:?}",
                        id, site.site_id, kind
                    ))
                }
            }
        }
        // 5b. loop_slots：非空仅 Arrays 族；不重复；须至少一个站点（循环终止/条件）。
        if !s.loop_slots.is_empty() {
            if s.family != Family::Arrays {
                return Err(format!(
                    "constructor '{}': loop_slots only allowed in Family::Arrays",
                    id
                ));
            }
            if s.expr_sites.is_empty() {
                return Err(format!(
                    "constructor '{}': loop_slots require at least one ExprSiteSpec",
                    id
                ));
            }
            let mut slots = s.loop_slots.to_vec();
            slots.sort_by_key(|l| l.as_str());
            if slots.windows(2).any(|w| w[0] == w[1]) {
                return Err(format!("constructor '{}': duplicate loop slot", id));
            }
        }
        // 4. Child ↔ ChildSlotSpec 双向。
        for p in s.params.iter().filter(|p| p.kind == ParamKind::Child) {
            if !s.children.iter().any(|c| c.attr == p.name) {
                return Err(format!(
                    "constructor '{}': child param '{}' has no ChildSlotSpec",
                    id, p.name
                ));
            }
        }
        for c in s.children {
            if !s
                .params
                .iter()
                .any(|p| p.name == c.attr && p.kind == ParamKind::Child)
            {
                return Err(format!(
                    "constructor '{}': child slot '{}' has no Child param",
                    id, c.attr
                ));
            }
        }
    }
    Ok(())
}

/// 注册表一致性检查（模块初始化与 `cargo test` 均调用；失败 → `PyImportError`）。
pub fn init_check() -> Result<(), String> {
    check_entries(REGISTRY.iter())
        // 生产条目 builder 必须为 Some（None 仅允许测试 overlay）。
        .and_then(|_| {
            let missing: Vec<&str> = REGISTRY
                .iter()
                .filter(|e| e.builder.is_none())
                .map(|e| e.spec.id.as_str())
                .collect();
            if missing.is_empty() {
                Ok(())
            } else {
                Err(format!("production entries without builder: {:?}", missing))
            }
        })
        // 6. 排序不变量（lookup 二分依赖）。
        .and_then(|_| {
            let sorted = REGISTRY
                .windows(2)
                .all(|w| w[0].spec.id.as_str() < w[1].spec.id.as_str());
            if sorted {
                Ok(())
            } else {
                Err("REGISTRY must be sorted by ConstructorId".to_string())
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::prelude::*;

    fn spec_with(
        id: &'static str,
        family: Family,
        params: &'static [ParamSpec],
        sites: &'static [ExprSiteSpec],
        children: &'static [ChildSlotSpec],
    ) -> ConstructorEntry {
        spec_with_loop(id, family, params, sites, children, &[])
    }

    fn spec_with_loop(
        id: &'static str,
        family: Family,
        params: &'static [ParamSpec],
        sites: &'static [ExprSiteSpec],
        children: &'static [ChildSlotSpec],
        loop_slots: &'static [LoopSlot],
    ) -> ConstructorEntry {
        ConstructorEntry {
            spec: ConstructorSpec {
                id: ConstructorId(id),
                family,
                params,
                expr_sites: sites,
                children,
                loop_slots,
            },
            builder: None,
        }
    }

    #[test]
    fn init_check_passes_for_production_registry() {
        init_check().expect("production registry must be consistent");
        // 排序不变量与 lookup 二分一致。
        for e in all() {
            assert!(std::ptr::eq(
                lookup(e.spec.id.as_str()).unwrap(),
                e as *const _
            ));
        }
        assert!(lookup("nope.nope").is_none());
    }

    #[test]
    fn pilot_entries_match_declared_specs() {
        let b = lookup("primitive.bytes").unwrap().spec;
        assert_eq!(b.family, Family::Primitive);
        assert_eq!(b.params.len(), 1);
        assert_eq!(
            b.params[0].kind,
            ParamKind::StaticOrExprSite {
                int_literal_is_expr: false
            }
        );
        assert_eq!(b.expr_sites[0].site_id, "length");
        let a = lookup("arrays.array").unwrap().spec;
        assert_eq!(
            a.children,
            &[ChildSlotSpec {
                attr: "subcon",
                shape: ChildShape::Single
            }]
        );
        assert!(a
            .params
            .iter()
            .any(|p| p.name == "discard" && !p.required && p.kind == ParamKind::Static));
        let f = lookup("primitive.format_field").unwrap().spec;
        assert!(f.expr_sites.is_empty() && f.children.is_empty());
    }

    #[test]
    fn negative_cases_are_rejected() {
        let site = &[ExprSiteSpec {
            site_id: "x",
            param: "length",
            expected_type: ExprTypeRef::Int,
        }];
        // Static 参数带站点 → 拒绝。
        let e = [spec_with(
            "primitive.t",
            Family::Primitive,
            &[ParamSpec {
                name: "length",
                kind: ParamKind::Static,
                required: true,
            }],
            site,
            &[],
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("must map to a StaticOrExprSite"));
        // Child 参数带站点 → 拒绝。
        let e = [spec_with(
            "wrappers.t",
            Family::Wrappers,
            &[ParamSpec {
                name: "subcon",
                kind: ParamKind::Child,
                required: true,
            }],
            &[ExprSiteSpec {
                site_id: "x",
                param: "subcon",
                expected_type: ExprTypeRef::Any,
            }],
            &[ChildSlotSpec {
                attr: "subcon",
                shape: ChildShape::Single,
            }],
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("must map to a StaticOrExprSite"));
        // StaticOrExprSite{false}/{true} 带站点 → 接受（bytes.length / arrays.array.count）。
        const P_FALSE: &[ParamSpec] = &[ParamSpec {
            name: "length",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: false,
            },
            required: true,
        }];
        const P_TRUE: &[ParamSpec] = &[ParamSpec {
            name: "length",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: true,
        }];
        for p in [P_FALSE, P_TRUE] {
            let e = [spec_with("primitive.t", Family::Primitive, p, site, &[])];
            check_entries(e.iter()).expect("site on StaticOrExprSite accepted");
        }
        // 站点引用未知参数 → 拒绝。
        let e = [spec_with("primitive.t", Family::Primitive, &[], site, &[])];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("unknown param"));
        // site_id / param / attr 重名 → 拒绝。
        let e = [spec_with(
            "primitive.t",
            Family::Primitive,
            &[
                ParamSpec {
                    name: "a",
                    kind: ParamKind::Static,
                    required: true,
                },
                ParamSpec {
                    name: "a",
                    kind: ParamKind::Static,
                    required: true,
                },
            ],
            &[],
            &[],
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("duplicate params.name"));
        let e = [spec_with(
            "arrays.t",
            Family::Arrays,
            &[ParamSpec {
                name: "p",
                kind: ParamKind::StaticOrExprSite {
                    int_literal_is_expr: false,
                },
                required: true,
            }],
            &[
                ExprSiteSpec {
                    site_id: "s",
                    param: "p",
                    expected_type: ExprTypeRef::Int,
                },
                ExprSiteSpec {
                    site_id: "s",
                    param: "p",
                    expected_type: ExprTypeRef::Int,
                },
            ],
            &[],
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("duplicate expr_sites.site_id"));
        // Child ↔ ChildSlotSpec 双向。
        let e = [spec_with(
            "wrappers.t",
            Family::Wrappers,
            &[ParamSpec {
                name: "subcon",
                kind: ParamKind::Child,
                required: true,
            }],
            &[],
            &[],
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("has no ChildSlotSpec"));
        let e = [spec_with(
            "wrappers.t",
            Family::Wrappers,
            &[],
            &[],
            &[ChildSlotSpec {
                attr: "subcon",
                shape: ChildShape::Single,
            }],
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("has no Child param"));
        // 前缀与 family 不一致 / ID 重复 → 拒绝。
        let e = [spec_with("arrays.t", Family::Primitive, &[], &[], &[])];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("prefix does not match"));
        let e = [
            spec_with("primitive.t", Family::Primitive, &[], &[], &[]),
            spec_with("primitive.t", Family::Primitive, &[], &[], &[]),
        ];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("duplicate constructor id"));
    }

    #[test]
    fn overlay_is_test_only_and_does_not_change_production() {
        let mut overlay = RegistryOverlay::new();
        overlay.insert(
            "wrappers.custom",
            spec_with("wrappers.custom", Family::Wrappers, &[], &[], &[]),
        );
        // 生产 lookup/all 不受影响。
        assert!(lookup("wrappers.custom").is_none());
        assert_eq!(all().len(), 60);
        // lookup_with / all_with 看见 overlay；同 ID 覆盖以 overlay 为准。
        assert!(lookup_with(Some(&overlay), "wrappers.custom").is_some());
        assert!(lookup_with(Some(&overlay), "primitive.bytes").is_some());
        assert!(lookup_with(None, "wrappers.custom").is_none());
        let all_o = all_with(Some(&overlay));
        assert_eq!(all_o.len(), 61);
        check_entries(all_o).expect("overlay entries consistent");
        overlay.insert(
            "primitive.bytes",
            spec_with("primitive.bytes", Family::Primitive, &[], &[], &[]),
        );
        assert!(lookup_with(Some(&overlay), "primitive.bytes")
            .unwrap()
            .spec
            .params
            .is_empty());
        assert_eq!(lookup("primitive.bytes").unwrap().spec.params.len(), 1);
    }

    #[test]
    fn value_kind_views_cover_all_variants() {
        use crate::nodes::struct_node::ValueKind;
        pyo3::prepare_freethreaded_python();
        let py = unsafe { Python::assume_gil_acquired() };

        fn policy_label(kind: &ValueKind) -> &'static str {
            match kind {
                ValueKind::Instance { .. } => "Instance",
                ValueKind::Const(_) => "Const",
                ValueKind::Default(_) => "Default",
                ValueKind::Rebuild(_) => "Rebuild",
                ValueKind::Computed(_) => "Computed",
                ValueKind::Tell => "Tell",
                ValueKind::Void => "Void",
                ValueKind::Control => "Control",
                ValueKind::Conditional => "Conditional",
                ValueKind::Index => "Index",
            }
        }

        let cases: Vec<(ValueKind, &str)> = vec![
            (
                ValueKind::Instance {
                    expr_derived: false,
                },
                "Instance",
            ),
            (ValueKind::Const(py.None()), "Const"),
            (
                ValueKind::Default(std::sync::Arc::new(crate::expr::ExprProgram::new(vec![]))),
                "Default",
            ),
            (
                ValueKind::Rebuild(std::sync::Arc::new(crate::expr::ExprProgram::new(vec![]))),
                "Rebuild",
            ),
            (
                ValueKind::Computed(std::sync::Arc::new(crate::expr::ExprProgram::new(vec![]))),
                "Computed",
            ),
            (ValueKind::Tell, "Tell"),
            (ValueKind::Void, "Void"),
            (ValueKind::Control, "Control"),
            (ValueKind::Conditional, "Conditional"),
            (ValueKind::Index, "Index"),
        ];
        for (kind, expected) in cases {
            assert_eq!(policy_label(&kind), expected);
        }
    }

    #[test]
    fn loop_slots_rules() {
        const P: &[ParamSpec] = &[ParamSpec {
            name: "cond",
            kind: ParamKind::StaticOrExprSite {
                int_literal_is_expr: true,
            },
            required: true,
        }];
        const S: &[ExprSiteSpec] = &[ExprSiteSpec {
            site_id: "cond",
            param: "cond",
            expected_type: ExprTypeRef::Bool,
        }];
        const LS: &[LoopSlot] = &[LoopSlot::Index, LoopSlot::Element];
        check_entries(
            [spec_with_loop(
                "arrays.repeat_until",
                Family::Arrays,
                P,
                S,
                &[],
                LS,
            )]
            .iter(),
        )
        .expect("ok");
        let e = [spec_with_loop(
            "primitive.t",
            Family::Primitive,
            P,
            S,
            &[],
            LS,
        )];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("loop_slots only allowed"));
        let e = [spec_with_loop("arrays.t", Family::Arrays, P, &[], &[], LS)];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("require at least one ExprSiteSpec"));
        const DUP: &[LoopSlot] = &[LoopSlot::Index, LoopSlot::Index];
        let e = [spec_with_loop("arrays.t", Family::Arrays, P, S, &[], DUP)];
        assert!(check_entries(e.iter())
            .unwrap_err()
            .contains("duplicate loop slot"));
        assert_eq!(LoopSlot::Index.as_str(), "index");
        assert_eq!(LoopSlot::Element.as_str(), "element");
        assert_eq!(ExprTypeRef::Object.as_str(), "object");
        // RepeatUntil 声明 [Index, Element]；其余为空。
        assert_eq!(
            lookup("arrays.repeat_until").unwrap().spec.loop_slots,
            &[LoopSlot::Index, LoopSlot::Element]
        );
        assert!(all()
            .iter()
            .filter(|e| e.spec.id.as_str() != "arrays.repeat_until")
            .all(|e| e.spec.loop_slots.is_empty()));
    }

    /// 生产条目 builder 必须全部为 `Some`。
    #[test]
    fn all_production_builders_are_present() {
        assert!(all().iter().all(|e| e.builder.is_some()));
        init_check().expect("init_check requires builders");
        let placeholder = spec_with("wrappers.t", Family::Wrappers, &[], &[], &[]);
        assert!(placeholder.builder.is_none());
        check_entries(std::iter::once(&placeholder)).expect("overlay placeholders allowed");
    }

    #[test]
    fn id_of_type_reads_mro_tp_dict() {
        use crate::constructors::id_of_type;
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let int8 = py.get_type_bound::<crate::descriptors::FormatFieldDescriptor>();
            // cargo 单测不经 #[pymodule]，ID 由 constructors::init 在模块初始化时 setattr；此处手动挂上。
            int8.setattr("__constructor_id__", "primitive.format_field")
                .unwrap();
            assert_eq!(id_of_type(&int8).as_deref(), Some("primitive.format_field"));
            // 用户 Python 类：继承 / 重设 __constructor_id__（MRO 最近定义优先）。
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(
                "class Base:\n    __constructor_id__ = 'primitive.format_field'\nclass Sub(Base): pass\nclass Override(Base):\n    __constructor_id__ = 'primitive.bytes'\nclass Deeper(Sub):\n    __constructor_id__ = 'arrays.array'\n",
                Some(&globals),
                None,
            )
            .unwrap();
            let sub = globals.get_item("Sub").unwrap().unwrap();
            let sub_ty = sub.downcast::<pyo3::types::PyType>().unwrap();
            assert_eq!(
                id_of_type(sub_ty).as_deref(),
                Some("primitive.format_field")
            );
            let ov = globals.get_item("Override").unwrap().unwrap();
            let ov_ty = ov.downcast::<pyo3::types::PyType>().unwrap();
            assert_eq!(id_of_type(ov_ty).as_deref(), Some("primitive.bytes"));
            // 更近的子类重设优先于中间父类。
            let deeper = globals.get_item("Deeper").unwrap().unwrap();
            let deeper_ty = deeper.downcast::<pyo3::types::PyType>().unwrap();
            assert_eq!(id_of_type(deeper_ty).as_deref(), Some("arrays.array"));
            let plain = py.eval_bound("type('Plain', (), {})", None, None).unwrap();
            let plain_ty = plain.downcast::<pyo3::types::PyType>().unwrap();
            assert!(id_of_type(plain_ty).is_none());
        });
    }
}
