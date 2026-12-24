"""``compile_schema`` 扩展入口的签名与站点程序校验。"""

import pytest

from neoconstruct import (
    BitsInteger,
    Bytes,
    CompilationError,
    Default,
    Int8ub,
    PaddedString,
    ProcessRotateLeft,
    ProcessXor,
    field,
)
from neoconstruct._neoconstruct_core import compile_schema


class _Dummy:
    pass


def test_compile_schema_rejects_expr_programs_keyword():
    """旧 ``expr_programs=`` 关键字已被移除（未知关键字 → TypeError）。"""
    with pytest.raises(TypeError) as exc_info:
        compile_schema(_Dummy, ["data"], [Bytes(2)], expr_programs=[None])
    assert "expr_programs" in str(exc_info.value)


def test_compile_schema_without_site_programs_compiles_constant_field():
    schema = compile_schema(_Dummy, ["data"], [Bytes(2)])
    assert schema is not None


def test_compile_schema_missing_site_program_reports_site_context():
    """表达式字段缺少站点程序 → 明确指向缺少程序的字段。"""
    count = field(Int8ub)
    data = Bytes(count)

    with pytest.raises(
        CompilationError,
        match=r"Bytes field has non-constant length but no expression program was provided \(field index 1\)",
    ):
        compile_schema(_Dummy, ["count", "data"], [Int8ub, data])


def test_compile_schema_accepts_site_programs_by_consumer_identity():
    count = field(Int8ub)
    data = Bytes(count)
    sites = [
        None,
        [(data, "length", [("getint", 0), ("const", 2), ("mul",)])],
    ]
    schema = compile_schema(
        _Dummy, ["count", "data"], [Int8ub, data], site_programs=sites
    )
    parsed = schema._parse_raw(b"\x02ABCD")
    assert (parsed.count, parsed.data) == (2, b"ABCD")
    obj = _Dummy()
    obj.count = 2
    obj.data = b"ABCD"
    assert schema._build_raw(obj) == b"\x02ABCD"


def test_compile_schema_positional_accepts_modes_bitwise_and_site_programs():
    count = field(Int8ub)
    data = Bytes(count)
    sites = [None, [(data, "length", [("getint", 0)])]]
    schema = compile_schema(
        _Dummy, ["count", "data"], [Int8ub, data], None, False, sites
    )
    parsed = schema._parse_raw(b"\x03xyz")
    assert (parsed.count, parsed.data) == (3, b"xyz")
    obj = _Dummy()
    obj.count = 3
    obj.data = b"xyz"
    assert schema._build_raw(obj) == b"\x03xyz"


def test_compile_schema_positional_bitwise_flag():
    schema = compile_schema(_Dummy, ["v"], [BitsInteger(8)], None, True, None)
    parsed = schema._parse_raw(b"\xab")
    assert parsed.v == 0xAB
    obj = _Dummy()
    obj.v = 0xAB
    assert schema._build_raw(obj) == b"\xab"


@pytest.mark.parametrize(
    "make_desc, expected",
    [
        (
            lambda count: ProcessXor(count, Bytes(8)),
            "ProcessXor field has non-constant pad but no expression program was provided (field index 1)",
        ),
        (
            lambda count: ProcessRotateLeft(count, 1, Bytes(8)),
            "ProcessRotateLeft field has non-constant amount but no expression program was provided (field index 1)",
        ),
        (
            lambda count: ProcessRotateLeft(1, count, Bytes(8)),
            "ProcessRotateLeft field has non-constant group but no expression program was provided (field index 1)",
        ),
        (
            lambda count: PaddedString(count, "utf8"),
            "PaddedString field has non-constant length but no expression program was provided (field index 1)",
        ),
        (
            lambda count: Default(Int8ub, count),
            "DefaultDescriptor has no expression program for 'value' (field index 1)",
        ),
    ],
)
def test_compile_schema_missing_site_program_reports_field(make_desc, expected):
    count = field(Int8ub)
    with pytest.raises(CompilationError) as exc_info:
        compile_schema(_Dummy, ["count", "value"], [Int8ub, make_desc(count)])
    message = str(exc_info.value)
    assert "field 'value': " in message
    assert expected in message


def test_compile_schema_rejects_unknown_site_program():
    count = field(Int8ub)
    data = Bytes(count)
    sites = [
        None,
        [(data, "bogus", [("const", 1)])],
    ]
    with pytest.raises(CompilationError, match="unknown site program"):
        compile_schema(_Dummy, ["count", "data"], [Int8ub, data], site_programs=sites)


def test_flat_helpers_are_removed():
    import neoconstruct._mixin as mixin

    assert not hasattr(mixin, "_expr_programs_to_list")
    assert not hasattr(mixin, "_merge_expr_param")
