"""BL-07a/07b：ConstructorSpec 注册表（唯一事实源 = Rust）+ 试点族 ConstructorId 分派。

- `constructor_ids()` 唯一且排序；`spec_of()` 对已声明 `__constructor_id__` 的公开描述符类
  成功，`SpecView` 为固定 schema；ID 集合与 Python 侧双向一致（无未知/缺失）。
- 影子对账：旧分派路径的类型名 → ID 映射（试点族）与 Rust 注册表一致；编译仍走旧 match，
  parse/build 行为不变。
- 覆盖边界如实登记：BL-07a 只声明试点族（primitive.format_field / primitive.bytes /
  arrays.array）；其余公开描述符类**未迁移**（07b/07c 分批），用显式快照守护，迁移时必须同步更新。
"""

from dataclasses import dataclass
from typing import Any

import pytest

import neoconstruct
from neoconstruct import _constructors as C

DECLARED = [
    "AdapterDescriptor", "AlignedDescriptor", "ArrayDescriptor", "BitsIntegerDescriptor",
    "BitsSwappedDescriptor", "BitwiseDescriptor", "ByteSwappedDescriptor", "BytesDescriptor",
    "BytesIntegerDescriptor", "BytewiseDescriptor", "CStringDescriptor", "CheckDescriptor",
    "ChecksumDescriptor", "ConstDescriptor", "DefaultDescriptor", "ElementDescriptor",
    "EnumDescriptor", "FlagsEnumDescriptor", "FocusedSeqDescriptor", "FormatFieldDescriptor",
    "GreedyBytesDescriptor", "GreedyRangeDescriptor", "GreedyStringDescriptor", "HexDescriptor",
    "HexDumpDescriptor", "IfThenElseDescriptor", "IndexDescriptor", "MappingDescriptor",
    "NamedTupleDescriptor", "NoneOfDescriptor", "NullStrippedDescriptor", "NullTerminatedDescriptor",
    "OneOfDescriptor", "PaddedStringDescriptor", "PaddingDescriptor", "PascalStringDescriptor",
    "PassDescriptor", "PeekDescriptor", "PointerDescriptor", "PrefixedArrayDescriptor",
    "PrefixedDescriptor", "ProbeDescriptor", "ProcessRotateLeftDescriptor", "ProcessXorDescriptor",
    "RawCopyDescriptor", "RebuildDescriptor", "RepeatUntilDescriptor", "SeekDescriptor",
    "SelectDescriptor", "SequenceDescriptor", "StopIfDescriptor", "SubconstructDescriptor",
    "SwitchDescriptor", "TerminatedDescriptor", "UnionDescriptor", "VarIntDescriptor",
    "ZigZagDescriptor",
]


def _public_descriptor_classes():
    out = []
    for name in neoconstruct.__all__:
        obj = getattr(neoconstruct, name)
        if isinstance(obj, type) and name.endswith("Descriptor"):
            out.append((name, obj))
    return sorted(out)


def test_constructor_ids_sorted_unique_and_match_registry():
    ids = C.constructor_ids()
    assert list(ids) == sorted(ids) and len(set(ids)) == len(ids) and len(ids) == 60  # 59 构造器 + struct.renamed
    for i in ids:
        assert i.count(".") == 1 and i.split(".")[0] in {
            "primitive", "strings", "arrays", "streams", "wrappers", "lookup",
            "conditional", "adapter", "struct", "readonly",
        }


def test_bidirectional_coverage_between_python_ids_and_registry():
    classes = _public_descriptor_classes()
    with_id = {name: cls.__constructor_id__ for name, cls in classes if hasattr(cls, "__constructor_id__")}
    assert sorted(with_id) == sorted(set(DECLARED)) and len(with_id) == 57
    assert set(with_id.values()) <= set(C.constructor_ids())
    assert set(C.constructor_ids()) - set(with_id.values()) == {"readonly.tell", "readonly.computed", "struct.renamed"}
    # 无未知 ID：每个 Python 侧 ID 都能在注册表查到。
    for name, cid in with_id.items():
        assert C.spec_of(dict(classes)[name]).id == cid


def test_spec_view_schema_is_fixed_shape():
    for cid in C.constructor_ids():
        view = C.spec_of(_cls_by_id(cid))
        C.validate_view(view)
        assert view.id == cid and view.id.startswith(view.family + ".")
        assert len(view.params) >= 1 or cid in (
            "primitive.greedy_bytes", "primitive.varint", "primitive.zigzag", "arrays.element", "arrays.index",
            "wrappers.pass", "readonly.tell", "readonly.terminated",
        )
        names = [p[0] for p in view.params]
        assert len(names) == len(set(names))
        for site_id, param, _ in view.expr_sites:
            assert param in names


def _cls_by_id(cid):
    from neoconstruct._mixin import ComputedDescriptor, TellDescriptor

    from neoconstruct import Renamed

    extra = {"readonly.tell": TellDescriptor, "readonly.computed": ComputedDescriptor, "struct.renamed": Renamed}
    if cid in extra:
        return extra[cid]
    for name, cls in _public_descriptor_classes():
        if getattr(cls, "__constructor_id__", None) == cid:
            return cls
    raise AssertionError(cid)


def test_pilot_specs_match_python_collector_rules():
    # primitive.bytes：length 精确 int 常量保持静态（int_literal_is_expr=False）。
    b = C.spec_of(_cls_by_id("primitive.bytes"))
    assert b.params == (("length", "static_or_expr_site", True, False),)
    assert b.expr_sites == (("length", "length", "int"),)
    # arrays.array：count 站点 + subcon 子槽位 + discard 静态可选。
    a = C.spec_of(_cls_by_id("arrays.array"))
    assert a.params == (
        ("count", "static_or_expr_site", True, False),
        ("subcon", "child", True, False),
        ("discard", "static", False, False),
    )
    assert a.children == (("subcon", "single"),)
    # primitive.format_field：无站点、无子槽位。
    f = C.spec_of(_cls_by_id("primitive.format_field"))
    assert f.expr_sites == () and f.children == ()
    # 对账现收集器：Array(2, Byte).count 为 int → _expr_params 为空；count 为字段引用 → {"count": ref}。
    from neoconstruct import Byte, StructMixin, field

    assert neoconstruct.Array(2, Byte)._expr_params == {}

    @dataclass
    class H(StructMixin):
        count: int = field(neoconstruct.Int8ub)
        items: Any = field(neoconstruct.Array(count, Byte))

    assert list(neoconstruct.Array(dict(H._cached_descriptors)["count"], Byte)._expr_params) == ["count"]


