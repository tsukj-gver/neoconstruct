"""BL-03 错误边界与分类学门禁（DEC-06/09、FR-OWN-08/09/13、AC-OWN-05/06/13）。

所有用户 Python 回调经内核唯一 ``call_user`` 边界；异常按下表处理：

- ``ExplicitError`` / ``CancelParsing`` 及其**用户子类**按 ``isinstance`` 识别并保真：
  抛到用户代码的仍是用户定义的子类**同一对象**（含 traceback）；
- ``KeyboardInterrupt`` / ``SystemExit`` 等非 ``Exception`` 的 ``BaseException``
  原样传播（不包装成 GenericConstructError、不被吞）；
- 普通异常（如 ``ValueError``）包装为带 ``path`` / ``call_site`` 的构造错误，
  原始异常保留为 ``__cause__``；
- ``Select`` / ``Peek`` / ``GreedyRange`` 只对 DataMismatch 重试 / 返回空；
  Program / Control / Host / User 原样传播；``SelectError.candidates`` 带候选链；
- parse 顶层 ``CancelParsing`` → ``None``；build 顶层不转 ``None``。

修复前失败基线（docs/architecture-evidence.md AR-05/06）：子类在 Select 被吞 /
在 ``__post_init__`` 被包成 Generic；KeyboardInterrupt 被吞或包成 Generic；
``__cause__`` 为 None；hashfunc 抛 CancelParsing 变成 ChecksumError；
SelectError 无候选链。
"""

import builtins
from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    Bytes,
    CancelParsing,
    Checksum,
    ConstructError,
    ExplicitError,
    GenericConstructError,
    GreedyRange,
    Int8ub,
    Int16ub,
    Int32ub,
    Peek,
    Probe,
    Select,
    SelectError,
    StreamError,
    StructMixin,
    Tell,
    field,
    rfield,
)


# ---------------------------------------------------------------------------
# 异常工厂
# ---------------------------------------------------------------------------


class MyExplicit(ExplicitError):
    """用户子类：控制流保真必须按 isinstance 识别，且抛回的是同一对象。"""


class MyCancel(CancelParsing):
    """用户子类：parse 顶层仍转 None，build 顶层原样传播。"""


class MyBaseException(BaseException):
    """非 Exception 的 BaseException 子类（Host 类别）。"""


def make_exception(kind):
    if kind == "explicit_sub":
        return MyExplicit("explicit stop")
    if kind == "cancel_sub":
        return MyCancel()
    if kind == "keyboard_interrupt":
        return KeyboardInterrupt()
    if kind == "system_exit":
        return SystemExit(3)
    if kind == "base_exception":
        return MyBaseException("custom base")
    if kind == "value_error":
        return ValueError("boom from user callback")
    raise AssertionError(kind)


def expected_raised_class(kind):
    """用户代码最终捕获到的类：普通异常被包装，其余原样。"""
    if kind == "value_error":
        return GenericConstructError
    return type(make_exception(kind))


CONTROL_KINDS = ("explicit_sub", "cancel_sub")
HOST_KINDS = ("keyboard_interrupt", "system_exit", "base_exception")
ALL_KINDS = CONTROL_KINDS + HOST_KINDS + ("value_error",)


# ---------------------------------------------------------------------------
# 回调点清单（每项：(id, parse 触发函数, build 触发函数或 None, 期望 Python 类/ None=原样)）
# ---------------------------------------------------------------------------


def _raising_adapter(kind):
    exc = make_exception(kind)

    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise exc

        def _encode(self, obj, context, path):
            raise exc

    return Raiser


def _site_adapter_decode(kind):
    Raiser = _raising_adapter(kind)

    @dataclass
    class P(StructMixin):
        x: Any = field(Raiser(Int8ub))

    return (lambda: P.parse(b"\x01")), None


def _site_adapter_encode(kind):
    Raiser = _raising_adapter(kind)

    @dataclass
    class P(StructMixin):
        x: Any = field(Raiser(Int8ub))

    return None, lambda: P.build(P(x=1))


def _site_post_init(kind):
    exc = make_exception(kind)

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self):
            raise exc

    return (lambda: P.parse(b"\x01")), None


def _site_hashfunc_parse(kind):
    exc = make_exception(kind)

    def bad_hash(data):
        raise exc

    @dataclass
    class P(StructMixin):
        body_start: int = rfield(Tell())
        data: bytes = field(Int16ub)
        body_end: int = rfield(Tell())
        crc: bytes = field(Checksum(Bytes(2), bad_hash, start=body_start, end=body_end))

    return (lambda: P.parse(b"\x01\x02\x03\x04")), (lambda: P.build(P(data=0x0102)))


def _site_attribute_read(kind):
    exc = make_exception(kind)

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)
        y: int = field(Int8ub)

    @dataclass
    class Weird:
        """非 StructMixin 的 dataclass：build 读取属性时由 ``__getattribute__`` 抛错。"""

        x: int = 1
        y: int = 2

        def __getattribute__(self, name):
            if name == "y":
                raise exc
            return object.__getattribute__(self, name)

    # 直接走内核 build 入口：obj 不是 StructMixin 实例（Python 层 build 的声明协议
    # 校验只接受本包 dataclass），但内核 build 对任意对象按字段 getattr 读取。
    return None, (lambda: P._construct_compiled._build_raw(Weird()))


