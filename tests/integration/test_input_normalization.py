"""描述符声明期归一化 + ``parse`` 入口归一化（BL-03b，设计 §2.2/§2.3，D1/D2）。

被测语义：

- **D2 声明期归一化**：int 型参数在描述符构造器内经 ``operator.index`` 变为
  精确 int（``IntEnum`` / ``__index__`` 对象兼容），bytes 型参数变 为精确
  ``bytes``，查找表复制为精确 ``dict`` / ``frozenset``，callable 参数只校验
  不调用。Rust 编译器只看到精确内置 / 表达式 / opaque 对象。
- **错误时机/类型变化**：类型不支持的参数在**构造器**抛 ``TypeError``（带
  参数名、期望契约、实际类型、建议），不再延迟到 ``compile_schema`` 的
  ``CompilationError``；``__index__`` 等用户协议抛出的异常（含
  ``KeyboardInterrupt`` / ``ExplicitError`` / ``CancelParsing`` 子类）**原样穿出
  构造器**，且不会在编译期被再次调用。
- **D1 运行期兼容**：``IntEnum`` / ``__index__`` / ``bytes-like`` 作为 build 值、
  ``bytearray`` / ``memoryview`` 作为 ``parse`` 输入继续可用；
  ``Select(Int8ub, CString)`` 仍按值类型拆分。
- 表达式参数（``FieldRef`` / ``ExprRef``）原样透传，不受归一化影响。
"""

import enum
from dataclasses import dataclass
from typing import Any

import pytest

import neoconstruct
from neoconstruct import (
    Aligned,
    Array,
    BitsInteger,
    Byte,
    Bytes,
    BytesInteger,
    Checksum,
    Const,
    CString,
    Enum,
    FlagsEnum,
    HashAlgo,
    Int8ub,
    Int16ub,
    Int32ub,
    Mapping,
    NoneOf,
    NullStripped,
    NullTerminated,
    OneOf,
    PaddedString,
    Padding,
    Pointer,
    Probe,
    ProcessRotateLeft,
    ProcessXor,
    Seek,
    Select,
    StructMixin,
    Switch,
    Union,
    field,
)
from neoconstruct._errors import CancelParsing, CompilationError, ExplicitError
from neoconstruct._normalize import Mismatch


# ---------------------------------------------------------------------------
# 用户对象
# ---------------------------------------------------------------------------


class Kind(enum.IntEnum):
    A = 1
    B = 2


class MyExplicit(ExplicitError):
    pass


class MyCancel(CancelParsing):
    pass


class IndexLike:
    """int-like（``__index__``），非 int 子类——模拟 numpy 整数标量。"""

    def __init__(self, value):
        self.value = value

    def __index__(self):
        return self.value


class IntSub(int):
    """int 子类（非精确 int）。"""

    pass


class BytesLike:
    def __init__(self, data):
        self.data = bytes(data)

    def __bytes__(self):
        return self.data


RAISE_KINDS = {
    "value_error": ValueError,
    "keyboard_interrupt": KeyboardInterrupt,
    "system_exit": SystemExit,
    "explicit_sub": MyExplicit,
    "cancel_sub": MyCancel,
}


def evil_index(kind):
    exc = RAISE_KINDS[kind]()

    class Evil:
        calls = 0

        def __index__(self):
            type(self).calls += 1
            raise exc

    return Evil(), exc


# ---------------------------------------------------------------------------
# 1) 声明期 int 归一化（D2）
# ---------------------------------------------------------------------------


INT_PARAMS = [
    ("Bytes", lambda: Bytes(Kind.A), "length", 1),
    ("BytesInteger", lambda: BytesInteger(IndexLike(3)), "length", 3),
    ("BitsInteger", lambda: BitsInteger(IndexLike(8)), "length", 8),
    ("Padding", lambda: Padding(IntSub(4)), "length", 4),
    ("Array", lambda: Array(Kind.B, Byte), "count", 2),
    ("PaddedString", lambda: PaddedString(IndexLike(4), "utf8"), "length", 4),
    ("ProcessRotateLeft.amount", lambda: ProcessRotateLeft(IndexLike(4), Kind.B, Int16ub), "amount", 4),
    ("ProcessRotateLeft.group", lambda: ProcessRotateLeft(4, IndexLike(2), Int16ub), "group", 2),
    ("Seek.at", lambda: Seek(IndexLike(5)), "at", 5),
    ("Seek.whence", lambda: Seek(5, IntSub(2)), "whence", 2),
    ("Pointer", lambda: Pointer(IndexLike(8), Byte), "offset", 8),
    ("Aligned", lambda: Aligned(Kind.B, Int16ub), "modulus", 2),
    ("Probe", lambda: Probe(lookahead=IndexLike(3)), "lookahead", 3),
]


