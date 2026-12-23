"""BL-02 GC 生命周期回归：动态 StructMixin 类 / 计划强引用环可回收。

旧实现：``CompiledSchema.cls``、``StructNode.cls``、``StructRefNode.cls`` 以及
``StructRefNode`` 曾在 Rust 侧强持用户类 / 对端计划（现为弱类引用 + `Weak<Node>` 根缓存），与 Python 类的
``_construct_compiled`` 组成 GC 不可见强环；没有外部引用的动态类经多次
``gc.collect()`` 仍存活（AlignedStruct 批量生成、含 Adapter 的类同样泄漏）。

修复分两层：
1) 计划节点不直接强持用户类（弱类引用），嵌套 schema 只做弱缓存；嵌套类活性由
   外层类的 Python 描述符（``_cached_descriptors``）保持；
2) 计划仍合法拥有任意 Python 对象强引用（``Const`` 值、Switch key、Enum/OneOf
   映射、Adapter bound method、init_defaults 等），这些对象可间接回指用户类。
   ``CompiledSchema`` 实现完整 ``__traverse__``（``Node::visit_py`` 穷尽节点树 +
   ``init_defaults``），让 CPython GC 看见这类环并回收。

因此：
- 仍有实例/引用时，类与计划不会提前死，parse/build 正常；
- 丢弃所有外部引用并多次 ``gc.collect()`` 后，类弱引用失效（可回收）。
"""

import gc
import weakref
from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Adapter,
    AlignedStruct,
    Const,
    IfThenElse,
    Int8ub,
    Int16ub,
    Pass,
    StructMixin,
    UnresolvedReferenceError,
    field,
)


def _gc_collect():
    """反复回收，覆盖多轮 GC 才能断开的环。"""
    for _ in range(3):
        gc.collect()


# ---------------------------------------------------------------------------
# (a) 普通动态 StructMixin 类
# ---------------------------------------------------------------------------


def _make_dynamic_struct():
    @dataclass
    class Packet(StructMixin):
        x: int = field(Int8ub)

    assert Packet.parse(b"\x05").x == 5
    return Packet, weakref.ref(Packet), weakref.ref(Packet._construct_compiled)


def test_dynamic_struct_class_collected_after_external_refs_dropped():
    Packet, ref, schema_ref = _make_dynamic_struct()
    _gc_collect()
    assert ref() is not None  # 仍有类引用：不提前死
    assert schema_ref() is not None  # 类强持 _construct_compiled 计划
    assert gc.is_tracked(schema_ref()), "CompiledSchema must be registered with CPython GC"

    del Packet
    _gc_collect()
    assert ref() is None, "dynamic StructMixin class leaked (GC-invisible strong cycle)"
    assert schema_ref() is None, "CompiledSchema plan leaked after its class was collected"


def test_dynamic_class_alive_while_instance_referenced_then_collected():
    Packet, ref, schema_ref = _make_dynamic_struct()
    inst = Packet.parse(b"\x07")

    # 删除类名，仅保留实例：实例持有其类 → 类/计划必须仍可用
    del Packet
    _gc_collect()
    assert ref() is not None, "class collected while an instance is still referenced"
    assert inst.build() == b"\x07"
    assert type(inst).parse(b"\x08").x == 8

    del inst
    _gc_collect()
    assert ref() is None, "class leaked after last instance was dropped"
    assert schema_ref() is None, "CompiledSchema plan leaked after instance drop"


# ---------------------------------------------------------------------------
# (b) 自引用 / 互引用 StructRef 类
# ---------------------------------------------------------------------------


def _recompile_fields(cls, fields):
    """用真实编译路径重新编译 cls（公开语法无法表达前向/自引用；测试脚手架）。

    先创建带占位 child=Pass 的 @dataclass 类，再把 child 替换为指向自身/对方的
    ``IfThenElse(..., StructRef, Pass)`` 并调用真实 ``_compile_schema_for_class``。
    不 monkeypatch 任何缓存/解析逻辑，生成的是真正的 StructRefNode 计划。
    """
    for name, desc in fields:
        setattr(cls, name, desc)
    from neoconstruct._mixin import _compile_schema_for_class

    _compile_schema_for_class(cls)


