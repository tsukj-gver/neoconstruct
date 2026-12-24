"""BL-03a R2 must-fix（task-57）回归：lengthfield/countfield 门控、Int64 范围、to_bool。

边界规则（`.dsh/notes/bl03-boundary-redesign.md`）：Rust 只对精确内置做 C 级转换；
非精确值经 L7 ② normalize 门（Python 内执行协议）；Mismatch → 节点 DataMismatch；
协议异常按 Host / Control / User 分类原样传播。
"""

from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    CancelParsing,
    Const,
    ConstructError,
    ExplicitError,
    FlagsEnum,
    FormatFieldError,
    GreedyBytes,
    Int8ub,
    Int16ub,
    Int64sb,
    Int64ub,
    PascalString,
    Prefixed,
    PrefixedArray,
    RangeError,
    StructMixin,
    field,
)


class MyExplicit(ExplicitError):
    pass


class MyCancel(CancelParsing):
    pass


def _exc(kind):
    return {
        "explicit_sub": MyExplicit("stop"),
        "cancel_sub": MyCancel(),
        "keyboard_interrupt": KeyboardInterrupt(),
        "system_exit": SystemExit(3),
        "value_error": ValueError("index boom"),
    }[kind]


KINDS = ("explicit_sub", "cancel_sub", "keyboard_interrupt", "system_exit", "value_error")


class _IndexAdapter(Adapter):
    """`_decode` 返回带 `__index__` 的对象：lengthfield/countfield 结果非精确 int。"""

    def __init__(self, subcon, exc):
        super().__init__(subcon)
        self.exc = exc

    def _decode(self, obj, context, path):
        exc = self.exc

        class V:
            def __index__(self):
                raise exc

        return V()

    def _encode(self, obj, context, path):
        return obj


def _schemas(exc):
    lf = _IndexAdapter(Int8ub, exc)

    @dataclass
    class P(StructMixin):
        body: Any = field(Prefixed(lf, GreedyBytes))

    @dataclass
    class Q(StructMixin):
        items: Any = field(PrefixedArray(lf, Int8ub))

    @dataclass
    class R(StructMixin):
        s: str = field(PascalString(lf, "utf8"))

    return {"prefixed": P, "prefixed_array": Q, "pascal": R}


@pytest.mark.parametrize("kind", KINDS)
@pytest.mark.parametrize("which", ["prefixed", "prefixed_array", "pascal"])
def test_lengthfield_index_object_exceptions_propagate(which, kind):
    """lengthfield/countfield 结果的 __index__ 异常：Host/Control 原样，普通异常 → User。"""
    exc = _exc(kind)
    schema = _schemas(exc)[which]
    data = b"\x01ab" if which == "pascal" else b"\x01ab"
    expected = type(exc)
    if kind == "cancel_sub":
        assert schema.parse(data) is None
        return
    if kind == "value_error":
        with pytest.raises(ConstructError) as exc_info:
            schema.parse(data)
        assert exc_info.value.call_site == "value_normalize"
        assert exc_info.value.__cause__ is exc
        return
    with pytest.raises(expected) as exc_info:
        schema.parse(data)
    assert exc_info.value is exc


def test_lengthfield_plain_non_integer_is_range_error():
    """非 int-like（str）→ Mismatch → RangeError（DataMismatch，无 cause）。"""
    data = b"\x01ab"

    @dataclass
    class P(StructMixin):
        body: Any = field(Prefixed(Int8ub, GreedyBytes))

    assert P.parse(data).body == b"a"
    with pytest.raises(RangeError):
        # 用 Adapter 返回 str 作为长度字段
        class StrAdapter(Adapter):
            def _decode(self, obj, context, path):
                return "not-int"

            def _encode(self, obj, context, path):
                return obj

        @dataclass
        class Q(StructMixin):
            body: Any = field(Prefixed(StrAdapter(Int8ub), GreedyBytes))

        Q.parse(data)


# ---------------------------------------------------------------------------
# M2：Int64 范围——不钳位
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "fmt, value",
    [
        (Int64sb, 2**63),
        (Int64sb, -(2**63) - 1),
        (Int64sb, 2**64),
        (Int64ub, 2**64),
        (Int64ub, -(2**63) - 1),
        (Int64ub, -1),
    ],
    ids=["i64-pos", "i64-neg", "i64-huge", "u64-pos", "u64-neg", "u64-minus1"],
)
def test_int64_build_out_of_range_is_data_mismatch_not_clamped(fmt, value):
    @dataclass
    class P(StructMixin):
        x: int = field(fmt)

    with pytest.raises(FormatFieldError) as exc_info:
        P.build(P(x=value))
    err = exc_info.value
    # DataMismatch：无 __cause__（不是 normalize 协议异常），不钳位到边界值。
    assert err.__cause__ is None
    assert err.path == "root.x"


