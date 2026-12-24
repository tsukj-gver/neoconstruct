"""`_init_defaults` 的 required / optional / value 标签与 dataclass 配置回归。"""
import dataclasses

import pytest

from neoconstruct import (
    Bytes,
    Computed,
    Const,
    Default,
    Int8ub,
    Probe,
    StructMixin,
    field,
)
from neoconstruct._mixin import (
    _apply_dataclass_field_config,
    _collect_field_descriptors,
)


def test_init_default_labels_cover_required_optional_value():
    @dataclasses.dataclass
    class S(StructMixin):
        req: int = field(Int8ub)
        opt: object = field(Probe())
        val: int = field(Const(7, Int8ub))

    assert S._construct_compiled._init_defaults() == [
        ("required", None),
        ("optional", None),
        ("value", 7),
    ]
    fields = {f.name: f for f in dataclasses.fields(S)}
    assert fields["req"].kw_only is False
    assert fields["req"].default is dataclasses.MISSING
    assert fields["opt"].kw_only is True
    assert fields["opt"].default is None
    assert fields["val"].kw_only is True
    assert fields["val"].default == 7
    assert S(req=1).val == 7


def test_expression_derived_instance_is_optional():
    @dataclasses.dataclass
    class E(StructMixin):
        n: int = field(Int8ub)
        b: bytes = field(Bytes(n))

    assert E._construct_compiled._init_defaults() == [
        ("required", None),
        ("optional", None),
    ]
    fields = {f.name: f for f in dataclasses.fields(E)}
    assert fields["n"].kw_only is False
    assert fields["b"].kw_only is True
    assert fields["b"].default is None


def test_constant_folded_value_kinds_produce_value_tag():
    @dataclasses.dataclass
    class C(StructMixin):
        c: int = field(Computed(42))
        d: int = field(Default(Int8ub, 5))

    assert C._construct_compiled._init_defaults() == [
        ("value", 42),
        ("value", 5),
    ]
    assert C().c == 42 and C().d == 5


def test_apply_dataclass_field_config_fallback_is_optional():
    class Owner:
        x: int = field(Int8ub)

    descriptors = _collect_field_descriptors(Owner)
    _apply_dataclass_field_config(Owner, descriptors, schema=None)
    configured = Owner.x
    assert isinstance(configured, dataclasses.Field)
    assert configured.kw_only is True
    assert configured.default is None


def test_unknown_init_default_tag_raises():
    class FakeSchema:
        def _init_defaults(self):
            return [("bogus", None)]

    class Owner:
        x: int = field(Int8ub)

    descriptors = _collect_field_descriptors(Owner)
    with pytest.raises(ValueError, match="InitDefault"):
        _apply_dataclass_field_config(Owner, descriptors, schema=FakeSchema())