@pytest.mark.parametrize(("owner", "factory", "param", "expected"), INT_PARAMS)
def test_int_like_params_become_exact_int(owner, factory, param, expected):
    desc = factory()
    assert getattr(desc, param) == expected
    assert type(getattr(desc, param)) is int


def test_exact_int_and_bool_params_are_preserved():
    assert Bytes(4).length == 4 and type(Bytes(4).length) is int
    assert Array(Kind.A, Byte).count == 1
    assert Probe().lookahead is None


@pytest.mark.parametrize(
    ("factory", "kwargs"),
    [
        (Bytes, dict(length=object())),
        (Bytes, dict(length="4")),
        (Bytes, dict(length=2.5)),
        (Bytes, dict(length=None)),
        (Array, dict(count=object(), subcon=Byte)),
        (BitsInteger, dict(length="8")),
        (PaddedString, dict(length=object(), encoding="utf8")),
        (Padding, dict(length=object())),
        (ProcessRotateLeft, dict(amount=object(), group=1, subcon=Int16ub)),
    ],
)
def test_unsupported_types_are_rejected_in_constructor_with_type_error(factory, kwargs):
    with pytest.raises(TypeError) as exc_info:
        factory(**kwargs)
    message = str(exc_info.value)
    assert "expects an int" in message
    assert "Convert explicitly with int(x)" in message
    # 不是编译期错误，也不是 Mismatch 泄漏。
    assert not isinstance(exc_info.value, (CompilationError, Mismatch))


def test_type_error_message_names_parameter_owner_and_actual_type():
    with pytest.raises(TypeError) as exc_info:
        Bytes("4")
    message = str(exc_info.value)
    assert message.startswith("Bytes: parameter 'length' expects an int")
    assert "got str ('4')" in message


@pytest.mark.parametrize("kind", sorted(RAISE_KINDS))
def test_evil_index_exception_in_constructor_propagates_unchanged(kind):
    evil, exc = evil_index(kind)
    with pytest.raises(RAISE_KINDS[kind]) as exc_info:
        Bytes(evil)
    assert exc_info.value is exc
    # __index__ 只在构造器被调用一次（Python 侧），之后没有编译期再次调用。
    assert type(evil).calls == 1


@pytest.mark.parametrize("kind", sorted(RAISE_KINDS))
def test_evil_index_in_array_constructor_propagates_unchanged(kind):
    evil, exc = evil_index(kind)
    with pytest.raises(RAISE_KINDS[kind]) as exc_info:
        Array(evil, Byte)
    assert exc_info.value is exc


def test_constructor_normalization_does_not_reach_compile_time():
    """``Bytes(EvilIndex())``：__index__ 不在 compile_schema 内被调用。"""
    calls = []

    class Counting:
        def __index__(self):
            calls.append(1)
            return 2

    @dataclass
    class P(StructMixin):
        data: bytes = field(Bytes(Counting()))

    assert calls == [1]
    assert P.parse(b"ab") == P(data=b"ab")


def test_oversized_int_still_rejected_at_compile_time():
    """精确 int 的范围校验仍由编译器负责（与声明期类型归一化无关）。"""
    with pytest.raises(CompilationError) as exc_info:

        @dataclass
        class Huge(StructMixin):  # noqa: F841
            data: bytes = field(Bytes(2 ** 100))

    assert "non-constant" not in str(exc_info.value)
    assert "out of range" in str(exc_info.value)


# ---------------------------------------------------------------------------
# 2) bytes / 集合 / callable 参数
# ---------------------------------------------------------------------------


def test_bytes_like_params_become_exact_bytes():
    assert Aligned(4, Int16ub, pattern=BytesLike(b"\xff")).pattern == b"\xff"
    assert type(Aligned(4, Int16ub, pattern=bytearray(b"\xff")).pattern) is bytes
    assert NullStripped(Byte, pad=memoryview(b"\x01")).pad == b"\x01"
    assert NullTerminated(Byte, term=bytearray(b"\xff\xff")).term == b"\xff\xff"
    assert CString("utf8", term=BytesLike(b"\x00")).term == b"\x00"
    assert CString("utf8").term is None
    assert ProcessXor(BytesLike(b"\xf0\xf1"), Int16ub).padfunc == b"\xf0\xf1"
    assert type(ProcessXor(b"\xf0", Int16ub).padfunc) is bytes
    assert ProcessXor(Kind.A, Int16ub).padfunc == 1  # int pad 归一化


