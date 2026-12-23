"""Adapter 独立 parse/build 明确拒绝（BL-06a，DEC-12 / FR-DESC-16 / AC-DESC-16）。

历史缺口（AR-17）：``Adapter``/``SymmetricAdapter``/``Validator`` 实例的独立
``parse``/``build`` 只在 subcon 恰好是另一个 Adapter 或 StructMixin 子类时
部分可用，且 context（``dict(kw)``）、异常（裸 ``ValueError`` 无 path/cause）、
取消（``CancelParsing`` 直接抛出）语义与嵌入路径完全不同。

锁定：Adapter 及其子类实例的独立 parse/build 无条件抛 ``TypeError``（消息含
类型名、``StructMixin`` 与 ``field(`` 嵌入示例），任何调用形态（含 ``**kw``）
结果一致；嵌入路径（Rust ``AdapterCallbackNode``：回调、只读 context、
``call_user`` 分类、顶层取消捕获）完全不变；非 Adapter 的内置描述符仍无
``parse``/``build`` 属性（``AttributeError``）；公开导出不变。
"""

from dataclasses import dataclass
from typing import Any

import pytest

import neoconstruct
from neoconstruct import (
    Adapter,
    AdapterDescriptor,
    Byte,
    Bytes,
    CancelParsing,
    GenericConstructError,
    GreedyBytes,
    Hex,
    Int8ub,
    Sequence,
    StructMixin,
    SymmetricAdapter,
    Validator,
    field,
)


# ---------------------------------------------------------------------------
# 测试用 Adapter 子类
# ---------------------------------------------------------------------------


class HexAdapter(Adapter):
    def _decode(self, obj, context, path):
        return hex(obj)

    def _encode(self, obj, context, path):
        return int(obj, 16)


class UpperAdapter(SymmetricAdapter):
    def _decode(self, obj, context, path):
        return obj.upper()


class Positive(Validator):
    def _validate(self, obj, context, path):
        return obj > 0


class Chain(Adapter):
    """subcon 是另一个 Adapter 实例（旧实现“可用”路径）。"""

    def _decode(self, obj, context, path):
        return obj

    def _encode(self, obj, context, path):
        return obj


class Boom(Adapter):
    def _decode(self, obj, context, path):
        raise ValueError("boom")

    def _encode(self, obj, context, path):
        raise ValueError("boom")


class Canc(Adapter):
    def _decode(self, obj, context, path):
        raise CancelParsing()

    def _encode(self, obj, context, path):
        raise CancelParsing()


@dataclass
class Inner(StructMixin):
    v: int = field(Int8ub)


ADAPTER_SUBCLASSES = [Adapter, SymmetricAdapter, Validator, AdapterDescriptor, HexAdapter, UpperAdapter, Positive]
SUBCONS = {
    "atomic": lambda: Int8ub,
    "struct": lambda: Inner,
    "adapter": lambda: HexAdapter(Int8ub),
}
CALLS = {
    "parse": lambda inst: inst.parse(b"\x07"),
    "parse_kw": lambda inst: inst.parse(b"\x07", x=1),
    "build": lambda inst: inst.build(7),
    "build_kw": lambda inst: inst.build(7, x=1),
}


# ---------------------------------------------------------------------------
# 1) 独立调用：统一 TypeError
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("cls", ADAPTER_SUBCLASSES, ids=lambda c: c.__name__)
@pytest.mark.parametrize("subcon_id", sorted(SUBCONS))
@pytest.mark.parametrize("call_id", sorted(CALLS))
def test_standalone_parse_build_always_type_error(cls, subcon_id, call_id):
    inst = cls(SUBCONS[subcon_id]())
    with pytest.raises(TypeError) as exc_info:
        CALLS[call_id](inst)
    message = str(exc_info.value)
    assert message.startswith("{}.{}() is not supported".format(cls.__name__, call_id.split("_")[0]))
    assert "StructMixin" in message
    assert "field({}(...))".format(cls.__name__) in message
    # 不执行 subcon / 用户回调：不是 ConstructError，也不是裸用户异常。
    assert not isinstance(exc_info.value, neoconstruct.ConstructError)
    assert exc_info.value.__cause__ is None


