"""表达式类型的归属、兼容别名与序列化身份回归。"""

import operator
import pickle

import pytest

import neoconstruct._conditional as _conditional
import neoconstruct._descriptors as _descriptors
import neoconstruct._expr as _expr
import neoconstruct._mixin as _mixin
from neoconstruct.constructors import _params
from neoconstruct import Int8ub


def test_expr_types_have_single_identity_with_mixin_aliases():
    assert _mixin._ExprMixin is _expr._ExprMixin
    assert _mixin._FieldDescriptor is _expr._FieldDescriptor
    assert _mixin._ExprRef is _expr._ExprRef
    assert _mixin._MISSING is _expr._MISSING
    assert _conditional._FieldDescriptor is _expr._FieldDescriptor
    assert _conditional._ExprRef is _expr._ExprRef
    assert _descriptors._is_expression is _expr.is_expression


def test_is_expression_uses_real_type_identity():
    desc = _expr._FieldDescriptor(Int8ub)
    expr = desc + 1
    assert isinstance(desc, _expr._ExprMixin)
    assert isinstance(expr, _expr._ExprRef)
    assert _expr.is_expression(desc)
    assert _expr.is_expression(expr)
    assert not _expr.is_expression(Int8ub)
    assert not _expr.is_expression(type("_ExprMixin", (), {})())


def test_expr_types_keep_legacy_module_qualname_and_repr():
    assert _expr._ExprMixin.__module__ == "neoconstruct._mixin"
    assert _expr._FieldDescriptor.__module__ == "neoconstruct._mixin"
    assert _expr._ExprRef.__module__ == "neoconstruct._mixin"
    assert _expr._ExprMixin.__qualname__ == "_ExprMixin"
    assert _expr._FieldDescriptor.__qualname__ == "_FieldDescriptor"
    assert _expr._ExprRef.__qualname__ == "_ExprRef"
    desc = _expr._FieldDescriptor(Int8ub)
    assert repr(desc) == "_FieldDescriptor(name=None, mode='rw', subcon=FormatFieldDescriptor(\"Int8ub\"))"
    assert repr(desc + 1) == "_ExprRef(op='add')"


@pytest.mark.parametrize("protocol", [2, pickle.HIGHEST_PROTOCOL])
def test_expr_types_pickle_roundtrip_through_legacy_alias(protocol):
    desc = _expr._FieldDescriptor(Int8ub)
    expr = _expr._ExprRef(operator.add, desc, 1)
    restored_desc = pickle.loads(pickle.dumps(desc, protocol=protocol))
    restored_expr = pickle.loads(pickle.dumps(expr, protocol=protocol))
    assert type(restored_desc) is _mixin._FieldDescriptor
    assert type(restored_expr) is _mixin._ExprRef
    assert repr(restored_desc) == repr(desc)
    assert repr(restored_expr) == repr(expr)
    assert restored_expr.lhs.__class__ is _expr._FieldDescriptor


def test_type_label_still_reports_legacy_module():
    desc = _expr._FieldDescriptor(Int8ub)
    assert _descriptors._type_label(desc) == "neoconstruct._mixin._FieldDescriptor"
    assert _descriptors._brief(desc).startswith("_FieldDescriptor(")


def test_descriptors_keep_legacy_param_helper_aliases():
    names = (
        "_is_expression",
        "_type_label",
        "_brief",
        "_reject",
        "_int_param",
        "_opt_int_param",
        "_bytes_param",
        "_callable_param",
        "_lookup_key",
        "_frozenset_param",
    )
    for name in names:
        assert getattr(_descriptors, name) is getattr(_params, name), name


def test_descriptor_expression_detection_accepts_expr_nodes():
    desc = _expr._FieldDescriptor(Int8ub)
    assert _descriptors._is_expression(desc)
    assert not _descriptors._is_expression(object())
    assert _descriptors.Bytes(desc).length is desc