def test_padding_pattern_bytes_or_int():
    assert Padding(4, b"\xab").pattern == 0xAB
    assert Padding(4, bytearray(b"\x01")).pattern == 1
    assert Padding(4, 0xFF).pattern == 255
    assert Padding(4, Kind.B).pattern == 2
    with pytest.raises(TypeError):
        Padding(4, "x")


@pytest.mark.parametrize(
    ("factory", "kwargs"),
    [
        (Aligned, dict(modulus=4, subcon=Int16ub, pattern="x")),
        (NullStripped, dict(subcon=Byte, pad=1)),
        (NullTerminated, dict(subcon=Byte, term=object())),
        (CString, dict(encoding="utf8", term=1.5)),
        (ProcessXor, dict(padfunc=object(), subcon=Int16ub)),
        (ProcessXor, dict(padfunc=lambda ctx: 1, subcon=Int16ub)),
    ],
)
def test_unsupported_bytes_or_callable_params_rejected_in_constructor(factory, kwargs):
    with pytest.raises(TypeError) as exc_info:
        factory(**kwargs)
    assert not isinstance(exc_info.value, CompilationError)


@pytest.mark.parametrize("kind", sorted(RAISE_KINDS))
def test_evil_bytes_protocol_exception_propagates_unchanged(kind):
    exc = RAISE_KINDS[kind]()

    class Evil:
        def __bytes__(self):
            raise exc

    with pytest.raises(RAISE_KINDS[kind]) as exc_info:
        Aligned(4, Int16ub, pattern=Evil())
    assert exc_info.value is exc


def test_process_xor_still_accepts_expressions_untouched():
    padref = field(Byte)

    @dataclass
    class P(StructMixin):
        pad: int = padref
        data: Any = field(ProcessXor(padref, Int16ub))

    assert P(pad=0xF0, data=0xF00F).build() == b"\xf0\x00\xff"
    assert P.parse(b"\xf0\x00\xff").data == 0xF00F


def test_lookup_tables_are_copied_to_exact_dict_and_values_normalized():
    class MyDict(dict):
        pass

    e = Enum(Int8ub, MyDict(one=Kind.A, two=IndexLike(2)))
    assert type(e.encmapping) is dict and e.encmapping == {"one": 1, "two": 2}
    assert all(type(v) is int for v in e.encmapping.values())
    assert set(e.decmapping) == {1, 2}
    assert all(type(k) is int for k in e.decmapping)
    assert [type(v).__name__ for v in e.decmapping.values()] == ["EnumIntegerString"] * 2

    fe = FlagsEnum(Byte, MyDict(one=Kind.A, two=IntSub(2)))
    assert type(fe.flags) is dict and fe.flags == {"one": 1, "two": 2}
    assert all(type(v) is int for v in fe.flags.values())

    m = Mapping(Int8ub, MyDict({Kind.B: "x"}))
    assert type(m.decmapping) is dict and m.decmapping == {2: "x"}
    assert type(next(iter(m.decmapping))) is int
    assert m.encmapping == {"x": 2}


def test_enum_invalid_value_rejected_in_constructor():
    with pytest.raises(TypeError) as exc_info:
        Enum(Int8ub, one="1")
    assert "mapping['one']" in str(exc_info.value)
    with pytest.raises(TypeError):
        FlagsEnum(Byte, one=object())
    with pytest.raises(TypeError):
        Mapping(Int8ub, [1, 2])


def test_oneof_noneof_copy_to_exact_frozenset():
    class StrSub(str):
        pass

    v = OneOf(Int8ub, [Kind.A, IntSub(2), 3])
    assert type(v.valids) is frozenset and v.valids == frozenset({1, 2, 3})
    n = NoneOf(Int8ub, (x for x in [Kind.B, StrSub("s")]))
    assert type(n.invalids) is frozenset
    assert n.invalids == frozenset({2, "s"})
    assert all(type(x) is int for x in n.invalids if isinstance(x, int))
    with pytest.raises(TypeError):
        OneOf(Int8ub, "abc")
    with pytest.raises(TypeError):
        NoneOf(Int8ub, object())


def test_checksum_hashfunc_must_be_hashalgo_or_callable():
    from neoconstruct import Checksum

    Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="data")
    Checksum(Bytes(4), lambda d: b"\x00" * 4, bytesfunc="data")
    with pytest.raises(TypeError) as exc_info:
        Checksum(Bytes(4), "sha256", bytesfunc="data")
    assert "hashfunc" in str(exc_info.value)
    assert not isinstance(exc_info.value, CompilationError)


