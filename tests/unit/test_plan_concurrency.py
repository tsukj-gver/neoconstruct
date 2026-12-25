"""Plan sharing isolation: GIL-constrained concurrent calls and Adapter reentry."""

import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    Bytes,
    CompilationError,
    GenericConstructError,
    Int8ub,
    StreamError,
    StructMixin,
    field,
)
from neoconstruct._mixin import _compile_schema_for_class


def _make_packet():
    @dataclass
    class Inner(StructMixin):
        x: int = field(Int8ub)

    @dataclass
    class Packet(StructMixin):
        n: int = field(Int8ub)
        inner: Inner = field(Inner)
        payload: bytes = field(Bytes(n))

    return Packet, Inner


def _case_data(worker: int, iteration: int):
    n = 1 + ((worker + iteration) % 4)
    inner_x = (worker * 17 + iteration * 7) % 256
    payload = bytes((worker * 31 + iteration * 13 + i) % 256 for i in range(n))
    return n, inner_x, payload, bytes([n, inner_x]) + payload


def test_concurrent_parse_build_share_handle_with_independent_results():
    Packet, Inner = _make_packet()
    schema = Packet._construct_compiled
    shared = Packet(n=2, inner=Inner(x=99), payload=b"hi")
    shared_data = b"\x02\x63hi"
    workers = 6
    barrier = threading.Barrier(workers)

    def run(worker):
        barrier.wait(timeout=10)
        for iteration in range(20):
            n, inner_x, payload, data = _case_data(worker, iteration)
            parsed = Packet.parse(data)
            assert (parsed.n, parsed.inner.x, parsed.payload) == (n, inner_x, payload)
            assert parsed.build() == data

            raw = schema._parse_raw(data, Packet)
            assert (raw.n, raw.inner.x, raw.payload) == (n, inner_x, payload)
            assert schema._build_raw(raw, Packet) == data

            assert shared.build() == shared_data
            assert schema._build_raw(shared, Packet) == shared_data
        return worker

    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = [pool.submit(run, worker) for worker in range(workers)]
        assert sorted(future.result() for future in futures) == list(range(workers))


def test_concurrent_parse_errors_are_isolated_and_recoverable():
    Packet, _ = _make_packet()
    schema = Packet._construct_compiled
    bad = b"\x05\x63ab"
    good = b"\x02\x63ab"
    workers = 4
    barrier = threading.Barrier(workers)

    def run(worker):
        barrier.wait(timeout=10)
        for _ in range(20):
            for call in (Packet.parse, lambda data: schema._parse_raw(data, Packet)):
                try:
                    call(bad)
                except StreamError:
                    pass
                else:
                    raise AssertionError("short bytes must raise StreamError")
            parsed = Packet.parse(good)
            assert (parsed.n, parsed.inner.x, parsed.payload) == (2, 99, b"ab")
            assert schema._build_raw(parsed, Packet) == good
        return worker

    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = [pool.submit(run, worker) for worker in range(workers)]
        assert sorted(future.result() for future in futures) == list(range(workers))


def test_concurrent_stale_token_is_rejected_while_new_handle_works():
    @dataclass
    class Packet(StructMixin):
        x: int = field(Int8ub)

    old = Packet._construct_compiled
    for name, desc in list(Packet._cached_descriptors):
        type.__setattr__(Packet, name, desc)
    _compile_schema_for_class(Packet)
    new = Packet._construct_compiled
    assert new is not old
    workers = 4
    barrier = threading.Barrier(workers)

    def run(worker):
        barrier.wait(timeout=10)
        for _ in range(20):
            try:
                old._parse_raw(b"\x05", Packet)
            except CompilationError as error:
                assert "stale" in str(error)
            else:
                raise AssertionError("old handle must be stale after recompile")
            parsed = new._parse_raw(b"\x05", Packet)
            assert parsed.x == 5
            assert new._build_raw(parsed, Packet) == b"\x05"
        return worker

    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = [pool.submit(run, worker) for worker in range(workers)]
        assert sorted(future.result() for future in futures) == list(range(workers))


def _make_reentrant_packet():
    holder = {}
    local = threading.local()

    class ReenterAdapter(Adapter):
        def _state(self):
            state = getattr(local, "state", None)
            if state is None:
                state = {
                    "stack": [],
                    "max_decode": 0,
                    "max_encode": 0,
                }
                local.state = state
            return state

        def _decode(self, obj, context, path):
            state = self._state()
            Packet = holder["Packet"]
            schema = holder["schema"]
            prefix = context["prefix"]
            depth = len(state["stack"])
            state["max_decode"] = max(state["max_decode"], depth)
            if depth < 3:
                child_prefix = prefix + 1
                state["stack"].append(depth)
                try:
                    child = schema._parse_raw(bytes([child_prefix, obj]), Packet)
                    assert child.prefix == child_prefix
                    assert child.x == obj
                    assert context["prefix"] == prefix
                finally:
                    state["stack"].pop()
            if depth == 0 and holder.get("fail_decode"):
                holder["fail_decode"] = False
                raise ValueError("reentrant decode failure")
            return obj

        def _encode(self, obj, context, path):
            state = self._state()
            Packet = holder["Packet"]
            schema = holder["schema"]
            prefix = context["prefix"]
            depth = len(state["stack"])
            state["max_encode"] = max(state["max_encode"], depth)
            if depth < 3:
                child_prefix = prefix + 1
                state["stack"].append(depth)
                try:
                    child = Packet(prefix=child_prefix, x=obj)
                    child_bytes = schema._build_raw(child, Packet)
                    assert child_bytes == bytes([child_prefix, obj])
                    assert context["prefix"] == prefix
                finally:
                    state["stack"].pop()
            if depth == 0 and holder.get("fail_encode"):
                holder["fail_encode"] = False
                raise ValueError("reentrant encode failure")
            return obj

    adapter = ReenterAdapter(Int8ub)
    holder["adapter"] = adapter

    @dataclass
    class Packet(StructMixin):
        prefix: int = field(Int8ub)
        x: Any = field(adapter)

    holder["Packet"] = Packet
    holder["schema"] = Packet._construct_compiled
    return Packet, adapter, holder


def test_adapter_reentry_three_levels_parse_build_outer_context_and_errors():
    Packet, adapter, holder = _make_reentrant_packet()
    data = b"\x00\x05"

    parsed = Packet.parse(data)
    assert (parsed.prefix, parsed.x) == (0, 5)
    assert parsed.build() == data

    state = adapter._state()
    assert state["max_decode"] == 3
    assert state["max_encode"] == 3
    assert state["stack"] == []

    holder["fail_decode"] = True
    with pytest.raises(GenericConstructError) as decode_error:
        Packet.parse(data)
    assert isinstance(decode_error.value.__cause__, ValueError)
    assert str(decode_error.value.__cause__) == "reentrant decode failure"
    assert holder["fail_decode"] is False
    assert adapter._state()["stack"] == []
    assert Packet.parse(data).x == 5

    holder["fail_encode"] = True
    with pytest.raises(GenericConstructError) as encode_error:
        Packet(prefix=0, x=5).build()
    assert isinstance(encode_error.value.__cause__, ValueError)
    assert str(encode_error.value.__cause__) == "reentrant encode failure"
    assert holder["fail_encode"] is False
    assert adapter._state()["stack"] == []
    assert Packet(prefix=0, x=5).build() == data
