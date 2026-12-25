"""Shared-plan lifecycle: weak resolver/StructRef entries and cross-thread owners."""

import gc
import threading
import weakref
from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    Int8ub,
    Pass,
    StructMixin,
    UnresolvedReferenceError,
    _neoconstruct_core as core,
    field,
)
from neoconstruct._mixin import _compile_schema_for_class


def _gc_collect():
    for _ in range(3):
        gc.collect()


def _recompile_fields(cls, fields):
    for name, desc in fields:
        setattr(cls, name, desc)
    _compile_schema_for_class(cls)


def test_resolver_weak_entry_is_pruned_after_owner_release():
    core._prune_resolver()

    @dataclass
    class Packet(StructMixin):
        x: int = field(Int8ub)

    schema = Packet._construct_compiled
    assert Packet.parse(b"\x07").x == 7
    class_ref = weakref.ref(Packet)
    schema_ref = weakref.ref(schema)
    del Packet, schema
    _gc_collect()

    assert class_ref() is None
    assert schema_ref() is None
    assert core._prune_resolver() >= 1


def test_live_outer_structref_does_not_keep_dead_inner_schema_alive():
    @dataclass
    class Inner(StructMixin):
        x: int = field(Int8ub)

    @dataclass
    class Outer(StructMixin):
        y: int = field(Int8ub)
        inner: Any = field(Pass)

    descs = dict(Outer._cached_descriptors)
    _recompile_fields(Outer, [("y", descs["y"]), ("inner", field(Inner))])
    inner_ref = weakref.ref(Inner)
    inner_schema_ref = weakref.ref(Inner._construct_compiled)
    outer_ref = weakref.ref(Outer)

    parsed = Outer.parse(b"\x01\x02")
    assert parsed.y == 1 and parsed.inner.x == 2
    del parsed

    # Break the test-only Python descriptor edge; the outer plan itself only
    # holds a WeakClass to Inner.
    Outer._cached_descriptors = []
    del Inner
    _gc_collect()

    assert inner_ref() is None
    assert inner_schema_ref() is None
    assert outer_ref() is not None
    with pytest.raises(UnresolvedReferenceError):
        Outer.parse(b"\x01\x02")
    assert core._prune_resolver() >= 1

    outer_schema_ref = weakref.ref(Outer._construct_compiled)
    del Outer
    _gc_collect()
    assert outer_ref() is None
    assert outer_schema_ref() is None


def test_thread_holding_instance_and_schema_keeps_class_alive_until_release():
    @dataclass
    class Packet(StructMixin):
        x: int = field(Int8ub)

    schema = Packet._construct_compiled
    instance = Packet.parse(b"\x07")
    class_ref = weakref.ref(Packet)
    schema_ref = weakref.ref(schema)
    started = threading.Event()
    release = threading.Event()

    def hold(obj, held_schema):
        started.set()
        assert release.wait(10)
        assert obj.build() == b"\x07"
        parsed = held_schema._parse_raw(b"\x08", type(obj))
        assert parsed.x == 8

    thread = threading.Thread(target=hold, args=(instance, schema), daemon=True)
    thread.start()
    assert started.wait(10)

    del Packet, schema, instance
    _gc_collect()
    assert class_ref() is not None
    assert schema_ref() is not None

    release.set()
    thread.join(10)
    assert not thread.is_alive()
    _gc_collect()
    assert class_ref() is None
    assert schema_ref() is None


def test_reentrant_callback_does_not_leave_owner_alive_after_release():
    holder = {}
    state = threading.local()

    class ReenterAdapter(Adapter):
        def _decode(self, obj, context, path):
            if getattr(state, "inside", False):
                return obj
            state.inside = True
            try:
                schema = holder["schema"]
                Packet = holder["Packet"]
                assert schema._parse_raw(bytes([obj]), Packet).x == obj
            finally:
                state.inside = False
            return obj

        def _encode(self, obj, context, path):
            if getattr(state, "inside", False):
                return obj
            state.inside = True
            try:
                schema = holder["schema"]
                Packet = holder["Packet"]
                child = Packet(x=obj)
                assert schema._build_raw(child, Packet) == bytes([obj])
            finally:
                state.inside = False
            return obj

    adapter = ReenterAdapter(Int8ub)
    holder["adapter"] = adapter

    @dataclass
    class Packet(StructMixin):
        x: Any = field(adapter)

    holder["Packet"] = Packet
    holder["schema"] = Packet._construct_compiled
    assert Packet.parse(b"\x05").build() == b"\x05"

    class_ref = weakref.ref(Packet)
    schema_ref = weakref.ref(Packet._construct_compiled)
    adapter_ref = weakref.ref(adapter)
    holder.clear()
    del adapter, Packet
    _gc_collect()

    assert class_ref() is None
    assert schema_ref() is None
    assert adapter_ref() is None
