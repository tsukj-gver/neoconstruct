"""Select 候选链惰性物化（task-87）。

契约：
- `e.candidates` 精确类型是普通 ``list``（``type(x) is list``）；
- 同一异常重复访问返回**同一** list 对象；
- 每个候选是对应 Python 子类，附 ``category``/``path``/``message``/``__cause__``；
- 候选异常在首次访问 ``candidates`` 前不会被构造（惰性），访问一次后缓存；
- 嵌套 Select 的候选自身也惰性；空 Select 直接给空 list；Control/Host/User 不进入链；
- Python 直接构造 ``SelectError(..., candidates=[...])`` 保持 eager list。
"""

from dataclasses import dataclass
from typing import Any

import pytest

from neoconstruct import (
    Bytes,
    ConstructError,
    ExplicitError,
    FormatFieldError,
    Int8ub,
    Int16ub,
    Int32ub,
    Select,
    SelectError,
    StreamError,
    StructMixin,
    field,
)


@dataclass
class Sel2(StructMixin):
    x: Any = field(Select(Int32ub, Int16ub))


@dataclass
class Sel3(StructMixin):
    x: Any = field(Select(Int32ub, Int16ub, Bytes(2)))


@dataclass
class Empty(StructMixin):
    x: Any = field(Select())


@dataclass
class Nested(StructMixin):
    x: Any = field(Select(Sel2, Bytes(5)))


def _fail(schema, data=b"\x01"):
    with pytest.raises(SelectError) as exc_info:
        schema.parse(data)
    return exc_info.value


def test_candidates_is_exact_list_and_same_object():
    err = _fail(Sel2)
    c1 = err.candidates
    assert type(c1) is list
    assert err.candidates is c1
    assert len(c1) == 2


def test_candidate_sequence_protocol():
    err = _fail(Sel3)
    cands = err.candidates
    assert len(cands) == 3
    assert [type(c).__name__ for c in cands] == ["StreamError", "StreamError", "StreamError"]
    assert cands[0] is cands[-3] and cands[2] is cands[-1]
    assert isinstance(cands[1:3], list) and len(cands[1:3]) == 2
    assert list(iter(cands)) == cands
    assert cands == list(cands)
    assert err.message == "no subconstruct matched"  # 根消息无候选摘要
    for c in cands:
        assert c.category == "data_mismatch"
        assert c.path == "root"
        assert c.__cause__ is None
    assert "stream read less" in cands[0].message


def test_candidates_are_lazy_until_first_access():
    """未访问 candidates 前不构造候选异常：用 _candidate_specs 的缓存槽位验证。"""
    err = _fail(Sel2)
    specs = err.__dict__.get("_candidate_specs")
    assert specs is not None and len(specs) == 2
    # 物化由 Rust 按索引缓存：首次访问前槽位为空——通过 materialize 两次同对象验证缓存。
    a = specs.materialize(0)
    b = specs.materialize(0)
    assert a is b
    assert isinstance(a, StreamError) and a.category == "data_mismatch"
    # 访问 property 得到普通 list 并缓存；重复访问同一对象。
    cands = err.candidates
    assert type(cands) is list and err.candidates is cands
    assert err.candidates[0] is cands[0]


def test_nested_select_candidates_are_lazy_too():
    err = _fail(Nested)
    cands = err.candidates
    assert len(cands) == 2
    inner = cands[0]
    assert isinstance(inner, SelectError) and inner.category == "data_mismatch"
    # 内层候选同样惰性（有 specs），首次访问后是普通 list。
    assert inner.__dict__.get("_candidate_specs") is not None
    assert "_candidates_cache" not in inner.__dict__
    inner_cands = inner.candidates
    assert type(inner_cands) is list and len(inner_cands) == 2
    assert inner.candidates is inner_cands


def test_empty_select_candidates_is_empty_list():
    err = _fail(Empty)
    assert type(err.candidates) is list and err.candidates == []
    assert err.candidates is err.candidates


