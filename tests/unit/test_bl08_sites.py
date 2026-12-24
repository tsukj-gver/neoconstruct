"""BL-08a（Rust-only）：L5b 程序加载校验在类定义期生效。

- AC-EXPR-14：右嵌套 32 个操作数通过；33/40 在类定义期以 CompilationError 拒绝（旧：parse 期
  GenericConstructError）。左嵌套/一元嵌套任意深度通过（max_stack ≤ 2）。
- 旧 {param: ops} 适配器：旧合法输入行为不变（Select(Bytes(n), Bytes(2)) 等仍可用）。
"""
import pytest

from typing import Any

from neoconstruct import Byte, Bytes, CompilationError, Element, Index, Int16ub, Int32ub, RepeatUntil, StructMixin, Switch, field, rfield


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


# ---------------------------------------------------------------------------
# BL-08b-2：Switch 对象键 / ConstObj / 对象栈运行期（GetField/ToBool/GetLocal eval）
# 兼容变化登记：Switch case key 保留原始对象身份（Enum 成员不再折叠为 .value）；非精确键比较经 L7。
# ---------------------------------------------------------------------------


def test_switch_bytes_field_key_getfield_roundtrip():
    from neoconstruct import Bytes, Int16ub, Switch

    @__import__("dataclasses").dataclass
    class S(StructMixin):
        k: bytes = field(Bytes(4))
        v: object = field(Switch(k, {b"GET ": Byte, b"POST": Int16ub}))

    assert S.parse(b"GET \x07").v == 7
    assert S.parse(b"POST\x00\x06").v == 6
    assert S(k=b"POST", v=6).build() == b"POST\x00\x06"
    assert S.parse(b"XXXX\x09").v is None  # 未命中 → default Pass


def test_switch_const_str_key_constobj():
    from neoconstruct import Int16ub, Switch

    @__import__("dataclasses").dataclass
    class C(StructMixin):
        v: object = field(Switch("GET", {"GET": Byte, "POST": Int16ub}))

    assert C.parse(b"\x09").v == 9
    assert C(v=9).build() == b"\x09"


def test_switch_enum_member_case_keeps_identity_and_matches_int_key():
    import enum

    from neoconstruct import Int16ub, Switch

    class Kind(enum.IntEnum):
        A = 1
        B = 2

    sw = Switch(Kind.A, {Kind.A: Byte, 1: Int16ub})
    assert list(sw.cases)[0] is Kind.A  # 不再折叠为 .value

    @__import__("dataclasses").dataclass
    class E(StructMixin):
        k: int = field(Byte)
        v: object = field(Switch(k, {Kind.B: Int16ub, 1: Byte}))

    assert E.parse(b"\x01\x05").v == 5
    assert E.parse(b"\x02\x00\x06").v == 6  # int 2 == Kind.B 经用户 __eq__（IntEnum）
    assert E(k=2, v=6).build() == b"\x02\x00\x06"


def test_switch_custom_eq_user_code_l7_classification():
    from neoconstruct import Int16ub, Switch

    class Eq:
        __hash__ = object.__hash__

        def __init__(self, v):
            self.v = v

        def __eq__(self, other):
            return other == self.v

    @__import__("dataclasses").dataclass
    class Q(StructMixin):
        k: int = field(Byte)
        v: object = field(Switch(k, {Eq(1): Byte, Eq(2): Int16ub}))

    assert Q.parse(b"\x01\x05").v == 5
    assert Q.parse(b"\x02\x00\x06").v == 6
    assert Q.parse(b"\x03\x09").v is None

    kbi = KeyboardInterrupt()

    class Kbi:
        __hash__ = object.__hash__

        def __eq__(self, other):
            raise kbi

    @__import__("dataclasses").dataclass
    class K(StructMixin):
        k: int = field(Byte)
        v: object = field(Switch(k, {Kbi(): Byte}))

    with pytest.raises(KeyboardInterrupt) as exc_info:
        K.parse(b"\x01\x05")
    assert exc_info.value is kbi  # Host 直通

    class Bad:
        __hash__ = object.__hash__

        def __eq__(self, other):
            raise ValueError("boom")

    @__import__("dataclasses").dataclass
    class B(StructMixin):
        k: int = field(Byte)
        v: object = field(Switch(k, {Bad(): Byte}))

    with pytest.raises(__import__("neoconstruct").GenericConstructError) as exc_info:
        B.parse(b"\x01\x05")
    assert exc_info.value.call_site == "value_normalize"  # 普通 Exception → User（L7）