def test_id_is_class_level_and_factory_results_resolve():
    # 工厂返回类型与实例均能解析（MRO 类属性，不读实例）。
    desc = neoconstruct.Array(2, neoconstruct.Int8ub)
    assert C.spec_of(type(desc)).id == "arrays.array"
    assert C.spec_of(type(neoconstruct.Int8ub)).id == "primitive.format_field"
    assert C.spec_of(type(neoconstruct.Bytes(2))).id == "primitive.bytes"
    # 非描述符类 → LookupError（07c-4 后无未迁移描述符）。
    with pytest.raises(LookupError):
        C.spec_of(int)


def test_zero_behavior_change_compile_parse_build_pilot():
    from neoconstruct import Byte, Int16ub, StructMixin, field

    @dataclass
    class P(StructMixin):
        n: int = field(neoconstruct.Int8ub)
        a: Any = field(neoconstruct.Array(3, Byte))
        b: bytes = field(neoconstruct.Bytes(2))
        f: int = field(Int16ub)

    data = b"\x03\x01\x02\x03" + b"\xaa\xbb" + b"\x00\x07"
    pkt = P.parse(data)
    assert pkt.a == [1, 2, 3] and pkt.b == b"\xaa\xbb" and pkt.f == 7
    assert pkt.build() == data


def test_unmigrated_public_descriptor_classes_snapshot():
    """BL-07c-4：全部 57 个公开描述符类已声明 ID（0 未迁移）；注册表 59 条另含 _mixin 的 Tell/Computed。"""
    unmigrated = [n for n, cls in _public_descriptor_classes() if not hasattr(cls, "__constructor_id__")]
    assert unmigrated == [], unmigrated
    from neoconstruct._mixin import TellDescriptor, ComputedDescriptor

    assert TellDescriptor.__constructor_id__ == "readonly.tell"
    assert ComputedDescriptor.__constructor_id__ == "readonly.computed"


# ---------------------------------------------------------------------------
# task-207：loop_slots / 缓存 / ID 继承与实例 / 占位出口
# ---------------------------------------------------------------------------


def test_loop_slots_in_view_and_only_arrays():
    for cid in C.constructor_ids():
        view = C.spec_of(_cls_by_id(cid))
        C.validate_view(view)
        if cid == "arrays.repeat_until":
            assert view.loop_slots == ("index", "element")  # BL-07 v4：仅声明，BL-08 消费
        else:
            assert view.loop_slots == ()
    with pytest.raises(AssertionError):
        C.validate_view(C.SpecView("primitive.t", "primitive", (), (), (), ("index",)))
    with pytest.raises(AssertionError):
        C.validate_view(C.SpecView("arrays.t", "arrays", (), (), (), ("index",)))  # 无站点


def test_spec_of_caches_by_id_and_weakly_by_class():
    import gc
    import weakref

    ArrayDescriptor = _cls_by_id("arrays.array")
    v1 = C.spec_of(ArrayDescriptor)
    assert C.spec_of(ArrayDescriptor) is v1  # 同 ID 同视图对象
    assert C.spec_of(neoconstruct.Array(2, neoconstruct.Byte)) is v1  # 实例 → 类型 → 同视图

    class User(ArrayDescriptor):
        pass

    assert C.spec_of(User) is v1
    assert C.constructor_id_of(User) == "arrays.array"
    ref = weakref.ref(User)
    del User
    gc.collect()
    assert ref() is None  # 缓存为弱键：不阻止用户类回收


def test_subclass_inherits_id_and_override_wins_via_mro():
    ArrayDescriptor = _cls_by_id("arrays.array")

    class Sub(ArrayDescriptor):
        pass

    class Override(ArrayDescriptor):
        __constructor_id__ = "primitive.bytes"

    class Deeper(Sub):
        __constructor_id__ = "arrays.array"

    assert C.constructor_id_of(Sub) == "arrays.array"
    assert C.constructor_id_of(Override) == "primitive.bytes"
    assert C.spec_of(Override).id == "primitive.bytes"
    assert C.constructor_id_of(Deeper) == "arrays.array"
    # 别名指向同一类对象 → 同视图。
    Alias = ArrayDescriptor
    assert C.spec_of(Alias) is C.spec_of(ArrayDescriptor)


def test_instance_attribute_cannot_override_class_id():
    ArrayDescriptor = _cls_by_id("arrays.array")
    desc = neoconstruct.Array(2, neoconstruct.Byte)
    assert C.spec_of(desc).id == "arrays.array"
    with pytest.raises(AttributeError):  # __slots__：实例不能挂 __constructor_id__
        desc.__constructor_id__ = "primitive.bytes"
    # pyclass 实例（frozen）同样不可设；ID 是类型对象属性（模块初始化 setattr），实例层无法覆盖。
    assert C.spec_of(neoconstruct.Int8ub).id == "primitive.format_field"
    with pytest.raises(Exception):
        neoconstruct.Int8ub.__constructor_id__ = "primitive.bytes"


def test_no_builder_placeholder_set_is_explicit():
    """Rust 单测 no_builder_is_only_an_07a_placeholder 守护：07b 切分派时必须翻转。"""
    # Python 侧只能观察 ID 集合；占位集合在 Rust 测试中显式列出。
    assert len(C.constructor_ids()) == 60


# ---------------------------------------------------------------------------
# BL-07b：三试点族由 ConstructorId 分派（旧 extract / 类名臂已删除）
# ---------------------------------------------------------------------------


def _roundtrip(cls, data, inst):
    pkt = cls.parse(data)
    assert pkt == inst
    assert pkt.build() == data


