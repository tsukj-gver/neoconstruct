"""BL-07a：ConstructorSpec 注册表（唯一事实源 = Rust）+ 影子对账（零行为变化）。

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

# 旧分派路径的描述符类型名 → 注册表 ID（影子对账表；07d 删除）。
SHADOW_NAME_TO_ID = {
    "FormatFieldDescriptor": "primitive.format_field",  # pyclass extract 分支
    "BytesDescriptor": "primitive.bytes",  # pyclass extract 分支
    "ArrayDescriptor": "arrays.array",  # 类名 match 臂
}

# BL-07a 已声明 ID 的公开描述符类（按名排序）。
DECLARED = ["ArrayDescriptor", "BytesDescriptor", "FormatFieldDescriptor"]


def _public_descriptor_classes():
    out = []
    for name in neoconstruct.__all__:
        obj = getattr(neoconstruct, name)
        if isinstance(obj, type) and name.endswith("Descriptor"):
            out.append((name, obj))
    return sorted(out)


def test_constructor_ids_sorted_unique_and_match_registry():
    ids = C.constructor_ids()
    assert list(ids) == sorted(ids) and len(set(ids)) == len(ids)
    assert set(ids) == set(SHADOW_NAME_TO_ID.values())
    for i in ids:
        assert i.count(".") == 1 and i.split(".")[0] in {
            "primitive", "strings", "arrays", "streams", "wrappers", "lookup",
            "conditional", "adapter", "struct", "readonly",
        }


def test_bidirectional_coverage_between_python_ids_and_registry():
    classes = _public_descriptor_classes()
    with_id = {name: cls.__constructor_id__ for name, cls in classes if hasattr(cls, "__constructor_id__")}
    assert sorted(with_id) == DECLARED
    assert set(with_id.values()) == set(C.constructor_ids())
    # 无未知 ID：每个 Python 侧 ID 都能在注册表查到。
    for name, cid in with_id.items():
        assert C.spec_of(dict(classes)[name]).id == cid


def test_spec_view_schema_is_fixed_shape():
    for cid in C.constructor_ids():
        view = C.spec_of(_cls_by_id(cid))
        C.validate_view(view)
        assert view.id == cid and view.id.startswith(view.family + ".")
        assert len(view.params) >= 1
        names = [p[0] for p in view.params]
        assert len(names) == len(set(names))
        for site_id, param, _ in view.expr_sites:
            assert param in names


def _cls_by_id(cid):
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


def test_shadow_reconciliation_old_dispatch_names_match_ids():
    for type_name, cid in SHADOW_NAME_TO_ID.items():
        cls = getattr(neoconstruct, type_name)
        assert cls.__name__ == type_name
        assert cls.__constructor_id__ == cid
        assert cid in C.constructor_ids()


def test_id_is_class_level_and_factory_results_resolve():
    # 工厂返回类型与实例均能解析（MRO 类属性，不读实例）。
    desc = neoconstruct.Array(2, neoconstruct.Int8ub)
    assert C.spec_of(type(desc)).id == "arrays.array"
    assert C.spec_of(type(neoconstruct.Int8ub)).id == "primitive.format_field"
    assert C.spec_of(type(neoconstruct.Bytes(2))).id == "primitive.bytes"
    # 未迁移 / 非描述符类 → LookupError。
    with pytest.raises(LookupError):
        C.spec_of(type(neoconstruct.GreedyBytes))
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
    """BL-07a 覆盖边界（如实）：未声明 ID 的公开描述符类快照。07b/07c 迁移时必须同步更新。"""
    unmigrated = [n for n, cls in _public_descriptor_classes() if not hasattr(cls, "__constructor_id__")]
    assert len(unmigrated) == 54, unmigrated
    assert "GreedyBytesDescriptor" in unmigrated and "SwitchDescriptor" in unmigrated


# ---------------------------------------------------------------------------
# task-207：loop_slots / 缓存 / ID 继承与实例 / 占位出口
# ---------------------------------------------------------------------------


def test_loop_slots_in_view_and_only_arrays():
    for cid in C.constructor_ids():
        view = C.spec_of(_cls_by_id(cid))
        C.validate_view(view)
        assert view.loop_slots == ()  # 07a 无 RepeatUntil 条目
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
    assert C.constructor_ids() == ("arrays.array", "primitive.bytes", "primitive.format_field")