def test_repeat_until_callable_terminator_still_rejected():
    from neoconstruct import RepeatUntil

    with pytest.raises(CompilationError):
        RepeatUntil(lambda e: True, Byte)


def test_union_parsefrom_normalized_but_str_and_none_kept():
    assert Union(Kind.B, raw=Bytes(2)).parsefrom == 2
    assert type(Union(Kind.B, raw=Bytes(2)).parsefrom) is int
    assert Union("raw", raw=Bytes(2)).parsefrom == "raw"
    assert Union(None, raw=Bytes(2)).parsefrom is None
    with pytest.raises(TypeError):
        Union(object(), raw=Bytes(2))


# ---------------------------------------------------------------------------
# 3) parse 入口归一化（L1）
# ---------------------------------------------------------------------------


@dataclass
class Packet(StructMixin):
    a: int = field(Int8ub)
    b: bytes = field(Bytes(2))


@pytest.mark.parametrize(
    "data",
    [b"\x01xy", bytearray(b"\x01xy"), memoryview(b"\x01xy"), BytesLike(b"\x01xy")],
    ids=["bytes", "bytearray", "memoryview", "__bytes__"],
)
def test_parse_normalizes_bytes_like_input(data):
    assert Packet.parse(data) == Packet(a=1, b=b"xy")


@pytest.mark.parametrize("data", ["\x01xy", 123, None, [1, 2], object()])
def test_parse_rejects_non_bytes_like_with_type_error(data):
    with pytest.raises(TypeError) as exc_info:
        Packet.parse(data)
    message = str(exc_info.value)
    assert message.startswith("Packet.parse() expects bytes-like data")
    assert type(data).__name__ in message
    assert not isinstance(exc_info.value, (neoconstruct.ConstructError, Mismatch))


@pytest.mark.parametrize("kind", sorted(RAISE_KINDS))
def test_parse_user_bytes_protocol_exception_propagates_unchanged(kind):
    exc = RAISE_KINDS[kind]()

    class Evil:
        def __bytes__(self):
            raise exc

    with pytest.raises(RAISE_KINDS[kind]) as exc_info:
        Packet.parse(Evil())
    assert exc_info.value is exc


def test_parse_normalization_keeps_truncation_error():
    with pytest.raises(neoconstruct.StreamError):
        Packet.parse(bytearray(b"\x01x"))


# ---------------------------------------------------------------------------
# 4) 运行期兼容（D1）：IntEnum / __index__ / bytes-like build 值
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("value", [Kind.A, IntSub(1), IndexLike(1), True])
def test_build_accepts_int_like_values(value):
    assert Packet(a=value, b=b"xy").build() == b"\x01xy"


@pytest.mark.parametrize("value", [b"xy", bytearray(b"xy"), memoryview(b"xy"), BytesLike(b"xy")])
def test_build_accepts_bytes_like_values(value):
    assert Packet(a=1, b=value).build() == b"\x01xy"


def test_build_accepts_dunder_bytes_value():
    """``__bytes__`` 对象作为运行期 build 值经 Rust normalize 门（BL-03a）归一化。"""
    assert Packet(a=1, b=BytesLike(b"xy")).build() == b"\x01xy"


def test_runtime_index_exception_is_not_swallowed_by_field_root():
    class Bad:
        def __index__(self):
            raise MyExplicit("stop")

    with pytest.raises(MyExplicit):
        Packet(a=Bad(), b=b"xy").build()


def test_select_build_still_splits_candidates_by_value_type():
    text_or_int = Select(Int8ub, CString("utf8"))

    @dataclass
    class P(StructMixin):
        v: Any = field(text_or_int)

    assert P(v=Kind.A).build() == b"\x01"
    assert P(v="ab").build() == b"ab\x00"
    assert P.parse(b"ab\x00").v == 97


def test_runtime_values_with_builtin_type_mismatch_are_data_mismatch():
    """纯类型不匹配仍是 DataMismatch（Select 不改判为用户错误）。"""
    with pytest.raises(neoconstruct.ConstructError) as exc_info:
        Packet(a="1", b=b"xy").build()
    assert getattr(exc_info.value, "category", "data_mismatch") == "data_mismatch"


# ---------------------------------------------------------------------------
# 6) R2 MF-1 / MF-2：Const 值与 Switch cases 归一化
# ---------------------------------------------------------------------------