def _site_probe_print(kind):
    exc = make_exception(kind)

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)
        p: Any = rfield(Probe())

    original_print = builtins.print

    def install():
        def bad_print(*args, **kwargs):
            raise exc

        builtins.print = bad_print

    def restore():
        builtins.print = original_print

    def run():
        install()
        try:
            return P.parse(b"\x01")
        finally:
            restore()

    return run, None


SITES = {
    "adapter_decode": (_site_adapter_decode, "adapter_decode"),
    "adapter_encode": (_site_adapter_encode, "adapter_encode"),
    "post_init": (_site_post_init, "post_init"),
    "hashfunc": (_site_hashfunc_parse, "hashfunc"),
    "attribute_read": (_site_attribute_read, "attribute_read"),
    "probe_print": (_site_probe_print, "probe_print"),
}


def _run_site(site_id, kind):
    """返回 (action, expected_call_site)。action 执行 parse 或 build。"""
    factory, call_site = SITES[site_id]
    parse_fn, build_fn = factory(kind)
    action = parse_fn if parse_fn is not None else build_fn
    assert action is not None, site_id
    return action, call_site


# ---------------------------------------------------------------------------
# 1) 控制流子类保真（Adapter / post-init / hashfunc / 属性读取 / Probe）
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("site_id", sorted(SITES))
@pytest.mark.parametrize("kind", CONTROL_KINDS)
def test_control_subclass_is_preserved_at_every_callback_site(site_id, kind):
    """ExplicitError 子类原样抛回同一对象；CancelParsing 子类 parse→None / build→传播。"""
    action, _ = _run_site(site_id, kind)
    is_parse = site_id not in ("adapter_encode", "attribute_read")
    if kind == "cancel_sub":
        if is_parse:
            assert action() is None
        else:
            with pytest.raises(MyCancel) as exc_info:
                action()
            assert isinstance(exc_info.value, CancelParsing)
        return
    with pytest.raises(MyExplicit) as exc_info:
        action()
    err = exc_info.value
    assert isinstance(err, ExplicitError)
    assert err.message == "explicit stop"


# ---------------------------------------------------------------------------
# 2) BaseException 原样传播（字段根 / post-init / hashfunc / Probe）
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("site_id", sorted(SITES))
@pytest.mark.parametrize("kind", HOST_KINDS)
def test_base_exception_propagates_unwrapped_at_every_callback_site(site_id, kind):
    action, _ = _run_site(site_id, kind)
    expected_cls = type(make_exception(kind))
    with pytest.raises(expected_cls) as exc_info:
        action()
    assert type(exc_info.value) is expected_cls
    assert not isinstance(exc_info.value, ConstructError)


# ---------------------------------------------------------------------------
# 3) 普通异常：带 path / call_site / __cause__（原因不丢）
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("site_id", sorted(SITES))
def test_ordinary_exception_keeps_cause_path_and_call_site(site_id):
    action, call_site = _run_site(site_id, "value_error")
    with pytest.raises(ConstructError) as exc_info:
        action()
    err = exc_info.value
    # 包装类：hashfunc 保留历史 ChecksumError 类，其余为 GenericConstructError。
    if site_id == "hashfunc":
        from neoconstruct import ChecksumError

        assert isinstance(err, ChecksumError)
    else:
        assert type(err) is GenericConstructError
    # path 指向出错的回调点字段 / 结构。
    assert err.path is not None and err.path.startswith("root"), err.path
    # 回调点标识。
    assert getattr(err, "call_site", None) == call_site
    # 原始异常保留为 __cause__（同一对象，traceback 可追溯）。
    cause = err.__cause__
    assert isinstance(cause, ValueError)
    assert str(cause) == "boom from user callback"
    assert cause.__traceback__ is not None


# ---------------------------------------------------------------------------
# 4) Select / Peek / GreedyRange：只重试 DataMismatch
# ---------------------------------------------------------------------------


def _select_schema(kind):
    """Select(Raiser(Int8ub), Recorder(Int16ub))：第二候选记录是否被尝试。"""
    exc = make_exception(kind)
    tried = {"second": False}

    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise exc

        def _encode(self, obj, context, path):
            raise exc

    class Recorder(Adapter):
        def _decode(self, obj, context, path):
            tried["second"] = True
            return obj

        def _encode(self, obj, context, path):
            tried["second"] = True
            return obj

    @dataclass
    class P(StructMixin):
        x: Any = field(Select(Raiser(Int8ub), Recorder(Int16ub)))

    return P, tried


@pytest.mark.parametrize("kind", ALL_KINDS)
def test_select_does_not_swallow_non_data_mismatch(kind):
    P, tried = _select_schema(kind)
    if kind == "cancel_sub":
        assert P.parse(b"\x01\x02") is None
    else:
        expected_cls = expected_raised_class(kind)
        with pytest.raises(expected_cls):
            P.parse(b"\x01\x02")
    assert tried["second"] is False, "非 DataMismatch 错误不得触发下一候选"


@pytest.mark.parametrize("kind", ALL_KINDS)
def test_select_build_does_not_swallow_non_data_mismatch(kind):
    P, tried = _select_schema(kind)
    expected_cls = expected_raised_class(kind)
    with pytest.raises(expected_cls):
        P.build(P(x=1))
    assert tried["second"] is False


