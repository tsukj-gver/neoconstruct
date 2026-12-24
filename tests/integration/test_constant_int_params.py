"""常量整型参数不是 ExprSite（DEC-13 / FR-EXPR-13 / FR-DESC-13 / AC-EXPR-12 / AC-DESC-13）。

历史缺陷（AR-16）：``Bytes(2)`` 的 2 被编译为单条 Const ExprProgram →
``expr_derived=true`` → 字段从 Required 变成 ``kw_only/default=None``、整 Struct
走表达式路径，与 ``Bytes(count)`` 的站点语义混同。

本文件锁定“常量 vs 字段引用”的默认值 / 计划矩阵，并确认 spec 明确声明的
表达式型参数（Default.value / Rebuild.func / Computed.func / Check.func /
Checksum.start,end 的 StreamRange / IfThenElse、StopIf 的 int cond）其 int
常量仍按现状编译为 Const 程序（FR-EXPR-13 的表达式参数例外）。
"""

import dataclasses
from dataclasses import dataclass

import pytest

from neoconstruct import (
    Adapter,
    Array,
    BitsInteger,
    Bitwise,
    Byte,
    Bytes,
    Check,
    Checksum,
    CompilationError,
    Computed,
    Default,
    FieldLengthError,
    HashAlgo,
    IfThenElse,
    Int8ub,
    Int16ub,
    ProcessRotateLeft,
    Rebuild,
    StopIf,
    StructMixin,
    field,
    rfield,
)
from neoconstruct._mixin import _compile_expressions


def _site_programs(cls):
    """对类缓存的 descriptors 重跑 Python 侧表达式收集，返回按站点的程序
    ``{field_index: [(site_id, ops), ...]}``（聚焦站点与程序内容）。"""
    descriptors = cls._cached_descriptors
    index_map = {id(desc): idx for idx, (_, desc) in enumerate(descriptors)}
    sites = _compile_expressions(descriptors, index_map)
    return {
        idx: [(site_id, ops) for _consumer, site_id, ops in entries]
        for idx, entries in sites.items()
    }


# ---------------------------------------------------------------------------
# 常量整型参数：Bytes(2) / Array(2, X) / BitsInteger(8) 等
# ---------------------------------------------------------------------------


@dataclass
class FixedBytes(StructMixin):
    data: bytes = field(Bytes(2))


@dataclass
class DynamicBytes(StructMixin):
    count: int = field(Int8ub)
    data: bytes = field(Bytes(count))


@dataclass
class FixedArray(StructMixin):
    items: list = field(Array(2, Int8ub))


@dataclass
class DynamicArray(StructMixin):
    count: int = field(Int8ub)
    items: list = field(Array(count, Int8ub))


@dataclass
class FixedBits(StructMixin):
    bits: int = field(Bitwise(BitsInteger(8)))


@dataclass
class FixedRotate(StructMixin):
    data: bytes = field(ProcessRotateLeft(1, 8, Bytes(8)))


def test_bytes_constant_field_is_required_positional():
    (f,) = dataclasses.fields(FixedBytes)
    assert f.name == "data"
    assert f.kw_only is False
    assert f.default is dataclasses.MISSING
    assert f.init is True
    assert FixedBytes._construct_compiled._init_defaults() == [("required", None)]


def test_bytes_constant_produces_no_expr_program():
    assert _site_programs(FixedBytes) == {}


def test_bytes_constant_roundtrip_and_positional_construction():
    obj = FixedBytes(b"ab")  # 常量参数不应把字段变成 kw_only
    assert obj.data == b"ab"
    assert obj.build() == b"ab"

    parsed = FixedBytes.parse(b"cd")
    assert parsed.data == b"cd"
    assert parsed.build() == b"cd"


def test_bytes_expression_field_is_optional_and_expr_derived():
    count_field, data_field = dataclasses.fields(DynamicBytes)
    assert count_field.name == "count"
    assert count_field.kw_only is False
    assert count_field.default is dataclasses.MISSING
    assert data_field.name == "data"
    assert data_field.kw_only is True
    assert data_field.default is None
    assert DynamicBytes._construct_compiled._init_defaults() == [
        ("required", None),
        ("optional", None),
    ]


def test_bytes_expression_produces_length_site():
    assert _site_programs(DynamicBytes) == {1: [("length", [("getint", 0)])]}
    assert _site_programs(FixedBytes) == {}


def test_bytes_expression_roundtrip():
    parsed = DynamicBytes.parse(b"\x02ab")
    assert (parsed.count, parsed.data) == (2, b"ab")
    assert parsed.build() == b"\x02ab"