def test_int64_build_in_range_roundtrip():
    @dataclass
    class P(StructMixin):
        s: int = field(Int64sb)
        u: int = field(Int64ub)

    assert P.build(P(s=2**63 - 1, u=2**64 - 1)) == b"\x7f" + b"\xff" * 7 + b"\xff" * 8
    assert P.build(P(s=-(2**63), u=0)) == b"\x80" + b"\x00" * 7 + b"\x00" * 8


# ---------------------------------------------------------------------------
# C2：FlagsEnum 真值——非精确值经 normalize(Bool)（to_bool），用户 __bool__ 保留
# ---------------------------------------------------------------------------


class _Truthy:
    def __init__(self, result):
        self.result = result
        self.calls = 0

    def __bool__(self):
        self.calls += 1
        return self.result


class _BoolRaises:
    def __init__(self, exc):
        self.exc = exc

    def __bool__(self):
        raise self.exc


@dataclass
class _Flags(StructMixin):
    x: Any = field(FlagsEnum(Int8ub, A=1, B=2))


def test_flags_enum_custom_bool_is_normalized_in_python():
    truthy = _Truthy(True)
    falsy = _Truthy(False)
    assert _Flags.build(_Flags(x={"A": truthy, "B": falsy})) == b"\x01"
    assert truthy.calls == 1 and falsy.calls == 1


@pytest.mark.parametrize("kind", KINDS)
def test_flags_enum_bool_exceptions_propagate(kind):
    exc = _exc(kind)
    with pytest.raises(BaseException) as exc_info:
        _Flags.build(_Flags(x={"A": _BoolRaises(exc)}))
    if kind == "value_error":
        assert isinstance(exc_info.value, ConstructError)
        assert exc_info.value.call_site == "value_normalize"
        assert exc_info.value.__cause__ is exc
    else:
        assert exc_info.value is exc


def test_flags_enum_non_boolable_is_rejected():
    """不可 bool 的值（__bool__/__len__ 置 None）：由 Python to_bool 决定 Mismatch 或
    TypeError→User；两者都是错误，不会静默当真/假。"""

    class NoBool:
        __bool__ = None
        __len__ = None

    with pytest.raises(ConstructError):
        _Flags.build(_Flags(x={"A": NoBool()}))


# ---------------------------------------------------------------------------
# MF-2：Switch case key 非精确 → 声明期/编译期拒绝（不执行协议）
# ---------------------------------------------------------------------------


def test_switch_case_key_protocol_not_run_at_declaration_or_compile():
    """BL-08b-2（兼容变化登记）：Switch case key 保留原始对象身份，构造期与编译期都**不**执行
    `__index__`/`__eq__`/`__int__`（旧版在 Python 构造期经 enum_value 折叠 Enum 成员 → .value，
    会运行 `__index__`）。非精确键的比较推迟到运行期经 L7（`SwitchCase::needs_user_eq`）。"""
    from neoconstruct import Switch

    kbi = KeyboardInterrupt()

    class Evil:
        def __index__(self):
            raise kbi

    calls = []

    class Spy:
        __hash__ = object.__hash__

        def __eq__(self, other):
            calls.append("__eq__")
            return True

    # 构造期不运行协议（可哈希即可）。
    sw = Switch(Int8ub, {Evil(): Int8ub, Spy(): Int16ub})  # noqa: F841
    assert len(sw.cases) == 2 and calls == []


def test_const_non_exact_value_never_dispatches_user_hash_or_eq():
    """Const 值为 opaque 对象（不归一化）：build 比较时 Rust 不调用 __eq__/__hash__。"""
    from neoconstruct import ConstError

    calls = []

    class Evil:
        __hash__ = None

        def __eq__(self, other):
            calls.append("__eq__")
            raise AssertionError("Rust must not call __eq__ on a non-exact object")

    @dataclass
    class P(StructMixin):
        c: int = field(Const(1, Int8ub))

    assert P.build(P(c=1)) == b"\x01"
    with pytest.raises(ConstError):
        P.build(P(c=Evil()))
    assert calls == []


def test_int16_range_and_negatives_keep_data_mismatch():
    @dataclass
    class P(StructMixin):
        x: int = field(Int16ub)

    with pytest.raises(FormatFieldError):
        P.build(P(x=2**16))
    with pytest.raises(FormatFieldError):
        P.build(P(x=-1))
    assert P.build(P(x=65535)) == b"\xff\xff"