def test_select_retries_data_mismatch_and_reports_candidate_chain():
    """DataMismatch 候选 → 回退重试；全败 → SelectError 带 candidates 链。"""
    tried = {"second": False}

    class Recorder(Adapter):
        def _decode(self, obj, context, path):
            tried["second"] = True
            return obj

        def _encode(self, obj, context, path):
            raise ValueError("never reached")

    @dataclass
    class P(StructMixin):
        x: Any = field(Select(Int32ub, Recorder(Int16ub)))

    # 首候选 Int32ub 需要 4 字节，仅 2 字节 → StreamError（DataMismatch）→ 回退重试。
    parsed = P.parse(b"\x01\x02")
    assert parsed.x == 0x0102
    assert tried["second"] is True

    @dataclass
    class Q(StructMixin):
        x: Any = field(Select(Int32ub, Int32ub))

    with pytest.raises(SelectError) as exc_info:
        Q.parse(b"\x01\x02")
    err = exc_info.value
    assert err.path == "root.x"
    # 根 message 只含 base（不再预拼候选摘要）；完整候选链在 err.candidates。
    assert err.message == "no subconstruct matched"
    assert "candidates:" not in err.message
    chain = err.candidates
    assert len(chain) == 2
    for cand in chain:
        assert isinstance(cand, StreamError)
        assert cand.category == "data_mismatch"
    # build 方向同样带候选链：Bytes(4) build(int) 对两个候选都是类型不匹配。

    @dataclass
    class B(StructMixin):
        x: Any = field(Select(Bytes(4), Bytes(4)))

    with pytest.raises(SelectError) as exc_info:
        B.build(B(x=1))
    assert len(exc_info.value.candidates) == 2
    assert all(c.category == "data_mismatch" for c in exc_info.value.candidates)


@pytest.mark.parametrize("kind", ALL_KINDS)
def test_peek_only_swallows_data_mismatch(kind):
    exc = make_exception(kind)

    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise exc

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class P(StructMixin):
        x: Any = field(Peek(Raiser(Int8ub)))
        y: int = field(Int8ub)

    if kind == "cancel_sub":
        assert P.parse(b"\x01\x02") is None
    elif kind == "value_error":
        with pytest.raises(GenericConstructError) as exc_info:
            P.parse(b"\x01\x02")
        assert isinstance(exc_info.value.__cause__, ValueError)
    else:
        expected_cls = expected_raised_class(kind)
        with pytest.raises(expected_cls):
            P.parse(b"\x01\x02")

    # 对照：DataMismatch（流不足）→ Peek 返回 None，不消费字节。
    @dataclass
    class Q(StructMixin):
        a: Any = field(Peek(Bytes(5)))
        b: int = field(Int8ub)

    parsed = Q.parse(b"\x07")
    assert parsed.a is None and parsed.b == 7


@pytest.mark.parametrize("kind", ALL_KINDS)
def test_greedy_range_does_not_swallow_non_data_mismatch(kind):
    exc = make_exception(kind)

    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise exc

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class P(StructMixin):
        items: Any = field(GreedyRange(Raiser(Int8ub)))

    if kind == "cancel_sub":
        assert P.parse(b"\x01\x02") is None
    else:
        expected_cls = expected_raised_class(kind)
        with pytest.raises(expected_cls):
            P.parse(b"\x01\x02")

    # 对照：DataMismatch（EOF）→ 正常终止，已解析元素保留。
    @dataclass
    class Q(StructMixin):
        items: Any = field(GreedyRange(Int8ub))

    assert Q.parse(b"\x01\x02\x03").items == [1, 2, 3]


# ---------------------------------------------------------------------------
# 5) 顶层策略：parse CancelParsing → None；build 不转 None
# ---------------------------------------------------------------------------


def test_top_level_cancel_parsing_parse_returns_none_build_propagates():
    class Canceller(Adapter):
        def _decode(self, obj, context, path):
            raise CancelParsing("stop here")

        def _encode(self, obj, context, path):
            raise CancelParsing("stop here")

    @dataclass
    class P(StructMixin):
        x: Any = field(Canceller(Int8ub))

    assert P.parse(b"\x01") is None
    with pytest.raises(CancelParsing) as exc_info:
        P.build(P(x=1))
    assert type(exc_info.value) is CancelParsing


# ---------------------------------------------------------------------------
# 6) 包装错误的 path 重建跨嵌套结构
# ---------------------------------------------------------------------------


def test_user_error_path_is_rebuilt_through_nested_structs():
    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise ValueError("inner boom")

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class Inner(StructMixin):
        v: Any = field(Raiser(Int8ub))

    @dataclass
    class Outer(StructMixin):
        inner: Inner = field(Inner)

    with pytest.raises(GenericConstructError) as exc_info:
        Outer.parse(b"\x01")
    err = exc_info.value
    assert err.path == "root.inner.v"
    assert err.call_site == "adapter_decode"
    assert "_decode" in err.message
    assert isinstance(err.__cause__, ValueError)

# ===========================================================================
# R2 must-fix（task-39）
# ===========================================================================