def test_array_constant_field_is_static_required():
    (f,) = dataclasses.fields(FixedArray)
    assert f.kw_only is False
    assert f.default is dataclasses.MISSING
    assert _site_programs(FixedArray) == {}
    assert FixedArray._construct_compiled._init_defaults() == [("required", None)]

    obj = FixedArray([1, 2])  # 位置参数可用
    assert obj.build() == b"\x01\x02"
    assert FixedArray.parse(b"\x03\x04").items == [3, 4]


def test_array_expression_field_is_optional_and_expr_derived():
    count_field, items_field = dataclasses.fields(DynamicArray)
    assert count_field.default is dataclasses.MISSING
    assert items_field.kw_only is True
    assert items_field.default is None
    assert _site_programs(DynamicArray) == {1: [("count", [("getint", 0)])]}
    assert DynamicArray._construct_compiled._init_defaults() == [
        ("required", None),
        ("optional", None),
    ]

    parsed = DynamicArray.parse(b"\x02\x01\x02")
    assert (parsed.count, parsed.items) == (2, [1, 2])
    assert parsed.build() == b"\x02\x01\x02"


def test_bits_integer_constant_is_static_required():
    """Bitwise 内 BitsInteger(8) 的 8 是静态参数，不生成 length 程序。"""
    (f,) = dataclasses.fields(FixedBits)
    assert f.kw_only is False
    assert f.default is dataclasses.MISSING
    assert _site_programs(FixedBits) == {}
    assert FixedBits._construct_compiled._init_defaults() == [("required", None)]

    assert FixedBits.parse(b"\xab").bits == 0xAB
    assert FixedBits(0xCD).build() == b"\xCD"


def test_nested_constant_bytes_inside_wrapper_is_static():
    """包装器内 Bytes(8) 的常量 length 同样是静态参数（不置 expr_derived）。"""
    (f,) = dataclasses.fields(FixedRotate)
    assert f.kw_only is False
    assert f.default is dataclasses.MISSING
    assert _site_programs(FixedRotate) == {}
    assert FixedRotate._construct_compiled._init_defaults() == [("required", None)]

    original = b"12345678"
    built = FixedRotate(original).build()
    assert FixedRotate.parse(built).data == original


# ---------------------------------------------------------------------------
# 整 Struct 的表达式路径：常量为静态路径，字段引用才进入表达式路径
# ---------------------------------------------------------------------------


_CONTEXT_SEEN = []


class _ContextProbe(Adapter):
    """记录 Adapter 收到的 context（BL-04a：恒为只读 `neoconstruct._ContextView`）。"""

    def _decode(self, obj, context, path):
        _CONTEXT_SEEN.append(context)
        return obj

    def _encode(self, obj, context, path):
        _CONTEXT_SEEN.append(context)
        return obj


@dataclass
class PlainForContext(StructMixin):
    a: int = field(_ContextProbe(Int8ub))


@dataclass
class FixedBytesForContext(StructMixin):
    data: bytes = field(Bytes(2))
    a: int = field(_ContextProbe(Int8ub))


@dataclass
class DynamicBytesForContext(StructMixin):
    n: int = field(Int8ub)
    data: bytes = field(Bytes(n))
    a: int = field(_ContextProbe(Int8ub))


@dataclass
class StaticRotateForContext(StructMixin):
    """amount/group 均为常量的 ProcessRotateLeft：节点树无运行期表达式。"""

    a: int = field(_ContextProbe(Int8ub))
    data: bytes = field(ProcessRotateLeft(1, 8, Bytes(8)))


@dataclass
class DynamicRotateForContext(StructMixin):
    """amount/group 为字段引用：ProcessRotateLeft 含运行期表达式。"""

    amount: int = field(Int8ub)
    group: int = field(Int8ub)
    a: int = field(_ContextProbe(Int8ub))
    data: bytes = field(ProcessRotateLeft(amount, group, Bytes(8)))


def _context_types(cls, data):
    """返回 (parse 侧 context 类型列表, build 侧 context 类型列表)。

    BL-04a（AR-08 修复）：Adapter `context` 在无表达式/有表达式、parse/build 四路径
    统一为只读 `_ContextView`——类型形态不再区分“是否走表达式路径”；表达式路径
    是否被触发改由 `_site_programs` 判定。
    """
    _CONTEXT_SEEN.clear()
    obj = cls.parse(data)
    parse_types = [type(c) for c in _CONTEXT_SEEN]
    _CONTEXT_SEEN.clear()
    obj.build()
    build_types = [type(c) for c in _CONTEXT_SEEN]
    return parse_types, build_types


_CTX_VIEW = type(None)  # 占位，下方 import 后替换
from neoconstruct._neoconstruct_core import _ContextView as _CTX_VIEW_T  # noqa: E402
_CTX_VIEW = _CTX_VIEW_T


