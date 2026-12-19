"""声明协议校验回归（DEC-14 / FR-DESC-14 / AC-DESC-14）。

历史缺口：缺 @dataclass 的 StructMixin 子类可静默 compile/parse；带
InitVar 的类可静默 parse；带参 ``__post_init__`` 到 parse 才由 Rust 调用时抛
裸 TypeError（包成 GenericConstructError）；``@dataclass(slots=True)`` 的
错误信息没有明确指向 slots=True。

本文件锁定：缺 @dataclass、InitVar、带参 ``__post_init__``、slots 的声明在
编译期或首次 parse/build 前得到带原因的 ``CompilationError``；合法的
@dataclass（含无参/带默认参数 ``__post_init__``）不受影响。
"""

import textwrap
from dataclasses import InitVar, dataclass

import pytest

from neoconstruct import (
    BitStructMixin,
    BitsInteger,
    CompilationError,
    Int8ub,
    StructMixin,
    field,
)


# ---------------------------------------------------------------------------
# 缺 @dataclass
# ---------------------------------------------------------------------------


def test_missing_dataclass_rejected_on_first_parse():
    """缺 @dataclass：编译阶段（装饰器前）不知道，但首次 parse 前必须拒绝。"""
    class NoDataclass(StructMixin):
        x: int = field(Int8ub)

    assert NoDataclass._construct_compiled is not None
    with pytest.raises(CompilationError) as exc_info:
        NoDataclass.parse(b"\x01")

    message = str(exc_info.value)
    assert "NoDataclass" in message
    assert "@dataclass" in message


def test_missing_dataclass_rejected_on_first_build():
    class NoDataclass(StructMixin):
        x: int = field(Int8ub)

    obj = object.__new__(NoDataclass)
    obj.x = 1
    with pytest.raises(CompilationError, match="@dataclass"):
        obj.build()


def test_missing_dataclass_rejected_for_bitstruct():
    class NoDataclassBits(BitStructMixin):
        x: int = field(BitsInteger(8))

    with pytest.raises(CompilationError, match="@dataclass"):
        NoDataclassBits.parse(b"\x01")


def test_missing_dataclass_nested_class_rejected_at_outer_compile():
    """内层 StructMixin 类缺 @dataclass → 外层类定义/编译时即拒绝（不是静默嵌套）。"""
    class Inner(StructMixin):
        x: int = field(Int8ub)

    with pytest.raises(CompilationError, match="@dataclass"):
        @dataclass
        class Outer(StructMixin):
            inner: Inner = field(Inner)


# ---------------------------------------------------------------------------
# InitVar
# ---------------------------------------------------------------------------


def test_initvar_rejected_at_class_definition():
    """InitVar 伪字段不受支持：parse 绕过 __init__，无法提供 InitVar 值。"""
    with pytest.raises(CompilationError) as exc_info:
        @dataclass
        class WithInitVar(StructMixin):
            x: int = field(Int8ub)
            scale: InitVar[int] = 1

            def __post_init__(self, scale):
                self.x = self.x * scale

    message = str(exc_info.value)
    assert "InitVar" in message
    assert "scale" in message


def test_initvar_without_post_init_rejected():
    """InitVar 即使没有被 __post_init__ 消费也必须拒绝（不能静默 parse）。"""
    with pytest.raises(CompilationError, match="InitVar"):
        @dataclass
        class WithInitVar(StructMixin):
            x: int = field(Int8ub)
            seed: InitVar[int] = 0


def test_initvar_string_annotation_rejected():
    """PEP 563 字符串注解（from __future__ import annotations）同样识别。"""
    namespace = {
        "dataclass": dataclass,
        "InitVar": InitVar,
        "StructMixin": StructMixin,
        "field": field,
        "Int8ub": Int8ub,
    }
    source = textwrap.dedent(
        """
        @dataclass
        class StrInitVar(StructMixin):
            x: int = field(Int8ub)
            extra: "InitVar[int]" = 0
        """
    )
    with pytest.raises(CompilationError, match="InitVar"):
        exec(source, namespace)


# ---------------------------------------------------------------------------
# 带参 __post_init__
# ---------------------------------------------------------------------------


def test_parameterized_post_init_rejected_at_class_definition():
    """parse 只调用无参 __post_init__()；带必需参数应在类定义/编译期拒绝。"""
    with pytest.raises(CompilationError) as exc_info:
        @dataclass
        class BadPostInit(StructMixin):
            x: int = field(Int8ub)

            def __post_init__(self, extra):
                self.x += extra

    message = str(exc_info.value)
    assert "BadPostInit" in message
    assert "__post_init__" in message
    assert "extra" in message