from neoconstruct import (  # noqa: E402
    Array,
    ByteSwapped,
    Const,
    Enum,
    GreedyBytes,
    Mapping,
    NamedTuple,
    OneOf,
    PaddedString,
    PrefixedArray,
    Sequence,
)


def _raiser_adapter(exc):
    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise exc

        def _encode(self, obj, context, path):
            raise exc

    return Raiser


# ---------------------------------------------------------------------------
# MF1：表达式（Program 类）错误在 Select 内传播，不得被当作候选不匹配重试
# ---------------------------------------------------------------------------


_NEVER = ValueError("never reached")


class _NeverRaiser(Adapter):
    """第二候选：一旦被尝试就抛 ValueError（用于证明 Select 没有回退重试）。"""

    def _decode(self, obj, context, path):
        raise _NEVER

    def _encode(self, obj, context, path):
        raise _NEVER


def _assert_program_propagates(schema, data, path_prefix):
    with pytest.raises(ConstructError) as exc_info:
        schema.parse(data)
    err = exc_info.value
    # Program 类：Expr* / SizeofError 映射到 ConstructError / SizeofError；不是
    # SelectError，也没有被包成 GenericConstructError 回退到第二候选。
    assert not isinstance(err, (SelectError, GenericConstructError)), repr(err)
    assert err.path is not None and err.path.startswith(path_prefix), err.path
    return err


@dataclass
class _BytesLenProg(StructMixin):
    n: bytes = field(Bytes(1))
    x: Any = field(Select(Bytes(n), _NeverRaiser(Int8ub)))


def test_select_propagates_bytes_length_expr_program_error():
    """Bytes(n) 的 n 是 bytes → ExprType（Program）→ Select 不得回退到下一候选。"""
    err = _assert_program_propagates(_BytesLenProg, b"abc", "root.x.length")
    assert type(err) is ConstructError
    assert "wrong type" in err.message


@dataclass
class _ArrayCountProg(StructMixin):
    n: bytes = field(Bytes(1))
    x: Any = field(Select(Array(n, Int8ub), _NeverRaiser(Int8ub)))


@dataclass
class _PaddedLenProg(StructMixin):
    n: bytes = field(Bytes(1))
    x: Any = field(Select(PaddedString(n, "utf8"), _NeverRaiser(Int8ub)))


@pytest.mark.parametrize(
    "schema", [_ArrayCountProg, _PaddedLenProg], ids=["array", "padded_string"]
)
def test_select_propagates_count_length_expr_program_error(schema):
    err = _assert_program_propagates(schema, b"ab", "root.x")
    assert type(err) is ConstructError
    assert "wrong type" in err.message


def test_select_propagates_transform_non_fixed_size_program_error():
    """ByteSwapped(GreedyBytes) 无定长 → Sizeof（Program）→ Select 不重试。"""
    exc = ValueError("never")

    @dataclass
    class P(StructMixin):
        x: Any = field(Select(ByteSwapped(GreedyBytes), _raiser_adapter(exc)(Int8ub)))

    with pytest.raises(ConstructError) as exc_info:
        P.parse(b"ab")
    err = exc_info.value
    assert not isinstance(err, SelectError)
    assert type(err).__name__ == "SizeofError"


# ---------------------------------------------------------------------------
# MF2：用户协议调用（迭代 / 映射读取 / 相等比较 / 实例创建）经 call_user
# ---------------------------------------------------------------------------


class BadIter:
    """__iter__ 抛出指定异常的用户对象。"""

    def __init__(self, exc):
        self.exc = exc

    def __iter__(self):
        raise self.exc


class BadHash:
    def __init__(self, exc):
        self.exc = exc

    def __hash__(self):
        raise self.exc


class BadEq:
    def __init__(self, exc):
        self.exc = exc

    def __eq__(self, other):
        raise self.exc


PROTO_KINDS = CONTROL_KINDS + HOST_KINDS + ("value_error",)


def _proto_sites():
    """(site_id, 触发函数工厂, 期望 call_site, 期望包装类)。"""

    def iterable_read(kind):
        exc = make_exception(kind)

        @dataclass
        class P(StructMixin):
            items: Any = field(GreedyRange(Int8ub))

        return lambda: P.build(P(items=BadIter(exc))), "value_normalize", GenericConstructError

    def iterable_read_namedtuple(kind):
        exc = make_exception(kind)

        @dataclass
        class P(StructMixin):
            pair: Any = field(NamedTuple("pair", "a b", Sequence(Int8ub, Int8ub)))

        return lambda: P.build(P(pair=BadIter(exc))), "value_normalize", None

    def instance_create(kind):
        exc = make_exception(kind)

        @dataclass
        class P(StructMixin):
            x: int = field(Int8ub)

            def __new__(cls, *a, **k):
                raise exc

        return (lambda: P.parse(b"\x01")), "instance_create", GenericConstructError

    return {
        # B 类（隐式协议）唯一入口：normalize 门 → call_site == "value_normalize"。
        "value_normalize": (iterable_read, "value_normalize", GenericConstructError),
        "namedtuple_iterate": (iterable_read_namedtuple, "value_normalize", None),
        "instance_create": (instance_create, "instance_create", GenericConstructError),
    }


PROTO_SITES = _proto_sites()