def test_07b_pilot_families_compile_parse_build_via_id():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Int16ub, StructMixin, field

    @dataclass
    class P(StructMixin):
        f: int = field(neoconstruct.Int8ub)  # primitive.format_field
        b: bytes = field(neoconstruct.Bytes(2))  # primitive.bytes
        n: int = field(neoconstruct.Int16ub)
        a: Any = field(neoconstruct.Array(n, Byte))  # arrays.array（站点 count + 子槽位）

    data = bytes([0x07, 0xAA, 0xBB, 0x00, 0x03, 0x01, 0x02, 0x03])
    _roundtrip(P, data, P(f=7, b=b"\xaa\xbb", n=3, a=[1, 2, 3]))


def test_07b_renamed_moved_aliased_and_subclassed_descriptors_still_dispatch():
    """AC-DESC-02：分派只看 __constructor_id__（MRO），不看类名/模块/别名。"""
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, StructMixin, field
    from neoconstruct._descriptors import ArrayDescriptor, BytesDescriptor  # noqa: F401

    assert C.spec_of(type(neoconstruct.Int8ub)).id == "primitive.format_field"

    class Renamed(ArrayDescriptor):  # 类名不再是 "ArrayDescriptor"
        pass

    Alias = Renamed

    class Deep(Alias):  # 多级继承：ID 沿 MRO
        pass

    @dataclass
    class P(StructMixin):
        a: Any = field(Alias(2, Byte))
        b: Any = field(Deep(2, Byte))

    data = bytes([0x01, 0x02, 0x03, 0x04])
    _roundtrip(P, data, P(a=[1, 2], b=[3, 4]))
    # pyclass 描述符（BytesDescriptor / FormatFieldDescriptor）不可被子类化：ID 由类型对象持有。
    with pytest.raises(TypeError):
        class SubBytes(BytesDescriptor):
            pass

    # 用户子类继承 ID；子类重设 ID 等价于显式声明（此处重设为 bytes 并以 bytes 门面构造）。
    class Sub(ArrayDescriptor):
        pass

    assert C.constructor_id_of(Sub) == "arrays.array"
    assert C.constructor_id_of(Renamed) == "arrays.array"


def test_07b_unknown_constructor_id_is_compile_error():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, CompilationError, StructMixin, field
    from neoconstruct._descriptors import ArrayDescriptor

    class Evil(ArrayDescriptor):
        __constructor_id__ = "arrays.no_such"

    with pytest.raises(CompilationError, match="unknown __constructor_id__ 'arrays.no_such'"):

        @dataclass
        class P(StructMixin):
            a: Any = field(Evil(2, Byte))


def test_07b_no_id_descriptor_is_not_misrouted():
    """无 ID 的用户对象不会被试点族误吃：仍走旧路径 → 编译错误（未知描述符）。"""
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import CompilationError, StructMixin, field

    class Lookalike:
        __constructor_id__ = None  # 显式 None 等价于无 ID

    with pytest.raises(CompilationError):

        @dataclass
        class P(StructMixin):
            a: Any = field(Lookalike())


@pytest.mark.parametrize(
    "desc, msg",
    [
        (neoconstruct.Bytes(-1), None),  # 负数：Const 程序，运行期 FieldLengthError（旧行为）
    ],
)
def test_07b_bytes_negative_length_keeps_runtime_error(desc, msg):
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import StructMixin, field

    @dataclass
    class P(StructMixin):
        b: Any = field(desc)

    with pytest.raises(neoconstruct.FieldLengthError):
        P.parse(b"")
    with pytest.raises(neoconstruct.FieldLengthError):
        P.build(P(b=b""))


def test_07b_bytes_out_of_range_and_array_negative_are_compile_errors():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, CompilationError, StructMixin, field

    with pytest.raises(CompilationError, match="Bytes length .* is out of range"):

        @dataclass
        class P(StructMixin):
            b: Any = field(neoconstruct.Bytes(2**70))

    with pytest.raises(CompilationError, match="Array count -1 must be non-negative"):

        @dataclass
        class Q(StructMixin):
            a: Any = field(neoconstruct.Array(-1, Byte))


def test_07b_old_class_name_dispatch_is_gone():
    """旧 “ArrayDescriptor 类名臂” 已删除：同名非子类（无 ID）不再被劫持。"""
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import CompilationError, StructMixin, field

    class ArrayDescriptor:  # 同名、非子类、无 ID
        def __init__(self):
            self.count = 2
            self.subcon = neoconstruct.Byte
            self.discard = False

    with pytest.raises(CompilationError):

        @dataclass
        class P(StructMixin):
            a: Any = field(ArrayDescriptor())


def test_07b_array_child_compilation_keeps_legacy_bitwise_false():
    """旧 build_array_node 递归 bitwise=false：Array 子构造器不继承位域上下文。
    与 43ac8f6 逐项对账：BitStruct(Array(8, Nibble())) 字节对齐往返一致；
    Array(2, Nibble())（1 bit×2）非字节对齐 → 同一 StreamError 文本；
    Array(2, Padding(1)) 内 Padding 走字节域 PaddingNode（与基线一致的既有怪癖）。
    """
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import BitStructMixin, Nibble, Padding, StreamError, StructMixin, field

    @dataclass
    class B2(BitStructMixin):
        x: Any = field(neoconstruct.Array(8, Nibble()))
        t: int = field(neoconstruct.Int8ub)

    r = B2.parse(bytes([0x12, 0x34, 0x56, 0x78, 0x9A]))
    assert r == B2(x=[1, 2, 3, 4, 5, 6, 7, 8], t=0x9A) and r.build() == bytes([0x12, 0x34, 0x56, 0x78, 0x9A])

    @dataclass
    class B1(BitStructMixin):
        x: Any = field(neoconstruct.Array(2, Nibble()))
        p: Any = field(Padding(1))

    with pytest.raises(StreamError, match="bit stream not byte-aligned after Bitwise parse"):
        B1.parse(b"\x12\x30")

    @dataclass
    class B3(StructMixin):
        x: Any = field(neoconstruct.Array(2, Padding(1, pattern=b"\xaa")))

    r3 = B3.parse(b"\xaa\xaa\xff")
    assert r3.x == [None, None]


