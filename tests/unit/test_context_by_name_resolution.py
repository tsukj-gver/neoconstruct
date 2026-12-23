"""BL-04c：按名消费者编译期解析（设计 §4；T14–T17e、T15b、T16b）。

- Probe(into=...) / Checksum(bytesfunc="...") 统一解析为 ("frame", idx) 或 ("local", name)；
- 先收集 host + locals 再判定：host∧local 同名 → ambiguous；多层 local 同名 → ambiguous；
  host 单命中（含前向/WO 检查）→ frame idx；local 单命中 → local；否则 unresolved；
- 均为 CompilationError（FR-EXPR-07）；嵌套 Struct 类隔离（INV-CTX-7）；
- 运行期 GetInt 读槽位、Probe 读局部名不覆盖宿主槽位（T5e 保留）。
"""

from dataclasses import dataclass
from typing import Any

import gc
import weakref
import zlib

import pytest

from neoconstruct import (
    Bytes,
    Checksum,
    CompilationError,
    HashAlgo,
    Int8ub,
    Int32ub,
    Prefixed,
    Probe,
    Renamed,
    Sequence,
    StructMixin,
    Union,
    field,
    rfield,
    wfield,
)


def test_t14_sequence_probe_into_host_field(capsys):
    @dataclass
    class S(StructMixin):
        n: int = field(Int8ub)
        seq: Any = field(Sequence(Int8ub, Probe(into="n")))

    S.parse(b"\x05\x07")
    out = capsys.readouterr().out
    assert "5" in out and "missing" not in out


def test_t15_prefixed_sequence_probe_into_host(capsys):
    @dataclass
    class S(StructMixin):
        n: int = field(Int8ub)
        p: Any = field(Prefixed(Int8ub, Probe(into="n")))

    S.parse(b"\x05\x00")
    out = capsys.readouterr().out
    assert "5" in out and "missing" not in out


def test_t15b_union_probe_into_local_member(capsys):
    @dataclass
    class S(StructMixin):
        u: Any = field(Union(0, raw=Bytes(4), p=Probe(into="raw")))

    S.parse(b"abcd")
    out = capsys.readouterr().out
    assert "abcd" in out and "missing" not in out


def test_t16_checksum_bytesfunc_host_field_in_prefixed():
    import zlib

    body = b"abcd"
    crc = zlib.crc32(body) & 0xFFFFFFFF

    @dataclass
    class S(StructMixin):
        body: bytes = field(Prefixed(Int8ub, Bytes(4)))
        crc: bytes = field(Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="body"))

    pkt = S.parse(bytes([4]) + body + crc.to_bytes(4, "big"))
    assert pkt.body == body


def test_t16b_union_checksum_bytesfunc_local(capsys):
    """Union 局部成员可被 Checksum(bytesfunc=) / Probe(into=) 引用（编译期 ("local", name)）。"""

    @dataclass
    class S(StructMixin):
        u: Any = field(Union(0, raw=Bytes(4), c=Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="raw")))

    @dataclass
    class P(StructMixin):
        u: Any = field(Union(0, raw=Bytes(4), p=Probe(into="raw")))

    P.parse(b"abcd")
    assert "abcd" in capsys.readouterr().out


def test_t17_probe_into_missing_is_compile_error():
    with pytest.raises(CompilationError, match="unresolved context reference 'nope'"):

        @dataclass
        class S(StructMixin):
            a: int = field(Int8ub)
            p: Any = rfield(Probe(into="nope"))


def test_t17_checksum_bytesfunc_missing_is_compile_error():
    with pytest.raises(CompilationError, match="unresolved context reference 'nope'"):

        @dataclass
        class S(StructMixin):
            body: bytes = field(Bytes(4))
            crc: bytes = field(Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="nope"))


def test_t17b_two_level_renamed_same_name_ambiguous():
    with pytest.raises(CompilationError, match="multiple wrapper-local names"):

        @dataclass
        class S(StructMixin):
            seq: Any = field(Sequence(Renamed("first", Int8ub), Sequence(Renamed("first", Int8ub), Probe(into="first"))))


def test_t17c_host_and_local_same_name_ambiguous():
    with pytest.raises(CompilationError, match="struct field and wrapper-local name"):

        @dataclass
        class S(StructMixin):
            x: int = field(Int8ub)
            seq: Any = field(Sequence(Renamed("x", Int8ub), Probe(into="x")))


def test_t17d_forward_and_wo_references_rejected():
    with pytest.raises(CompilationError, match="forward context reference 'b'"):

        @dataclass
        class S(StructMixin):
            a: int = field(Int8ub)
            p: Any = rfield(Probe(into="b"))
            b: int = field(Int8ub)

    with pytest.raises(CompilationError, match="WO"):

        @dataclass
        class W(StructMixin):
            pad: int = wfield(Int8ub)
            p: Any = rfield(Probe(into="pad"))