def test_post_init_with_default_parameters_is_allowed():
    """带默认参数 / *args / **kwargs 的无参调用合法，不应误拒。"""
    @dataclass
    class GoodPostInit(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self, extra=1, *args, **kwargs):
            self.x += extra

    parsed = GoodPostInit.parse(b"\x01")
    assert parsed.x == 2


def test_noarg_post_init_still_called_on_parse_and_construct():
    calls = []

    @dataclass
    class GoodPostInit(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self):
            calls.append(self.x)

    parsed = GoodPostInit.parse(b"\x05")
    assert parsed.x == 5
    assert calls == [5]
    assert GoodPostInit(x=7).build() == b"\x07"
    assert calls == [5, 7]


def test_staticmethod_post_init_with_required_arg_rejected():
    """staticmethod __post_init__ 不绑定 self：lambda v 的 v 仍是必需参数 → 拒绝。

    旧检查把 ``(None,)`` 也试 bind（想兼容普通方法的 self），会误把
    ``staticmethod(lambda v: v)`` 当作可无参调用而放过。
    """
    with pytest.raises(CompilationError) as exc_info:
        @dataclass
        class BadStaticPostInit(StructMixin):
            x: int = field(Int8ub)
            __post_init__ = staticmethod(lambda v: v)

    message = str(exc_info.value)
    assert "BadStaticPostInit" in message
    assert "__post_init__" in message
    assert "v" in message


def test_classmethod_post_init_with_required_arg_rejected():
    """classmethod __post_init__ 只绑定 cls：额外必需参数仍是缺参 → 拒绝。"""
    with pytest.raises(CompilationError) as exc_info:
        @dataclass
        class BadClassPostInit(StructMixin):
            x: int = field(Int8ub)

            @classmethod
            def __post_init__(cls, extra):
                pass

    message = str(exc_info.value)
    assert "__post_init__" in message
    assert "extra" in message


def test_staticmethod_post_init_without_required_arg_allowed():
    calls = []

    @dataclass
    class GoodStaticPostInit(StructMixin):
        x: int = field(Int8ub)
        __post_init__ = staticmethod(lambda: calls.append("called"))

    parsed = GoodStaticPostInit.parse(b"\x01")
    assert parsed.x == 1
    assert calls == ["called"]


def test_classmethod_post_init_without_required_arg_allowed():
    calls = []

    @dataclass
    class GoodClassPostInit(StructMixin):
        x: int = field(Int8ub)

        @classmethod
        def __post_init__(cls):
            calls.append(cls.__name__)

    parsed = GoodClassPostInit.parse(b"\x02")
    assert parsed.x == 2
    assert calls == ["GoodClassPostInit"]


def test_staticmethod_and_classmethod_post_init_with_default_args_allowed():
    @dataclass
    class GoodStaticDefault(StructMixin):
        x: int = field(Int8ub)
        __post_init__ = staticmethod(lambda extra=0: extra)

    @dataclass
    class GoodClassDefault(StructMixin):
        x: int = field(Int8ub)

        @classmethod
        def __post_init__(cls, extra=0):
            pass

    assert GoodStaticDefault.parse(b"\x01").x == 1
    assert GoodClassDefault.parse(b"\x02").x == 2


def test_callable_object_post_init_without_required_args_allowed():
    """callable 对象（非描述符）的无参 __call__ 仍可作 __post_init__。"""

    class NoArgsPostInit:
        def __call__(self):
            pass

    @dataclass
    class WithCallablePostInit(StructMixin):
        x: int = field(Int8ub)
        __post_init__ = NoArgsPostInit()

    assert WithCallablePostInit.parse(b"\x01").x == 1


def test_post_init_keyword_only_with_default_allowed():
    @dataclass
    class GoodKeywordOnly(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self, *, k=1):
            self.x += k

    assert GoodKeywordOnly.parse(b"\x01").x == 2


def test_post_init_positional_only_required_rejected():
    with pytest.raises(CompilationError, match="__post_init__"):
        @dataclass
        class BadPositionalOnly(StructMixin):
            x: int = field(Int8ub)

            def __post_init__(self, k, /):
                pass


# ---------------------------------------------------------------------------
# slots
# ---------------------------------------------------------------------------


def test_dataclass_slots_true_rejected_at_class_definition():
    """@dataclass(slots=True) 重新创建的类没有 __dict__，不能注入字段。"""
    with pytest.raises(CompilationError) as exc_info:
        @dataclass(slots=True)
        class Slotted(StructMixin):
            x: int = field(Int8ub)

    message = str(exc_info.value)
    assert "Slotted" in message
    assert "slots" in message.lower()


def test_manual_empty_slots_rejected_at_class_definition():
    with pytest.raises(CompilationError, match="slots"):
        @dataclass
        class ManualSlots(StructMixin):
            __slots__ = ()
            x: int = field(Int8ub)
