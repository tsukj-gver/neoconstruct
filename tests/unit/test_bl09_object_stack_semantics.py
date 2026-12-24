"""对象栈表达式（GetLocal）与 i64 VM 共用语义的公开回归矩阵。

同一表达式、同一输入分别经宿主字段（纯 i64 VM）与包装器局部名（对象栈，含 GetLocal）
求值：结果、错误类别与消息中的语义词必须一致。覆盖负数 floor 整除/取余、i64 边界、
移位、溢出与除零/取模零。
"""
from dataclasses import dataclass

import pytest

from neoconstruct import (
    Computed,
    ConstructError,
    Int64sb,
    Int8sb,
    Renamed,
    Sequence,
    StructMixin,
    field,
    rfield,
)

_MIN = -(2**63)
_MAX = 2**63 - 1


class _Refs:
    n: "int" = field(Int64sb)
    k: "int" = field(Int8sb)
    z: "int" = field(Int8sb)


def _data(n, k, z):
    return (
        int(n).to_bytes(8, "big", signed=True)
        + int(k).to_bytes(1, "big", signed=True)
        + int(z).to_bytes(1, "big", signed=True)
    )


def _object_schema(factory):
    @dataclass
    class Obj(StructMixin):
        s: object = field(
            Sequence(
                Renamed("n", Int64sb),
                Renamed("k", Int8sb),
                Renamed("z", Int8sb),
                Computed(factory(_Refs.n, _Refs.k, _Refs.z)),
            )
        )

    return Obj


def _vm_schema(factory):
    @dataclass
    class Vm(StructMixin):
        n: int = field(Int64sb)
        k: int = field(Int8sb)
        z: int = field(Int8sb)
        c: int = rfield(Computed(factory(n, k, z)))

    return Vm


_VALUE_CASES = [
    (lambda n, k, z: n + k, 5, 3, 0, 8),
    (lambda n, k, z: n - k, 5, 3, 0, 2),
    (lambda n, k, z: n * k, -7, 3, 0, -21),
    (lambda n, k, z: n // 2, -7, 0, 0, -4),
    (lambda n, k, z: n % 2, -7, 0, 0, 1),
    (lambda n, k, z: n // -2, 7, 0, 0, -4),
    (lambda n, k, z: n % -2, 7, 0, 0, -1),
    (lambda n, k, z: n // -2, -7, 0, 0, 3),
    (lambda n, k, z: n % -2, -7, 0, 0, -1),
    (lambda n, k, z: n % -1, _MIN, 0, 0, 0),
    (lambda n, k, z: n & k, -7, 2, 0, 0),
    (lambda n, k, z: n | k, -7, 2, 0, -5),
    (lambda n, k, z: n ^ k, -7, 2, 0, -5),
    (lambda n, k, z: n << k, 3, 2, 0, 12),
    (lambda n, k, z: n << k, -1, 63, 0, _MIN),
    (lambda n, k, z: n >> k, -8, 1, 0, -4),
    (lambda n, k, z: n >> k, 7, 1, 0, 3),
    (lambda n, k, z: -n, 5, 0, 0, -5),
    (lambda n, k, z: ~n, 5, 0, 0, -6),
    (lambda n, k, z: n == k, -7, 2, 0, 0),
    (lambda n, k, z: n > k, 2, -7, 0, 1),
]

_ERROR_CASES = [
    (lambda n, k, z: n // -1, _MIN, 0, 0, "overflow"),
    (lambda n, k, z: n + k, _MAX, 1, 0, "overflow"),
    (lambda n, k, z: n - k, _MIN, 1, 0, "overflow"),
    (lambda n, k, z: n * k, _MAX, 2, 0, "overflow"),
    (lambda n, k, z: -n, _MIN, 0, 0, "overflow"),
    (lambda n, k, z: n // z, 5, 0, 0, "division by zero"),
    (lambda n, k, z: n % z, 5, 0, 0, "modulo by zero"),
    (lambda n, k, z: n // 0, 5, 0, 0, "division by zero"),
    (lambda n, k, z: n % 0, 5, 0, 0, "modulo by zero"),
    (lambda n, k, z: n << k, 1, -1, 0, "negative shift count"),
    (lambda n, k, z: n >> k, 1, -1, 0, "negative shift count"),
    (lambda n, k, z: n << k, 1, 63, 0, "overflow"),
    (lambda n, k, z: n << k, 1, 64, 0, "overflow"),
    (lambda n, k, z: n >> k, 1, 64, 0, "overflow"),
]


@pytest.mark.parametrize("factory,n,k,z,expected", _VALUE_CASES)
def test_object_stack_arithmetic_matches_vm_values(factory, n, k, z, expected):
    data = _data(n, k, z)
    assert _object_schema(factory).parse(data).s[-1] == expected
    assert _vm_schema(factory).parse(data).c == expected


@pytest.mark.parametrize("factory,n,k,z,keyword", _ERROR_CASES)
def test_object_stack_arithmetic_matches_vm_errors(factory, n, k, z, keyword):
    data = _data(n, k, z)
    with pytest.raises(ConstructError) as obj_exc:
        _object_schema(factory).parse(data)
    with pytest.raises(ConstructError) as vm_exc:
        _vm_schema(factory).parse(data)
    assert type(obj_exc.value) is type(vm_exc.value)
    assert keyword in str(obj_exc.value)
    assert keyword in str(vm_exc.value)
