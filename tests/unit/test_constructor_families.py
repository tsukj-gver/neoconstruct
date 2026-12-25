"""构造器族所有权、旧导出兼容与身份/序列化回归。"""

import ast
import importlib
import pickle
from pathlib import Path

import neoconstruct
import neoconstruct._adapters as _adapters
import neoconstruct._conditional as _conditional
import neoconstruct._descriptors as _descriptors
import neoconstruct._internals as _internals
import neoconstruct._mixin as _mixin
import neoconstruct._normalize as _normalize
import neoconstruct._constructors as _constructors

FAMILIES = (
    "primitive", "strings", "arrays", "streams", "wrappers",
    "lookup", "conditional", "adapter", "struct", "readonly",
)

EXPECTED_DESCRIPTOR_ALL = ('FormatFieldDescriptor',
 'BytesDescriptor',
 'GreedyBytesDescriptor',
 'Bytes',
 'Int8ub',
 'Int8ul',
 'Int8sb',
 'Int8sl',
 'Int16ub',
 'Int16ul',
 'Int16sb',
 'Int16sl',
 'Int32ub',
 'Int32ul',
 'Int32sb',
 'Int32sl',
 'Int64ub',
 'Int64ul',
 'Int64sb',
 'Int64sl',
 'GreedyBytes',
 'BytesIntegerDescriptor',
 'BytesInteger',
 'Float16b',
 'Float16l',
 'Float32b',
 'Float32l',
 'Float64b',
 'Float64l',
 'Int24ub',
 'Int24ul',
 'Int24sb',
 'Int24sl',
 'VarIntDescriptor',
 'VarInt',
 'ZigZagDescriptor',
 'ZigZag',
 'Byte',
 'Short',
 'Int',
 'Long',
 'Half',
 'Single',
 'Double',
 'BitsIntegerDescriptor',
 'BitsInteger',
 'Bit',
 'Nibble',
 'Octet',
 'BitwiseDescriptor',
 'Bitwise',
 'PaddingDescriptor',
 'Padding',
 'BytewiseDescriptor',
 'Bytewise',
 'BitsSwappedDescriptor',
 'BitsSwapped',
 'ByteSwappedDescriptor',
 'ByteSwapped',
 'ArrayDescriptor',
 'Array',
 'GreedyRangeDescriptor',
 'GreedyRange',
 'PrefixedArrayDescriptor',
 'PrefixedArray',
 'IndexDescriptor',
 'Index',
 'StopIfDescriptor',
 'StopIf',
 'RepeatUntilDescriptor',
 'RepeatUntil',
 'ElementDescriptor',
 'Element',
 'CStringDescriptor',
 'CString',
 'GreedyStringDescriptor',
 'GreedyString',
 'PaddedStringDescriptor',
 'PaddedString',
 'PascalStringDescriptor',
 'PascalString',
 'NullTerminatedDescriptor',
 'NullTerminated',
 'NullStrippedDescriptor',
 'NullStripped',
 'SubconstructDescriptor',
 'Subconstruct',
 'PeekDescriptor',
 'Peek',
 'RawCopyDescriptor',
 'RawCopy',
 'RebuildDescriptor',
 'Rebuild',
 'PassDescriptor',
 'Pass',
 'SeekDescriptor',
 'Seek',
 'PointerDescriptor',
 'Pointer',
 'PrefixedDescriptor',
 'Prefixed',
 'ConstDescriptor',
 'Const',
 'DefaultDescriptor',
 'Default',
 'CheckDescriptor',
 'Check',
 'TerminatedDescriptor',
 'Terminated',
 'ProbeDescriptor',
 'Probe',
 'AlignedDescriptor',
 'Aligned',
 'HexDescriptor',
 'Hex',
 'HexDumpDescriptor',
 'HexDump',
 'ChecksumDescriptor',
 'Checksum',
 'EnumDescriptor',
 'Enum',
 'FlagsEnumDescriptor',
 'FlagsEnum',
 'MappingDescriptor',
 'Mapping',
 'OneOfDescriptor',
 'OneOf',
 'NoneOfDescriptor',
 'NoneOf',
 'UnionDescriptor',
 'Union',
 'SequenceDescriptor',
 'Sequence',
 'Renamed',
 'ProcessXorDescriptor',
 'ProcessXor',
 'ProcessRotateLeftDescriptor',
 'ProcessRotateLeft',
 'NamedTupleDescriptor',
 'NamedTuple',
 'EnumInteger',
 'EnumIntegerString')