def test_constant_bytes_does_not_force_struct_expression_path():
    """Bytes(2) 应和纯原子字段 Struct 一样不产生表达式程序。"""
    plain_parse, plain_build = _context_types(PlainForContext, b"\x01")
    const_parse, const_build = _context_types(
        FixedBytesForContext, b"\x01\x02\x03"
    )
    expr_parse, expr_build = _context_types(
        DynamicBytesForContext, b"\x02\x01\x02\x03"
    )

    # BL-04a：Adapter context 四路径同形态（只读 _ContextView），不再是路径指示器。
    for types in (plain_parse, plain_build, const_parse, const_build, expr_parse, expr_build):
        assert types == [_CTX_VIEW]
    # 字段引用才产生表达式程序。
    assert _site_programs(PlainForContext) == {}
    assert _site_programs(FixedBytesForContext) == {}
    assert _site_programs(DynamicBytesForContext) != {}


def test_process_rotate_left_constants_do_not_force_struct_expression_path():
    """M1：ProcessRotateLeft(1, 8, Bytes(8)) 的 amount/group 都是单条 Const，
    inner 无表达式 → 无 ExprProgram；带 Adapter 时 context 与普通 Struct 同形态
    （BL-04a：均为只读 _ContextView）。"""
    plain_parse, plain_build = _context_types(PlainForContext, b"\x01")
    static_parse, static_build = _context_types(
        StaticRotateForContext, b"\x03" + b"12345678"
    )

    assert static_parse == plain_parse == [_CTX_VIEW]
    assert static_build == plain_build == [_CTX_VIEW]

    # 字段仍为静态 Required，且 Python 侧无 ExprProgram。
    assert _site_programs(StaticRotateForContext) == {}
    data_field = dataclasses.fields(StaticRotateForContext)[1]
    assert data_field.name == "data"
    assert data_field.kw_only is False
    assert data_field.default is dataclasses.MISSING


def test_process_rotate_left_field_refs_force_expression_path():
    """amount/group 为 FieldRef 时节点含运行期表达式（正例，防止 has_expressions 恒 false）；
    Adapter context 仍为只读 _ContextView（BL-04a 同形态）。"""
    assert _site_programs(DynamicRotateForContext) == {
        3: [("amount", [("getint", 0)]), ("group", [("getint", 1)])]
    }
    parse_types, build_types = _context_types(
        DynamicRotateForContext, b"\x01\x08\x03" + b"12345678"
    )
    assert parse_types == [_CTX_VIEW]
    assert build_types == [_CTX_VIEW]


# ---------------------------------------------------------------------------
# 条件型参数是表达式参数：int 常量按 Const 表达式求值（Rust 只把 Python bool
# 当作静态条件常量）。这是 spec 明确声明的表达式参数，不属于 DEC-13 的静态参数。
# ---------------------------------------------------------------------------


@dataclass
class StopIfConst(StructMixin):
    x: int = field(Int8ub)
    stop: object = rfield(StopIf(1))
    never: int = field(Int8ub)


@dataclass
class IfThenElseConst(StructMixin):
    v: object = field(IfThenElse(1, Int8ub, Int16ub))


def test_stop_if_int_constant_is_still_const_expression():
    assert _site_programs(StopIfConst) == {
        1: [("cond", [("const", 1)])]
    }
    parsed = StopIfConst.parse(b"\x01\x02")
    assert parsed.x == 1
    assert "never" not in vars(parsed)  # StopIf(1) 仍按 Always 生效


def test_if_then_else_int_constant_is_still_const_expression():
    assert _site_programs(IfThenElseConst) == {
        0: [("cond", [("const", 1)])]
    }
    assert IfThenElseConst.parse(b"\x01").v == 1
    assert IfThenElseConst.parse(b"\x01\x02").v == 1


# ---------------------------------------------------------------------------
# 表达式型参数的 int 常量仍按现状编译为 Const 程序（spec 明确声明的表达式参数）
# ---------------------------------------------------------------------------


@dataclass
class DefaultConst(StructMixin):
    v: int = field(Default(Byte, 0))


@dataclass
class ComputedConst(StructMixin):
    v: int = rfield(Computed(42))


@dataclass
class RebuildConst(StructMixin):
    v: int = rfield(Rebuild(Byte, 5))


@dataclass
class CheckConst(StructMixin):
    v: object = rfield(Check(1))


def test_default_int_value_is_still_const_expression():
    (f,) = dataclasses.fields(DefaultConst)
    assert f.kw_only is True
    assert f.default == 0
    assert DefaultConst._construct_compiled._init_defaults() == [("value", 0)]
    assert _site_programs(DefaultConst) == {
        0: [("value", [("const", 0)])]
    }
    assert DefaultConst().build() == b"\x00"
    assert DefaultConst(v=7).build() == b"\x07"


