"""元数据聚合（uses_expr/needs_frame/claims）的公开运行期回归。"""
import zlib
from dataclasses import dataclass
from typing import Any

from neoconstruct import (
    Adapter,
    Bytes,
    Checksum,
    Computed,
    Const,
    Default,
    HashAlgo,
    If,
    Int8ub,
    Probe,
    Renamed,
    Sequence,
    StructMixin,
    field,
    rfield,
)


def test_probe_without_into_parses_and_builds():
    @dataclass
    class S(StructMixin):
        a: int = field(Int8ub)
        p: Any = rfield(Probe())
        b: int = field(Int8ub)

    r = S.parse(b"\x01\x02")
    assert r.a == 1 and r.b == 2
    assert S(a=1, b=2).build() == b"\x01\x02"


def test_probe_into_and_nested_sequence_probe():
    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)
        p: Any = rfield(Probe(into="x"))

    r = P.parse(b"\x05")
    assert r.x == 5

    @dataclass
    class N(StructMixin):
        a: int = field(Int8ub)
        s: Any = field(Sequence(Probe(), Int8ub))

    r = N.parse(b"\x01\x02")
    assert r.a == 1 and r.s[1] == 2


def test_adapter_context_snapshot_field():
    class AddOne(Adapter):
        def _decode(self, obj, context, path):
            return obj + 1

        def _encode(self, obj, context, path):
            return obj - 1

    @dataclass
    class A(StructMixin):
        v: int = field(AddOne(Int8ub))

    assert A.parse(b"\x05").v == 6
    assert A(v=6).build() == b"\x05"


def test_checksum_context_bytes_roundtrip():
    body = b"ab"
    crc = zlib.crc32(body) & 0xFFFFFFFF

    @dataclass
    class C(StructMixin):
        body: bytes = field(Bytes(2))
        crc: bytes = field(Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="body"))

    data = body + crc.to_bytes(4, "big")
    pkt = C.parse(data)
    assert pkt.crc == crc.to_bytes(4, "big")
    assert pkt.build() == data


def test_struct_ref_inner_probe_uses_inner_frame():
    @dataclass
    class Inner(StructMixin):
        a: int = field(Int8ub)
        p: Any = rfield(Probe())

    @dataclass
    class Outer(StructMixin):
        x: int = field(Int8ub)
        inner: Inner = field(Inner)

    r = Outer.parse(b"\x01\x02")
    assert r.x == 1 and r.inner.a == 2
    assert Outer(x=1, inner=Inner(a=2)).build() == b"\x01\x02"


def test_nested_sequence_expression_and_member_value_kinds():
    @dataclass
    class S(StructMixin):
        n: int = field(Int8ub)
        s: Any = field(Sequence(Bytes(n), Int8ub))

    assert S.parse(b"\x02AB\x07").s == [b"AB", 7]

    @dataclass
    class K(StructMixin):
        n: int = field(Int8ub)
        s: Any = field(
            Sequence(
                Const(5, Int8ub),
                Default(Int8ub, n),
                Computed(n * 2),
                If(n, Int8ub),
                Renamed("a", Int8ub),
            )
        )

    # Const/Default/Computed 由各自分类提供值，Conditional/Instance 消费 list 位置。
    r = K.parse(b"\x01\x05\x07\x09\x03")
    assert r.s == [5, 7, 2, 9, 3]
    assert K(n=1, s=[9, 3]).build() == b"\x01\x05\x01\x09\x03"


def test_checksum_callable_class_hashfunc_is_invoked():
    class Crc32Hash:
        def __new__(cls, data):
            return zlib.crc32(data).to_bytes(4, "big")

    @dataclass
    class C(StructMixin):
        body: bytes = field(Bytes(2))
        crc: bytes = field(Checksum(Bytes(4), Crc32Hash, bytesfunc="body"))

    body = b"ab"
    crc = zlib.crc32(body)
    data = body + crc.to_bytes(4, "big")
    pkt = C.parse(data)
    assert pkt.crc == crc.to_bytes(4, "big")
    assert pkt.build() == data
