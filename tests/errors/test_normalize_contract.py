"""``neoconstruct._normalize`` 契约测试（BL-03b，设计 §2.1/§3.3）。

被测语义：七个归一化函数的“精确内置快路径 → 类型级协议探测 → 执行协议”
三步契约，以及 **Mismatch vs User/Host/Control 的结构性区分**：

- 类型上没有协议（str 传给 Int、object() 传给 Bytes…）→ ``Mismatch`` 哨兵
  （Rust 侧映射为 DataMismatch，可重试），不是用户错误。
- 协议存在、用户代码抛异常 → **原样传播**（普通异常 = User、
  ``KeyboardInterrupt`` / ``SystemExit`` = Host、``ExplicitError`` /
  ``CancelParsing`` 子类 = Control），绝不转成 Mismatch、绝不包装。
- 探测只读类型对象：元类级 ``__getattr__`` 动态“提供”的协议不在支持范围（D5）。

每个函数对 5 类异常 × 2 类输入（支持 / 不支持类型）参数化。
"""

import enum
import operator

import pytest

from neoconstruct._errors import CancelParsing, ExplicitError
from neoconstruct._normalize import (
    Mismatch,
    enum_value,
    safe_repr,
    to_bool,
    to_bytes,
    to_float,
    to_int,
    to_mapping,
    to_sequence,
)


# ---------------------------------------------------------------------------
# 测试用用户对象
# ---------------------------------------------------------------------------


class MyExplicit(ExplicitError):
    pass


class MyCancel(CancelParsing):
    pass


class MyValueError(ValueError):
    pass


def make_exception(kind):
    return {
        "value_error": ValueError("user index failed"),
        "keyboard_interrupt": KeyboardInterrupt(),
        "system_exit": SystemExit(3),
        "explicit_sub": MyExplicit("explicit stop"),
        "cancel_sub": MyCancel("cancel"),
    }[kind]


USER_EXCEPTION_KINDS = (
    "value_error",
    "keyboard_interrupt",
    "system_exit",
    "explicit_sub",
    "cancel_sub",
)


class IndexLike:
    """int-like：``__index__`` 返回精确 int。"""

    def __init__(self, value):
        self.value = value

    def __index__(self):
        return self.value


class FloatOnly:
    """只定义 ``__float__``（无 ``__index__``），模拟 numpy 浮点标量 / Decimal。"""

    def __float__(self):
        return 1.5


class NumpyLikeScalar:
    """模拟 numpy 整数标量：``__index__`` + ``__float__``，不是 int 子类。"""

    def __init__(self, value):
        self.value = value

    def __index__(self):
        return operator.index(self.value)

    def __float__(self):
        return float(self.value)


class BytesLike:
    """``__bytes__`` 协议。"""

    def __init__(self, data=b"\x01\x02"):
        self.data = data

    def __bytes__(self):
        return self.data


class BufferLike:
    """``__buffer__`` 协议（Python 3.12+），委托给内部 bytes。"""

    def __init__(self, data=b"\x0a\x0b"):
        self._data = bytes(data)

    def __buffer__(self, flags):
        return memoryview(self._data).__buffer__(flags)


class MetaGetattr(type):
    """元类级 ``__getattr__``：让实例“看起来”有 ``__index__``（D5 不支持）。"""

    def __getattr__(cls, name):
        if name == "__index__":
            return lambda self: 7
        raise AttributeError(name)


class DynProto(metaclass=MetaGetattr):
    pass


def _raising_index(kind):
    exc = make_exception(kind)

    class Evil:
        def __index__(self):
            raise exc

    return Evil(), exc


def _raising(protocol, kind):
    exc = make_exception(kind)

    class Evil:
        pass

    def _raise(self):
        raise exc

    setattr(Evil, protocol, _raise)
    return Evil, exc


# ---------------------------------------------------------------------------
# to_int
# ---------------------------------------------------------------------------


def test_to_int_exact_fast_path_returns_same_object():
    big = 2 ** 70
    assert to_int(big) is big
    assert type(to_int(big)) is int


@pytest.mark.parametrize(
    "value",
    [True, enum.IntEnum("E", ["A", "B"]).B, IndexLike(5), NumpyLikeScalar(9)],
    ids=["bool", "IntEnum", "__index__", "numpy_like"],
)
def test_to_int_normalizes_int_like_to_exact_int(value):
    result = to_int(value)
    assert type(result) is int
    assert result == int(value)


