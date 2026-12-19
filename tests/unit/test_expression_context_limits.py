"""表达式上下文回归：>16 字段混合槽位 + 嵌套包装器继承外层表达式环境。

覆盖：
- 18 字段 Struct：表达式引用 0-based idx 16（overflow 首槽）与 idx 17（最后一个
  字段，同时作为 ``Bytes(f17)`` 的长度）；parse/build 均可用。旧实现
  ``MAX_INLINE_FIELDS=16`` 静默截断，这些表达式会报 GenericConstructError。
- ``Node::has_expressions`` 补齐 ``Bytes(Expr)`` / ``Computed`` 后，Sequence / Union /
  FocusedSeq 内嵌表达式引用外层 Struct 字段（child Context 继承外层 expr 槽位，
  且本层命名字段不覆盖继承槽位）；覆盖 parse + build + roundtrip。
- 单独使用 ``Bytes(Expr)`` 与 ``Computed`` 正常。
- Bitwise + Switch 表达式包装器不回归。
"""

from dataclasses import dataclass
from typing import Any

from neoconstruct import (
    Bitwise,
    Bytes,
    Computed,
    FocusedSeq,
    Int8ub,
    Pass,
    Renamed,
    Sequence,
    StructMixin,
    Switch,
    Union,
    field,
    rfield,
)


# ---------------------------------------------------------------------------
# >=18 字段：表达式越过旧 MAX_INLINE_FIELDS=16 截断上限
# ---------------------------------------------------------------------------


@dataclass
class Big(StructMixin):
    """18 个整数字段（0..17）+ 引用 idx 0/16/17 的表达式字段。"""

    f0: int = field(Int8ub, default=0)
    f1: int = field(Int8ub, default=0)
    f2: int = field(Int8ub, default=0)
    f3: int = field(Int8ub, default=0)
    f4: int = field(Int8ub, default=0)
    f5: int = field(Int8ub, default=0)
    f6: int = field(Int8ub, default=0)
    f7: int = field(Int8ub, default=0)
    f8: int = field(Int8ub, default=0)
    f9: int = field(Int8ub, default=0)
    f10: int = field(Int8ub, default=0)
    f11: int = field(Int8ub, default=0)
    f12: int = field(Int8ub, default=0)
    f13: int = field(Int8ub, default=0)
    f14: int = field(Int8ub, default=0)
    f15: int = field(Int8ub, default=0)
    f16: int = field(Int8ub, default=0)
    f17: int = field(Int8ub)
    # Bytes 长度引用最后一个字段（idx 17，overflow 区）。
    tail: bytes = field(Bytes(f17))
    # Computed 引用 idx 0（内联区）+ idx 16（overflow 首槽）+ idx 17（末字段）。
    total: int = rfield(Computed(f0 + f16 + f17))


def test_eighteen_field_struct_expression_parse_and_build():
    """>16 字段不再截断：Bytes(f17) / Computed(f0+f16+f17) parse+build 正确。"""
    data = bytes([0] * 17 + [2]) + b"ab"

    parsed = Big.parse(data)
    assert parsed.f0 == 0
    assert parsed.f16 == 0
    assert parsed.f17 == 2
    assert parsed.tail == b"ab"
    assert parsed.total == 2

    # 构建：f0..f16 用默认值 0，f17=2，tail=b"ab" → 与 parse 输入一致。
    built = Big.build(Big(f17=2, tail=b"ab"))
    assert built == data
    reparsed = Big.parse(built)
    assert reparsed.f17 == 2
    assert reparsed.tail == b"ab"
    assert reparsed.total == 2


@dataclass
class BigSequence(StructMixin):
    """18 字段 + Sequence 内嵌 Bytes(f17)：验证继承环境也复制 overflow 槽位。"""

    g0: int = field(Int8ub, default=0)
    g1: int = field(Int8ub, default=0)
    g2: int = field(Int8ub, default=0)
    g3: int = field(Int8ub, default=0)
    g4: int = field(Int8ub, default=0)
    g5: int = field(Int8ub, default=0)
    g6: int = field(Int8ub, default=0)
    g7: int = field(Int8ub, default=0)
    g8: int = field(Int8ub, default=0)
    g9: int = field(Int8ub, default=0)
    g10: int = field(Int8ub, default=0)
    g11: int = field(Int8ub, default=0)
    g12: int = field(Int8ub, default=0)
    g13: int = field(Int8ub, default=0)
    g14: int = field(Int8ub, default=0)
    g15: int = field(Int8ub, default=0)
    g16: int = field(Int8ub, default=0)
    g17: int = field(Int8ub)
    seq: Any = field(Sequence(Bytes(g17), Int8ub))


