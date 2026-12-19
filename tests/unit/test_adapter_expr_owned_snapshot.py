"""Adapter 改写 context dict 后表达式槽位 owned 快照稳定性回归。

旧实现 expr 槽位是 borrowed 指针：Adapter 回调拿到真实的 context dict，执行
``context["a"] = 0`` 会 DECREF 旧的大整数 PyLong；槽位仍指向已释放对象，随后
``Computed(a + 1)`` 读到被堆 churn 复用的随机值（设计文档复现：期望
1099511640122，实际 200000）。

修复后槽位是 owned 强引用（最近一次 set_field_at* 的快照）：dict 被 Adapter
改写、旧值被 DECREF、堆大量分配同尺寸 PyLong churn，都不会影响表达式读取；
Computed(a+1) 稳定得到原值 +1 = 1099511640122。build 方向同样成立（用
IfThenElse 分支选择观察 computed 值）。
"""

from dataclasses import dataclass

from neoconstruct import (
    Adapter,
    Computed,
    IfThenElse,
    Int8ub,
    Int16ub,
    Int64ub,
    StructMixin,
    field,
    rfield,
)

BIG = 1099511640121  # 2-digit PyLong（>2^30），非小整数缓存
EXPECTED = BIG + 1  # 1099511640122

# 让 churn 分配的 PyLong 存活到表达式求值之后，确保旧实现的悬空槽位读到稳定
# 的复用值（199999 → a+1 = 200000），而不是再次释放后的偶然旧字节。
_KEEP_ALIVE = []


class ContextChurnAdapter(Adapter):
    """在 _decode/_encode 中改写 context["a"] 并做等尺寸 PyLong 堆 churn。"""

    @staticmethod
    def _mutate(context):
        context["a"] = 0  # dict 覆盖：旧 BIG 的 PyLong 被 DECREF（旧实现的悬空起点）
        _KEEP_ALIVE.clear()
        # 199999 在 2^30 以内、与 BIG 同为 pymalloc 32 字节尺寸类；首个分配最可能
        # 复用刚释放的旧 PyLong 块。保持存活，保证后续表达式读到这个复用对象。
        _KEEP_ALIVE.extend(199999 + i for i in range(256))

    def _decode(self, obj, context, path):
        self._mutate(context)
        return obj

    def _encode(self, obj, context, path):
        self._mutate(context)
        return obj


@dataclass
class P(StructMixin):
    a: int = field(Int64ub)
    ad: int = field(ContextChurnAdapter(Int8ub))
    # 表达式在 Adapter 之后求值：读的必须是 owned 快照 BIG，不是 dict 中被
    # Adapter 改写的 0，也不是被复用块里的 199999。
    c: int = rfield(Computed(a + 1))
    # 观察 build 方向的 c：快照正确选 Int8ub（1 字节），错误则选 Int16ub（2 字节）。
    probe: int = field(IfThenElse(c == EXPECTED, Int8ub, Int16ub))


DATA = BIG.to_bytes(8, "big") + b"\x00\x2a"


def test_adapter_dict_mutation_does_not_affect_owned_expr_snapshot_parse():
    pkt = P.parse(DATA)
    # Adapter 确实改写了真实 context dict（parse 时即实例 __dict__）。
    assert pkt.a == 0
    assert pkt.ad == 0
    # 表达式槽位是 owned 快照：仍是 BIG → +1 = 1099511640122。
    assert pkt.c == EXPECTED
    assert pkt.probe == 0x2A


def test_adapter_dict_mutation_does_not_affect_owned_expr_snapshot_build():
    built = P.build(P(a=BIG, ad=0, probe=0x2A))
    # probe 因快照 c == EXPECTED 选中 Int8ub：输出与输入一致（不是 11 字节）。
    assert built == DATA
    reparsed = P.parse(built)
    assert reparsed.c == EXPECTED
    assert reparsed.probe == 0x2A
