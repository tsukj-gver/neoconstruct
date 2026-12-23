"""Python 公开契约回归：延迟编译的异常分派 + pyclass 规范 ``__module__``。

锁定两项契约：

1. ``_compile_schema_for_class`` 仅在真正的"前向引用未解析"
   （``UnresolvedReferenceError``）时安装延迟桩；其他异常一律重抛，
   不得根据异常消息子串（``"unresolved"`` / ``"未解析"``）猜测错误类型。
2. Rust pyclass（四个描述符类与 ``CompiledSchema``）的 ``__module__`` 为
   公开可导入的规范模块名 ``neoconstruct``（不再是上游 ``construct`` 或
   ``builtins``）；repr、pickle 与 ``_is_protocol_descriptor`` 仍正常。
"""

import dataclasses
import pickle
from dataclasses import dataclass

import pytest

import neoconstruct
import neoconstruct._mixin as mixin
from neoconstruct import (
    BitsInteger,
    Bytes,
    BytesDescriptor,
    BytesInteger,
    BytesIntegerDescriptor,
    CompilationError,
    CompiledSchema,
    ConstructError,
    FormatFieldDescriptor,
    GreedyBytes,
    GreedyBytesDescriptor,
    Int8ub,
    StructMixin,
    UnresolvedReferenceError,
    field,
)
from neoconstruct._mixin import _is_protocol_descriptor

PYCLASS_MODULE = "neoconstruct"


# ---------------------------------------------------------------------------
# 1. 延迟编译：只捕获 UnresolvedReferenceError，不按消息子串判断
# ---------------------------------------------------------------------------


def test_unresolved_reference_error_installs_lazy_stubs(monkeypatch):
    """真正的前向引用未解析 → 安装延迟桩（parse/build 被替换）。"""
    compile_calls = []
    install_calls = []
    real_install = mixin._install_lazy_stubs

    def fake_compile_schema(cls, field_names, subcons, **kwargs):
        compile_calls.append(cls)
        raise UnresolvedReferenceError(
            "class 'Later' is still a lazy stub, forward reference unresolved"
        )

    def spy_install(cls):
        install_calls.append(cls)
        real_install(cls)

    monkeypatch.setattr(mixin, "_compile_schema", fake_compile_schema)
    monkeypatch.setattr(mixin, "_install_lazy_stubs", spy_install)

    @dataclass
    class Deferred(StructMixin):
        x: int = field(Int8ub)

    assert compile_calls == [Deferred]
    assert install_calls == [Deferred]
    assert Deferred._construct_compiled is None
    # 延迟桩方法确实挂到了类上（不是 StructMixin 的普通 parse/build）。
    assert Deferred.__dict__["parse"].__name__ == "_lazy_parse"
    assert Deferred.__dict__["build"].__name__ == "_lazy_build"

    # 首次 parse 触发重试编译；仍报 UnresolvedReferenceError（原始类型不被改写）。
    with pytest.raises(UnresolvedReferenceError):
        Deferred.parse(b"\x01")
    assert compile_calls == [Deferred, Deferred]


def test_lazy_stub_retry_compiles_and_removes_stubs(monkeypatch):
    """延迟桩重试成功后存下编译产物，并删除桩回到普通 parse/build。"""
    real_compile_schema = mixin._compile_schema
    attempts = []

    def flaky_compile_schema(cls, field_names, subcons, **kwargs):
        attempts.append(cls.__name__)
        if len(attempts) == 1:
            raise UnresolvedReferenceError("forward reference unresolved")
        return real_compile_schema(cls, field_names, subcons, **kwargs)

    monkeypatch.setattr(mixin, "_compile_schema", flaky_compile_schema)

    @dataclass
    class Deferred(StructMixin):
        x: int = field(Int8ub)

    assert attempts == ["Deferred"]
    assert Deferred._construct_compiled is None
    assert "parse" in Deferred.__dict__

    parsed = Deferred.parse(b"\x05")
    assert parsed.x == 5
    assert attempts == ["Deferred", "Deferred"]
    assert Deferred._construct_compiled is not None
    # 延迟桩已删除：类上的 parse/build 不再是 _lazy_*；阶段 A 性能修复后
    # 桩删除即绑定无声明检查的快路径（_fast_parse/_fast_build）。
    assert Deferred.__dict__["parse"].__func__._neoconstruct_fast_path == "parse"
    assert Deferred.__dict__["build"]._neoconstruct_fast_path == "build"
    assert parsed.build() == b"\x05"