def _make_self_referential():
    @dataclass
    class Node(StructMixin):
        v: int = field(Int8ub)
        child: Any = field(Pass)

    descs = dict(Node._cached_descriptors)
    v_desc = descs["v"]
    _recompile_fields(
        Node,
        [
            ("v", v_desc),
            ("child", field(IfThenElse(v_desc != 0, Node, Pass))),
        ],
    )
    return Node, weakref.ref(Node), weakref.ref(Node._construct_compiled)


def test_self_referential_structref_class_collected():
    Node, ref, schema_ref = _make_self_referential()
    data = b"\x01\x02\x00"
    parsed = Node.parse(data)
    assert parsed.v == 1
    assert parsed.child.v == 2
    assert parsed.child.child.v == 0
    assert parsed.child.child.child is None
    assert parsed.build() == data

    _gc_collect()
    assert ref() is not None
    assert schema_ref() is not None

    del Node
    _gc_collect()
    # 实例仍保活类；自引用 StructRef 仍能解析（类弱引用活着）
    assert ref() is not None, "self-referential class collected while instance referenced"
    assert parsed.build() == data

    del parsed
    _gc_collect()
    assert ref() is None, "self-referential StructRef class leaked after instance drop"
    assert schema_ref() is None, "self-referential plan leaked"


def _make_mutual_referential():
    # 先创建两个占位类（child=Pass），再分别把 child 指向对方并走真实编译路径。
    @dataclass
    class A(StructMixin):
        tag: int = field(Int8ub)
        child: Any = field(Pass)

    @dataclass
    class B(StructMixin):
        tag: int = field(Int8ub)
        child: Any = field(Pass)

    descs_a = dict(A._cached_descriptors)
    descs_b = dict(B._cached_descriptors)
    tag_a, tag_b = descs_a["tag"], descs_b["tag"]

    _recompile_fields(
        A,
        [
            ("tag", tag_a),
            ("child", field(IfThenElse(tag_a != 0, B, Pass))),
        ],
    )
    _recompile_fields(
        B,
        [
            ("tag", tag_b),
            ("child", field(IfThenElse(tag_b != 0, A, Pass))),
        ],
    )
    return A, B, weakref.ref(A), weakref.ref(B)


def test_mutually_referential_structref_classes_collected():
    A, B, aref, bref = _make_mutual_referential()
    data = b"\x01\x00"
    parsed = A.parse(data)
    assert parsed.tag == 1
    assert parsed.child.tag == 0
    assert parsed.child.child is None
    assert parsed.build() == data

    _gc_collect()
    assert aref() is not None and bref() is not None

    del A, B
    _gc_collect()
    # 实例链保活 A/B；互引用 StructRef 运行正常
    assert aref() is not None, "mutual A collected while instance referenced"
    assert bref() is not None, "mutual B collected while A instance referenced"
    assert parsed.build() == data

    del parsed
    _gc_collect()
    assert aref() is None, "mutually-referential class A leaked"
    assert bref() is None, "mutually-referential class B leaked"


# ---------------------------------------------------------------------------
# (c) AlignedStruct 批量生成
# ---------------------------------------------------------------------------

_ALIGNED_BYTES = b"\x01\x00\x00\x00\x00\x02\x00\x00"  # a=1 (+3 pad), b=2 (+2 pad)


def test_aligned_struct_generated_classes_collected_batch():
    refs = []
    for _ in range(25):
        cls = AlignedStruct(4, a=Int8ub, b=Int16ub)
        parsed = cls.parse(_ALIGNED_BYTES)
        assert parsed.a == 1 and parsed.b == 2
        assert parsed.build() == _ALIGNED_BYTES
        refs.append(weakref.ref(cls))
        del cls, parsed

    _gc_collect()
    alive = sum(1 for ref in refs if ref() is not None)
    assert alive == 0, f"{alive}/{len(refs)} AlignedStruct-generated classes leaked"


def test_aligned_struct_class_alive_with_instance_then_collected():
    cls = AlignedStruct(4, a=Int8ub, b=Int16ub)
    ref = weakref.ref(cls)
    inst = cls.parse(_ALIGNED_BYTES)

    del cls
    _gc_collect()
    assert ref() is not None, "AlignedStruct class collected while instance referenced"
    assert inst.build() == _ALIGNED_BYTES

    del inst
    _gc_collect()
    assert ref() is None, "AlignedStruct class leaked after instance drop"