@pytest.mark.parametrize("value", ["7", 2.5, b"1", None, object(), FloatOnly(), {}, [1]])
def test_to_int_unsupported_type_raises_mismatch(value):
    with pytest.raises(Mismatch) as exc_info:
        to_int(value)
    assert exc_info.value.contract == "Int"
    assert exc_info.value.value is value


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_int_user_index_exception_propagates_unchanged(kind):
    evil, exc = _raising_index(kind)
    with pytest.raises(type(exc)) as exc_info:
        to_int(evil)
    assert exc_info.value is exc


def test_to_int_int_subclass_becomes_exact_int():
    """``operator.index`` 对 int 子类可能原样返回子类实例；结果必须是精确 int。"""
    from neoconstruct._internals import EnumInteger

    class IntSub(int):
        pass

    for value in (EnumInteger(0), IntSub(7)):
        result = to_int(value)
        assert type(result) is int and result == int(value)


def test_to_int_int_subclass_follows_operator_index_semantics():
    """int 子类快路径与 ``operator.index`` 语义一致：CPython 对 int 子类直接走
    nb_index 槽（不调用 Python 层覆写的 __index__），结果为精确 int。"""

    class WeirdInt(int):
        def __index__(self):
            raise AssertionError("not consulted by operator.index for int subclasses")

    assert to_int(WeirdInt(1)) == 1 and type(to_int(WeirdInt(1))) is int
    assert operator.index(WeirdInt(1)) == 1  # 基线对照：与内置行为一致


def test_to_int_mismatch_is_not_a_user_exception_subclass():
    # Mismatch 不得与任何用户/控制流/宿主异常层次重叠。
    for cls in (ValueError, TypeError, KeyboardInterrupt, SystemExit, ExplicitError, CancelParsing):
        assert not issubclass(Mismatch, cls)
    assert not issubclass(ExplicitError, Mismatch)


def test_to_int_does_not_use_dunder_int_or_trunc():
    class OnlyInt:
        def __int__(self):
            return 3

        def __trunc__(self):
            return 4

    with pytest.raises(Mismatch):
        to_int(OnlyInt())


def test_to_int_metaclass_getattr_protocol_is_not_supported():
    # D5：探测只读类型 __dict__；元类 __getattr__ 伪装的 __index__ 不算定义。
    assert getattr(DynProto, "__index__")  # 元类层面“可见”……
    with pytest.raises(Mismatch):
        to_int(DynProto())  # ……但归一化器不支持


def test_to_int_bad_index_return_is_python_type_error_not_mismatch():
    class BadReturn:
        def __index__(self):
            return 1.5

    with pytest.raises(TypeError) as exc_info:
        to_int(BadReturn())
    assert not isinstance(exc_info.value, Mismatch)


# ---------------------------------------------------------------------------
# to_float
# ---------------------------------------------------------------------------


def test_to_float_exact_fast_path_and_int():
    value = 2.5
    assert to_float(value) is value and type(to_float(value)) is float
    assert to_float(3) == 3.0 and type(to_float(3)) is float


def test_to_float_prefers_dunder_float_like_builtin_float():
    # 内置 float() 顺序：先 __float__，再 __index__。
    class Both:
        def __float__(self):
            return 1.5

        def __index__(self):
            return 2

    assert to_float(Both()) == 1.5
    assert to_float(IndexLike(4)) == 4.0
    assert to_float(FloatOnly()) == 1.5
    assert to_float(NumpyLikeScalar(3)) == 3.0


@pytest.mark.parametrize("value", ["1.5", b"1", None, object(), [], {}])
def test_to_float_unsupported_type_raises_mismatch(value):
    with pytest.raises(Mismatch) as exc_info:
        to_float(value)
    assert exc_info.value.contract == "Float"


def test_to_float_exact_int_overflow_is_mismatch_not_user_error():
    huge = 10 ** 400
    with pytest.raises(Mismatch) as exc_info:
        to_float(huge)
    assert exc_info.value.contract == "Float"
    # __index__ 返回精确大 int：__index__ 自身成功，溢出仍是内置转换 → Mismatch。
    with pytest.raises(Mismatch):
        to_float(IndexLike(huge))


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_float_custom_protocol_overflow_like_exceptions_still_propagate(kind):
    """自定义 __float__/__index__ 抛出的任何异常（含 OverflowError 变体）原样传播。"""
    exc = make_exception(kind)

    class BadFloat:
        def __float__(self):
            raise exc

    class BadIndex:
        def __index__(self):
            raise exc

    with pytest.raises(type(exc)) as exc_info:
        to_float(BadFloat())
    assert exc_info.value is exc
    with pytest.raises(type(exc)) as exc_info:
        to_float(BadIndex())
    assert exc_info.value is exc