def test_ordinary_compilation_error_propagates_without_lazy_stub(monkeypatch):
    """普通 CompilationError（消息不含 unresolved）→ 原样重抛，不装延迟桩。"""
    install_calls = []

    def fake_compile_schema(*args, **kwargs):
        raise CompilationError("unknown descriptor at field 'x'")

    monkeypatch.setattr(mixin, "_compile_schema", fake_compile_schema)
    monkeypatch.setattr(
        mixin, "_install_lazy_stubs", lambda cls: install_calls.append(cls)
    )

    with pytest.raises(CompilationError, match="unknown descriptor"):
        @dataclass
        class Broken(StructMixin):
            x: int = field(Int8ub)

    assert install_calls == []


@pytest.mark.parametrize(
    "exc",
    [
        RuntimeError("unresolved host dependency"),
        RuntimeError("内部状态未解析"),
        ConstructError("unresolved class reference"),
        CompilationError("unresolved name in expression"),
    ],
    ids=[
        "runtime-error-unresolved",
        "runtime-error-cjk",
        "construct-error-unresolved",
        "compilation-error-unresolved",
    ],
)
def test_unrelated_exception_with_unresolved_wording_is_not_swallowed(
    monkeypatch, exc
):
    """无关异常即使消息含 "unresolved"/"未解析" 也必须原样重抛。"""
    install_calls = []

    def fake_compile_schema(*args, **kwargs):
        raise exc

    monkeypatch.setattr(mixin, "_compile_schema", fake_compile_schema)
    monkeypatch.setattr(
        mixin, "_install_lazy_stubs", lambda cls: install_calls.append(cls)
    )

    with pytest.raises(type(exc)) as exc_info:
        @dataclass
        class Broken(StructMixin):
            x: int = field(Int8ub)

    # 同一个异常对象被重抛（没有被吞掉后改装成延迟桩）。
    assert exc_info.value is exc
    assert install_calls == []


# ---------------------------------------------------------------------------
# 2. pyclass 规范模块名 + repr / pickle
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("class_name", "instance"),
    [
        ("FormatFieldDescriptor", Int8ub),
        ("BytesDescriptor", Bytes(4)),
        ("GreedyBytesDescriptor", GreedyBytes),
        ("BytesIntegerDescriptor", BytesInteger(3)),
    ],
)
def test_descriptor_pyclass_module_is_public_canonical_module(
    class_name, instance
):
    """描述符 pyclass 的 __module__/__qualname__ 指向公开包路径。"""
    cls = type(instance)
    assert cls.__name__ == class_name
    assert cls.__qualname__ == class_name
    assert cls.__module__ == PYCLASS_MODULE
    # 规范模块的顶层可查（pickle 靠 module + qualname 定位类型）。
    assert getattr(neoconstruct, class_name) is cls
    assert pickle.loads(pickle.dumps(cls)) is cls


def test_compiled_schema_module_is_public_canonical_module():
    """CompiledSchema 不再落在 builtins，而在公开包 neoconstruct。"""
    assert CompiledSchema.__module__ == PYCLASS_MODULE
    assert CompiledSchema.__qualname__ == "CompiledSchema"
    assert neoconstruct.CompiledSchema is CompiledSchema
    assert pickle.loads(pickle.dumps(CompiledSchema)) is CompiledSchema


def test_compiled_schema_instance_type_module():
    """实例的类型也报告规范模块名。"""

    @dataclass
    class S(StructMixin):
        x: int = field(Int8ub)

    schema = S._construct_compiled
    assert type(schema) is CompiledSchema
    assert type(schema).__module__ == PYCLASS_MODULE


def test_public_descriptor_aliases_resolve_to_canonical_classes():
    """构造器别名产出公开 pyclass 类型（BL-03b 起 Bytes/BytesInteger 是带声明期
    归一化的 Python 门面函数，实例类型仍是规范 pyclass）。"""
    assert callable(neoconstruct.Bytes) and type(Bytes(4)) is BytesDescriptor
    assert callable(neoconstruct.BytesInteger) and type(BytesInteger(3)) is BytesIntegerDescriptor
    assert neoconstruct.FormatFieldDescriptor is type(Int8ub)
    assert neoconstruct.GreedyBytesDescriptor is type(GreedyBytes)