@pytest.mark.parametrize("kind", CONTROL_KINDS)
@pytest.mark.parametrize("site_id", sorted(PROTO_SITES))
def test_protocol_control_subclass_preserved(site_id, kind):
    factory, _, _ = PROTO_SITES[site_id]
    action, call_site, _ = factory(kind)
    if kind == "cancel_sub" and site_id == "instance_create":
        assert action() is None
        return
    expected_cls = type(make_exception(kind))
    with pytest.raises(expected_cls):
        action()


@pytest.mark.parametrize("kind", HOST_KINDS)
@pytest.mark.parametrize("site_id", sorted(PROTO_SITES))
def test_protocol_base_exception_propagates(site_id, kind):
    factory, _, _ = PROTO_SITES[site_id]
    action, _, _ = factory(kind)
    expected_cls = type(make_exception(kind))
    with pytest.raises(expected_cls) as exc_info:
        action()
    assert type(exc_info.value) is expected_cls
    assert not isinstance(exc_info.value, ConstructError)


@pytest.mark.parametrize("site_id", sorted(PROTO_SITES))
def test_protocol_ordinary_exception_is_user_with_cause(site_id, kind="value_error"):
    factory, expected_site, expected_cls = PROTO_SITES[site_id]
    action, call_site, wrapped_cls = factory(kind)
    assert call_site == expected_site
    with pytest.raises(ConstructError) as exc_info:
        action()
    err = exc_info.value
    if wrapped_cls is not None:
        assert type(err) is wrapped_cls
    assert getattr(err, "call_site", None) == expected_site
    assert err.path is not None and err.path.startswith("root")
    assert isinstance(err.__cause__, ValueError)
    assert str(err.__cause__) == "boom from user callback"


# ---------------------------------------------------------------------------
# BL-03a 边界：Rust 不对非精确对象派发 __hash__ / __eq__ / __bool__ / __iter__
# ---------------------------------------------------------------------------


class _Never:
    """一旦协议被调用就置位（用于证明 Rust 没有派发）。"""

    def __init__(self):
        self.calls = []

    def __hash__(self):
        self.calls.append("__hash__")
        raise AssertionError("Rust must not call __hash__ on a non-exact object")

    def __eq__(self, other):
        self.calls.append("__eq__")
        raise AssertionError("Rust must not call __eq__ on a non-exact object")

    def __iter__(self):
        self.calls.append("__iter__")
        raise AssertionError("Rust must not iterate a non-exact object outside normalize")


class _IntSub(int):
    """int 子类：覆写 __float__（float(v) 在 Python normalize 内执行）。"""

    def __new__(cls, value, exc):
        obj = super().__new__(cls, value)
        obj.exc = exc
        return obj

    def __float__(self):
        raise self.exc


class _OneShotIndex:
    """__index__ 只成功一次，之后抛错（Rust 若重复调用会暴露）。"""

    def __init__(self):
        self.calls = 0

    def __index__(self):
        self.calls += 1
        if self.calls > 1:
            raise RuntimeError("__index__ called more than once")
        return 7


class _Buffer:
    def __init__(self, exc):
        self.exc = exc

    def __buffer__(self, flags):
        raise self.exc


@pytest.mark.parametrize("kind", ALL_KINDS)
def test_lookup_keys_never_dispatch_user_hash_or_eq(kind):
    """Mapping / Enum / OneOf 查找：非精确键 → normalize → Mismatch → 节点 DataMismatch；
    用户的 __hash__/__eq__ 从未被 Rust 调用。"""
    from neoconstruct import MappingError, ValidationError

    @dataclass
    class P(StructMixin):
        m: Any = field(Mapping(Int8ub, {1: "one"}))
        e: Any = field(Enum(Int8ub, A=1))
        o: Any = field(OneOf(Int8ub, [1, 2]))

    never = _Never()
    # Mapping build 接受映射后的 label（encmapping: {"one": 1}）。
    with pytest.raises(MappingError):
        P.build(P(m=never, e=1, o=1))
    with pytest.raises(MappingError):
        P.build(P(m="one", e=never, o=1))
    with pytest.raises(ValidationError):
        P.build(P(m="one", e=1, o=never))
    # 对照：精确 label 正常 build。
    assert P.build(P(m="one", e=1, o=1)) == b"\x01\x01\x01"
    assert never.calls == []
    # 构造期：__init_subclass__ 归一化失败应在声明期报错，而不是编译期调用协议。
    with pytest.raises(Exception) as exc_info:
        Bytes(never)  # noqa: F841 — 声明期 to_int 在构造器内执行（Python）
    assert not isinstance(exc_info.value, AssertionError)


def test_const_compare_never_dispatches_user_eq():
    from neoconstruct import ConstError

    @dataclass
    class P(StructMixin):
        c: bytes = field(Const(b"\x01"))

    never = _Never()
    with pytest.raises(ConstError):
        P.build(P(c=never))
    assert never.calls == []


def test_unhashable_lookup_is_data_mismatch_without_cause():
    """BL-03a：不可哈希 / 非精确键 → 归一化器 Mismatch → 节点 DataMismatch（无 __cause__）。"""
    from neoconstruct import MappingError, ValidationError

    @dataclass
    class P(StructMixin):
        x: Any = field(Mapping(Int8ub, {1: "one"}))

    with pytest.raises(MappingError) as exc_info:
        P.build(P(x=[1]))
    assert exc_info.value.__cause__ is None

    @dataclass
    class Q(StructMixin):
        x: Any = field(OneOf(Int8ub, [1, 2]))

    with pytest.raises(ValidationError):
        Q.build(Q(x=[1]))