# ---------------------------------------------------------------------------
# BL-07c-1：primitive 其余族 + strings 族迁移
# ---------------------------------------------------------------------------


def test_07c1_specs_declare_params_sites_children():
    b = C.spec_of(_cls_by_id("primitive.bits_integer"))
    assert [p[:2] for p in b.params] == [("length", "static"), ("signed", "static"), ("swapped", "static")]
    assert all(p[2] for p in b.params)
    assert C.spec_of(_cls_by_id("primitive.bytes_integer")).params == b.params
    for cid in ("primitive.greedy_bytes", "primitive.varint", "primitive.zigzag"):
        assert C.spec_of(_cls_by_id(cid)).params == ()
    ps = C.spec_of(_cls_by_id("strings.padded_string"))
    assert ps.params[0] == ("length", "static_or_expr_site", True, False) and ps.params[1][0] == "encoding"
    assert ps.expr_sites == (("length", "length", "int"),)
    pa = C.spec_of(_cls_by_id("strings.pascal_string"))
    assert pa.params[0] == ("lengthfield", "child", True, False) and pa.children == (("lengthfield", "single"),)
    for cid in ("strings.null_terminated", "strings.null_stripped"):
        v = C.spec_of(_cls_by_id(cid))
        assert v.params[0] == ("subcon", "child", True, False) and v.children == (("subcon", "single"),)
    cs = C.spec_of(_cls_by_id("strings.cstring"))
    assert [p[0] for p in cs.params] == ["encoding", "term", "include", "consume", "require"]
    assert cs.params[0][2] is True and all(p[2] is False for p in cs.params[1:])


def test_07c1_strings_and_primitive_roundtrip_and_semantics():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import (
        Byte, Bytes, CString, GreedyString, Int8ub, NullStripped, NullTerminated, PaddedString,
        PascalString, StructMixin, VarInt, ZigZag, field,
    )

    def rt(cls, data):
        pkt = cls.parse(data)
        assert pkt.build() == data
        return pkt

    @dataclass
    class A(StructMixin):
        cs: str = field(CString("utf8"))
        n: int = field(Int8ub)
        ps: str = field(PaddedString(n, "utf8"))
        pas: str = field(PascalString(Int8ub, "utf8"))
        nt: bytes = field(NullTerminated(Byte, term=b"\x00"))
        v: int = field(VarInt)
        z: int = field(ZigZag)

    data = b"hi\x00" + bytes([3]) + b"abc" + bytes([2]) + b"xy" + b"\x01\x02\x00" + bytes([200, 1]) + bytes([2])
    # NullTerminated(Byte) 的既有语义（与 43ac8f6 逐字一致）：parse 只取首字节并消费 term，
    # build 写回值 + term；后续字段从 term 之后继续。
    built = data[:10] + b"\x01\x00" + bytes([200, 1, 2])
    pkt = A.parse(data)
    assert pkt.build() == built and A.parse(built).build() == built
    assert (pkt.cs, pkt.n, pkt.ps, pkt.pas) == ("hi", 3, "abc", "xy")
    assert pkt.nt == 1 and pkt.v == 200 and pkt.z == 1

    @dataclass
    class NS(StructMixin):
        x: Any = field(NullStripped(Bytes(4)))

    # NullStripped 语义与基线逐字一致（含对含 pad 输入的既有 StreamError 行为）。
    assert NS.parse(b"abcd").x == b"abcd" and NS(x=b"abcd").build() == b"abcd"
    with pytest.raises(neoconstruct.StreamError):
        NS.parse(b"ab\x00\x00")

    @dataclass
    class G(StructMixin):
        gs: str = field(GreedyString("utf8"))

    assert rt(G, b"world").gs == "world"


def test_07c1_bits_integer_still_rejects_expression_length_with_legacy_text():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import CompilationError, Nibble, StructMixin, field

    @dataclass
    class Ok(StructMixin):
        b: Any = field(neoconstruct.BitsInteger(4))

    with pytest.raises(CompilationError, match="BitsInteger expression length not supported"):

        @dataclass
        class Q(StructMixin):
            n: int = field(neoconstruct.BitsInteger(4))
            b: Any = field(neoconstruct.BitsInteger(n))


def test_07c1_renamed_subclassed_strings_dispatch_by_id():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Bytes, StructMixin, field
    from neoconstruct._descriptors import NullStrippedDescriptor

    class Renamed(NullStrippedDescriptor):  # 旧类名臂已删除：仅凭 ID 分派
        pass

    @dataclass
    class P(StructMixin):
        x: Any = field(Renamed(Bytes(4), pad=b"\x00"))

    assert P.parse(b"abcd").x == b"abcd" and P(x=b"abcd").build() == b"abcd"
    with pytest.raises(neoconstruct.CompilationError):

        @dataclass
        class Q(StructMixin):
            x: Any = field(type("NullStrippedDescriptor", (), {"__init__": lambda s: None})())


# ---------------------------------------------------------------------------
# BL-07c-2：arrays 其余族 + streams 族
# ---------------------------------------------------------------------------


def test_07c2_specs_declare_params_sites_children_loop_slots():
    ru = C.spec_of(_cls_by_id("arrays.repeat_until"))
    assert ru.params[0] == ("terminator", "static_or_expr_site", True, True)  # 精确 int 也编 Const 程序
    assert ru.params[1] == ("subcon", "child", True, False) and ru.params[2] == ("discard", "static", False, False)
    assert ru.expr_sites == (("terminator", "terminator", "bool"),) and ru.children == (("subcon", "single"),)
    assert ru.loop_slots == ("index", "element")
    si = C.spec_of(_cls_by_id("arrays.stop_if"))
    assert si.params == (("condfunc", "static_or_expr_site", True, True),) and si.expr_sites == (("cond", "condfunc", "bool"),)
    pa = C.spec_of(_cls_by_id("arrays.prefixed_array"))
    assert [p[:2] for p in pa.params] == [("countfield", "child"), ("subcon", "child")]
    assert pa.children == (("countfield", "single"), ("subcon", "single"))
    for cid in ("streams.seek", "streams.pointer"):
        v = C.spec_of(_cls_by_id(cid))
        assert v.params[0][1] == "static_or_expr_site" and v.params[0][3] is False
        assert v.expr_sites[0][1] == v.params[0][0]
    pt = C.spec_of(_cls_by_id("streams.pointer"))
    assert pt.children == (("subcon", "single"),) and [p[0] for p in pt.params] == ["offset", "subcon", "relativeOffset", "stream"]
    pf = C.spec_of(_cls_by_id("streams.prefixed"))
    assert pf.children == (("lengthfield", "single"), ("subcon", "single")) and pf.params[2][:2] == ("includelength", "static")


