"""BL-04a CtxView / Context 单权威契约（设计 §6.4 T1/T2/T3/T5/T5b/T5b2/T5c/T5d/T5e）。

- T1 仅原子字段 Struct + Adapter：`context` 非 None、`isinstance(_, Mapping)`、内容正确；
- T2 含表达式 Struct + Adapter parse/build：同一 `_ContextView` 类型；
- T3 Adapter 写 context → User `TypeError`（cause 含 item assignment）；
- T5 快照可长期保留；T5b Mapping 语义 / 不可哈希 / pickle TypeError / 非 dict；
- T5b2 presence：None 值字段存在、未解析字段不存在、`len` 只计存在键；
- T5c GC：字段值持 ctx 成环可回收；T5d 包装器内 Adapter 可见 outer + local；
- T5e 局部名不覆盖外层槽位。
"""

import gc
import pickle
import weakref
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    Computed,
    Const,
    ConstructError,
    Int8ub,
    Int32ub,
    Pass,
    Renamed,
    Sequence,
    StructMixin,
    field,
    rfield,
)
from types import MappingProxyType

from neoconstruct._neoconstruct_core import _ContextView  # 名称别名 = types.MappingProxyType

assert _ContextView is MappingProxyType


class Recorder(Adapter):
    seen = []

    def _decode(self, obj, context, path):
        type(self).seen.append(context)
        return obj

    def _encode(self, obj, context, path):
        type(self).seen.append(context)
        return obj


@dataclass
class Atomic(StructMixin):
    """无表达式 + Adapter（needs_frame 仅因 Adapter）。"""

    x: int = field(Int8ub)
    r: int = field(Recorder(Int8ub))


@dataclass
class WithExpr(StructMixin):
    n: int = field(Int8ub)
    a: int = field(Recorder(Int8ub))
    c: int = rfield(Computed(n + 1))


def test_t1_atomic_struct_adapter_context_is_mapping_snapshot():
    pkt = Atomic.parse(b"\x07\x2a")
    ctx = Recorder.seen[-1]
    assert ctx is not None
    assert isinstance(ctx, Mapping) and not isinstance(ctx, dict)
    assert type(ctx) is _ContextView
    # a 自身字段尚未写入槽位（回调在写入前），x 已写。
    assert ctx == {"x": 7}
    pkt.build()
    ctx_b = Recorder.seen[-1]
    assert type(ctx_b) is _ContextView
    assert ctx_b == {"x": 7, "r": 42}


def test_t2_expr_struct_same_context_type_parse_and_build():
    WithExpr.parse(b"\x01\x02")
    WithExpr.build(WithExpr(n=1, a=2))
    types = {type(c) for c in Recorder.seen[-2:]}
    assert types == {_ContextView}
    assert isinstance(Recorder.seen[-1], Mapping)


def test_t3_write_is_user_type_error():
    class Writer(Adapter):
        def _decode(self, obj, context, path):
            context["x"] = 99
            return obj

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class W(StructMixin):
        x: int = field(Int8ub)
        a: int = field(Writer(Int8ub))

    with pytest.raises(ConstructError) as exc_info:
        W.parse(b"\x01\x02")
    err = exc_info.value
    assert isinstance(err.__cause__, TypeError)
    assert "item assignment" in str(err.__cause__)
    assert err.call_site == "adapter_decode"
    assert err.path == "root.a"


def test_t5_snapshot_outlives_call():
    Atomic.parse(b"\x07\x2a")
    ctx = Recorder.seen[-1]
    gc.collect()
    assert ctx == {"x": 7}
    Atomic.parse(b"\x09\x01")
    # 旧快照不随后续调用改变。
    assert ctx == {"x": 7}


def test_t5b_mapping_semantics_hash_pickle_repr():
    Atomic.parse(b"\x07\x2a")
    ctx = Recorder.seen[-1]
    assert list(ctx.keys()) == ["x"] and list(ctx) == ["x"]
    assert ctx["x"] == 7 and "x" in ctx and "r" not in ctx
    assert ctx.get("r") is None
    sentinel = object()
    assert ctx.get("r", sentinel) is sentinel
    with pytest.raises(KeyError):
        ctx["r"]
    assert dict(ctx) == {"x": 7} and len(ctx) == 1
    assert ctx == {"x": 7} and {"x": 7} == ctx and ctx != {"x": 8} and ctx != 1
    # 实现为 types.MappingProxyType（lib.rs 导出 `_ContextView` 名称别名）：repr 为 CPython 原生形态。
    assert repr(ctx) == "mappingproxy({'x': 7})"
    assert list(ctx.items()) == [("x", 7)] and list(ctx.values()) == [7]
    with pytest.raises(TypeError):
        hash(ctx)
    # pickle：mappingproxy 不可 pickle（TypeError）——快照不承诺序列化。
    with pytest.raises(TypeError):
        pickle.dumps(ctx)
    with pytest.raises(TypeError):
        ctx["x"] = 1
    with pytest.raises(TypeError):
        del ctx["x"]
    # 可变 Mapping 方法未实现（D1：不提供写入口）。
    for name in ("update", "pop", "setdefault", "clear", "popitem"):
        assert not hasattr(ctx, name)



def test_t5b2_presence_none_vs_missing():
    class Probe(Adapter):
        seen = None

        def _decode(self, obj, context, path):
            type(self).seen = context
            return obj

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class S(StructMixin):
        x: object = field(Const(None, Pass))
        y: int = field(Probe(Int8ub))
        z: bytes = field(Int32ub)  # 占位：尚未解析

    S.parse(b"\x2a\x00\x00\x00\x00")
    ctx = Probe.seen
    assert "x" in ctx and ctx["x"] is None
    assert "y" not in ctx and "z" not in ctx
    with pytest.raises(KeyError):
        ctx["z"]
    assert ctx.get("z") is None
    assert len(ctx) == 1


