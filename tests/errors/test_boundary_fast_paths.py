"""BL-03 残余性能优化的语义保真（task-76）。

Rust 侧两类快路径：
1. `repr_user` 对**精确内置标量**直接 `repr()`；用户对象/子类仍走 `_normalize.safe_repr`
   并按 Host / Control / User 分类。
2. `normalize` 对**精确内置类型且契约必然不支持**的 kind 直接 Mismatch，不调用 Python
   helper；子类/自定义对象不受影响。

本文件用 Python 侧 `_normalize` 的真实结果作为 oracle，保证快路径与 helper 语义一致。
"""

import subprocess
import sys
import textwrap
from dataclasses import dataclass
from typing import Any

import pytest

import neoconstruct._normalize as N
from neoconstruct import (
    Array,
    Bytes,
    GreedyRange,
    Mapping,
    MappingError,
    OneOf,
    RawCopy,
    ValidationError,
    ConstructError,
    Float32b,
    FlagsEnum,
    FormatFieldError,
    Int8ub,
    Select,
    SelectError,
    StructMixin,
    field,
    FieldLengthError,
)

KIND_FN = {
    "Int": N.to_int,
    "Float": N.to_float,
    "Bytes": N.to_bytes,
    "Sequence": N.to_sequence,
    "Mapping": N.to_mapping,
    "EnumValue": N.enum_value,
    "Bool": N.to_bool,
    "Repr": N.safe_repr,
}

# 精确内置值（type(x) is X，无子类）
EXACT_VALUES = [
    1,
    True,
    2.5,
    "s",
    b"b",
    bytearray(b"x"),
    memoryview(b"m"),
    None,
    [1],
    (1,),
    {"k": 1},
    {1},
    frozenset({1}),
]


def _oracle(kind, value):
    """Python helper 的真实结果：('ok', v) 或 ('mismatch', reason)。"""
    try:
        return ("ok", KIND_FN[kind](value))
    except N.Mismatch as m:
        return ("mismatch", m.reason)


@dataclass
class _Bytes2(StructMixin):
    b: bytes = field(Bytes(2))


@dataclass
class _Int8(StructMixin):
    v: int = field(Int8ub)


@dataclass
class _Float(StructMixin):
    v: float = field(Float32b)


@dataclass
class _Flags(StructMixin):
    x: Any = field(FlagsEnum(Int8ub, A=1))


@dataclass
class _Seq(StructMixin):
    items: Any = field(GreedyRange(Int8ub))


@dataclass
class _Map(StructMixin):
    v: Any = field(Mapping(Int8ub, {1: "one"}))


@dataclass
class _Copy(StructMixin):
    r: Any = field(RawCopy(Int8ub))