@pytest.mark.parametrize(
    ("value", "expected_repr"),
    [
        (Int8ub, 'FormatFieldDescriptor("Int8ub")'),
        (GreedyBytes, "GreedyBytesDescriptor()"),
        (Bytes(4), "BytesDescriptor(length=4)"),
        (
            BytesInteger(3),
            "BytesIntegerDescriptor(length=3, signed=false, swapped=false)",
        ),
        (
            BytesInteger(3, signed=True, swapped=True),
            "BytesIntegerDescriptor(length=3, signed=true, swapped=true)",
        ),
    ],
)
def test_descriptor_repr_unchanged_by_module_fix(value, expected_repr):
    assert repr(value) == expected_repr


@pytest.mark.parametrize("protocol", [0, pickle.HIGHEST_PROTOCOL])
def test_format_field_descriptor_pickle_restores_singleton(protocol):
    """FormatFieldDescriptor 反序列化回到模块级同名单例（is 恒等）。"""
    restored = pickle.loads(pickle.dumps(Int8ub, protocol=protocol))
    assert restored is Int8ub
    assert type(restored) is FormatFieldDescriptor
    assert repr(restored) == repr(Int8ub)


@pytest.mark.parametrize("protocol", [0, pickle.HIGHEST_PROTOCOL])
def test_bytes_descriptor_pickle_roundtrip(protocol):
    value = Bytes(4)
    restored = pickle.loads(pickle.dumps(value, protocol=protocol))
    assert type(restored) is BytesDescriptor
    assert restored.length == 4
    assert repr(restored) == repr(value)


@pytest.mark.parametrize("protocol", [0, pickle.HIGHEST_PROTOCOL])
def test_greedy_bytes_descriptor_pickle_roundtrip(protocol):
    restored = pickle.loads(pickle.dumps(GreedyBytes, protocol=protocol))
    assert type(restored) is GreedyBytesDescriptor
    assert repr(restored) == repr(GreedyBytes)


@pytest.mark.parametrize("protocol", [0, pickle.HIGHEST_PROTOCOL])
def test_bytes_integer_descriptor_pickle_roundtrip(protocol):
    value = BytesInteger(3, signed=True, swapped=True)
    restored = pickle.loads(pickle.dumps(value, protocol=protocol))
    assert type(restored) is BytesIntegerDescriptor
    assert (restored.length, restored.signed, restored.swapped) == (
        3,
        True,
        True,
    )
    assert repr(restored) == repr(value)


# ---------------------------------------------------------------------------
# _is_protocol_descriptor：去掉 module == "construct" 历史特判后仍正常
# ---------------------------------------------------------------------------


def test_is_protocol_descriptor_recognizes_rust_descriptors():
    """Rust pyclass 描述符靠规范模块名 neoconstruct 被识别。"""
    assert _is_protocol_descriptor(Int8ub) is True
    assert _is_protocol_descriptor(GreedyBytes) is True
    assert _is_protocol_descriptor(Bytes(4)) is True
    assert _is_protocol_descriptor(BytesInteger(3)) is True


def test_is_protocol_descriptor_recognizes_python_descriptors_and_structs():
    """Python 侧描述符（neoconstruct.*）与 StructMixin 子类仍被识别。"""
    assert _is_protocol_descriptor(BitsInteger(4)) is True

    @dataclass
    class Inner(StructMixin):
        x: int = field(Int8ub)

    assert _is_protocol_descriptor(Inner) is True


def test_is_protocol_descriptor_no_longer_treats_construct_module_as_ours():
    """外部 construct 模块里的同名类不再被误认成本库协议描述符。"""

    class ForeignDescriptor:
        pass

    ForeignDescriptor.__module__ = "construct"

    class Unrelated:
        pass

    assert _is_protocol_descriptor(ForeignDescriptor()) is False
    assert _is_protocol_descriptor(Unrelated()) is False
    assert _is_protocol_descriptor(4) is False
    assert _is_protocol_descriptor("Int8ub") is False


@pytest.mark.parametrize(
    "descriptor", [Int8ub, Bytes(4), GreedyBytes, BytesInteger(3)]
)
def test_dataclasses_field_wrapping_descriptor_is_still_rejected(descriptor):
    """_is_protocol_descriptor 仍驱动 dataclasses.field 误用检测。"""
    with pytest.raises(CompilationError, match="dataclasses.field"):
        @dataclass
        class Misused(StructMixin):
            x: object = dataclasses.field(default=descriptor)