def test_computed_int_expression_is_still_const_expression():
    assert _site_programs(ComputedConst) == {
        0: [("func", [("const", 42)])]
    }
    assert ComputedConst.parse(b"").v == 42


def test_rebuild_int_expression_is_still_const_expression():
    assert _site_programs(RebuildConst) == {
        0: [("func", [("const", 5)])]
    }
    assert RebuildConst.parse(b"\x07").build() == b"\x05"


def test_check_int_expression_is_still_const_expression():
    assert _site_programs(CheckConst) == {
        0: [("func", [("const", 1)])]
    }
    # Check 是控制节点，不产出字段值（v=None）；断言 parse 通过即可。
    assert CheckConst.parse(b"").v is None


# ---------------------------------------------------------------------------
# Bytes 的非法静态 int：负长度保留运行期 FieldLengthError；越界准确诊断（M2）
# ---------------------------------------------------------------------------


def test_bytes_negative_constant_length_preserves_runtime_field_length_error():
    """Bytes(-1)：编译成功，错误保持在 parse/build 值使用点的 FieldLengthError。

    运行期应保持 ``FieldLengthError``；不能因为把常量归为静态参数就误报成编译期
    "non-constant length" CompilationError。
    """

    @dataclass
    class NegativeBytes(StructMixin):
        data: bytes = field(Bytes(-1))

    with pytest.raises(FieldLengthError) as parse_exc:
        NegativeBytes.parse(b"abc")
    assert "negative" in str(parse_exc.value)
    assert "non-constant" not in str(parse_exc.value)
    assert parse_exc.value.path == "root.data"

    with pytest.raises(FieldLengthError) as build_exc:
        NegativeBytes(data=b"abc").build()
    assert "negative" in str(build_exc.value)
    assert build_exc.value.path == "root.data"


def test_bytes_oversized_constant_length_is_accurate_compilation_error():
    """Bytes(2**100)：编译期准确报“越界/超 usize 上界”，不说 non-constant。"""
    with pytest.raises(CompilationError) as exc_info:
        @dataclass
        class HugeBytes(StructMixin):
            data: bytes = field(Bytes(2**100))

    message = str(exc_info.value)
    assert "non-constant" not in message
    assert "out of range" in message
    assert "1267650600228229401496703205376" in message


def test_bytes_negative_out_of_i64_range_is_accurate_compilation_error():
    with pytest.raises(CompilationError) as exc_info:
        @dataclass
        class HugeNegativeBytes(StructMixin):
            data: bytes = field(Bytes(-(2**100)))

    message = str(exc_info.value)
    assert "non-constant" not in message
    assert "out of range" in message


def test_bytes_zero_constant_length_is_static_and_valid():
    """Bytes(0)：合法静态常量（usize 0）仍走静态路径 / Required（05b 不受影响）。"""

    @dataclass
    class ZeroBytes(StructMixin):
        data: bytes = field(Bytes(0))

    assert _site_programs(ZeroBytes) == {}
    (f,) = dataclasses.fields(ZeroBytes)
    assert f.kw_only is False
    assert f.default is dataclasses.MISSING
    assert ZeroBytes(b"").build() == b""
    assert ZeroBytes.parse(b"").data == b""


# ---------------------------------------------------------------------------
# Checksum StreamRange：start/end 是表达式型参数（保留 Const ExprProgram）
# ---------------------------------------------------------------------------


@dataclass
class ChecksumConstRange(StructMixin):
    data: bytes = field(Bytes(4))
    crc: bytes = field(Checksum(Bytes(4), HashAlgo.CRC32, start=0, end=4))


def test_checksum_constant_start_end_stay_const_expressions():
    """Checksum 的 start/end 是 spec 明确声明的表达式参数（StreamRange 例外），
    其 int 常量仍编译为 Const ExprProgram（不能按静态参数跳过）。"""
    assert _site_programs(ChecksumConstRange) == {
        1: [("start", [("const", 0)]), ("end", [("const", 4)])]
    }
    crc_field = dataclasses.fields(ChecksumConstRange)[1]
    assert crc_field.name == "crc"
    assert crc_field.kw_only is True
    assert crc_field.default is None
    assert ChecksumConstRange._construct_compiled._init_defaults() == [
        ("required", None),
        ("optional", None),
    ]


def test_checksum_constant_start_end_parse_build_roundtrip():
    built = ChecksumConstRange(data=b"abcd").build()
    assert built[:4] == b"abcd"
    assert len(built) == 8

    parsed = ChecksumConstRange.parse(built)
    assert parsed.data == b"abcd"
    assert parsed.crc == built[4:]
    assert parsed.build() == built