def test_standalone_rejection_replaces_old_behaviors():
    """旧异常（Chain 可用 / Boom 裸 ValueError / Canc CancelParsing）全部消失。"""
    with pytest.raises(TypeError):
        Chain(HexAdapter(Int8ub)).parse(b"\x07")
    with pytest.raises(TypeError):
        Boom(Inner).parse(b"\x07")
    with pytest.raises(TypeError):
        Canc(Inner).parse(b"\x07")
    with pytest.raises(TypeError):
        HexAdapter(Inner).parse(b"\x07")
    with pytest.raises(TypeError):
        HexAdapter(Inner).build(7)


def test_standalone_rejection_does_not_touch_hex_descriptor():
    """``Hex(Int8ub)`` 是 Rust pyclass 描述符（非 Adapter）：仍无 parse/build。"""
    for desc in (Int8ub, Hex(Int8ub), Sequence(Bytes(2)), Byte):
        for name in ("parse", "build"):
            assert not hasattr(desc, name)


def test_adapter_decode_encode_defaults_unchanged():
    inst = Adapter(Int8ub)
    with pytest.raises(NotImplementedError):
        inst._decode(1, {}, "root")
    with pytest.raises(NotImplementedError):
        inst._encode(1, {}, "root")
    with pytest.raises(NotImplementedError):
        Validator(Int8ub)._validate(1, {}, "root")


def test_make_context_removed_and_exports_unchanged():
    from neoconstruct import _adapters

    assert not hasattr(_adapters, "_make_context")
    assert _adapters.__all__ == ["Adapter", "SymmetricAdapter", "Validator", "AdapterDescriptor"]
    for name in _adapters.__all__:
        assert getattr(neoconstruct, name) is getattr(_adapters, name)


# ---------------------------------------------------------------------------
# 2) 嵌入路径：完全不变
# ---------------------------------------------------------------------------


def test_embedded_adapter_parse_build_work():
    @dataclass
    class P(StructMixin):
        value: str = field(HexAdapter(Int8ub))

    assert P.parse(b"\x10").value == "0x10"
    assert P(value="0x10").build() == b"\x10"

    @dataclass
    class U(StructMixin):
        v: bytes = field(UpperAdapter(Bytes(4)))

    assert U.parse(b"abCd").v == b"ABCD"
    assert U(v=b"abCd").build() == b"ABCD"  # 对称 Adapter：encode 同样 upper()
    assert U.parse(U(v=b"abCd").build()).v == b"ABCD"


def test_embedded_validator_works():
    @dataclass
    class P(StructMixin):
        val: int = field(Positive(Int8ub))

    assert P.parse(b"\x05").val == 5
    # 嵌入路径：_validate 失败抛出的 ValidationError 经 call_user 包装
    # （GenericConstructError + cause + path + call_site），与现有行为一致。
    for op in (lambda: P.parse(b"\x00"), lambda: P(val=0).build()):
        with pytest.raises(GenericConstructError) as exc_info:
            op()
        assert exc_info.value.path == "root.val"
        assert exc_info.value.call_site.startswith("adapter_")
        assert isinstance(exc_info.value.__cause__, neoconstruct.ValidationError)


def test_embedded_adapter_errors_are_classified_by_call_user():
    @dataclass
    class P(StructMixin):
        x: Any = field(Boom(Int8ub))

    with pytest.raises(GenericConstructError) as exc_info:
        P.parse(b"\x01")
    err = exc_info.value
    assert err.path == "root.x"
    assert err.call_site == "adapter_decode"
    assert isinstance(err.__cause__, ValueError)


def test_embedded_adapter_cancel_parsing_returns_none_at_top_level():
    @dataclass
    class P(StructMixin):
        x: Any = field(Canc(Int8ub))

    assert P.parse(b"\x01") is None
    with pytest.raises(CancelParsing):
        P(x=1).build()


def test_embedded_adapter_context_is_read_only_snapshot():
    seen = {}

    class Grab(Adapter):
        def _decode(self, obj, context, path):
            seen["ctx"] = context
            with pytest.raises(TypeError):
                context["a"] = 99
            return obj

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class P(StructMixin):
        a: int = field(Int8ub)
        b: int = field(Grab(Int8ub))

    assert P.parse(b"\x01\x02").b == 2
    assert dict(seen["ctx"]) == {"a": 1}
    assert P(a=1, b=2).build() == b"\x01\x02"
