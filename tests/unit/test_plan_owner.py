"""Owner/resolver Python-facing smoke and write-point checks."""

import gc
import weakref
from dataclasses import dataclass

import pytest

import neoconstruct
from neoconstruct import _neoconstruct_core as core


@dataclass
class _OwnerA(neoconstruct.StructMixin):
    x: int = neoconstruct.field(neoconstruct.Int8ub)


@dataclass
class _OwnerB(neoconstruct.StructMixin):
    y: int = neoconstruct.field(neoconstruct.Int8ub)


def test_new_owner_weakref_instances_and_internal_resolver_entrypoints():
    gc.collect()
    before = [o for o in gc.get_objects() if type(o) is core.CompiledSchema]
    @dataclass
    class _One(neoconstruct.StructMixin):
        x: int = neoconstruct.field(neoconstruct.Int8ub)

    @dataclass
    class _Two(neoconstruct.StructMixin):
        y: int = neoconstruct.field(neoconstruct.Int8ub)

    after = [o for o in gc.get_objects() if type(o) is core.CompiledSchema]
    assert len(after) - len(before) == 2
    assert weakref.ref(_One._construct_compiled)() is _One._construct_compiled
    assert weakref.ref(_Two._construct_compiled)() is _Two._construct_compiled
    assert _One._construct_compiled is not _Two._construct_compiled
    assert core.publish_schema is not None
    assert core.unpublish_schema is not None
    assert core._prune_resolver() >= 0
    assert "publish_schema" not in neoconstruct.__all__
    assert "unpublish_schema" not in neoconstruct.__all__


def test_publish_foreign_handle_is_type_error_and_unpublish_clears_handle():
    schema = _OwnerA._construct_compiled
    with pytest.raises(TypeError, match="does not belong to class"):
        core.publish_schema(_OwnerB, schema)
    core.publish_schema(_OwnerA, schema)
    core.unpublish_schema(_OwnerA)
    assert _OwnerA._construct_compiled is None
    # The repository write point is unpublish; direct setattr is not supported.
    # Restore the class attribute for the rest of this process.
    type.__setattr__(_OwnerA, "_construct_compiled", schema)
    core.publish_schema(_OwnerA, schema)


def test_struct_ref_node_source_has_no_once_lock_cache():
    from pathlib import Path

    source = (
        Path(__file__).resolve().parents[2]
        / "src"
        / "nodes"
        / "struct_ref.rs"
    ).read_text(encoding="utf-8")
    assert "OnceLock" not in source
    assert "root_cache" not in source


def test_set_compiled_helper_writes_directly_without_metaclass_setattr():
    from neoconstruct import _mixin

    sentinel = object()

    class Meta(type):
        def __setattr__(cls, name, value):
            raise AssertionError("metaclass __setattr__ must not be called")

    class Host(metaclass=Meta):
        pass

    _mixin._set_compiled(Host, sentinel)
    assert Host.__dict__["_construct_compiled"] is sentinel
