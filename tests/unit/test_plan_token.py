"""Entry class-token contract for CompiledSchema parse/build."""

import gc
import weakref
from dataclasses import dataclass

import pytest

import neoconstruct
from neoconstruct import (
    CompilationError,
    Int8ub,
    StructMixin,
    _neoconstruct_core as core,
    field,
)
from neoconstruct._mixin import _compile_schema_for_class


def _make_p():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    return P


def _recompile_same(cls):
    for name, desc in list(cls._cached_descriptors):
        type.__setattr__(cls, name, desc)
    _compile_schema_for_class(cls)


def test_token_none_and_owner_class_keep_parse_build_compatible():
    P = _make_p()
    schema = P._construct_compiled
    assert schema._parse_raw(b"\x05") == P(x=5)
    assert schema._parse_raw(b"\x05", P) == P(x=5)
    assert schema._parse_raw(b"\x05", cls=P) == P(x=5)
    obj = P(x=5)
    assert schema._build_raw(obj) == b"\x05"
    assert schema._build_raw(obj, P) == b"\x05"
    assert schema._build_raw(obj, cls=P) == b"\x05"


def test_token_rejects_non_type_base_unrelated_and_subclass():
    P = _make_p()
    schema = P._construct_compiled
    with pytest.raises(TypeError, match="schema token must be the owner class"):
        schema._parse_raw(b"\x05", 42)
    with pytest.raises(TypeError, match="does not belong to class"):
        schema._parse_raw(b"\x05", P.__mro__[1])  # base class token
    other = type("OtherTokenClass", (), {})
    with pytest.raises(TypeError, match="does not belong to class"):
        schema._parse_raw(b"\x05", other)

    Base = type("TokenBase", (), {})
    Sub = type("TokenSub", (Base,), {})
    plain_schema = core.compile_schema(Base, ["x"], [Int8ub])
    with pytest.raises(TypeError, match="does not belong to class"):
        plain_schema._parse_raw(b"\x05", Sub)


def test_token_same_class_after_recompile_is_stale():
    P = _make_p()
    old = P._construct_compiled
    _recompile_same(P)
    new = P._construct_compiled
    assert new is not old
    with pytest.raises(CompilationError, match="stale"):
        old._parse_raw(b"\x05", P)
    with pytest.raises(CompilationError, match="stale"):
        old._build_raw(P(x=5), P)
    assert new._parse_raw(b"\x05", P) == P(x=5)
    assert new._build_raw(P(x=5), P) == b"\x05"


def test_token_only_keeps_alive_when_current_handle_is_none():
    P = _make_p()
    schema = P._construct_compiled
    core.unpublish_schema(P)
    assert P._construct_compiled is None
    assert schema._parse_raw(b"\x05", P) == P(x=5)
    assert schema._build_raw(P(x=5), P) == b"\x05"
    assert P._construct_compiled is None


def test_build_token_rejects_non_type_and_foreign_token_before_building():
    P = _make_p()
    schema = P._construct_compiled
    obj = P(x=5)
    with pytest.raises(TypeError, match="schema token must be the owner class"):
        schema._build_raw(obj, 42)
    with pytest.raises(TypeError, match="does not belong to class"):
        schema._build_raw(obj, type("BuildOther", (), {}))


def test_token_rejects_dead_owner_class():
    P = _make_p()
    schema = P._construct_compiled
    owner_ref = weakref.ref(P)
    del P
    gc.collect()
    assert owner_ref() is None
    with pytest.raises(TypeError, match="owner class is no longer alive"):
        schema._parse_raw(b"\x05", type("LiveToken", (), {}))
