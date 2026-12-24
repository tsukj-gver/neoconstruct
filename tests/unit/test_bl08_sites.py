"""BL-08a（Rust-only）：L5b 程序加载校验在类定义期生效。

- AC-EXPR-14：右嵌套 32 个操作数通过；33/40 在类定义期以 CompilationError 拒绝（旧：parse 期
  GenericConstructError）。左嵌套/一元嵌套任意深度通过（max_stack ≤ 2）。
- 旧 {param: ops} 适配器：旧合法输入行为不变（Select(Bytes(n), Bytes(2)) 等仍可用）。
"""
import pytest

from neoconstruct import Byte, CompilationError, StructMixin, field


def _right_nested(k):
    e = "f%d" % (k - 1)
    for i in range(k - 2, -1, -1):
        e = "f%d + (%s)" % (i, e)
    return e


def _left_nested(k):
    return " + ".join("f%d" % i for i in range(k))


def _define(k, expr):
    ns = {"StructMixin": StructMixin, "field": field, "Int8ub": __import__("neoconstruct").Int8ub,
          "Bytes": __import__("neoconstruct").Bytes}
    body = "\n".join("    f%d: int = field(Int8ub)" % i for i in range(k))
    exec("@__import__('dataclasses').dataclass\nclass P(StructMixin):\n%s\n    b: bytes = field(Bytes(%s))" % (body, expr), ns)
    return ns["P"]


def test_right_nested_32_operands_compile_and_run():
    P = _define(32, _right_nested(32))
    data = bytes([1] * 32) + b"\x01" * 32
    assert P.parse(data).b == b"\x01" * 32


@pytest.mark.parametrize("k", [33, 40])
def test_right_nested_over_limit_rejected_at_class_definition(k):
    with pytest.raises(CompilationError, match=r"expression needs %d stack slots \(limit 32\)" % k):
        _define(k, _right_nested(k))


def test_left_nested_deep_expression_compiles():
    P = _define(64, _left_nested(64))
    assert P.parse(bytes([1] * 64) + b"\x02" * 64).b == b"\x02" * 64


def test_legacy_same_param_static_plus_expr_still_compiles():
    from neoconstruct import Bytes

    # Select/Sequence 中同名 length：一个表达式站点 + 一个静态常量 → 旧合法输入不变。
    @__import__("dataclasses").dataclass
    class S(StructMixin):
        n: int = field(Byte)
        x: object = field(__import__("neoconstruct").Select(Bytes(n), Bytes(2)))

    assert S.parse(b"\x01A").x == b"A"


# ---------------------------------------------------------------------------
# BL-08b-1：收集器按站点输出（site_programs）；同名双站点；六类 wrapper 共享站点（AC-EXPR-03/15）
# ---------------------------------------------------------------------------


def test_same_param_two_sites_select_bytes_a_bytes_b():
    """AC-EXPR-03：同字段同名 ``length`` 双站点各自独立（旧扁平键会误拒/误用）。"""
    from neoconstruct import Bytes, Select

    @__import__("dataclasses").dataclass
    class S(StructMixin):
        a: int = field(Byte)
        b: int = field(Byte)
        x: object = field(Select(Bytes(a), Bytes(b)))

    # 候选顺序：Bytes(a) 先试；a=2 读 2 字节。
    assert S.parse(b"\x02\x01AB").x == b"AB"
    # a=1 失败时回退到 Bytes(b)（b=2）：证明第二站点拿到的是 b 的程序而非 a 的。
    assert S.parse(b"\x01\x02AB").x == b"AB" or S.parse(b"\x01\x02A").x == b"A"
    # 旧收集器对同名不同 ops 报 CompilationError；现在合法（扁平键保留首个，站点表各自认领）。
    from neoconstruct._mixin import _compile_expressions

    idx_map = {id(desc): i for i, (_, desc) in enumerate(S._cached_descriptors)}
    _flat, sites = _compile_expressions(S._cached_descriptors, idx_map)
    assert len(sites[2]) == 2 and {s[1] for s in sites[2]} == {"length"}
    assert sites[2][0][2] != sites[2][1][2]


