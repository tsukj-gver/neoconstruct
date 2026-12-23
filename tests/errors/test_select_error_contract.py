"""Select 错误契约（task-97）：默认不保留候选链，只保留 base SelectError + 分类重试语义。

- DataMismatch 候选失败 → 回退并丢弃候选错误，继续重试；
- 全部失败 → ``SelectError``，message 为 base（parse ``no subconstruct matched``；build
  ``no subconstruct matched: <obj>``），``path`` 正确，**没有** ``candidates`` 属性；
- Program / Control / Host / User 类错误原样传播，不产生 SelectError；
- 空 Select 同样 SelectError；
- ``SelectError`` 是普通 ``ConstructError`` 子类：pickle / copy 行为与基类一致。
"""

import copy
import pickle
from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    Bytes,
    ConstructError,
    ExplicitError,
    Int8ub,
    Int16ub,
    Int32ub,
    Select,
    SelectError,
    StructMixin,
    field,
)


@dataclass
class Retry(StructMixin):
    x: Any = field(Select(Int32ub, Int16ub))


@dataclass
class First(StructMixin):
    x: Any = field(Select(Int8ub, Int32ub))


@dataclass
class All2(StructMixin):
    x: Any = field(Select(Int32ub, Int16ub))


@dataclass
class Empty(StructMixin):
    x: Any = field(Select())


class _Expl(ExplicitError):
    pass


def test_retry_after_data_mismatch_succeeds():
    assert Retry.parse(b"\x01\x02").x == 0x0102
    assert First.parse(b"\x07").x == 7
    # build 侧首候选 Int32ub 接受 int（不按类型拆分）：与 Python construct 一致。
    assert Retry.build(Retry(x=0x0102)) == b"\x00\x00\x01\x02"


def test_all_fail_is_base_select_error_without_candidates():
    with pytest.raises(SelectError) as exc_info:
        All2.parse(b"\x01")
    err = exc_info.value
    assert type(err) is SelectError
    assert err.message == "no subconstruct matched"
    assert err.path == "root.x"
    assert not hasattr(err, "candidates")
    assert "no subconstruct matched" in str(err)
    # build 侧 base 带 obj。
    with pytest.raises(SelectError) as exc_info:
        All2.build(All2(x=2.5))
    assert exc_info.value.message.startswith("no subconstruct matched: ")


def test_empty_select_raises_base_select_error():
    with pytest.raises(SelectError) as exc_info:
        Empty.parse(b"\x01")
    assert exc_info.value.message == "no subconstruct matched"
    assert not hasattr(exc_info.value, "candidates")


@pytest.mark.parametrize("kind", ["control", "host", "user"])
def test_non_data_mismatch_propagates_instead_of_select_error(kind):
    exc = {"control": _Expl("stop"), "host": KeyboardInterrupt(), "user": ValueError("boom")}[kind]

    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise exc

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class P(StructMixin):
        x: Any = field(Select(Int32ub, Raiser(Int8ub)))

    with pytest.raises(BaseException) as exc_info:
        P.parse(b"\x01")
    if kind == "user":
        assert isinstance(exc_info.value, ConstructError) and not isinstance(exc_info.value, SelectError)
        assert exc_info.value.__cause__ is exc
    else:
        assert exc_info.value is exc


def test_select_error_pickle_and_copy_like_plain_exception():
    with pytest.raises(SelectError) as exc_info:
        All2.parse(b"\x01")
    err = exc_info.value
    restored = pickle.loads(pickle.dumps(err))
    assert type(restored) is SelectError
    assert restored.path == err.path
    assert restored.message == err.message
    shallow = copy.copy(err)
    assert type(shallow) is SelectError and shallow.path == err.path
    assert "__cause__" not in SelectError.__dict__ and not hasattr(err, "candidates")