# ---------------------------------------------------------------------------
# (d) 含 Adapter 的类（Adapter 实例由计划持有，也应随类/计划一起释放）
# ---------------------------------------------------------------------------


class _NoopAdapter(Adapter):
    def _decode(self, obj, context, path):
        return obj

    def _encode(self, obj, context, path):
        return obj


def _make_adapter_struct():
    adapter = _NoopAdapter(Int8ub)
    adapter_ref = weakref.ref(adapter)

    @dataclass
    class Packet(StructMixin):
        x: Any = field(adapter)

    del adapter
    assert Packet.parse(b"\x05").x == 5
    return Packet, weakref.ref(Packet), adapter_ref


def test_adapter_struct_class_and_adapter_instance_collected():
    Packet, cls_ref, adapter_ref = _make_adapter_struct()
    inst = Packet.parse(b"\x07")

    _gc_collect()
    assert cls_ref() is not None and adapter_ref() is not None

    del Packet
    _gc_collect()
    assert cls_ref() is not None, "Adapter-containing class collected while instance referenced"
    assert adapter_ref() is not None, "Adapter instance collected while class still alive"
    assert inst.build() == b"\x07"

    del inst
    _gc_collect()
    assert cls_ref() is None, "Adapter-containing StructMixin class leaked"
    assert adapter_ref() is None, "Adapter instance leaked with the class plan"


# ---------------------------------------------------------------------------
# (e) 任意 Python 对象回指环（R2 评审 must-fix）：依赖 CompiledSchema.__traverse__
# ---------------------------------------------------------------------------


class _PassThroughAdapter(Adapter):
    """Adapter 实例持有 subcon（这里是用户类 B）；bound method 又持 Adapter 实例。"""

    def _decode(self, obj, context, path):
        return obj

    def _encode(self, obj, context, path):
        return obj


def _make_adapter_bound_method_cycle():
    """A.b = PassThrough(B)（Adapter 持 subcon=B），B.a = IfThenElse(..., A, Pass)。

    强引用路径：A 类 → ``_construct_compiled`` schemaA → AdapterCallbackNode.decode
    bound method → Adapter 实例 → ``subcon`` = B 类 → B 的 ``_construct_compiled`` /
    ``_cached_descriptors`` → A 类。只有 schemaA 的 ``__traverse__`` 访问 decode/
    encode bound method，GC 才能看到这条回指环并回收。
    """

    @dataclass
    class A(StructMixin):
        b: Any = field(Pass)

    @dataclass
    class B(StructMixin):
        tag: int = field(Int8ub)
        a: Any = field(Pass)

    descs_b = dict(B._cached_descriptors)
    _recompile_fields(
        B,
        [
            ("tag", descs_b["tag"]),
            ("a", field(IfThenElse(descs_b["tag"] != 0, A, Pass))),
        ],
    )

    adapter = _PassThroughAdapter(B)
    adapter_ref = weakref.ref(adapter)
    _recompile_fields(A, [("b", field(adapter))])
    del adapter  # 只剩 A 的描述符/计划持有的 bound method 强持它
    schema_refs = (
        weakref.ref(A._construct_compiled),
        weakref.ref(B._construct_compiled),
    )
    return A, B, weakref.ref(A), weakref.ref(B), adapter_ref, schema_refs


def test_adapter_bound_method_backreference_cycle_collected_by_gc():
    A, B, a_ref, b_ref, adapter_ref, (a_schema_ref, b_schema_ref) = (
        _make_adapter_bound_method_cycle()
    )
    data = b"\x00"
    parsed = A.parse(data)
    assert parsed.b.tag == 0
    assert parsed.b.a is None
    assert parsed.build() == data

    _gc_collect()
    assert a_ref() is not None and b_ref() is not None
    assert adapter_ref() is not None
    assert a_schema_ref() is not None and b_schema_ref() is not None

    del A, B
    _gc_collect()
    # A 实例仍保活 A 类 → 描述符 → adapter → B；全部不得提前死。
    assert a_ref() is not None and b_ref() is not None
    assert adapter_ref() is not None
    assert a_schema_ref() is not None and b_schema_ref() is not None
    assert parsed.build() == data

    del parsed
    _gc_collect()
    assert a_ref() is None, "A leaked via Adapter bound method back-reference"
    assert b_ref() is None, "B leaked via Adapter bound method back-reference"
    assert adapter_ref() is None, "Adapter instance leaked via bound method cycle"
    assert a_schema_ref() is None, "A CompiledSchema leaked via bound method cycle"
    assert b_schema_ref() is None, "B CompiledSchema leaked via bound method cycle"


