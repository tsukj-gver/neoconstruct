"""Union.build 单次 get_item 回归（自定义键 __hash__/__eq__ 触发 panic）。

修复前 ``UnionNode::build`` 先 ``get_item(name).is_some()`` 判断命中，命中后又
二次 ``get_item(name).expect(...)`` 取值。自定义 dict 键若与 ``"raw"`` hash
相同、``__eq__`` 第一次返回 True 之后返回 False，第二次查找得到 None 并在
Rust 侧 ``expect`` panic（Python 侧是 PyO3 ``PanicException``，不是
``UnionError``）。

修复后只做一次 ``get_item`` 并直接使用取到的值：命中即按"首个命中优先"的
原有优先级 build 该 subcon；未命中则继续下一个 subcon，全部未命中仍抛
``UnionError``。
"""

from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Bytes,
    Int16ub,
    StructMixin,
    Union,
    UnionError,
    field,
)


class _OnceEqualKey:
    """``hash == hash("raw")``；仅第一次与 ``"raw"`` 比较返回 True。"""

    def __init__(self, match: bool = True):
        self.match = match
        self.eq_calls = 0

    def __hash__(self):
        return hash("raw")

    def __eq__(self, other):
        self.eq_calls += 1
        return self.match and self.eq_calls == 1 and other == "raw"

    def __repr__(self):
        return f"<OnceEqualKey eq_calls={self.eq_calls}>"


@dataclass
class P(StructMixin):
    u: Any = field(Union(0, raw=Bytes(2), num=Int16ub))


def test_union_build_custom_key_single_lookup_succeeds_without_panic():
    """自定义键首次命中：只查找一次，直接 build raw → b"AB"，不再 panic。"""
    key = _OnceEqualKey()
    built = P.build(P(u={key: b"AB"}))
    assert built == b"AB"
    # 修复前这里是 2 次（第二次返回 None → expect("value present when take=true") panic）。
    assert key.eq_calls == 1


def test_union_build_custom_key_first_match_keeps_subcon_priority():
    """同时提供 'num' 键时，首个命中的 raw 仍优先（原有优先级不变）。"""
    key = _OnceEqualKey()
    built = P.build(P(u={key: b"AB", "num": 0x4142}))
    assert built == b"AB"
    assert key.eq_calls == 1


def test_union_build_custom_key_no_match_falls_through_to_next_subcon():
    """自定义键不匹配时继续下一个 subcon（num）→ b"AB"（无 panic / 正常回退）。"""
    key = _OnceEqualKey(match=False)
    built = P.build(P(u={key: b"ZZ", "num": 0x4142}))
    assert built == b"AB"  # Int16ub big-endian 0x4142
    # 不断言精确 __eq__ 次数：不匹配路径上 Python dict 的探测（及错误路径的
    # dict repr）对自定义键可能多次调用 __eq__，次数依赖 PYTHONHASHSEED；
    # 本用例锁定的行为是"无 panic + 正确回退到下一个 subcon"。


def test_union_build_custom_key_no_match_only_raises_union_error():
    """仅自定义键且不匹配 → UnionError（不是 PanicException）。"""
    key = _OnceEqualKey(match=False)
    with pytest.raises(UnionError, match="cannot build"):
        P.build(P(u={key: b"ZZ"}))
    # 同上：UnionError 消息里的 obj.repr() 可能再次调用自定义键 __eq__，故不
    # 断言精确次数；关键是抛 UnionError 而不是 PanicException。