def test_t5c_gc_cycle_through_ctx():
    """环：Adapter `Boom` 的 _decode 返回自身 → 字段 x 的值就是 Boom 实例；
    第二个 Adapter 的 CtxView 含 x=Boom，而 Boom.ctx 持该 CtxView → 环。"""

    class Boom(Adapter):
        def _decode(self, obj, context, path):
            return self

        def _encode(self, obj, context, path):
            return 0

    class Grab(Adapter):
        def _decode(self, obj, context, path):
            self.ctx = context
            return obj

        def _encode(self, obj, context, path):
            return obj

    boom, grab = Boom(Int8ub), Grab(Int8ub)

    @dataclass
    class S(StructMixin):
        x: Any = field(boom)
        y: int = field(grab)

    S.parse(b"\x2a\x01")
    assert grab.ctx == {"x": boom}
    cls_ref, boom_ref, grab_ref = weakref.ref(S), weakref.ref(boom), weakref.ref(grab)
    del S, boom, grab
    gc.collect()
    assert cls_ref() is None and boom_ref() is None and grab_ref() is None


def test_t5d_wrapper_adapter_sees_outer_and_local():
    class Local(Adapter):
        seen = None

        def _decode(self, obj, context, path):
            type(self).seen = context
            return obj

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class S(StructMixin):
        n: int = field(Int8ub)
        seq: Any = field(Sequence(Renamed("first", Int8ub), Renamed("a", Local(Int8ub))))

    S.parse(b"\x05\x07\x09")
    assert Local.seen == {"n": 5, "first": 7}


def test_t5e_local_name_does_not_override_outer_slot():
    from neoconstruct import Bytes

    @dataclass
    class S(StructMixin):
        n: int = field(Int8ub)
        # 包装器局部 Renamed("n")=9 只写 locals；Bytes(n) 读宿主槽位 n=2。
        seq: Any = field(Sequence(Renamed("n", Int8ub), Bytes(n)))

    pkt = S.parse(b"\x02\x09\xaa\xbb")
    assert pkt.n == 2
    assert pkt.seq == [9, b"\xaa\xbb"]


# ---------------------------------------------------------------------------
# task-131：If/Switch 分支递归 needs_frame、Probe() 无 into、公开 ContextView
# ---------------------------------------------------------------------------

import neoconstruct
from neoconstruct import IfThenElse, If, Probe, Switch  # noqa: E402


def _seen_adapter():
    class Seen(Adapter):
        seen = None

        def _decode(self, obj, context, path):
            type(self).seen = context
            return obj

        def _encode(self, obj, context, path):
            type(self).seen = context
            return obj

    return Seen


def test_if_branch_adapter_sees_host_fields():
    Seen = _seen_adapter()

    @dataclass
    class S(StructMixin):
        x: int = field(Int8ub)
        a: int = field(If(True, Seen(Int8ub)))

    S.parse(b"\x05\x07")
    assert Seen.seen == {"x": 5}
    S.build(S(x=5, a=7))
    # build 侧 Adapter 自身字段在回调前已写入槽位（与 T1 一致）。
    assert Seen.seen == {"x": 5, "a": 7}


def test_switch_branch_adapter_sees_host_fields():
    Seen = _seen_adapter()

    @dataclass
    class S(StructMixin):
        x: int = field(Int8ub)
        a: int = field(Switch(0, {0: Seen(Int8ub)}))

    S.parse(b"\x05\x07")
    assert Seen.seen == {"x": 5}
    S.build(S(x=5, a=7))
    assert Seen.seen == {"x": 5, "a": 7}


def test_if_branch_probe_into_reads_host_field(capsys):
    @dataclass
    class S(StructMixin):
        x: int = field(Int8ub)
        a: Any = rfield(If(True, Probe(into="x")))

    S.parse(b"\x2a")
    out = capsys.readouterr().out
    assert "42" in out and "missing" not in out
    S.build(S(x=42))
    out = capsys.readouterr().out
    assert "42" in out and "missing" not in out


def test_switch_branch_probe_into_reads_host_field(capsys):
    @dataclass
    class S(StructMixin):
        x: int = field(Int8ub)
        a: Any = rfield(Switch(0, {0: Probe(into="x")}))

    S.parse(b"\x2a")
    out = capsys.readouterr().out
    assert "42" in out and "missing" not in out
    S.build(S(x=42))
    out = capsys.readouterr().out
    assert "42" in out and "missing" not in out


def test_probe_without_into_on_atomic_struct_sees_fields(capsys):
    """纯原子 Struct + Probe()：needs_frame（无表达式）→ context 快照非空、可见 x（parse/build）。"""

    @dataclass
    class S(StructMixin):
        x: int = field(Int8ub)
        p: Any = rfield(Probe())

    S.parse(b"\x05")
    out_parse = capsys.readouterr().out
    assert "'x': 5" in out_parse
    S.build(S(x=5))
    out_build = capsys.readouterr().out
    assert "'x': 5" in out_build
    assert "no context" not in out_parse + out_build


def test_public_context_view_alias_identity():
    import types

    assert neoconstruct.ContextView is types.MappingProxyType
    assert neoconstruct.ContextView is neoconstruct._neoconstruct_core._ContextView
    assert "ContextView" in neoconstruct.__all__
