"""Recompile transaction, pending-window and write-point behavior."""

from dataclasses import dataclass

import pytest

from neoconstruct import (
    CompilationError,
    Int8ub,
    StructMixin,
    UnresolvedReferenceError,
    _neoconstruct_core as core,
    field,
)
import neoconstruct._mixin as mixin
from neoconstruct._mixin import _compile_schema_for_class


def _make_p_and_wrap():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

    @dataclass
    class Wrap(StructMixin):
        inner: P = field(P)

    return P, Wrap


def _recompile_same(cls):
    for name, desc in list(cls._cached_descriptors):
        type.__setattr__(cls, name, desc)
    _compile_schema_for_class(cls)


def _recompile_with(cls, fields):
    for name, desc in fields:
        type.__setattr__(cls, name, desc)
    _compile_schema_for_class(cls)


def _assert_restored_entry_is_resolvable(P, Wrap, old):
    # Probe the restored registry entry without fallback: Plan B's fast path
    # must return the old plan even while the class attribute is directly
    # cleared (direct setattr is intentionally unsupported as a write point).
    type.__setattr__(P, "_construct_compiled", None)
    try:
        assert Wrap.parse(b"\x05").inner.x == 5
    finally:
        type.__setattr__(P, "_construct_compiled", old)
        core.publish_schema(P, old)


def test_recompile_success_resolves_new_plan_pending_and_old_token_stale(monkeypatch):
    P, Wrap = _make_p_and_wrap()
    old = P._construct_compiled
    seen = {}
    original_publish = mixin._core.publish_schema
    in_hook = False

    def delayed_publish(cls, schema):
        nonlocal in_hook
        if cls is P and schema is not old and not in_hook:
            in_hook = True
            try:
                # ④→⑤ pending：属性已是新句柄，旧条目已由 unpublish 删除。
                seen["parsed"] = Wrap.parse(b"\x05\x06")
            finally:
                in_hook = False
        return original_publish(cls, schema)

    monkeypatch.setattr(mixin._core, "publish_schema", delayed_publish)
    _recompile_with(P, [("x", field(Int8ub)), ("y", field(Int8ub))])
    new = P._construct_compiled
    assert new is not old
    parsed = seen["parsed"]
    assert parsed.inner.x == 5
    assert getattr(parsed.inner, "y", None) == 6
    assert Wrap.parse(b"\x05\x06").inner.y == 6
    with pytest.raises(CompilationError, match="stale"):
        old._parse_raw(b"\x05", P)


def test_unpublish_before_assignment_is_unresolved_for_resolve(monkeypatch):
    P, Wrap = _make_p_and_wrap()
    old = P._construct_compiled
    seen = {}
    real_compile = mixin._compile_schema

    def observe_unpublished(cls, *args, **kwargs):
        if cls is P:
            try:
                Wrap.parse(b"\x05")
            except UnresolvedReferenceError as error:
                seen["error"] = error
        return real_compile(cls, *args, **kwargs)

    monkeypatch.setattr(mixin, "_compile_schema", observe_unpublished)
    _recompile_same(P)
    assert isinstance(seen.get("error"), UnresolvedReferenceError)
    assert P._construct_compiled is not old
    assert Wrap.parse(b"\x05").inner.x == 5


def test_recompile_compile_error_restores_old_handle_plan_and_error(monkeypatch):
    P, Wrap = _make_p_and_wrap()
    old = P._construct_compiled
    failure = CompilationError("recompile boom")

    def fail_compile(*args, **kwargs):
        raise failure

    monkeypatch.setattr(mixin, "_compile_schema", fail_compile)
    with pytest.raises(CompilationError, match="recompile boom") as caught:
        _recompile_same(P)
    assert caught.value is failure
    assert P._construct_compiled is old
    assert old._parse_raw(b"\x05", P).x == 5
    assert Wrap.parse(b"\x05").inner.x == 5
    _assert_restored_entry_is_resolvable(P, Wrap, old)


def test_recompile_set_compiled_error_restores_old_handle_plan_and_error(monkeypatch):
    P, Wrap = _make_p_and_wrap()
    old = P._construct_compiled
    failure = RuntimeError("set_compiled failed")

    def fail_set(cls, schema):
        raise failure

    monkeypatch.setattr(mixin, "_set_compiled", fail_set)
    with pytest.raises(RuntimeError, match="set_compiled failed") as caught:
        _recompile_same(P)
    assert caught.value is failure
    assert P._construct_compiled is old
    assert old._parse_raw(b"\x05", P).x == 5
    assert Wrap.parse(b"\x05").inner.x == 5
    _assert_restored_entry_is_resolvable(P, Wrap, old)


def test_recompile_publish_error_restores_old_handle_plan_and_error(monkeypatch):
    P, Wrap = _make_p_and_wrap()
    old = P._construct_compiled
    failure = RuntimeError("publish new failed")
    original_publish = mixin._core.publish_schema

    def fail_new_publish(cls, schema):
        if cls is P and schema is not old:
            raise failure
        return original_publish(cls, schema)

    monkeypatch.setattr(mixin._core, "publish_schema", fail_new_publish)
    with pytest.raises(RuntimeError, match="publish new failed") as caught:
        _recompile_same(P)
    assert caught.value is failure
    assert P._construct_compiled is old
    assert old._parse_raw(b"\x05", P).x == 5
    assert Wrap.parse(b"\x05").inner.x == 5
    _assert_restored_entry_is_resolvable(P, Wrap, old)


def test_first_compile_failure_keeps_handle_none(monkeypatch):
    seen = {}

    def fail_compile(cls, *args, **kwargs):
        seen["cls"] = cls
        raise CompilationError("first compile failed")

    monkeypatch.setattr(mixin, "_compile_schema", fail_compile)
    with pytest.raises(CompilationError, match="first compile failed"):
        @dataclass
        class FirstFailure(StructMixin):
            x: int = field(Int8ub)

    assert seen["cls"]._construct_compiled is None
    assert seen["cls"].__dict__.get("_construct_compiled") is None