EXPECTED_CONDITIONAL_ALL = ('IfThenElseDescriptor',
 'IfThenElse',
 'If',
 'SwitchDescriptor',
 'Switch',
 'SelectDescriptor',
 'Select',
 'FocusedSeqDescriptor',
 'FocusedSeq',
 'Renamed')

READONLY_EXTRA = {"TellDescriptor", "Tell", "ComputedDescriptor", "Computed"}


def _family_modules():
    return {name: importlib.import_module("neoconstruct.constructors." + name)
            for name in FAMILIES}


def test_legacy_export_snapshots_are_exact():
    assert tuple(_descriptors.__all__) == EXPECTED_DESCRIPTOR_ALL
    assert tuple(_conditional.__all__) == EXPECTED_CONDITIONAL_ALL
    assert len(_descriptors.__all__) == 142
    assert len(_conditional.__all__) == 10
    assert tuple(_mixin.__all__) == (
        "StructMixin", "BitStructMixin", "field", "rfield", "wfield",
        "Tell", "Computed",
    )
    assert tuple(_adapters.__all__) == (
        "Adapter", "SymmetricAdapter", "Validator", "AdapterDescriptor",
    )
    assert _conditional.Pass is not None
    assert "Pass" not in _conditional.__all__


def test_family_exports_are_unique_and_cover_all_owners():
    modules = _family_modules()
    family_all = {name: tuple(mod.__all__) for name, mod in modules.items()}
    all_owner = {}
    for family, names in family_all.items():
        assert len(names) == len(set(names)), family
        for name in names:
            assert name not in all_owner, (name, family, all_owner.get(name))
            all_owner[name] = family
    expected = (
        (set(EXPECTED_DESCRIPTOR_ALL) - {"EnumInteger", "EnumIntegerString"})
        | (set(EXPECTED_CONDITIONAL_ALL) - {"Renamed"})
        | set(_adapters.__all__)
        | READONLY_EXTRA
    )
    assert set(all_owner) == expected
    assert all_owner["Renamed"] == "struct"
    assert all_owner["Pass"] == "wrappers"
    assert all_owner["Tell"] == "readonly"
    assert all_owner["Computed"] == "readonly"
    assert all_owner["AdapterDescriptor"] == "adapter"
    for internal in ("EnumInteger", "EnumIntegerString"):
        assert internal not in all_owner
        assert getattr(_descriptors, internal) is getattr(_internals, internal)


def test_shared_reexports_and_constructor_ids_stay_identical():
    modules = _family_modules()
    struct_mod = modules["struct"]
    wrappers_mod = modules["wrappers"]
    assert _descriptors.Renamed is struct_mod.Renamed
    assert _conditional.Renamed is struct_mod.Renamed
    assert neoconstruct.Renamed is struct_mod.Renamed
    assert _descriptors.Pass is wrappers_mod.Pass
    assert _conditional.Pass is wrappers_mod.Pass
    assert neoconstruct.Pass is wrappers_mod.Pass
    assert "Renamed" in _conditional.__all__
    assert "Renamed" not in modules["conditional"].__all__

    ids = set()
    for mod in modules.values():
        for name in mod.__all__:
            obj = getattr(mod, name)
            try:
                ids.add(_constructors.constructor_id_of(obj))
            except LookupError:
                pass
    assert ids == set(_constructors.constructor_ids())