def _make_const_self_class():
    """Packet 的字段 Const((Packet,), Int8ub)：ConstNode.value 元组强持自身类。"""

    @dataclass
    class Packet(StructMixin):
        x: int = field(Int8ub)
        tag: Any = field(Pass)

    descs = dict(Packet._cached_descriptors)
    _recompile_fields(
        Packet,
        [
            ("x", descs["x"]),
            ("tag", field(Const((Packet,), Int8ub))),
        ],
    )
    return Packet, weakref.ref(Packet), weakref.ref(Packet._construct_compiled)


def test_const_value_holding_own_class_cycle_collected_by_gc():
    """Const 值既被 ConstNode.value 拥有，也进入 init_defaults（Value 变体）——两处都需被 traverse。"""
    Packet, packet_ref, schema_ref = _make_const_self_class()
    _gc_collect()
    assert packet_ref() is not None and schema_ref() is not None

    del Packet
    _gc_collect()
    assert packet_ref() is None, "Const value holding its own class leaked the class"
    assert schema_ref() is None, "CompiledSchema leaked through Const self-reference cycle"


# ---------------------------------------------------------------------------
# (f) 仅持 schema（类已回收）时的结构化错误路径（R2 评审缺口）
# ---------------------------------------------------------------------------


def test_parse_raw_with_only_schema_after_class_collected_raises_unresolved_error():
    @dataclass
    class Packet(StructMixin):
        x: int = field(Int8ub)

    schema = Packet._construct_compiled
    class_ref = weakref.ref(Packet)
    del Packet
    _gc_collect()
    assert class_ref() is None, "class should be collected when only schema is held"

    with pytest.raises(UnresolvedReferenceError) as exc_info:
        schema._parse_raw(b"\x01")
    message = str(exc_info.value)
    assert "Packet" in message
    assert "no longer alive" in message or "unresolved" in message.lower()


def _make_outer_inner():
    @dataclass
    class Inner(StructMixin):
        x: int = field(Int8ub)

    @dataclass
    class Outer(StructMixin):
        y: int = field(Int8ub)
        inner: Any = field(Pass)

    descs = dict(Outer._cached_descriptors)
    _recompile_fields(
        Outer,
        [
            ("y", descs["y"]),
            ("inner", field(Inner)),
        ],
    )
    return Inner, Outer, weakref.ref(Inner), weakref.ref(Outer)


def test_nested_structref_dead_target_raises_unresolved_error_during_parse():
    Inner, Outer, inner_ref, outer_ref = _make_outer_inner()
    data = b"\x01\x02"
    parsed = Outer.parse(data)
    assert parsed.y == 1
    assert parsed.inner.x == 2
    assert parsed.build() == data

    # 测试脚手架：生产路径外层类经 _cached_descriptors 强持 Inner；这里手动断开
    # 该 Python 侧引用，使 Inner 只被计划的 WeakClass 弱引用，以覆盖 StructRefNode
    # 的 dead-weak-class 错误分支。
    del parsed
    Outer._cached_descriptors = []
    del Inner
    _gc_collect()
    assert inner_ref() is None, "Inner should be collectable once no Python edge keeps it"
    assert outer_ref() is not None, "Outer class must stay alive for this error-path test"

    with pytest.raises(UnresolvedReferenceError) as exc_info:
        Outer.parse(data)
    message = str(exc_info.value)
    assert "Inner" in message
    assert "no longer alive" in message or "unresolved" in message.lower()
    # schema 直入口（_parse_raw）走同一 StructRefNode 错误分支。
    with pytest.raises(UnresolvedReferenceError):
        Outer._construct_compiled._parse_raw(data)

    # 类/计划未被清空或损坏，仍持有外部引用。
    assert outer_ref() is not None
    assert Outer._construct_compiled is not None