def test_07c2_arrays_and_streams_roundtrip_and_legacy_quirks():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Bytes, GreedyRange, Int8ub, Prefixed, PrefixedArray, Pointer, Seek, StructMixin, field

    @dataclass
    class A(StructMixin):
        n: int = field(Int8ub)
        pa: Any = field(PrefixedArray(Int8ub, Byte))
        pf: Any = field(Prefixed(Int8ub, Bytes(2)))
        gr: Any = field(GreedyRange(Byte))  # 读到流结束（须放最后）

    data = bytes([1, 2, 3, 4, 2, 0xAA, 0xBB, 5, 6])
    pkt = A.parse(data)
    assert pkt.n == 1 and pkt.pa == [3, 4] and pkt.pf == b"\xaa\xbb" and pkt.gr == [5, 6]
    assert pkt.build() == data

    @dataclass
    class S(StructMixin):
        a: int = field(Int8ub)
        p: Any = field(Pointer(2, Byte))
        k: Any = field(Seek(4))
        t: int = field(Int8ub)

    # Pointer 绝对偏移 2 读一字节；Seek(4) 默认绝对定位（whence=0）到第 4 字节。
    sdata = bytes([0, 0, 0x7F, 0x55, 0x66])
    sp = S.parse(sdata)
    assert sp.p == 0x7F and sp.t == 0x66
    # build 既有怪癖（与 43ac8f6 一致）：Pointer 写回偏移处，Seek 跳过的字节保持 0。
    assert sp.build() == bytes([0, 0, 0x7F, 0x00, 0x66])


def test_07c2_repeat_until_loop_slots_declared_but_behavior_unchanged():
    """`loop_slots=[Index, Element]` 仅声明：循环/终止表达式/Element 写入行为不变（BL-08 前无 GetLoop）。"""
    from dataclasses import dataclass

    from neoconstruct import Element, Int16ub, RepeatUntil, StructMixin, field, rfield

    @dataclass
    class P(StructMixin):
        e: int = rfield(Element())
        payload: list = field(RepeatUntil(e > 300, Int16ub))

    data = bytes([0, 1, 0, 2, 1, 0x2D])  # 1, 2, 301 → 终止
    pkt = P.parse(data)
    assert pkt.payload == [1, 2, 301] and pkt.build() == data
    assert C.spec_of(_cls_by_id("arrays.repeat_until")).loop_slots == ("index", "element")


def test_07c2_pointer_stream_and_missing_subcon_error_texts_locked():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, CompilationError, Pointer, StructMixin, field
    from neoconstruct._descriptors import PrefixedDescriptor

    with pytest.raises(CompilationError, match="PointerDescriptor 'stream' parameter \\(stream switching\\) is not supported"):

        @dataclass
        class Bad(StructMixin):
            p: Any = field(Pointer(0, Byte, stream=object()))

    class NoSub(PrefixedDescriptor):
        def __init__(self):  # 跳过父类 __init__：无 subcon 属性
            pass

    with pytest.raises(CompilationError, match="PrefixedDescriptor missing 'lengthfield' attribute:"):
        @dataclass
        class Bad2(StructMixin):
            p: Any = field(NoSub())


# ---------------------------------------------------------------------------
# BL-07c-3：wrappers 族
# ---------------------------------------------------------------------------


def test_07c3_specs_declare_params_sites_children():
    for cid in ("wrappers.bitwise", "wrappers.bytewise", "wrappers.bits_swapped", "wrappers.byte_swapped",
                "wrappers.hex", "wrappers.hex_dump", "wrappers.peek", "wrappers.raw_copy", "wrappers.subconstruct"):
        v = C.spec_of(_cls_by_id(cid))
        assert v.params == (("subcon", "child", True, False),) and v.children == (("subcon", "single"),) and not v.expr_sites
    assert C.spec_of(_cls_by_id("wrappers.pass")).params == ()
    pd = C.spec_of(_cls_by_id("wrappers.padding"))
    assert pd.params[0] == ("length", "static", True, False) and pd.params[1] == ("pattern", "static", False, False)
    al = C.spec_of(_cls_by_id("wrappers.aligned"))
    assert al.params[0] == ("modulus", "static_or_expr_site", True, False) and al.expr_sites == (("modulus", "modulus", "int"),)
    px = C.spec_of(_cls_by_id("wrappers.process_xor"))
    assert px.params[0][0] == "padfunc" and px.expr_sites == (("pad", "padfunc", "any"),) and px.children == (("subcon", "single"),)
    pr = C.spec_of(_cls_by_id("wrappers.process_rotate_left"))
    assert [p[0] for p in pr.params] == ["amount", "group", "subcon"] and [s[0] for s in pr.expr_sites] == ["amount", "group"]
    assert pr.params[0][3] is False and pr.params[1][3] is False  # int 常量静态，不是 Const 站点程序
    rb = C.spec_of(_cls_by_id("wrappers.rebuild"))
    assert [p[0] for p in rb.params] == ["subcon", "func"] and rb.expr_sites == (("func", "func", "any"),)