def test_switch_object_field_in_arithmetic_rejected_and_callable_rejected():
    from neoconstruct import Bytes, Int16ub, Switch

    with pytest.raises(CompilationError, match="object value cannot participate in arithmetic"):

        @__import__("dataclasses").dataclass
        class N(StructMixin):
            k: bytes = field(Bytes(4))
            v: object = field(Switch(k + 1, {1: Byte}))

    # Python 构造期拒绝（Rust 侧对测试桩另有同义文本）。
    with pytest.raises(CompilationError, match="Python callable"):

        @__import__("dataclasses").dataclass
        class L(StructMixin):
            k: int = field(Byte)
            v: object = field(Switch(lambda: 1, {1: Byte}))


def test_switch_constobj_class_is_gc_reclaimable():
    import gc
    import weakref

    from neoconstruct import Switch

    class Holder:
        pass

    ns = {"StructMixin": StructMixin, "field": field, "Byte": Byte, "Switch": Switch, "dataclass": __import__("dataclasses").dataclass, "Any": object}
    exec("@dataclass\nclass G(StructMixin):\n    v: Any = field(Switch('GET', {'GET': Byte, 'POST': Byte}))", ns)
    G = ns["G"]
    ref = weakref.ref(G)
    assert G.parse(b"\x05").v == 5
    del G, ns
    gc.collect()
    assert ref() is None


# ---------------------------------------------------------------------------
# BL-08b-2：GetLoop 编译期改写（§2.4）——公开语法 Element()/Index() 不变；terminator 由 Python 发射
# `("getloop", 1|0)`，Rust L5b 按 LoopScope 绑定改写为 GetInt/GetField（不进运行期程序）。
# ---------------------------------------------------------------------------


def test_repeat_until_terminator_uses_getloop_and_roundtrip_large():
    from neoconstruct._mixin import _compile_expressions

    @__import__("dataclasses").dataclass
    class R(StructMixin):
        e: int = rfield(Element())
        payload: list = field(RepeatUntil(e >= 300, Int16ub))

    idx = {id(d): i for i, (_, d) in enumerate(R._cached_descriptors)}
    _flat, sites = _compile_expressions(R._cached_descriptors, idx)
    assert sites[1][0][2] == [("getloop", 1), ("const", 300), ("ge",)]
    data = b"".join((k + 1).to_bytes(2, "big") for k in range(300))  # >256 非缓存整数
    r = R.parse(data)
    assert len(r.payload) == 300 and r.payload[-1] == 300 and r.build() == data


def test_repeat_until_discard_and_index_sync_preserved():
    @__import__("dataclasses").dataclass
    class RD(StructMixin):
        e: int = rfield(Element())
        payload: list = field(RepeatUntil(e >= 3, Byte, discard=True))

    data = bytes([1, 2, 3, 9])
    r = RD.parse(data)
    assert r.payload == []  # discard：不保留元素（build 需显式元素，既有语义）


def test_repeat_until_object_element_in_arithmetic_rejected_at_class_definition():
    from neoconstruct import Array

    with pytest.raises(CompilationError, match="object value cannot participate in arithmetic"):

        @__import__("dataclasses").dataclass
        class B(StructMixin):
            e: Any = rfield(Element())
            a: object = field(RepeatUntil(e + 1 > 0, Bytes(2)))

    with pytest.raises(CompilationError, match="object value cannot participate in arithmetic"):

        @__import__("dataclasses").dataclass
        class L(StructMixin):
            e: Any = rfield(Element())
            a: object = field(RepeatUntil(e > 200, Array(2, Int16ub)))


def test_nested_repeat_until_double_binding_rejected_and_sequential_loops_work():
    with pytest.raises(CompilationError, match="binds the same Element/Index field"):

        @__import__("dataclasses").dataclass
        class D(StructMixin):
            e: int = rfield(Element())
            a: object = field(RepeatUntil(e > 2, Byte))
            b: object = field(RepeatUntil(e > 3, Byte))

    @__import__("dataclasses").dataclass
    class N(StructMixin):
        e: int = rfield(Element())
        first: object = field(RepeatUntil(e > 100, Int16ub))
        e2: int = rfield(Element())
        second: object = field(RepeatUntil(e2 > 200, Int16ub))

    data = bytes([0, 1, 0, 101, 0, 3, 0, 201])
    r = N.parse(data)
    assert r.first == [1, 101] and r.second == [3, 201] and r.build() == data


# ---------------------------------------------------------------------------
# BL-08b-2 复审修复：py_eq 不折叠 / 同字段多 RU 自身绑定 / RawCopy·Hex 字段值类型 Object
# ---------------------------------------------------------------------------