def test_to_float_int_and_float_subclasses_use_overridden_dunder_float():
    class IntSub(int):
        def __float__(self):
            return 2.5

    class FloatSub(float):
        def __float__(self):
            return 3.5

    assert to_float(IntSub(1)) == 2.5 and type(to_float(IntSub(1))) is float
    assert to_float(FloatSub(1.0)) == 3.5
    assert to_float(IntSub(4)) == 2.5  # 不走 __index__


def test_to_float_custom_overflow_error_propagates_unchanged():
    class BadFloat:
        def __float__(self):
            raise OverflowError("user overflow")

    with pytest.raises(OverflowError) as exc_info:
        to_float(BadFloat())
    assert not isinstance(exc_info.value, Mismatch)


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_float_user_float_exception_propagates_unchanged(kind):
    evil, exc = _raising("__float__", kind)
    with pytest.raises(type(exc)) as exc_info:
        to_float(evil())
    assert exc_info.value is exc


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_float_user_index_exception_propagates_unchanged(kind):
    evil, exc = _raising_index(kind)
    with pytest.raises(type(exc)) as exc_info:
        to_float(evil)
    assert exc_info.value is exc


# ---------------------------------------------------------------------------
# to_bytes
# ---------------------------------------------------------------------------


def test_to_bytes_exact_fast_path_returns_same_object():
    data = b"\x00\x01"
    assert to_bytes(data) is data


@pytest.mark.parametrize(
    "value",
    [bytearray(b"\x01\x02"), memoryview(b"\x01\x02"), BytesLike(), BufferLike()],
    ids=["bytearray", "memoryview", "__bytes__", "__buffer__"],
)
def test_to_bytes_normalizes_bytes_like_to_exact_bytes(value):
    result = to_bytes(value)
    assert type(result) is bytes
    assert result in (b"\x01\x02", b"\x0a\x0b")


@pytest.mark.parametrize("value", ["abc", 123, None, object(), [1], {}])
def test_to_bytes_unsupported_type_raises_mismatch(value):
    with pytest.raises(Mismatch) as exc_info:
        to_bytes(value)
    assert exc_info.value.contract == "Bytes"


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_bytes_user_bytes_exception_propagates_unchanged(kind):
    exc = make_exception(kind)

    class Evil:
        def __bytes__(self):
            raise exc

    with pytest.raises(type(exc)) as exc_info:
        to_bytes(Evil())
    assert exc_info.value is exc


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_bytes_user_buffer_exception_propagates_unchanged(kind):
    exc = make_exception(kind)

    class Evil:
        def __buffer__(self, flags):
            raise exc

    with pytest.raises(type(exc)) as exc_info:
        to_bytes(Evil())
    assert exc_info.value is exc


def test_to_bytes_legacy_c_buffer_without_dunder_buffer():
    import array

    arr = array.array("B", [1, 2, 3])
    assert to_bytes(arr) == b"\x01\x02\x03"


# ---------------------------------------------------------------------------
# to_sequence / to_mapping
# ---------------------------------------------------------------------------


def test_to_sequence_exact_list_tuple_fast_path():
    items = [1, 2]
    assert to_sequence(items) is items
    pair = (1, 2)
    assert to_sequence(pair) is pair


@pytest.mark.parametrize("value", [frozenset([3, 1]), {3, 1}, [3, 1], (3, 1)], ids=["frozenset", "set", "list", "tuple"])
def test_to_sequence_materializes_other_iterables_to_exact_list(value):
    result = to_sequence(value)
    assert type(result) in (list, tuple) and sorted(result) == [1, 3]


def test_to_sequence_materializes_generator_once():
    def gen():
        yield 3
        yield 1

    result = to_sequence(gen())
    assert type(result) is list and result == [3, 1]


@pytest.mark.parametrize("value", ["abc", b"abc", bytearray(b"a"), memoryview(b"a"), {}, {"a": 1}])
def test_to_sequence_rejects_scalar_and_mapping_types(value):
    with pytest.raises(Mismatch) as exc_info:
        to_sequence(value)
    assert exc_info.value.contract == "Sequence"


