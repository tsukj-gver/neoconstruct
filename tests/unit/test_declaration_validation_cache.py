"""声明协议校验的 per-class 成功标记（阶段 A 性能修复，task-65）。

历史缺口：``_ensure_declaration_protocol`` 每次 parse/build 都做一次
``WeakSet`` 成员查找（约 85–100 ns 固定开销），小 Struct 出现 1.3–1.5×
回退。修复后每类首次 parse/build 完整校验一次，成功后在类 ``__dict__``
写入唯一 sentinel；后续调用只做一次 ``__dict__.get``。

锁定：坏类仍每次报 ``CompilationError``（不被误标记）；好类只完整校验一次；
标记不进入 dataclass 字段/实例 ``__dict__``；类仍可被 GC 回收。
"""

import gc
import weakref

import pytest
from dataclasses import dataclass

from neoconstruct import CompilationError, Int8ub, StructMixin, field
from neoconstruct import _mixin
from neoconstruct import _errors as neoconstruct_errors


def _fast_kind(func):
    """绑定到类上的快路径函数带 ``_neoconstruct_fast_path`` 标记（"parse"/"build"）。

    parse 以 staticmethod 绑定（类/实例访问都得到同一函数，无绑定开销）。
    """
    if isinstance(func, staticmethod):
        func = func.__func__
    return getattr(func, "_neoconstruct_fast_path", None)


@dataclass
class Good(StructMixin):
    x: int = field(Int8ub)


def test_bad_class_is_rejected_on_every_call_not_marked():
    class Bad(StructMixin):
        x: int = field(Int8ub)

    for _ in range(2):
        with pytest.raises(CompilationError, match="@dataclass"):
            Bad.parse(b"\x01")
    assert _mixin._DECLARATION_VALIDATED_ATTR not in Bad.__dict__


def test_good_class_is_fully_validated_once(monkeypatch):
    calls = []
    original = _mixin._validate_declaration_protocol

    def spy(cls):
        calls.append(cls)
        return original(cls)

    monkeypatch.setattr(_mixin, "_validate_declaration_protocol", spy)

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    assert P.parse(b"\x01").x == 1
    assert len(calls) == 1
    assert P.parse(b"\x02").x == 2
    assert P(x=3).build() == b"\x03"
    assert P.parse(b"\x04").x == 4
    assert len(calls) == 1


def test_marker_is_sentinel_in_class_dict_and_not_a_field_or_instance_attr():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    P.parse(b"\x01")
    assert P.__dict__.get(_mixin._DECLARATION_VALIDATED_ATTR) is _mixin._DECLARATION_VALIDATED
    assert _mixin._DECLARATION_VALIDATED_ATTR not in P.__dataclass_fields__
    inst = P.parse(b"\x01")
    assert _mixin._DECLARATION_VALIDATED_ATTR not in inst.__dict__
    assert set(inst.__dict__) == {"x"}


def test_build_path_also_marks_class():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    assert P(x=1).build() == b"\x01"
    assert P.__dict__.get(_mixin._DECLARATION_VALIDATED_ATTR) is _mixin._DECLARATION_VALIDATED


def test_validated_class_is_still_garbage_collected():
    class Holder:
        pass

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    Holder.ref = weakref.ref(P)
    Holder.cls = P
    P.parse(b"\x01")
    del P
    gc.collect()
    Holder.cls = None
    gc.collect()
    assert Holder.ref() is None


def test_hot_path_does_not_call_ensure_once_marked(monkeypatch):
    """parse/build 内联 sentinel 检查：已标记的类不再调用 ``_ensure_declaration_protocol``。"""

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    P.parse(b"\x01")
    # 校验成功后无 sentinel 检查的快路径已绑到类上：按类生成的普通函数闭包
    # （parse 无 classmethod 绑定开销；build 为实例方法），带标记属性。
    assert _fast_kind(P.__dict__["parse"]) == "parse"
    assert _fast_kind(P.__dict__["build"]) == "build"
    assert P.__dict__["parse"].__func__.__name__ == "_fast_parse"
    calls = []

    def fail_if_called(cls):
        calls.append(cls)
        raise AssertionError("ensure must not be called on the hot path")

    monkeypatch.setattr(_mixin, "_ensure_declaration_protocol", fail_if_called)
    assert P.parse(b"\x02").x == 2
    assert P(x=3).build() == b"\x03"
    assert calls == []


def test_fast_path_keeps_bytes_like_and_type_error_semantics():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    P.parse(b"\x01")  # 绑定快路径
    assert P.parse(bytearray(b"\x02")).x == 2
    assert P.parse(memoryview(b"\x03")).x == 3
    with pytest.raises(TypeError, match=r"P\.parse\(\) expects bytes-like data, got str"):
        P.parse("x")
    with pytest.raises(neoconstruct_errors.StreamError):
        P.parse(b"")


def test_unbound_structmixin_parse_still_works_after_binding():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    P.parse(b"\x01")
    unbound_parse = StructMixin.__dict__["parse"].__func__
    assert unbound_parse(P, b"\x05").x == 5
    assert StructMixin.__dict__["build"](P(x=6)) == b"\x06"