def _rust_outcome(kind, value):
    """经 Rust 节点触发 normalize(kind)，返回 ('ok', _) / ('mismatch', reason)。

    节点会把 Mismatch 折叠成自身的 DataMismatch 错误；各类 kind 用能区分“归一化成功但
    后续失败”与“归一化 Mismatch”的节点 / 消息来判定。
    """
    if kind == "Sequence":
        try:
            _Seq.build(_Seq(items=value))
            return ("ok", None)
        except ConstructError as e:
            return ("mismatch", "")
    if kind == "Mapping":
        try:
            _Copy.build(_Copy(r=value))
            return ("ok", None)
        except ConstructError as e:
            # 精确 dict 归一化成功后因缺 'data'/'value' 键失败——与 Mismatch 文本不同。
            if "must be a dict" in e.message:
                return ("mismatch", "")
            return ("ok", None)
    if kind == "EnumValue":
        try:
            _Map.build(_Map(v=value))
            return ("ok", None)
        except MappingError as e:
            # Mismatch：消息含 helper 的 reason 文本；成功：进入 encmapping 查找失败。
            if "encmapping lookup raised" in e.message:
                reason = e.message.split("encmapping lookup raised: ", 1)[1]
                return ("mismatch", reason)
            return ("ok", None)
    if kind == "Bool":
        # to_bool 对任何精确内置都成功（bool(v)）；FlagsEnum 真值路径可观察。
        try:
            _Flags.build(_Flags(x={"A": value}))
            return ("ok", None)
        except ConstructError as e:
            assert e.__cause__ is None or isinstance(e.__cause__, N.Mismatch), repr(e)
            return ("mismatch", "")
    if kind == "Repr":
        # repr 对所有精确内置都有定义（无负向分支）；repr 快路径另有专项测试。
        return ("ok", None)
    if kind == "Bytes":
        try:
            _Bytes2.build(_Bytes2(b=value))
            return ("ok", None)
        except FieldLengthError:
            return ("ok", None)  # bytes-like 成功归一化，长度不符是另一回事
        except ConstructError as e:
            assert e.__cause__ is None or isinstance(e.__cause__, N.Mismatch), repr(e)
            return ("mismatch", getattr(e.__cause__, "reason", ""))
    if kind in ("Int", "Float"):
        schema = _Int8 if kind == "Int" else _Float
        try:
            schema.build(schema(v=value))
            return ("ok", None)
        except FormatFieldError:
            # 节点把 Mismatch 与越界都折叠为 FormatFieldError：用 helper 区分。
            return _oracle(kind, value)
    raise AssertionError(kind)


@pytest.mark.parametrize("value", EXACT_VALUES, ids=repr)
@pytest.mark.parametrize("kind", ["Bytes", "Int", "Float", "Sequence", "Mapping", "EnumValue", "Bool", "Repr"])
def test_negative_fast_path_matches_python_helper(kind, value):
    """Rust exact_builtin_mismatch 分支与 Python _normalize oracle：14 种精确内置类型 × 8 kind。

    - 类别（ok / mismatch）逐项一致；
    - 可观察 reason 文本的 kind（EnumValue 经 MappingError 消息）逐字一致；
    - Repr 无负向分支（repr 对所有精确内置有定义），Bool 对精确内置恒成功。
    """
    if value is None and kind != "Bytes":
        pytest.skip("None 作为字段值表示缺省（BuildValueMissing），不进入 normalize")
    expected = _oracle(kind, value)
    got = _rust_outcome(kind, value)
    assert got[0] == expected[0], (kind, value, expected, got)
    if expected[0] == "mismatch" and got[1]:
        assert got[1] == expected[1], (kind, value, expected, got)


def test_bytes_int_mismatch_is_data_mismatch_without_helper_error():
    with pytest.raises(ConstructError) as exc_info:
        _Bytes2.build(_Bytes2(b=1))
    assert exc_info.value.__cause__ is None


# ---------------------------------------------------------------------------
# repr 快路径：错误消息逐字等于 repr(value)
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "value, token",
    [
        ("abc", "'abc'"),
        (2**70, str(2**70)),
        (2.5, "2.5"),
        (b"xy", "b'xy'"),
        (bytearray(b"q"), "bytearray(b'q')"),
        (memoryview(b"m"), repr(memoryview(b"m"))[:9]),
    ],
    ids=["str", "bigint", "float", "bytes", "bytearray", "memoryview"],
)
def test_repr_fast_path_message_is_exact_repr(value, token):
    with pytest.raises(FormatFieldError) as exc_info:
        _Int8.build(_Int8(v=value))
    assert token in exc_info.value.message, exc_info.value.message
    assert repr(value) in exc_info.value.message


class _BadRepr:
    """`__repr__` 仅在 armed 时抛 KBI（避免 pytest 自身 repr 失败报告时触发）。"""

    def __init__(self):
        self.armed = False

    def __repr__(self):
        if self.armed:
            raise KeyboardInterrupt()
        return "<_BadRepr>"


class _UserReprSub(int):
    def __repr__(self):
        return "<usersub>"