@pytest.mark.parametrize("kind", CONTROL_KINDS + HOST_KINDS + ("value_error",))
def test_int_subclass_float_override_is_normalized_in_python(kind):
    """IntSub(int) 覆写 __float__：Rust 不 extract（M1），float(v) 在 Python 内执行并抛出。"""
    exc = make_exception(kind)

    @dataclass
    class P(StructMixin):
        x: float = field(Float32b)

    if kind == "value_error":
        with pytest.raises(ConstructError) as exc_info:
            P.build(P(x=_IntSub(3, exc)))
        assert exc_info.value.call_site == "value_normalize"
        assert exc_info.value.__cause__ is exc
        return
    expected_cls = type(exc)
    with pytest.raises(expected_cls) as exc_info:
        P.build(P(x=_IntSub(3, exc)))
    assert exc_info.value is exc


def test_one_shot_index_object_builds_int_field():
    """__index__ 对象：Rust 只经 normalize 调一次 operator.index。"""

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    one = _OneShotIndex()
    assert P.build(P(x=one)) == b"\x07"
    assert one.calls == 1


@pytest.mark.parametrize("kind", HOST_KINDS + CONTROL_KINDS + ("value_error",))
def test_buffer_protocol_exceptions_propagate_from_normalize(kind):
    """__buffer__ 抛出：bytes(v) 在 Python normalize 内执行；BaseException 直通。"""
    exc = make_exception(kind)

    @dataclass
    class P(StructMixin):
        b: bytes = field(Bytes(2))

    expected_cls = type(exc)
    if kind == "value_error":
        with pytest.raises(ConstructError) as exc_info:
            P.build(P(b=_Buffer(exc)))
        assert exc_info.value.call_site == "value_normalize"
        assert exc_info.value.__cause__ is exc
    elif kind == "cancel_sub":
        with pytest.raises(expected_cls):
            P.build(P(b=_Buffer(exc)))
    else:
        with pytest.raises(expected_cls) as exc_info:
            P.build(P(b=_Buffer(exc)))
        assert exc_info.value is exc


def test_declared_bytes_evil_index_not_executed_at_compile_time():
    """声明期参数：Bytes(EvilIndex()) 的 __index__ 只在构造器（Python to_int）执行一次，
    编译期不再调用（M2）。"""
    calls = {"n": 0}

    class EvilIndex:
        def __index__(self):
            calls["n"] += 1
            raise KeyboardInterrupt("evil index")

    with pytest.raises(KeyboardInterrupt):
        Bytes(EvilIndex())  # noqa: F841 — 构造器内 to_int 执行 operator.index

    # 编译期看到的只会是精确 int：类定义不再触发任何协议调用。
    calls["n"] = 0

    @dataclass
    class P(StructMixin):
        data: bytes = field(Bytes(2))

    assert calls["n"] == 0
    assert P.parse(b"ab").data == b"ab"


def test_select_build_still_splits_candidates_by_value_type():
    """Mismatch（DataMismatch）与 User 的区分：Select(Int8ub, CString) build 仍按类型拆分。"""
    from neoconstruct import CString


    @dataclass
    class P(StructMixin):
        v: Any = field(Select(Int8ub, CString("utf8")))

    assert P.build(P(v=7)) == b"\x07"
    assert P.build(P(v="hi")) == b"hi\x00"


def test_call_site_table_matches_errors_module():
    """taxonomy 锚点：Rust CallSite 全集 == _errors.CALL_SITES（CALLBACK + VALUE）。"""
    from neoconstruct import _errors
    from neoconstruct._neoconstruct_core import call_sites

    rust = set(call_sites())
    assert rust == set(_errors.CALL_SITES), (rust ^ set(_errors.CALL_SITES))
    assert set(_errors.VALUE_CALL_SITES) == {"value_normalize"}
    assert not (rust & set(_errors.LEGACY_CALL_SITES))


def test_hashfunc_build_control_and_host_propagate():
    exc = MyExplicit("hash build stop")

    def bad_hash(data):
        raise exc

    @dataclass
    class P(StructMixin):
        body_start: int = rfield(Tell())
        data: bytes = field(Int16ub)
        body_end: int = rfield(Tell())
        crc: bytes = field(Checksum(Bytes(2), bad_hash, start=body_start, end=body_end))

    with pytest.raises(MyExplicit) as exc_info:
        P.build(P(data=0x0102))
    assert exc_info.value is exc


# ---------------------------------------------------------------------------
# S2：原对象直通时补 path（不覆盖已有显式 path；不改对象身份）
# ---------------------------------------------------------------------------


def test_control_passthrough_fills_missing_path_and_keeps_identity():
    exc = MyExplicit("no path given")  # 未显式给 path

    @dataclass
    class P(StructMixin):
        x: Any = field(_raiser_adapter(exc)(Int8ub))

    with pytest.raises(MyExplicit) as exc_info:
        P.parse(b"\x01")
    err = exc_info.value
    assert err is exc
    assert err.path == "root.x"

    # 已有显式 path 不覆盖。
    exc2 = MyExplicit("explicit path", "root.custom")

    @dataclass
    class Q(StructMixin):
        x: Any = field(_raiser_adapter(exc2)(Int8ub))

    with pytest.raises(MyExplicit) as exc_info:
        Q.parse(b"\x01")
    assert exc_info.value is exc2
    assert exc_info.value.path == "root.custom"