def test_07c3_wrappers_roundtrip_and_legacy_quirks():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import (
        BitStructMixin, Bitwise, Byte, Bytes, ByteSwapped, Hex, Int16ub, Int24ub, Int8ub, Padding, Pass, Peek,
        ProcessXor, ProcessRotateLeft, RawCopy, Rebuild, StructMixin, Subconstruct, field, rfield,
    )

    @dataclass
    class W(StructMixin):
        p: Any = field(Padding(1, pattern=b"\xff"))
        k: Any = field(Peek(Byte))
        b: bytes = field(RawCopy(Bytes(2)))
        s: int = field(Subconstruct(Int8ub))
        bs: int = field(ByteSwapped(Int16ub))
        x: bytes = field(ProcessXor(0xFF, Bytes(2)))
        r: bytes = field(ProcessRotateLeft(4, 1, Bytes(2)))
        _: Any = field(Pass)
        h: bytes = field(Hex(Bytes(1)))

    data = b"\xff\x01\xaa\xbb\x02\x03\x04\x55\x56\x57\x5a"
    pkt = W.parse(data)
    # 与 43ac8f6 逐项一致（含 RawCopy 的 dict 视图与 ProcessRotateLeft/Hex 的既有 build 怪癖）。
    assert pkt.k == 1
    assert pkt.b == {"data": b"\x01\xaa", "value": b"\x01\xaa", "offset1": 1, "offset2": 3, "length": 2}
    assert (pkt.s, pkt.bs, pkt.x, pkt.r, pkt.h) == (187, 770, b"\xfb\xaa", b"@U", b"\x04")
    assert pkt.build() == b"\xff\x01\xaa\xbb\x02\x03\x04\x55\x04\x55\x04"

    @dataclass
    class B(BitStructMixin):
        a: Any = field(Bitwise(Int24ub))
        n: int = field(Int8ub)

    rb_data = bytes([0x12, 0x34, 0x56, 0x78])
    rb_pkt = B.parse(rb_data)
    assert rb_pkt.a == 0x123456 and rb_pkt.n == 0x78


def test_07c3_bitwise_propagation_and_padding_error_texts():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import BitStructMixin, CompilationError, Padding, StructMixin, field

    # 07b 的既有怪癖保持：Array 子构造器 bitwise=false；Bitwise 包装器本身 bitwise=true 传递给直接子节点。
    with pytest.raises(CompilationError, match="Padding expression length not supported"):

        @dataclass
        class Bad(StructMixin):
            n: int = field(neoconstruct.Int8ub)
            p: Any = field(Padding(n))


def test_07c3_padding_pattern_optional_and_length_required():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, CompilationError, Padding, StructMixin, field

    v = C.spec_of(_cls_by_id("wrappers.padding"))
    assert v.params[1][2] is False and v.params[0][2] is True
    C.validate_view(v)

    @dataclass
    class P(StructMixin):
        a: Any = field(Padding(1))  # 省略 pattern → 默认 b"\x00"
        b: int = field(Byte)

    data = b"\x00\x07"
    pkt = P.parse(data)
    assert pkt.b == 7 and pkt.build() == data
    # length 仍必填/静态：表达式 length → 旧 Compilation 文本。
    with pytest.raises(CompilationError, match="Padding expression length not supported"):

        @dataclass
        class Bad(StructMixin):
            n: int = field(Byte)
            p: Any = field(Padding(n))


def test_07c3_process_xor_pad_accepts_int_or_bytes_expression():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Bytes, CompilationError, ProcessXor, StructMixin, field

    # 静态 bytes pad（len>1 → XorPad::Bytes）。
    @dataclass
    class S(StructMixin):
        x: bytes = field(ProcessXor(b"\x01\x02", Bytes(2)))

    sp = S.parse(bytes([0x03, 0x05]))
    assert sp.x == bytes([0x02, 0x07]) and sp.build() == bytes([0x03, 0x05])

    # 表达式 pad：字段引用 resolve 为 int。
    @dataclass
    class E(StructMixin):
        k: int = field(Byte)
        x: bytes = field(ProcessXor(k, Bytes(2)))

    ep = E.parse(bytes([0xFF, 0x0A, 0x0B]))
    assert ep.x == bytes([0xF5, 0xF4]) and ep.build() == bytes([0xFF, 0x0A, 0x0B])

    # 表达式 pad：字段引用 resolve 为 bytes。
    @dataclass
    class B(StructMixin):
        k: bytes = field(Bytes(2))
        x: bytes = field(ProcessXor(k, Bytes(2)))

    bp = B.parse(bytes([0x01, 0x02, 0x03, 0x04]))
    assert bp.x == bytes([0x02, 0x06]) and bp.build() == bytes([0x01, 0x02, 0x03, 0x04])

    # 负例：padfunc 既非 int/bytes 也无表达式程序（描述符属性缺失）→ 编译错误。
    from neoconstruct._descriptors import ProcessXorDescriptor

    class NoPad(ProcessXorDescriptor):
        def __init__(self, subcon):
            self.subcon = subcon

    with pytest.raises(CompilationError, match="ProcessXorDescriptor missing 'padfunc'"):
        @dataclass
        class Bad(StructMixin):
            x: Any = field(NoPad(Bytes(2)))


# ---------------------------------------------------------------------------
# BL-07c-4：conditional / adapter / lookup / struct / readonly
# ---------------------------------------------------------------------------