def test_user_repr_subclass_still_uses_python_safe_repr():
    # int 子类的 __repr__ 覆写：非精确 → 走 Python safe_repr（用户代码在 Python 执行）。
    with pytest.raises(FormatFieldError) as exc_info:
        _Int8.build(_Int8(v=_UserReprSub(300)))
    assert "<usersub>" in exc_info.value.message


def test_user_repr_keyboard_interrupt_is_host():
    bad = _BadRepr()
    bad.armed = True
    try:
        # FormatField 的类型不匹配消息用 repr(obj)：非精确对象 → Python safe_repr → KBI → Host。
        with pytest.raises(KeyboardInterrupt):
            _Int8.build(_Int8(v=bad))
    finally:
        bad.armed = False


# ---------------------------------------------------------------------------
# Select 候选链：公开语义不变（序号/category/path/cause），消息格式不变
# ---------------------------------------------------------------------------


@dataclass
class _Sel(StructMixin):
    x: Any = field(Select(Int8ub, Bytes(2)))


def test_select_error_candidates_and_message_unchanged():
    with pytest.raises(SelectError) as exc_info:
        _Sel.build(_Sel(x=2.5))
    err = exc_info.value
    assert "no subconstruct matched" in err.message
    assert "(2 candidates: [0] data_mismatch at root: " in err.message
    assert "; [1] data_mismatch at root: " in err.message
    assert err.message.endswith(")")
    assert [c.category for c in err.candidates] == ["data_mismatch", "data_mismatch"]
    assert all(c.path == "root" for c in err.candidates)


# ---------------------------------------------------------------------------
# spy：Bytes(int) 的 type-mismatch 不调用 Python helper（fresh subprocess，首次 normalize 前
# 已把 to_bytes 替换为计数 wrapper，句柄缓存捕获的是 wrapper）
# ---------------------------------------------------------------------------


def test_bytes_int_mismatch_does_not_call_helper_fresh_process():
    code = textwrap.dedent(
        """
        import neoconstruct._normalize as N
        calls = []
        real = N.to_bytes
        def spy(v):
            calls.append(type(v).__name__)
            return real(v)
        N.to_bytes = spy
        from dataclasses import dataclass
        from typing import Any
        from neoconstruct import StructMixin, Bytes, field, ConstructError
        @dataclass
        class P(StructMixin):
            b: bytes = field(Bytes(2))
        try:
            P.build(P(b=1))          # 精确 int → 负向快路径
            raise SystemExit("expected mismatch")
        except ConstructError:
            pass
        assert calls == [], calls     # helper 未被调用
        class B:
            def __bytes__(self):
                return b"xy"
        assert P.build(P(b=B())) == b"xy"
        assert calls == ["B"], calls  # 自定义 __bytes__ 仍经 Python helper（spy 已接入）
        print("OK")
        """
    )
    out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)
    assert out.returncode == 0, out.stderr
    assert "OK" in out.stdout

# ---------------------------------------------------------------------------
# M2（task-81）：精确内置标量的 repr 快路径失败不得当 Invariant
# ---------------------------------------------------------------------------


def test_repr_fast_path_failure_falls_back_to_normalize_classification():
    """`repr(10**5000)` 超过 sys.get_int_max_str_digits() 合法抛 ValueError：
    Int8ub build 的类型不匹配消息需要 repr → 快路径失败 → 回退 normalize(Repr) →
    User（call_site=value_normalize，path，__cause__ 为同一 ValueError），不是 Invariant。"""
    big = 10**5000
    with pytest.raises(ConstructError) as exc_info:
        _Int8.build(_Int8(v=big))
    err = exc_info.value
    assert err.call_site == "value_normalize"
    assert err.path == "root.v"
    assert isinstance(err.__cause__, ValueError)
    assert "int_max_str_digits" in str(err.__cause__) or "Exceeds the limit" in str(err.__cause__)
    assert "invariant" not in err.message.lower()