class StrSub(str):
    pass


def test_const_value_is_normalized_to_exact_builtins():
    assert type(Const(Kind.A, Int8ub).value) is int and Const(Kind.A, Int8ub).value == 1
    assert type(Const(IntSub(7), Int8ub).value) is int and Const(IntSub(7), Int8ub).value == 7
    assert Const(bytearray(b"ab")).value == b"ab" and type(Const(bytearray(b"ab")).value) is bytes
    assert type(Const(BytesLike(b"ab")).value) is bytes
    assert type(Const(StrSub("x"), PaddedString(1, "utf8")).value) is str
    assert Const(None, Int8ub).value is None


def test_const_opaque_object_is_preserved_and_unsupported_builtin_rejected():
    marker = object()
    assert Const(marker, Int8ub).value is marker
    assert Const([1, 2], Int8ub).value == [1, 2]
    for bad in (1j, {1, 2}, frozenset({1}), range(2)):
        with pytest.raises(TypeError) as exc_info:
            Const(bad, Int8ub)
        assert "Const: parameter 'value'" in str(exc_info.value)


@pytest.mark.parametrize(
    "value",
    [Kind.A, IntSub(1), IndexLike(1)],
    ids=["IntEnum", "int_subclass", "__index__"],
)
def test_const_int_like_roundtrip(value):
    @dataclass
    class P(StructMixin):
        magic: int = field(Const(value, Int8ub))

    assert P.parse(b"\x01").magic == 1
    assert P(magic=None).build() == b"\x01"
    assert P(magic=value).build() == b"\x01"
    with pytest.raises(neoconstruct.ConstError):
        P.parse(b"\x02")


@pytest.mark.parametrize("value", [bytearray(b"OK"), BytesLike(b"OK")], ids=["bytearray", "__bytes__"])
def test_const_bytes_like_roundtrip(value):
    @dataclass
    class P(StructMixin):
        magic: bytes = field(Const(value))

    assert P.parse(b"OK").magic == b"OK"
    assert P(magic=None).build() == b"OK"
    with pytest.raises(neoconstruct.ConstError):
        P.parse(b"NO")


def test_switch_cases_keys_normalized_and_hit():
    @dataclass
    class P(StructMixin):
        n: int = field(Int8ub)
        v: Any = field(Switch(n, {Kind.A: Int8ub, IntSub(2): Int16ub}, default=Int32ub))

    assert P.parse(b"\x01\x05").v == 5
    assert P.parse(b"\x02\x00\x06").v == 6
    assert P.parse(b"\x09\x00\x00\x00\x07").v == 7
    assert P(n=Kind.B, v=6).build() == b"\x02\x00\x06"


def test_switch_descriptor_holds_exact_dict_with_exact_keys():
    class MyDict(dict):
        pass

    sw = Switch(1, MyDict({Kind.A: Byte, StrSub("2"): Byte}))
    assert type(sw.cases) is dict
    # BL-08b-2（兼容变化登记）：case key 保留原始对象身份（Enum 成员 / str 子类不再折叠）。
    keys = list(sw.cases)
    assert keys[0] is Kind.A and type(keys[1]) is StrSub
    # 不可哈希的键在构造器抛 TypeError（dict 语义）；非 dict 容器 TypeError 不变。
    with pytest.raises(TypeError):
        Switch(1, {[1]: Byte})
    with pytest.raises(TypeError):
        Switch(1, [1, 2])


# ---------------------------------------------------------------------------
# 5) 表达式参数透传 & 不支持项记录
# ---------------------------------------------------------------------------


def test_expression_params_are_not_normalized():
    nref = field(Int8ub)

    @dataclass
    class P(StructMixin):
        n: int = nref
        data: bytes = field(Bytes(nref))
        items: list = field(Array(nref, Byte))
        name: str = field(PaddedString(nref, "utf8"))

    built = bytes([2, 0, 1, 0, 1]) + b"hi"
    parsed = P.parse(built)
    assert parsed.data == b"\x00\x01" and parsed.items == [0, 1] and parsed.name == "hi"


def test_box_and_metaclass_getattr_are_not_supported():
    """D5：元类级 __getattr__ 伪装的协议在构造器被拒绝（TypeError），不执行。"""

    class Meta(type):
        def __getattr__(cls, name):
            raise AssertionError("metaclass __getattr__ must not be consulted")

    class Box(metaclass=Meta):
        pass

    with pytest.raises(TypeError):
        Bytes(Box())
    with pytest.raises(TypeError):
        Packet.parse(Box())