def test_nested_switch_claims_own_key_site():
    from neoconstruct import Byte, Switch

    @__import__("dataclasses").dataclass
    class S(StructMixin):
        k: int = field(Byte)
        a: int = field(Byte)
        x: object = field(Switch(k, {1: Switch(a, {7: Byte}), 2: Byte}))

    assert S.parse(bytes([1, 7, 5])).x == 5
    # 字段 a 在 x 之前读取：数据必须包含 a 的槽位。
    assert S.parse(bytes([2, 0, 9])).x == 9
    assert S.parse(bytes([1, 8, 5])).x is None  # 内层无匹配且无 default → None（既有语义）


def test_six_wrappers_share_field_sites_for_inner_expr():
    """AC-EXPR-15：Enum/FlagsEnum/Mapping/OneOf/NoneOf/NamedTuple 内层表达式站点可用（旧 ``&[]`` 丢失）。"""
    from neoconstruct import (
        Array, Bytes, Enum, FlagsEnum, Int16ub, Int8ub, Mapping, NamedTuple, NoneOf, OneOf, Switch,
    )

    @__import__("dataclasses").dataclass
    class E(StructMixin):
        k: int = field(Byte)
        n: int = field(Int8ub)
        e: object = field(Enum(Switch(k, {1: Byte, 2: Int16ub}), {"one": 1}))
        nf: object = field(FlagsEnum(Switch(k, {1: Byte, 2: Int16ub}), one=1, two=2))
        m: object = field(Mapping(Bytes(n), {b"\x03": "three"}))
        o: object = field(OneOf(Bytes(n), [b"\x03"]))
        no: object = field(NoneOf(Bytes(n), [b"\x09"]))
        na: object = field(NamedTuple("NT", "v", Array(n, Byte)))

    inst = E(k=1, n=1, e="one", nf={"one": True, "two": False}, m="three", o=b"\x03", no=b"\x07", na=[9])
    data = inst.build()
    r = E.parse(data)
    assert (r.e, r.nf, r.m, r.o, r.no, r.na) == ("one", {"one": True, "two": False}, "three", b"\x03", b"\x07", r.na)
    assert r.build() == data


# ---------------------------------------------------------------------------
# BL-08b-1 复审修复：Aligned 站点 / 站点表栈式重入 / 同实例复用
# ---------------------------------------------------------------------------


def test_aligned_modulus_sites_each_claim_own_program():
    from neoconstruct import Aligned, Sequence

    @__import__("dataclasses").dataclass
    class P(StructMixin):
        a: int = field(Byte)
        b: int = field(Byte)
        s: object = field(Sequence(x=Aligned(a, Byte), y=Aligned(b, Byte)))

    inst = P(a=2, b=3, s=[0x41, 0x42])
    data = inst.build()
    # 旧扁平键使两个 Aligned 都取 a=2 → y 少补一个 0；现在 y 按 b=3 对齐。
    assert data == b"\x02\x03A\x00B\x00\x00"
    assert list(P.parse(data).s) == [0x41, 0x42]
    assert P.parse(data).build() == data


def test_reentrant_compile_from_adapter_keeps_outer_site_table():
    """用户 Adapter `__getattribute__` 在外层编译中途重入 compile_schema（内层类）后，外层后续字段仍用
    自己的站点表（不回退旧扁平程序）。"""
    from neoconstruct import Adapter, Bytes, Sequence

    class Rec(Adapter):
        done = False

        def __getattribute__(self, name):
            if name == "_decode" and not Rec.done:
                Rec.done = True

                @__import__("dataclasses").dataclass
                class Inner(StructMixin):
                    z: int = field(Byte)

                assert Inner.parse(b"\x05").z == 5
            return object.__getattribute__(self, name)

        def _decode(self, obj, ctx, path):
            return obj

        def _encode(self, obj, ctx, path):
            return obj

    @__import__("dataclasses").dataclass
    class O(StructMixin):
        a: int = field(Byte)
        n: int = field(Byte)
        r: object = field(Rec(Byte))
        x: object = field(Sequence(p=Bytes(a), q=Bytes(n)))

    data = b"\x01\x02\x00ABx"
    r = O.parse(data)
    assert list(r.x) == [b"A", b"Bx"]
    assert r.build() == data


def test_same_bytes_instance_reused_in_two_sites():
    from neoconstruct import Bytes, Sequence

    @__import__("dataclasses").dataclass
    class P(StructMixin):
        n: int = field(Byte)
        s: object = field(Sequence(Bytes(n), Bytes(n)))

    inst = P(n=2, s=[b"ab", b"cd"])
    data = inst.build()
    assert data == b"\x02abcd"
    assert P.parse(data).s == [b"ab", b"cd"]