# ===========================================================================
# R2 轮 3 must-fix（task-41）：数值提取 / repr 用户代码收口、Host path、负移位
# ===========================================================================

from neoconstruct import (  # noqa: E402
    BitsInteger,
    Float32b,
    Float64b,
    FlagsEnum,
    Int24ub,
    VarInt,
)


class BadIndex:
    """`__index__` 抛出指定异常的用户对象（传给整数字段 build）。"""

    def __init__(self, exc):
        self.exc = exc

    def __index__(self):
        raise self.exc


class BadFloat:
    def __init__(self, exc):
        self.exc = exc

    def __float__(self):
        raise self.exc


class BadRepr:
    """可哈希；`__repr__` 在 armed 时抛出指定异常（避免 pytest 自身 repr 失败报告时触发）。"""

    def __init__(self, exc):
        self.exc = exc
        self.armed = False

    def __repr__(self):
        if self.armed:
            raise self.exc
        return "<BadRepr>"


class _armed:
    """with _armed(obj): ... —— 期间 obj.__repr__ 抛出。"""

    def __init__(self, *objs):
        self.objs = objs

    def __enter__(self):
        for o in self.objs:
            o.armed = True

    def __exit__(self, *exc):
        for o in self.objs:
            o.armed = False


class BadBool:
    def __init__(self, exc):
        self.exc = exc
        self.calls = []

    def __bool__(self):
        self.calls.append("__bool__")
        raise self.exc


EXTRACT_KINDS = CONTROL_KINDS + HOST_KINDS + ("value_error",)


def _numeric_sites():
    """(site_id, 构造 schema, 赋坏值) → build 触发 __index__/__float__。"""

    def int8(kind):
        @dataclass
        class P(StructMixin):
            x: int = field(Int8ub)

        return lambda: P.build(P(x=BadIndex(make_exception(kind))))

    def bits(kind):
        @dataclass
        class P(StructMixin):
            x: int = field(BitsInteger(8))

        return lambda: P.build(P(x=BadIndex(make_exception(kind))))

    def bytes_int(kind):
        @dataclass
        class P(StructMixin):
            x: int = field(Int24ub)

        return lambda: P.build(P(x=BadIndex(make_exception(kind))))

    def float32(kind):
        @dataclass
        class P(StructMixin):
            x: float = field(Float32b)

        return lambda: P.build(P(x=BadFloat(make_exception(kind))))

    def float64(kind):
        @dataclass
        class P(StructMixin):
            x: float = field(Float64b)

        return lambda: P.build(P(x=BadFloat(make_exception(kind))))

    def varint(kind):
        @dataclass
        class P(StructMixin):
            x: int = field(VarInt)

        return lambda: P.build(P(x=BadIndex(make_exception(kind))))

    return {
        "int8ub": (int8, "value_normalize"),
        "bits_integer": (bits, "value_normalize"),
        "bytes_integer": (bytes_int, "value_normalize"),
        "float32": (float32, "value_normalize"),
        "float64": (float64, "value_normalize"),
        "varint": (varint, "value_normalize"),
    }


NUMERIC_SITES = _numeric_sites()


@pytest.mark.parametrize("kind", CONTROL_KINDS + HOST_KINDS)
@pytest.mark.parametrize("site_id", sorted(NUMERIC_SITES))
def test_numeric_extract_control_and_host_propagate_unwrapped(site_id, kind):
    """__index__/__float__ 抛出的控制流/BaseException 不得被包成 FormatField/IntegerError。"""
    factory, _ = NUMERIC_SITES[site_id]
    action = factory(kind)
    expected_cls = type(make_exception(kind))
    with pytest.raises(expected_cls) as exc_info:
        action()
    assert type(exc_info.value) is expected_cls
    if kind in HOST_KINDS:
        assert not isinstance(exc_info.value, ConstructError)


@pytest.mark.parametrize("site_id", sorted(NUMERIC_SITES))
def test_numeric_extract_ordinary_exception_is_user_with_cause(site_id):
    factory, call_site = NUMERIC_SITES[site_id]
    action = factory("value_error")
    with pytest.raises(ConstructError) as exc_info:
        action()
    err = exc_info.value
    assert getattr(err, "call_site", None) == call_site
    assert err.path == "root.x"
    assert isinstance(err.__cause__, ValueError)
    assert str(err.__cause__) == "boom from user callback"


@dataclass
class _Int8Mismatch(StructMixin):
    x: int = field(Int8ub)


@dataclass
class _BitsMismatch(StructMixin):
    x: int = field(BitsInteger(8))


@dataclass
class _BytesIntMismatch(StructMixin):
    x: int = field(Int24ub)


@dataclass
class _FloatMismatch(StructMixin):
    x: float = field(Float32b)


