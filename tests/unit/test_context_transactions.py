"""BL-04b：Context 事务/候选回滚（设计 §3；T6/T7/T8/T11/T12/T13/T13b/T13c/T24）。

- Select 候选 = 事务（CommitOnOk）：DataMismatch/Control/Host/User 失败 → 回滚（D2）；
  StopField → commit 后传播（D3）。
- Peek = AlwaysRollback：成功也回滚（D4）；StopField 回滚后传播。
- GreedyRange 每迭代 = CommitOnOkRollbackAll。
"""

from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    Bytes,
    Element,
    GreedyBytes,
    GreedyRange,
    If,
    Int8ub,
    Int16ub,
    Peek,
    RepeatUntil,
    Select,
    Sequence,
    StopIf,
    StructMixin,
    field,
    rfield,
)
from neoconstruct import ConstructError, ExplicitError


class Seen(Adapter):
    seen = None

    def _decode(self, obj, context, path):
        type(self).seen = dict(context)
        return obj

    def _encode(self, obj, context, path):
        return obj


def _assert_element_slot_restored():
    # 事务前 Element 槽位为 None 对象（RO 字段初值）；回滚后不得残留候选写入值。
    assert Seen.seen.get("e", "absent") is None, Seen.seen


def test_t6_t11_select_failed_candidate_rolls_back_element_slot():
    """候选 1（RepeatUntil）写 Element 槽位（e=127）后 DataMismatch → 回滚；后续 Adapter 看不到 127。"""

    @dataclass
    class S(StructMixin):
        e: int = rfield(Element())
        items: list = field(Select(RepeatUntil(e > 300, Int8ub), Int8ub))
        after: int = field(Seen(Int8ub))

    pkt = S.parse(b"\x7f\x2a")
    assert pkt.items == 0x7F and pkt.after == 0x2A
    _assert_element_slot_restored()


def test_t7_build_side_failed_candidate_rollback():
    @dataclass
    class S(StructMixin):
        e: int = rfield(Element())
        items: list = field(Select(RepeatUntil(e > 300, Int8ub), Int8ub))
        after: int = field(Seen(Int8ub))

    built = S.build(S(items=1, after=2))
    assert built == b"\x01\x02"


def test_t8_peek_failure_rolls_back_context():
    @dataclass
    class S(StructMixin):
        e: int = rfield(Element())
        p: Any = field(Peek(RepeatUntil(e > 300, Int8ub)))
        a: int = field(Seen(Int8ub))

    pkt = S.parse(b"\x7f\x2a")
    assert pkt.p is None  # DataMismatch 被 Peek 吞掉
    assert pkt.a == 0x7F
    _assert_element_slot_restored()


def test_t8b_peek_success_rolls_back_context():
    """Peek 内成功写 Element（首元素 7 > 5）→ 仍回滚（D4）。"""

    @dataclass
    class S(StructMixin):
        e: int = rfield(Element())
        p: Any = field(Peek(RepeatUntil(e > 5, Int8ub)))
        a: int = field(Seen(Int8ub))

    pkt = S.parse(b"\x07\x2a")
    assert pkt.p == [7]
    assert pkt.a == 7
    _assert_element_slot_restored()


def test_t12_control_host_user_propagate_after_candidate_writes():
    class Stop(ExplicitError):
        pass

    def mk(exc):
        class Raiser(Adapter):
            def _decode(self, obj, context, path):
                raise exc

            def _encode(self, obj, context, path):
                return obj

        @dataclass
        class S(StructMixin):
            e: int = rfield(Element())
            items: list = field(Select(Sequence(RepeatUntil(e > 5, Int8ub), Raiser(Int8ub)), Int8ub))
            after: int = field(Seen(Int8ub))

        return S

    with pytest.raises(Stop):
        mk(Stop("stop")).parse(b"\x07\x01")
    with pytest.raises(KeyboardInterrupt):
        mk(KeyboardInterrupt()).parse(b"\x07\x01")
    with pytest.raises(ConstructError) as exc_info:
        mk(ValueError("boom")).parse(b"\x07\x01")
    assert isinstance(exc_info.value.__cause__, ValueError)


def test_t13_select_candidate_stopfield_commits_and_propagates():
    @dataclass
    class S(StructMixin):
        a: int = field(Int8ub)
        s: Any = field(Select(If(True, StopIf(True)), Int16ub))
        b: int = field(Int8ub)

    pkt = S.parse(b"\x01\x02\x03")
    assert pkt.a == 1
    # StopField 穿过 Select（commit）传播到 StructNode → break：s 未写入、b 不再解析。
    assert "s" not in vars(pkt) and "b" not in vars(pkt)
    # build 方向同样 commit + 传播。
    assert S.build(pkt) == b"\x01"


def test_t13b_peek_stopfield_rolls_back_and_propagates():
    @dataclass
    class S(StructMixin):
        a: int = field(Int8ub)
        p: Any = field(Peek(If(True, StopIf(True))))
        b: int = field(Int8ub)

    # StopField 回滚后传播（Peek 不吞）：StructNode 捕获 → break，b 不再解析。
    pkt = S.parse(b"\x01\x02")
    assert pkt.a == 1 and "b" not in vars(pkt)


def test_t13c_greedy_range_stopif_iteration_rolled_back():
    """GreedyRange 迭代 = CommitOnOkRollbackAll：StopField 迭代回滚（seek 到迭代起点）后 break。

    （Sequence 会捕获内部 StopField，故用 If 透传使 StopField 到达 GreedyRange。）

    注：设计 T13c 的"第 3 元素 StopIf"需要 Index 槽位在 GreedyRange 迭代内可被表达式读取
    （`Index()` 目前仅 RepeatUntil 写槽位；嵌套 Struct 的 StopIf 在 GreedyRange 内不生效，
    43ac8f6 同样如此），属既有 Index 语义限制，不在 04b 范围。
    """

    @dataclass
    class S(StructMixin):
        items: list = field(GreedyRange(If(True, StopIf(True))))
        tail: bytes = field(GreedyBytes)

    pkt = S.parse(b"\x0a\xff")
    assert pkt.items == []  # 终止迭代不算成功元素
    assert pkt.tail == b"\x0a\xff"  # 流回到迭代起点


def test_t24_failed_candidate_with_greedy_range_rolls_back_index():
    """候选 1 含 GreedyRange（改 `_index`）后 DataMismatch → `_index` 随事务恢复；候选 2 成功。"""

    @dataclass
    class S(StructMixin):
        g: Any = field(Select(Sequence(GreedyRange(Int8ub), Bytes(2)), Bytes(1)))
        tail: bytes = field(GreedyBytes)

    pkt = S.parse(b"\x07\x2a")
    assert pkt.g == b"\x07" and pkt.tail == b"\x2a"
