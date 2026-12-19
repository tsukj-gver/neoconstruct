"""RepeatUntil Element 槽位 owned 强引用回归（discard=True 后置 Bytes(e)/Computed(e)）。

旧实现 ``Context.expr_values`` 存 borrowed ``*mut PyObject``：
- parse 在 ``discard=True`` 时于迭代末尾 drop 最后元素（非 discard 由结果 list 保活）；
- build 的 ``items`` Vec 在 RepeatUntil.build 返回后 drop（迭代器来源的元素只由 Vec 持有）。
Element 槽位仍指向已释放的 PyLong；后置字段 ``Bytes(e)`` / ``Computed(e)`` 读到悬空
指针。``e=301``（>256，不在 CPython 小整数缓存）时没有缓存掩盖，是真实 UAF。

修复后槽位持有 owned 强引用：循环结束后保留最后一个元素（与旧行为兼容），
后置表达式稳定读到 301，parse/build 均不悬空。
"""

from dataclasses import dataclass

from neoconstruct import (
    Bytes,
    Computed,
    Element,
    Int16ub,
    RepeatUntil,
    StructMixin,
    field,
    rfield,
)


def _int16s(values):
    return b"".join(v.to_bytes(2, "big") for v in values)


@dataclass
class P(StructMixin):
    e: int = rfield(Element())
    # discard=True：结果为空 list，但仍求值 terminator（e > 300）。
    items: list = field(RepeatUntil(e > 300, Int16ub, discard=True))
    # 后置：Element 槽位保留最后元素 301（owned 保活）→ 读 301 字节。
    data: bytes = field(Bytes(e))
    seen: int = rfield(Computed(e))


ELEMS = [1, 257, 301]  # 257 与 301 均 >256（非小整数缓存）
PAYLOAD = b"x" * 301
DATA = _int16s(ELEMS) + PAYLOAD


def test_discard_repeat_until_element_slot_alive_for_late_bytes_parse():
    """parse discard=True：循环后 Element 槽位 owned 保活 301，后置 Bytes(e) 正确。"""
    pkt = P.parse(DATA)
    assert pkt.e is None  # Element 字段的实例值仍为 None（不落实例）
    assert pkt.items == []  # discard=True
    assert pkt.data == PAYLOAD
    assert len(pkt.data) == 301
    assert pkt.seen == 301


def test_discard_repeat_until_element_slot_alive_for_late_bytes_build():
    """build：items 用非保活迭代器（range 产生的新 PyLong 仅由 items Vec 持有）。

    旧实现 Vec drop 后 Element 槽位悬空，后置 Bytes(e) 读悬空 PyLong；修复后
    owned 槽位保留最后元素 301，Bytes(e) 期望长度 301，build 字节与输入一致。
    """
    built = P.build(P(items=iter(range(1, 302)), data=PAYLOAD))

    expected = _int16s(range(1, 302)) + PAYLOAD
    assert built == expected
    reparsed = P.parse(built)
    assert reparsed.items == []
    assert reparsed.data == PAYLOAD
    assert reparsed.seen == 301