@pytest.mark.parametrize(
    "schema", [_Int8Mismatch, _BitsMismatch, _BytesIntMismatch, _FloatMismatch],
    ids=["int8ub", "bits_integer", "bytes_integer", "float32"],
)
def test_numeric_extract_plain_type_mismatch_keeps_data_mismatch(schema):
    """纯类型不匹配（str 传给数值字段，无 __index__/__float__）仍是节点的 DataMismatch 错误。"""
    with pytest.raises(ConstructError) as exc_info:
        schema.build(schema(x="not-a-number"))
    err = exc_info.value
    assert err.__cause__ is None
    assert getattr(err, "call_site", None) is None
    assert not isinstance(err, SelectError)


# ---------------------------------------------------------------------------
# MF-B：repr 经 L7（Repr），不再吞掉 __repr__ 异常
# ---------------------------------------------------------------------------


def test_mapping_bad_repr_never_dispatched_for_non_exact_key():
    """BL-03a：非精确键 → normalize → Mismatch → MappingError（DataMismatch，无 cause）；
    诊断 repr 不会被调用来显示非精确对象，用户 __repr__ 从未执行。"""

    from neoconstruct import MappingError

    @dataclass
    class P(StructMixin):
        x: Any = field(Mapping(Int8ub, {1: "one"}))

    kbi = BadRepr(KeyboardInterrupt())
    with _armed(kbi), pytest.raises(MappingError) as exc_info:
        P.build(P(x=kbi))
    assert exc_info.value.__cause__ is None
    boom = BadRepr(ValueError("repr boom"))
    with _armed(boom), pytest.raises(MappingError) as exc_info:
        P.build(P(x=boom))
    assert exc_info.value.__cause__ is None
    # 对照：精确 int 键的 build 仍按映射表正常工作（label 路径）。
    assert P.build(P(x="one")) == b"\x01"


def test_one_of_and_const_bad_repr_propagate():
    @dataclass
    class P(StructMixin):
        x: Any = field(OneOf(Int8ub, [1, 2]))
        c: bytes = field(Const(b"\x01"))

    sysx = BadRepr(SystemExit(1))
    with _armed(sysx), pytest.raises(SystemExit):
        P.build(P(x=sysx, c=b"\x01"))
    # Const：非精确值 → normalize(EnumValue) Mismatch → 不相等 → ConstError 文本 repr 抛出 → 传播。
    kbi = BadReprEq(KeyboardInterrupt())
    with _armed(kbi), pytest.raises(KeyboardInterrupt):
        P.build(P(x=1, c=kbi))


class BadReprEq(BadRepr):
    __hash__ = object.__hash__


def test_flags_enum_truthiness_runs_in_python_normalize():
    """BL-03a：dict 值非精确 → normalize(Bool)（Python `bool(v)`）：用户 __bool__ 异常原样
    传播（Host/Control），普通异常 → User（call_site=value_normalize）；Rust 不直接派发。"""
    from neoconstruct import MappingError

    @dataclass
    class P(StructMixin):
        x: Any = field(FlagsEnum(Int8ub, A=1))

    kbi = BadBool(KeyboardInterrupt())
    with pytest.raises(KeyboardInterrupt) as exc_info:
        P.build(P(x={"A": kbi}))
    assert exc_info.value is kbi.exc
    assert kbi.calls == ["__bool__"]

    boom = BadBool(ValueError("bool boom"))
    with pytest.raises(ConstructError) as exc_info:
        P.build(P(x={"A": boom}))
    assert exc_info.value.call_site == "value_normalize"
    assert exc_info.value.__cause__ is boom.exc
    # 对照：精确值正常。
    assert P.build(P(x={"A": True})) == b"\x01"
    assert P.build(P(x={"A": 0})) == b"\x00"


# ---------------------------------------------------------------------------
# S2：Host 原异常 path 同步（嵌套结构），identity/traceback 不变，显式 path 不覆盖
# ---------------------------------------------------------------------------


def test_host_exception_path_synced_through_nested_structs():
    exc = KeyboardInterrupt("nested kbi")

    @dataclass
    class Inner(StructMixin):
        x: Any = field(_raiser_adapter(exc)(Int8ub))

    @dataclass
    class Outer(StructMixin):
        inner: Inner = field(Inner)

    with pytest.raises(KeyboardInterrupt) as exc_info:
        Outer.parse(b"\x01")
    err = exc_info.value
    assert err is exc
    assert err.path == "root.inner.x"
    assert err.__traceback__ is not None


def test_host_exception_explicit_path_not_overwritten():
    exc = KeyboardInterrupt("explicit path")
    exc.path = "root.custom"

    @dataclass
    class P(StructMixin):
        x: Any = field(_raiser_adapter(exc)(Int8ub))

    with pytest.raises(KeyboardInterrupt) as exc_info:
        P.parse(b"\x01")
    assert exc_info.value.path == "root.custom"


# ---------------------------------------------------------------------------
# 负移位：Program 类（ExprContext），Select 内传播
# ---------------------------------------------------------------------------


@dataclass
class _NegShiftProg(StructMixin):
    n: int = field(Int8ub)
    x: Any = field(Select(Bytes(n << -1), Bytes(2)))


def test_negative_shift_is_program_error_and_propagates_in_select():
    with pytest.raises(ConstructError) as exc_info:
        _NegShiftProg.parse(b"\x01ab")
    err = exc_info.value
    assert type(err) is ConstructError
    assert "negative shift" in str(err)
    assert err.path == "root.x.length"