def test_eighteen_field_struct_sequence_inherits_overflow_slots():
    """Sequence child Context 继承外层 >16 字段的 overflow 槽位（idx 17）。"""
    data = bytes([0] * 17 + [2]) + b"ab\x5a"

    parsed = BigSequence.parse(data)
    assert parsed.seq == [b"ab", 0x5A]

    built = BigSequence.build(BigSequence(g17=2, seq=[b"ab", 0x5A]))
    assert built == data
    assert BigSequence.parse(built).seq == [b"ab", 0x5A]


# ---------------------------------------------------------------------------
# Bytes(Expr) / Computed 单用
# ---------------------------------------------------------------------------


def test_bytes_expression_standalone_parse_and_build():
    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        data: bytes = field(Bytes(n))

    assert P.parse(b"\x02ab").data == b"ab"
    assert P.build(P(n=2, data=b"ab")) == b"\x02ab"
    assert P.parse(P.build(P(n=2, data=b"ab"))).data == b"ab"


def test_computed_standalone_parse_and_build():
    @dataclass
    class P(StructMixin):
        a: int = field(Int8ub)
        b: int = field(Int8ub)
        s: int = rfield(Computed(a + b))

    parsed = P.parse(b"\x02\x03")
    assert parsed.a == 2 and parsed.b == 3 and parsed.s == 5
    assert P.build(P(a=2, b=3)) == b"\x02\x03"
    assert P.parse(P.build(P(a=2, b=3))).s == 5


# ---------------------------------------------------------------------------
# Sequence / Union / FocusedSeq：child Context 继承外层 expr 槽位
# ---------------------------------------------------------------------------


def test_sequence_nested_bytes_expression_uses_outer_field():
    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        seq: Any = field(Sequence(Bytes(n), Int8ub))

    parsed = P.parse(b"\x02ab\x5a")
    assert parsed.seq == [b"ab", 0x5A]

    built = P.build(P(n=2, seq=[b"ab", 0x5A]))
    assert built == b"\x02ab\x5a"
    assert P.parse(built).seq == [b"ab", 0x5A]


def test_sequence_named_field_does_not_shadow_inherited_outer_slot():
    """命名字段 first=9 写入后，Bytes(n) 仍应读外层 n=2（旧 child 槽位碰撞）。"""

    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        seq: Any = field(Sequence(Renamed("first", Int8ub), Bytes(n), Int8ub))

    parsed = P.parse(b"\x02\x09ab\x5a")
    assert parsed.n == 2
    assert parsed.seq == [9, b"ab", 0x5A]

    built = P.build(P(n=2, seq=[9, b"ab", 0x5A]))
    assert built == b"\x02\x09ab\x5a"


def test_sequence_nested_computed_expression_uses_outer_field():
    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        seq: Any = field(Sequence(Int8ub, Computed(n)))

    parsed = P.parse(b"\x05\x07")
    assert parsed.seq == [7, 5]

    # Computed 是 RO：build 不消费 list 元素，只消费 Instance 的 Int8ub。
    built = P.build(P(n=5, seq=[7]))
    assert built == b"\x05\x07"


def test_union_nested_bytes_expression_uses_outer_field():
    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        u: Any = field(Union(0, raw=Bytes(n), num=Int8ub))

    parsed = P.parse(b"\x02ab")
    assert parsed.u == {"raw": b"ab", "num": 0x61}

    built = P.build(P(n=2, u={"raw": b"ab"}))
    assert built == b"\x02ab"
    reparsed = P.parse(built)
    assert reparsed.u["raw"] == b"ab"
    assert reparsed.u["num"] == 0x61


def test_focused_seq_nested_bytes_expression_uses_outer_field():
    @dataclass
    class RoundTrip(StructMixin):
        n: int = field(Int8ub)
        f: Any = field(FocusedSeq("x", Pass, Renamed("x", Bytes(n))))

    parsed = RoundTrip.parse(b"\x02ab")
    assert parsed.f == b"ab"

    built = RoundTrip.build(RoundTrip(n=2, f=b"ab"))
    assert built == b"\x02ab"
    assert RoundTrip.parse(built).f == b"ab"


def test_focused_seq_named_field_does_not_shadow_inherited_outer_slot():
    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        f: Any = field(FocusedSeq("x", Renamed("k", Int8ub), Renamed("x", Bytes(n))))

    parsed = P.parse(b"\x02\x09ab")
    assert parsed.n == 2
    assert parsed.f == b"ab"


# ---------------------------------------------------------------------------
# 包装器不回归（恒有表达式路径）
# ---------------------------------------------------------------------------


def test_bitwise_switch_expression_wrapper_no_regression():
    @dataclass
    class P(StructMixin):
        typ: int = field(Int8ub)
        br: Any = field(Bitwise(Switch(typ, {1: Int8ub, 2: Bytes(2)})))

    parsed = P.parse(b"\x01\x7f")
    assert parsed.typ == 1
    assert parsed.br == 127

    built = P.build(P(typ=1, br=127))
    assert built == b"\x01\x7f"
