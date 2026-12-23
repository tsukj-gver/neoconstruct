"""Adapter `context` 契约（BL-04a，替代旧 AR-08 "owned 快照" 契约）。

旧实现：Adapter 回调拿到**活** context dict（含表达式 parse 时即实例 `__dict__`），
`context["a"] = 0` 会写穿实例（AR-08 缺陷面）；表达式槽位是 owned 快照只保证求值稳定。

BL-04a（DEC-10 / D1 已决）：Adapter `context` 一律是只读 owned 快照
`neoconstruct._ContextView`（`collections.abc.Mapping`）；写入 → `TypeError`，经
`call_user` 归类为 User（GenericConstructError，`__cause__` 为 TypeError）；实例字段
与表达式读取不受回调影响（单一权威 = owned 槽位）。
"""

from dataclasses import dataclass

import pytest

from neoconstruct import (
    Adapter,
    Computed,
    ConstructError,
    IfThenElse,
    Int8ub,
    Int16ub,
    Int64ub,
    StructMixin,
    field,
    rfield,
)
from neoconstruct._neoconstruct_core import _ContextView

BIG = 1099511640121  # 2-digit PyLong（>2^30），非小整数缓存
EXPECTED = BIG + 1


class ContextWriterAdapter(Adapter):
    """在 _decode/_encode 中尝试写 context（旧实现会写穿实例 dict）。"""

    seen = []

    def _decode(self, obj, context, path):
        type(self).seen.append(context)
        context["a"] = 0
        return obj

    def _encode(self, obj, context, path):
        type(self).seen.append(context)
        context["a"] = 0
        return obj


@dataclass
class P(StructMixin):
    a: int = field(Int64ub)
    ad: int = field(ContextWriterAdapter(Int8ub))
    c: int = rfield(Computed(a + 1))
    probe: int = field(IfThenElse(c == EXPECTED, Int8ub, Int16ub))


DATA = BIG.to_bytes(8, "big") + b"\x00\x2a"


def _assert_read_only_user_error(exc_info):
    err = exc_info.value
    assert isinstance(err, ConstructError) and type(err) is not _ContextView
    cause = err.__cause__
    assert isinstance(cause, TypeError)
    assert "item assignment" in str(cause) or "read-only" in str(cause)
    assert err.call_site in ("adapter_decode", "adapter_encode")


def test_adapter_write_to_context_is_read_only_parse():
    with pytest.raises(ConstructError) as exc_info:
        P.parse(DATA)
    _assert_read_only_user_error(exc_info)
    # 回调拿到的 context 是只读快照，不是实例 dict。
    ctx = ContextWriterAdapter.seen[-1]
    assert type(ctx) is _ContextView and not isinstance(ctx, dict)


def test_adapter_write_to_context_is_read_only_build():
    with pytest.raises(ConstructError) as exc_info:
        P.build(P(a=BIG, ad=0, probe=0x2A))
    _assert_read_only_user_error(exc_info)


class ReadOnlyAdapter(Adapter):
    seen = []

    def _decode(self, obj, context, path):
        type(self).seen.append(context)
        return obj

    def _encode(self, obj, context, path):
        type(self).seen.append(context)
        return obj


@dataclass
class Q(StructMixin):
    a: int = field(Int64ub)
    ad: int = field(ReadOnlyAdapter(Int8ub))
    c: int = rfield(Computed(a + 1))
    probe: int = field(IfThenElse(c == EXPECTED, Int8ub, Int16ub))


def test_adapter_context_snapshot_is_consistent_with_expr_and_instance():
    """T2/T4：含表达式 Struct 的 Adapter context 与表达式/实例一致（BIG，不是复用块）。"""
    pkt = Q.parse(DATA)
    assert pkt.a == BIG and pkt.ad == 0
    assert pkt.c == EXPECTED and pkt.probe == 0x2A
    ctx = ReadOnlyAdapter.seen[-1]
    assert ctx["a"] == BIG
    # build 方向同形态；roundtrip 一致（快照正确选 Int8ub）。
    built = Q.build(Q(a=BIG, ad=0, probe=0x2A))
    assert built == DATA
    assert type(ReadOnlyAdapter.seen[-1]) is _ContextView