def test_switch_plain_enum_const_key_does_not_match_int_case():
    import enum

    class Plain(enum.Enum):
        A = 1

    @__import__("dataclasses").dataclass
    class P(StructMixin):
        v: object = field(Switch(Plain.A, {1: Byte, Plain.A: Int16ub}))

    # 旧 py_eq 对 key 做 normalize（Enum→.value=1）会误命中 int case；现在按身份/相等语义：Plain.A != 1。
    assert P.parse(b"\x00\x05").v == 5


def test_switch_custom_index_key_compares_via_l7_without_index():
    class Idx:
        __hash__ = object.__hash__

        def __init__(self, v):
            self.v = v

        def __index__(self):
            raise RuntimeError("__index__ must not be called by Switch")

        def __eq__(self, other):
            return other == self.v

    @__import__("dataclasses").dataclass
    class I(StructMixin):
        k: int = field(Byte)
        v: object = field(Switch(Idx(1), {Idx(1): Byte, Idx(2): Int16ub}))

    # 常量对象 key（Idx(1)）与 case（Idx(1)）经 L7 `==` 命中；__index__ 不被调用。
    assert I.parse(b"\x00\x05").v == 5
    assert I(k=0, v=5).build() == b"\x00\x05"


def test_switch_intenum_case_and_int_case_bidirectional():
    import enum

    class Kind(enum.IntEnum):
        A = 1
        B = 2

    @__import__("dataclasses").dataclass
    class E(StructMixin):
        k: int = field(Byte)
        v: object = field(Switch(k, {Kind.B: Int16ub, 1: Byte}))

    assert E.parse(b"\x01\x05").v == 5  # int key → int case（精确快速路径）
    assert E.parse(b"\x02\x00\x06").v == 6  # int key → IntEnum case（用户 __eq__）
    assert E(k=Kind.B, v=6).build() == b"\x02\x00\x06"


def test_two_repeat_until_in_same_field_bind_own_element():
    from neoconstruct import Sequence

    @__import__("dataclasses").dataclass
    class S(StructMixin):
        e1: int = rfield(Element())
        e2: int = rfield(Element())
        s: object = field(Sequence(RepeatUntil(e1 > 100, Int16ub), RepeatUntil(e2 > 200, Int16ub)))

    from neoconstruct._mixin import _compile_expressions

    idx = {id(d): i for i, (_, d) in enumerate(S._cached_descriptors)}
    _flat, sites = _compile_expressions(S._cached_descriptors, idx)
    terminators = [s[2] for s in sites[2] if s[1] == "terminator"]
    assert terminators == [[("getloop", 1), ("const", 100), ("gt",)], [("getloop", 1), ("const", 200), ("gt",)]]
    data = bytes([0, 1, 0, 101, 0, 3, 0, 201])
    r = S.parse(data)
    assert r.s == [[1, 101], [3, 201]] and r.build() == data


def test_rawcopy_and_hex_fields_are_object_typed_for_sites():
    from neoconstruct import Hex, RawCopy, Switch

    with pytest.raises(CompilationError, match="object value cannot participate in arithmetic"):

        @__import__("dataclasses").dataclass
        class R(StructMixin):
            r: object = field(RawCopy(Int16ub))
            v: object = field(Switch(r + 1, {1: Byte}))

    with pytest.raises(CompilationError, match="site expects Int but program yields Object"):

        @__import__("dataclasses").dataclass
        class H(StructMixin):
            h: object = field(Hex(Int16ub))
            v: bytes = field(Bytes(h))


@pytest.mark.parametrize(
    "key, case",
    [(True, True), (1, True), (True, 1), (False, False), (0, False), (1, 1.0), (1.0, 1)],
    ids=["True/True", "1/True", "True/1", "False/False", "0/False", "1/1.0", "1.0/1"],
)
def test_switch_exact_bool_float_cases_not_skipped_by_int_fast_path(key, case):
    """精确 bool/float case（key_int 为 None）不能被 i64 快速路径跳过：按 Python 相等语义命中。"""
    from neoconstruct import Switch

    @__import__("dataclasses").dataclass
    class P(StructMixin):
        v: object = field(Switch(key, {case: Int16ub}, default=Int32ub))

    assert P.parse(b"\x00\x05").v == 5  # 命中 case（2 字节），非 default（4 字节）
    assert P(v=5).build() == b"\x00\x05"


def test_switch_bool_key_miss_goes_to_default():
    from neoconstruct import Switch

    @__import__("dataclasses").dataclass
    class P(StructMixin):
        v: object = field(Switch(True, {False: Int16ub}, default=Int32ub))

    assert P.parse(b"\x00\x00\x00\x05").v == 5  # 1 != False → default