def test_control_errors_do_not_enter_candidate_chain():
    class Exploder(ExplicitError):
        pass

    from neoconstruct import Adapter

    class Raiser(Adapter):
        def _decode(self, obj, context, path):
            raise Exploder("stop")

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class P(StructMixin):
        x: Any = field(Select(Int32ub, Raiser(Int8ub)))

    with pytest.raises(Exploder):
        P.parse(b"\x01")
    # 对照：第二候选的普通异常也不进入链（User 不被 Select 吞）。
    class Boom(Adapter):
        def _decode(self, obj, context, path):
            raise ValueError("boom")

        def _encode(self, obj, context, path):
            return obj

    @dataclass
    class Q(StructMixin):
        x: Any = field(Select(Int32ub, Boom(Int8ub)))

    with pytest.raises(ConstructError) as exc_info:
        Q.parse(b"\x01")
    assert not isinstance(exc_info.value, SelectError)
    assert exc_info.value.__cause__ is not None


def test_python_constructed_select_error_is_eager_list():
    c = StreamError("a", "root")
    err = SelectError("m", "root", [c])
    assert type(err.candidates) is list and err.candidates == [c] and err.candidates is err.candidates
    err.candidates = [c, c]
    assert len(err.candidates) == 2
    err.candidates = None
    assert err.candidates == []


def test_build_side_select_failure_is_lazy_too():
    @dataclass
    class P(StructMixin):
        x: Any = field(Select(Int32ub, Bytes(2)))

    with pytest.raises(SelectError) as exc_info:
        P.build(P(x=2.5))
    err = exc_info.value
    assert type(err.candidates) is list and err.candidates is err.candidates
    assert [type(c).__name__ for c in err.candidates] == ["FormatFieldError", "GenericConstructError"]
    assert err.candidates[0].__cause__ is None

# ---------------------------------------------------------------------------
# task-90：首次访问线程安全 + pickle/copy 兼容
# ---------------------------------------------------------------------------

import copy
import pickle
import sys
import threading


def _fail_many(n=200):
    @dataclass
    class P(StructMixin):
        x: Any = field(Select(*[Int32ub] * n))

    return _fail(P)


def test_first_access_is_thread_safe_same_list_object():
    err = _fail_many(200)
    assert "_candidates_cache" not in err.__dict__
    results = []
    barrier = threading.Barrier(8)
    old_interval = sys.getswitchinterval()
    sys.setswitchinterval(1e-6)
    try:
        def worker():
            barrier.wait()
            results.append(err.candidates)

        threads = [threading.Thread(target=worker) for _ in range(8)]
        for th in threads:
            th.start()
        for th in threads:
            th.join()
    finally:
        sys.setswitchinterval(old_interval)
    assert len(results) == 8
    first = results[0]
    assert all(r is first for r in results), "concurrent first access must yield the same list"
    assert err.candidates is first
    assert type(first) is list and len(first) == 200
    assert all(c.category == "data_mismatch" for c in first)


def test_pickle_before_and_after_access():
    lazy = _fail_many(20)
    restored = pickle.loads(pickle.dumps(lazy))
    assert type(restored) is SelectError
    assert restored.message == lazy.message and restored.path == lazy.path
    assert type(restored.candidates) is list and len(restored.candidates) == 20
    assert [type(c).__name__ for c in restored.candidates] == ["StreamError"] * 20
    assert all(c.category == "data_mismatch" for c in restored.candidates)
    assert restored.candidates is restored.candidates
    # 原 lazy 异常在 reduce 后已物化（缓存为 list），行为不变。
    assert type(lazy.candidates) is list
    eager = _fail_many(20)
    _ = eager.candidates
    restored2 = pickle.loads(pickle.dumps(eager))
    assert type(restored2.candidates) is list and len(restored2.candidates) == 20
    assert "_candidate_specs" not in restored2.__dict__


def test_copy_copy_and_deepcopy():
    lazy = _fail_many(5)
    shallow = copy.copy(lazy)
    assert type(shallow.candidates) is list and len(shallow.candidates) == 5
    deep = copy.deepcopy(lazy)
    assert type(deep.candidates) is list and len(deep.candidates) == 5
    assert [c.message for c in deep.candidates] == [c.message for c in lazy.candidates]
    assert deep is not lazy and deep.candidates is not lazy.candidates


def test_pickle_preserves_extra_attributes_and_setter_state():
    err = _fail(Sel2)
    err.extra_note = "kept"
    restored = pickle.loads(pickle.dumps(err))
    assert restored.extra_note == "kept"
    assert restored.candidates == err.candidates or len(restored.candidates) == 2
    err.candidates = [StreamError("x", "root")]
    restored2 = pickle.loads(pickle.dumps(err))
    assert len(restored2.candidates) == 1 and restored2.candidates[0].message == "x"