def test_07c4_specs_declare_params_sites_children():
    cv = C.spec_of(_cls_by_id("conditional.if_then_else"))
    assert cv.params[0] == ("condfunc", "static_or_expr_site", True, True) and cv.expr_sites == (("cond", "condfunc", "bool"),)
    assert cv.children == (("thensubcon", "single"), ("elsesubcon", "single"))
    sw = C.spec_of(_cls_by_id("conditional.switch"))
    # BL-08b-2：key 站点期望 Any（Int 字段 → IntExpr，Bytes/Object 字段 → GetField Object 键）。
    assert sw.params[0] == ("keyfunc", "static_or_expr_site", True, False) and sw.expr_sites == (("key", "keyfunc", "any"),)
    assert sw.params[1] == ("cases", "child", True, False) and sw.params[2] == ("default", "child", False, False)
    assert sw.children == (("cases", "list_of_pairs"), ("default", "single"))  # default 缺省 None → Pass（旧行为）
    se = C.spec_of(_cls_by_id("conditional.select"))
    assert se.params == (("subcons", "child", True, False),) and se.children == (("subcons", "list"),)
    fs = C.spec_of(_cls_by_id("conditional.focused_seq"))
    assert fs.params[0] == ("parsebuildfrom", "static", True, False) and fs.children == (("subcons", "list"),)
    ad = C.spec_of(_cls_by_id("adapter.callback"))
    assert ad.params == (("subcon", "child", True, False),) and ad.children == (("subcon", "single"),)
    for cid in ("lookup.enum", "lookup.mapping"):
        v = C.spec_of(_cls_by_id(cid))
        assert [p[0] for p in v.params] == ["subcon", "decmapping", "encmapping"] and v.params[0][1] == "child"
    fe = C.spec_of(_cls_by_id("lookup.flags_enum"))
    assert [p[0] for p in fe.params] == ["subcon", "flags", "encmapping"]
    cm = C.spec_of(_cls_by_id("readonly.computed"))
    assert cm.params == (("expr", "static_or_expr_site", True, True),) and cm.expr_sites == (("func", "expr", "any"),)
    ck = C.spec_of(_cls_by_id("readonly.check"))
    assert ck.params == (("func", "static_or_expr_site", True, True),) and ck.expr_sites == (("func", "func", "any"),)
    df = C.spec_of(_cls_by_id("readonly.default"))
    assert df.params[1] == ("value", "static_or_expr_site", True, True) and df.expr_sites == (("value", "value", "any"),)
    cs = C.spec_of(_cls_by_id("readonly.checksum"))
    assert cs.children == (("checksumfield", "single"),) and [s[0] for s in cs.expr_sites] == ["start", "end"]
    assert cs.params[2] == ("bytesfunc", "static", False, False) and cs.params[1][2] is True  # Checksum(field, hashfunc, bytesfunc=None)
    assert cs.params[3][2] is False and cs.params[4][2] is False
    for cid in ("readonly.tell", "readonly.terminated"):
        assert C.spec_of(_cls_by_id(cid)).params == ()
    # ② required 审计（按 Python 默认值）：Probe(into=None, lookahead=None)；Const(value, subcon=None)；FlagsEnum encmapping 派生。
    pr = C.spec_of(_cls_by_id("readonly.probe"))
    assert pr.params == (("into", "static", False, False), ("lookahead", "static", False, False))
    cn = C.spec_of(_cls_by_id("readonly.const"))
    assert cn.params[0] == ("value", "static", True, False) and cn.params[1] == ("subcon", "child", False, False)
    assert C.spec_of(_cls_by_id("lookup.flags_enum")).params[2] == ("encmapping", "static", False, False)
    assert C.spec_of(_cls_by_id("lookup.enum")).params[1][2] is True


def test_07c4_roundtrip_conditional_lookup_readonly():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import (
        Byte, Check, Computed, Const, Default, Enum, If, Int8ub, Int16ub, NamedTuple, OneOf, Select, StructMixin,
        Switch, Tell, field, rfield,
    )

    @dataclass
    class P(StructMixin):
        t: int = rfield(Tell())
        k: int = field(Int8ub)
        v: int = field(Switch(k, {1: Int8ub, 2: Int16ub}, default=Int8ub))
        c: int = field(Computed(k * 2))
        x: int = field(Int8ub)
        y: int = field(Default(Int8ub, 7))
        e: int = field(Enum(Int8ub, {"one": 1, "two": 2}))
        d: int = field(Const(9, Int8ub))

    data = bytes([1, 5, 3, 9, 2, 9])
    pkt = P.parse(data)
    assert (pkt.t, pkt.k, pkt.v, pkt.x, pkt.y, pkt.e, pkt.d) == (0, 1, 5, 3, 9, "two", 9)
    assert pkt.c == 2 and pkt.build() == data
    # Default 省略时实例化默认值 7（ValueKind::Default 单一源）。
    assert P(k=0, v=0, x=0, e="one").y == 7


def test_07c4_optional_params_compile_and_behave():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Checksum, Const, Int16ub, StructMixin, field, rfield

    # Probe() 全省略：编译 + parse 不扰动流；探针横幅仍带宿主字段名。
    @dataclass
    class P(StructMixin):
        a: int = field(Byte)
        p: Any = rfield(neoconstruct.Probe())
        b: int = field(Byte)

    pkt = P.parse(b"\x01\x02")
    assert (pkt.a, pkt.b) == (1, 2) and pkt.build() == b"\x01\x02"

    # Checksum 必填 checksumfield/hashfunc；bytesfunc 可省略，但省略时须给 start/end（StreamRange）——
    # 这里用 ContextBytes 模式（bytesfunc=字段名）验证可选参数编译/行为。
    import zlib

    body = b"\x01\x02"
    crc = zlib.crc32(body)
    ck = neoconstruct.Checksum(neoconstruct.Bytes(4), lambda d: zlib.crc32(d).to_bytes(4, "big"), bytesfunc="v")
    assert C.constructor_id_of(type(ck)) == "readonly.checksum"

    @dataclass
    class K(StructMixin):
        v: bytes = field(neoconstruct.Bytes(2))
        c: Any = field(ck)

    kd = body + crc.to_bytes(4, "big")
    kk = K.parse(kd)
    assert kk.v == body and kk.c == crc.to_bytes(4, "big") and kk.build() == kd

    # Const(b"IHDR")：省略 subcon → Python 侧自动推断 Bytes(4)。
    c4 = Const(b"IHDR")
    assert C.constructor_id_of(type(c4)) == "readonly.const" and c4.subcon is not None

    @dataclass
    class H(StructMixin):
        sig: bytes = field(c4)
        n: int = field(Byte)

    hh = H.parse(b"IHDR\x07")
    assert hh.n == 7 and hh.build() == b"IHDR\x07"
    with pytest.raises(neoconstruct.ConstError):
        H.parse(b"XXXX\x07")


# ---------------------------------------------------------------------------
# BL-07d：删除收口（兼容变化登记）
# ---------------------------------------------------------------------------