def test_user_override_of_parse_or_build_is_not_clobbered():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

        @classmethod
        def parse(cls, data):
            return ("user", data)

        def build(self):
            return b"user"

    assert P.parse(b"\x01") == ("user", b"\x01")
    # 用户 override 未被校验/替换；通过 unbound 入口仍可完成校验并走正常路径。
    unbound_parse = StructMixin.__dict__["parse"].__func__
    assert unbound_parse(P, b"\x07").x == 7
    assert _fast_kind(P.__dict__["parse"]) is None
    assert _fast_kind(P.__dict__["build"]) is None


def test_mixin_base_parse_override_survives_build_first():
    class ParseMixin:
        @classmethod
        def parse(cls, data):
            return ("mixin", data)

    @dataclass
    class P(ParseMixin, StructMixin):
        x: int = field(Int8ub)

    assert P(x=7).build() == b"\x07"  # 首次 build 触发校验与绑定
    assert P.parse(b"\x01") == ("mixin", b"\x01")
    assert _fast_kind(P.__dict__["build"]) == "build"  # build 仍可绑快路径
    assert "parse" not in P.__dict__


def test_mixin_base_build_override_survives_parse_first():
    class BuildMixin:
        def build(self):
            return b"mixin-build"

    @dataclass
    class P(BuildMixin, StructMixin):
        x: int = field(Int8ub)

    assert P.parse(b"\x01").x == 1  # 首次 parse 触发校验与绑定
    assert P(x=7).build() == b"mixin-build"
    assert _fast_kind(P.__dict__["parse"]) == "parse"
    assert "build" not in P.__dict__


def test_class_decorator_override_is_not_clobbered():
    def decorator(cls):
        cls.parse = classmethod(lambda c, data: ("decorator", data))
        return cls

    @decorator
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    assert P.parse(b"\x01") == ("decorator", b"\x01")
    assert P(x=2).build() == b"\x02"
    assert "parse" not in P.__dict__ or _fast_kind(P.__dict__["parse"]) is None


def test_lazy_retry_binds_fast_path_only_for_structmixin_methods(monkeypatch):
    import textwrap
    from neoconstruct import _mixin as mixin
    from neoconstruct import UnresolvedReferenceError

    real = mixin._compile_schema
    attempts = []

    def flaky(cls, *args, **kwargs):
        attempts.append(cls.__name__)
        if len(attempts) == 1:
            raise UnresolvedReferenceError("forward reference unresolved")
        return real(cls, *args, **kwargs)

    monkeypatch.setattr(mixin, "_compile_schema", flaky)

    class ParseMixin:
        @classmethod
        def parse(cls, data):
            return ("mixin", data)

    @dataclass
    class Deferred(ParseMixin, StructMixin):
        x: int = field(Int8ub)

    assert Deferred._construct_compiled is None
    assert Deferred(x=3).build() == b"\x03"  # lazy 桩重试编译并删桩
    assert Deferred.parse(b"\x09") == ("mixin", b"\x09")
    assert _fast_kind(Deferred.__dict__["build"]) == "build"
    assert "parse" not in Deferred.__dict__


def test_validation_smoke_no_repeated_signature_work():
    """性能 smoke：校验成功后 ensure 的开销应远低于一次完整校验。"""
    import timeit

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    P.parse(b"\x01")
    ensure = _mixin._ensure_declaration_protocol
    ensure_t = timeit.timeit(lambda: ensure(P), number=20000) / 20000
    full_t = timeit.timeit(lambda: _mixin._validate_declaration_protocol(P), number=2000) / 2000
    assert ensure_t < full_t / 4


def test_aligned_struct_macro_class_gets_fast_path_bound():
    """AlignedStruct 宏生成的动态类与普通类在同一点绑定快路径。"""
    import neoconstruct

    A = neoconstruct.AlignedStruct(4, a=Int8ub, b=neoconstruct.Int16ub)
    assert _fast_kind(A.__dict__.get("parse")) is None  # 首次调用前未绑定
    obj = A(a=1, b=2)
    assert obj.build() == b"\x01\x00\x00\x00\x00\x02\x00\x00"
    assert _fast_kind(A.__dict__["parse"]) == "parse"
    assert _fast_kind(A.__dict__["build"]) == "build"
    assert A.parse(obj.build()) == obj
    assert A.parse(bytearray(obj.build())) == obj
    # 实例上也能调用（普通函数属性，不绑定 self）
    assert obj.parse(obj.build()) == obj

def test_fast_parse_bound_function_still_normalizes_and_reports_errors():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    P.parse(b"\x01")
    bound = P.__dict__["parse"].__func__
    assert bound(bytearray(b"\x02")).x == 2
    assert bound(memoryview(b"\x03")).x == 3
    with pytest.raises(TypeError, match=r"P\.parse\(\) expects bytes-like data, got int"):
        bound(5)
    with pytest.raises(neoconstruct_errors.StreamError):
        bound(b"")