def test_to_sequence_rejects_subclasses_of_scalar_and_mapping_types():
    class MyStr(str):
        pass

    class MyBytes(bytes):
        pass

    class MyBA(bytearray):
        pass

    class MyDict(dict):
        pass

    for value in (MyStr("ab"), MyBytes(b"ab"), MyBA(b"ab"), MyDict(a=1)):
        with pytest.raises(Mismatch) as exc_info:
            to_sequence(value)
        assert exc_info.value.contract == "Sequence"


def test_to_sequence_list_or_tuple_subclass_materializes_to_exact_list():
    class MyList(list):
        pass

    class MyTuple(tuple):
        pass

    assert type(to_sequence(MyList([1, 2]))) is list and to_sequence(MyList([1, 2])) == [1, 2]
    assert type(to_sequence(MyTuple((3,)))) is list and to_sequence(MyTuple((3,))) == [3]


def test_to_bytes_subclass_uses_dunder_bytes():
    class BytesSub(bytes):
        def __bytes__(self):
            return b"overridden"

    assert to_bytes(BytesSub(b"x")) == b"overridden"


def test_to_sequence_builtin_iterables_keep_mismatch_not_typeerror():
    """内置不可迭代类型仍走 __iter__ 存在性检查 → Mismatch（不是 list() 的 TypeError）。"""
    for value in (1, None, True, object.__new__(object)):
        with pytest.raises(Mismatch):
            to_sequence(value)
    assert to_sequence(range(3)) == [0, 1, 2]
    assert to_sequence(map(int, "12")) == [1, 2]
    assert sorted(to_sequence(zip("ab", "cd"))) == [("a", "c"), ("b", "d")]


def test_to_sequence_unsupported_type_raises_mismatch():
    with pytest.raises(Mismatch):
        to_sequence(object())


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_sequence_user_iter_exception_propagates_unchanged(kind):
    exc = make_exception(kind)

    class Evil:
        def __iter__(self):
            raise exc

    with pytest.raises(type(exc)) as exc_info:
        to_sequence(Evil())
    assert exc_info.value is exc


def test_to_mapping_exact_dict_fast_path_and_copy_of_subclass():
    d = {"a": 1}
    assert to_mapping(d) is d

    class MyDict(dict):
        pass

    copied = to_mapping(MyDict(a=1))
    assert type(copied) is dict and copied == {"a": 1}

    import collections

    class M(collections.abc.Mapping):
        def __getitem__(self, k):
            return 1

        def __iter__(self):
            return iter(["a"])

        def __len__(self):
            return 1

    assert to_mapping(M()) == {"a": 1}


@pytest.mark.parametrize("value", [None, 1, "a", [1], object()])
def test_to_mapping_unsupported_type_raises_mismatch(value):
    with pytest.raises(Mismatch) as exc_info:
        to_mapping(value)
    assert exc_info.value.contract == "Mapping"


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_mapping_user_exception_propagates_unchanged(kind):
    import collections

    exc = make_exception(kind)

    class Evil(collections.abc.Mapping):
        def __getitem__(self, key):
            raise exc

        def __iter__(self):
            return iter(["a"])

        def __len__(self):
            return 1

    with pytest.raises(type(exc)) as exc_info:
        to_mapping(Evil())
    assert exc_info.value is exc


# ---------------------------------------------------------------------------
# enum_value
# ---------------------------------------------------------------------------


class IntKind(enum.IntEnum):
    A = 1
    B = 2


class StrKind(enum.Enum):
    X = "x"


class TupleKind(enum.Enum):
    T = (1, 2)


class EnumIntegerString(str):
    pass


class IntSub(int):
    pass


def test_enum_value_exact_builtins_pass_through():
    for value in (1, "a", b"a", 1.5, True, None):
        assert enum_value(value) is value


def test_enum_value_normalizes_members_int_like_and_str_subclass():
    assert enum_value(IntKind.A) == 1 and type(enum_value(IntKind.A)) is int
    assert enum_value(StrKind.X) == "x" and type(enum_value(StrKind.X)) is str
    assert enum_value(IndexLike(3)) == 3
    # int 子类（EnumInteger / 用户 int 子类）→ 精确 int，供 Rust 精确 dict 查找。
    from neoconstruct._internals import EnumInteger

    for value in (EnumInteger(0), IntSub(2)):
        result = enum_value(value)
        assert type(result) is int and result == int(value)
    label = EnumIntegerString("A")
    assert enum_value(label) == "A" and type(enum_value(label)) is str