def test_moved_definitions_keep_legacy_module_repr_and_pickle():
    modules = _family_modules()
    assert _descriptors.Bytes is modules["primitive"].Bytes
    assert _descriptors.Bytes.__module__ == "neoconstruct._descriptors"
    assert _descriptors.Renamed.__module__ == "neoconstruct._descriptors"
    assert _descriptors.ConstDescriptor.__module__ == "neoconstruct._descriptors"
    assert _descriptors.EnumDescriptor.__module__ == "neoconstruct._descriptors"
    assert _conditional.If.__module__ == "neoconstruct._conditional"
    assert _conditional.IfThenElseDescriptor.__module__ == "neoconstruct._conditional"
    assert _mixin.Tell.__module__ == "neoconstruct._mixin"
    assert _mixin.TellDescriptor.__module__ == "neoconstruct._mixin"
    assert _mixin.Computed.__module__ == "neoconstruct._mixin"
    assert _mixin.ComputedDescriptor.__module__ == "neoconstruct._mixin"
    assert _adapters.Adapter.__module__ == "neoconstruct._adapters"
    assert _adapters.AdapterDescriptor.__module__ == "neoconstruct._adapters"
    assert "neoconstruct._descriptors.Renamed" in repr(_descriptors.Renamed)
    assert repr(_descriptors.VarInt) == "VarInt()"
    assert repr(_descriptors.Renamed("x", _descriptors.Int8ub)) == (
        "'x' / FormatFieldDescriptor(\"Int8ub\")"
    )
    assert _descriptors._type_label(_descriptors.Renamed("x", _descriptors.Int8ub)) == (
        "neoconstruct._descriptors.Renamed"
    )

    for obj in (
        _descriptors.Bytes,
        _descriptors.VarIntDescriptor,
        _descriptors.Renamed,
        _descriptors.ConstDescriptor,
        _descriptors.EnumDescriptor,
        _conditional.If,
        _conditional.IfThenElseDescriptor,
        _mixin.Tell,
        _mixin.TellDescriptor,
        _mixin.Computed,
        _mixin.ComputedDescriptor,
        _adapters.Adapter,
        _adapters.AdapterDescriptor,
    ):
        assert pickle.loads(pickle.dumps(obj)) is obj
    for obj in (
        _descriptors.Renamed("x", _descriptors.Int8ub),
        _descriptors.VarIntDescriptor(),
        _descriptors.ConstDescriptor(b"x"),
    ):
        restored = pickle.loads(pickle.dumps(obj))
        assert type(restored) is type(obj)
        assert repr(restored) == repr(obj)


def test_legacy_modules_are_thin_reexport_layers():
    for path in (_descriptors.__file__, _conditional.__file__):
        tree = ast.parse(Path(path).read_text(encoding="utf-8"))
        assert not any(
            isinstance(node, (ast.ClassDef, ast.FunctionDef))
            for node in tree.body
        ), path


def test_old_descriptor_private_aliases_stay_available():
    assert _descriptors.enum_value is _normalize.enum_value
    assert _descriptors.safe_repr is _normalize.safe_repr
    assert _descriptors.to_sequence is _normalize.to_sequence
    import neoconstruct._expr as _expr
    assert _descriptors._is_expression is _expr.is_expression


def test_mixin_only_imports_readonly_family_for_legacy_reexports():
    tree = ast.parse(Path(_mixin.__file__).read_text(encoding="utf-8"))
    family_imports = [
        node for node in ast.walk(tree)
        if isinstance(node, ast.ImportFrom)
        and (node.module or "").startswith("constructors.")
    ]
    assert len(family_imports) == 1
    node = family_imports[0]
    assert node.module == "constructors.readonly"
    assert {alias.name for alias in node.names} == {
        "TellDescriptor", "Tell", "ComputedDescriptor", "Computed",
    }