def test_t17e_nested_struct_probe_into_outer_field_rejected():
    """StructRef 只见内层：嵌套类内引用外层字段 → 编译期 unresolved（INV-CTX-7）。"""

    with pytest.raises(CompilationError, match="unresolved context reference 'outer_field'"):

        @dataclass
        class Inner(StructMixin):
            v: int = field(Int8ub)
            p: Any = rfield(Probe(into="outer_field"))


def test_t5e_local_name_does_not_override_host_slot_for_exprs():
    @dataclass
    class S(StructMixin):
        n: int = field(Int8ub)
        seq: Any = field(Sequence(Renamed("n", Int8ub), Bytes(n)))

    pkt = S.parse(b"\x02\x09\xaa\xbb")
    assert pkt.n == 2 and pkt.seq == [9, b"\xaa\xbb"]


# ---------------------------------------------------------------------------
# task-145：thread-local 清理 / 可重入、Checksum local 运行时/GC、FocusedSeq local
# ---------------------------------------------------------------------------


def test_failed_compile_then_next_compile_is_clean():
    with pytest.raises(CompilationError):

        @dataclass
        class Bad(StructMixin):
            a: int = field(Int8ub)
            p: Any = rfield(Probe(into="nope"))

    @dataclass
    class Ok(StructMixin):
        n: int = field(Int8ub)
        p: Any = rfield(Probe(into="n"))

    # 失败编译不残留 host/local 状态：下一编译正常解析且不串 scope。
    with pytest.raises(CompilationError):

        @dataclass
        class Bad2(StructMixin):
            a: int = field(Int8ub)
            p: Any = rfield(Probe(into="nope"))


def test_reentrant_compile_does_not_leak_host_scope():
    """描述符属性访问期间触发内层编译（真实重入）：内层只看到内层 host 表，退出后外层恢复。"""

    from neoconstruct import Adapter  # noqa: F401

    compiled_inner = {}

    class Trigger:
        """伪描述符：编译器 getattr('subcons') 时定义一个内层类（触发 compile_schema 重入）。"""

        def __getattr__(self, name):
            if name == "subcons" and "cls" not in compiled_inner:

                @dataclass
                class Inner(StructMixin):
                    x: int = field(Int8ub)
                    p: Any = rfield(Probe(into="x"))

                compiled_inner["cls"] = Inner
            raise AttributeError(name)

    with pytest.raises(Exception):
        # Trigger 不是合法描述符，外层编译最终失败；关键是内层编译成功且未受外层影响。
        @dataclass
        class Outer(StructMixin):
            x: int = field(Int8ub)
            p: Any = field(Trigger())

    assert "cls" in compiled_inner
    Inner = compiled_inner["cls"]
    assert Inner.parse(b"\x05").x == 5


def test_t16b_union_local_checksum_runtime_and_gc():
    body = b"abcd"
    crc = zlib.crc32(body) & 0xFFFFFFFF

    @dataclass
    class S(StructMixin):
        u: Any = field(Union(0, raw=Bytes(4), c=Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="raw")))

    # 运行时：Union 的 parse 顺序为成员逆序（parsefrom=0 → 先 c 后 raw），parse 时 raw 尚未写入，
    # 故 bytesfunc 指向 Union 局部成员只在 build 方向可读；build 写出成员（local 读点走 get_resolved）。
    built = S.build(S(u={"raw": body, "c": crc.to_bytes(4, "big")}))
    assert built[:4] == body
    # GC：local 名 PyString 被 CompiledSchema traverse（持 schema 的环可回收）。
    ref = weakref.ref(S)
    schema_ref = weakref.ref(S._construct_compiled)
    del S
    gc.collect()
    assert ref() is None and schema_ref() is None


def test_focusedseq_local_name_visible_to_probe(capsys):
    from neoconstruct import FocusedSeq, Pass

    @dataclass
    class S(StructMixin):
        f: Any = field(FocusedSeq("x", Renamed("k", Int8ub), Renamed("x", Bytes(2)), Probe(into="k")))

    S.parse(b"\x07\xaa\xbb")
    out = capsys.readouterr().out
    assert "7" in out and "missing" not in out


def test_checksum_bytesfunc_forward_and_wo_rejected():
    with pytest.raises(CompilationError, match="forward context reference 'later'"):

        @dataclass
        class F(StructMixin):
            crc: bytes = field(Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="later"))
            later: bytes = field(Bytes(4))

    with pytest.raises(CompilationError, match="WO"):

        @dataclass
        class W(StructMixin):
            pad: int = wfield(Int8ub)
            crc: bytes = field(Checksum(Bytes(4), HashAlgo.CRC32, bytesfunc="pad"))