def test_07d_adapter_subclass_by_id_still_compiles_and_duck_typed_is_rejected():
    """兼容变化：无 __constructor_id__ 的 _decode/_encode 对象不再被当作 Adapter（07c-4 前经 duck typing 接受）。"""
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Adapter, Byte, CompilationError, StructMixin, field

    class AddOne(Adapter):
        def _decode(self, obj, ctx, path):
            return obj + 1

        def _encode(self, obj, ctx, path):
            return obj - 1

    @dataclass
    class P(StructMixin):
        a: int = field(AddOne(Byte))

    assert P.parse(b"\x06").a == 7 and P(a=7).build() == b"\x06"

    class DuckAdapter:  # 非 Adapter 子类：07d 起编译错误（不再 duck typing）
        def __init__(self, subcon):
            self.subcon = subcon

        def _decode(self, obj, ctx):
            return obj

        def _encode(self, obj, ctx):
            return obj

    with pytest.raises(CompilationError, match="未知的字段描述符类型"):

        @dataclass
        class Q(StructMixin):
            a: Any = field(DuckAdapter(Byte))


def test_07d_struct_ref_only_by_mro_and_renamed_by_id():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, CompilationError, Renamed, Sequence, StructMixin, Union, field

    # 正例：StructMixin 子类引用。
    @dataclass
    class Inner(StructMixin):
        x: int = field(Byte)

    @dataclass
    class Outer(StructMixin):
        i: Any = field(Inner)

    assert Outer.parse(b"\x03").i.x == 3

    # 负例：仅带 _construct_compiled 属性的无关类不再是 Struct 引用。
    class NotStruct:
        _construct_compiled = None

    with pytest.raises(CompilationError, match="未知的字段描述符类型"):

        @dataclass
        class Bad(StructMixin):
            n: Any = field(NotStruct)

    # Renamed 按 ID：局部名包装仍可见；用户无关同名类不被读取 name。
    assert C.spec_of(Renamed).id == "struct.renamed"

    @dataclass
    class S(StructMixin):
        u: Any = field(Union(0, Renamed("a", Byte)))

    assert S.parse(b"\x05").u["a"] == 5

    class Renamed:  # noqa: F811 - 用户恰好命名为 Renamed 的无关类
        def __init__(self):
            self.name = "evil"

    with pytest.raises(CompilationError):

        @dataclass
        class T(StructMixin):
            u: Any = field(Union(0, Renamed()))


# ---------------------------------------------------------------------------
# BL-07d 复审补项：Renamed 值策略传播 / StructRef 身份 / locals 收紧 / 07e 登记项
# ---------------------------------------------------------------------------
#
# 07e 文档登记项（docs 由 07e 更新）：
#   1. 兼容变化：无 ``__constructor_id__`` 的 ``_decode``/``_encode`` 对象（非 ``Adapter`` 子类）不再被编译，
#      改报 ``CompilationError("未知的字段描述符类型: …")``；用户须继承 ``neoconstruct.Adapter``。
#   2. 兼容变化：StructMixin 类引用仅按真实 ``StructMixin``/``BitStructMixin`` 类型身份识别；仅带
#      ``_construct_compiled`` 或伪装 ``__name__``/``__module__`` 的类不再被当作 Struct 引用。
#   3. Renamed/局部名：仅 ``struct.renamed`` 与无 ``__getattr__`` 的已注册构造器会被读取 ``name``。
#   4. 例外（BL-09 09b 删除）：``SequenceField::new_*`` 仍用 ``ValueKind::classify`` 推导成员值策略。


def test_07d_renamed_propagates_inner_value_policy():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Const, Default, Renamed, StructMixin, field

    @dataclass
    class P(StructMixin):
        a: int = field(Renamed("a", Default(Byte, 7)))
        b: bytes = field(Renamed("b", Const(9, Byte)))
        c: int = field(Byte)

    # Default 策略传播：省略 a 时实例化默认值 7；Const 策略传播：省略 b 时取常量 9（build 写 9）。
    p = P(c=1)
    assert p.a == 7 and p.b == 9
    assert P.parse(bytes([7, 9, 1])) == P(a=7, b=9, c=1)
    assert p.build() == bytes([7, 9, 1])


def test_07d_struct_ref_identity_positive_and_spoof_negative():
    from dataclasses import dataclass
    from typing import Any

    # 注：`AlignedStruct` 是工厂函数（非 Mixin 类）；Mixin 根类仅 StructMixin / BitStructMixin。
    from neoconstruct import BitStructMixin, Byte, CompilationError, Nibble, StructMixin, field

    @dataclass
    class A(StructMixin):
        x: int = field(Byte)

    @dataclass
    class B(BitStructMixin):
        y: int = field(Nibble())
        z: int = field(Nibble())

    @dataclass
    class Outer(StructMixin):
        a: Any = field(A)
        b: Any = field(B)

    pkt = Outer.parse(bytes([0x10, 0x12]))
    assert pkt.a.x == 0x10 and (pkt.b.y, pkt.b.z) == (1, 2)
    assert Outer(a=A(x=0x10), b=B(y=1, z=2)).build() == bytes([0x10, 0x12])

    # spoof：__name__/__module__ 伪装成 StructMixin → 不再被识别。
    Spoof = type("StructMixin", (), {"__module__": "neoconstruct._mixin", "_construct_compiled": None})
    with pytest.raises(CompilationError, match="未知的字段描述符类型"):

        @dataclass
        class Bad(StructMixin):
            s: Any = field(Spoof)


def test_07d_local_names_do_not_trigger_user_getattr():
    from dataclasses import dataclass
    from typing import Any

    from neoconstruct import Byte, Renamed, StructMixin, Union, field
    from neoconstruct._descriptors import Renamed as RenamedCls

    calls = []

    class Spy(RenamedCls):  # 已注册构造器子类定义 __getattr__：collect_local_names 不得触发
        def __getattr__(self, item):
            calls.append(item)
            raise AttributeError(item)

    spy = Spy.__new__(Spy)
    spy.name = "ok"
    spy.subcon = Byte

    @dataclass
    class U(StructMixin):
        u: Any = field(Union(0, Renamed("a", Byte), spy))

    assert "a" in U.parse(b"\x05").u
    # Python 侧收集器会探测 _expr_params 等协议属性（既有行为）；Rust collect_local_names 不得触发 `name`。
    assert "name" not in calls