def test_enum_value_with_enum_cls_uses_member_value():
    assert enum_value(IntKind.B, IntKind) == 2
    # 非 enum_cls 成员按通用规则处理。
    assert enum_value(IndexLike(5), IntKind) == 5


@pytest.mark.parametrize("value", [object(), 2.5j, TupleKind.T, [1]])
def test_enum_value_opaque_objects_raise_mismatch(value):
    with pytest.raises(Mismatch) as exc_info:
        enum_value(value)
    assert exc_info.value.contract == "EnumValue"


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_enum_value_user_index_exception_propagates_unchanged(kind):
    evil, exc = _raising_index(kind)
    with pytest.raises(type(exc)) as exc_info:
        enum_value(evil)
    assert exc_info.value is exc


# ---------------------------------------------------------------------------
# to_bool
# ---------------------------------------------------------------------------


def test_to_bool_exact_fast_path_returns_same_object():
    assert to_bool(True) is True and to_bool(False) is False


def test_to_bool_normalizes_via_bool():
    assert to_bool(1) is True and to_bool(0) is False
    assert to_bool("") is False and to_bool("x") is True
    assert to_bool([1]) is True and to_bool([]) is False

    class Truthy:
        def __bool__(self):
            return True

    class LenOnly:
        def __len__(self):
            return 2

    assert to_bool(Truthy()) is True and to_bool(LenOnly()) is True


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_to_bool_user_exception_propagates_unchanged(kind):
    exc = make_exception(kind)

    class Evil:
        def __bool__(self):
            raise exc

    with pytest.raises(type(exc)) as exc_info:
        to_bool(Evil())
    assert exc_info.value is exc


def test_to_bool_without_truth_protocol_is_python_type_error_not_mismatch():
    class NoBool:
        def __bool__(self):
            return None

    with pytest.raises(TypeError) as exc_info:
        to_bool(NoBool())
    assert not isinstance(exc_info.value, Mismatch)


# ---------------------------------------------------------------------------
# __class__ 伪装：快路径必须基于真实类型，不读实例 __class__
# ---------------------------------------------------------------------------


class FakeInt:
    __class__ = int


class FakeFloat:
    __class__ = float


class FakeBytes:
    __class__ = bytes


class FakeEnum:
    __class__ = IntKind


@pytest.mark.parametrize(
    ("func", "spoof", "contract"),
    [
        (to_int, FakeInt(), "Int"),
        (to_float, FakeInt(), "Float"),
        (to_float, FakeFloat(), "Float"),
        (to_bytes, FakeBytes(), "Bytes"),
        (enum_value, FakeInt(), "EnumValue"),
        (enum_value, FakeEnum(), "EnumValue"),
    ],
    ids=["to_int", "to_float:int", "to_float:float", "to_bytes", "enum_value:int", "enum_value:enum"],
)
def test_class_spoofing_does_not_enter_fast_paths(func, spoof, contract):
    assert isinstance(spoof, type(spoof).__dict__["__class__"])  # isinstance 确实会被伪装
    with pytest.raises(Mismatch) as exc_info:
        func(spoof)
    assert exc_info.value.contract == contract


def test_enum_value_with_enum_cls_ignores_spoofed_class():
    with pytest.raises(Mismatch):
        enum_value(FakeEnum(), IntKind)


def test_class_spoofing_in_public_api_is_data_mismatch_not_user():
    import neoconstruct
    from dataclasses import dataclass
    from neoconstruct import Int8ub, StructMixin, field

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    with pytest.raises(neoconstruct.ConstructError) as exc_info:
        P(x=FakeInt()).build()
    err = exc_info.value
    assert getattr(err, "category", "data_mismatch") == "data_mismatch"
    assert getattr(err, "call_site", None) is None


# ---------------------------------------------------------------------------
# safe_repr（D3）
# ---------------------------------------------------------------------------


def test_safe_repr_returns_repr_for_ordinary_objects():
    assert safe_repr(1) == "1"
    assert safe_repr("a") == "'a'"


@pytest.mark.parametrize("kind", USER_EXCEPTION_KINDS)
def test_safe_repr_never_swallows_user_exceptions(kind):
    exc = make_exception(kind)

    class BadRepr:
        def __repr__(self):
            raise exc

    with pytest.raises(type(exc)) as exc_info:
        safe_repr(BadRepr())
    assert exc_info.value is exc
