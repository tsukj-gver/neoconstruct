"""导出门禁（BL-06c / AR-22）：``__all__`` 是文档化的唯一公开面。

维护流程：新增 / 删除 / 重命名导出时，必须同时更新
1. ``python/neoconstruct/__init__.py`` 的 ``__all__``；
2. 本文件 ``EXPECTED`` 快照（显式排序列表）；
3. ``docs/api/README.md`` 导出表与 ``docs/api/compatibility.md``。
三处一致才算完成；本测试同进程纯读取，不修改 ``sys.modules``。
"""

import neoconstruct

# 显式排序列表（当前 195 项）。任何差异都是公共 API 变更，需要走上面的流程。
EXPECTED = [
    "Adapter",
    "AdapterDescriptor",
    "Aligned",
    "AlignedDescriptor",
    "AlignedStruct",
    "Array",
    "ArrayDescriptor",
    "Bit",
    "BitStructMixin",
    "BitsInteger",
    "BitsIntegerDescriptor",
    "BitsSwapped",
    "BitsSwappedDescriptor",
    "Bitwise",
    "BitwiseDescriptor",
    "Byte",
    "ByteSwapped",
    "ByteSwappedDescriptor",
    "Bytes",
    "BytesDescriptor",
    "BytesInteger",
    "BytesIntegerDescriptor",
    "Bytewise",
    "BytewiseDescriptor",
    "CString",
    "CStringDescriptor",
    "CancelParsing",
    "Check",
    "CheckDescriptor",
    "CheckError",
    "Checksum",
    "ChecksumDescriptor",
    "ChecksumError",
    "CompilationError",
    "CompiledSchema",
    "Computed",
    "Const",
    "ConstDescriptor",
    "ConstError",
    "ConstructError",
    "ContextView",
    "Default",
    "DefaultDescriptor",
    "Double",
    "Element",
    "ElementDescriptor",
    "Enum",
    "EnumDescriptor",
    "ExplicitError",
    "FieldLengthError",
    "FieldValueMissingError",
    "FlagsEnum",
    "FlagsEnumDescriptor",
    "Float16b",
    "Float16l",
    "Float32b",
    "Float32l",
    "Float64b",
    "Float64l",
    "FocusedSeq",
    "FocusedSeqDescriptor",
    "FormatFieldDescriptor",
    "FormatFieldError",
    "GenericConstructError",
    "GreedyBytes",
    "GreedyBytesDescriptor",
    "GreedyRange",
    "GreedyRangeDescriptor",
    "GreedyString",
    "GreedyStringDescriptor",
    "Half",
    "HashAlgo",
    "Hex",
    "HexDescriptor",
    "HexDump",
    "HexDumpDescriptor",
    "If",
    "IfThenElse",
    "IfThenElseDescriptor",
    "Index",
    "IndexDescriptor",
    "IndexFieldError",
    "Int",
    "Int16sb",
    "Int16sl",
    "Int16ub",
    "Int16ul",
    "Int24sb",
    "Int24sl",
    "Int24ub",
    "Int24ul",
    "Int32sb",
    "Int32sl",
    "Int32ub",
    "Int32ul",
    "Int64sb",
    "Int64sl",
    "Int64ub",
    "Int64ul",
    "Int8sb",
    "Int8sl",
    "Int8ub",
    "Int8ul",
    "IntegerError",
    "Long",
    "Mapping",
    "MappingDescriptor",
    "MappingError",
    "NamedTuple",
    "NamedTupleDescriptor",
    "NamedTupleError",
    "Nibble",
    "NoneOf",
    "NoneOfDescriptor",
    "NullStripped",
    "NullStrippedDescriptor",
    "NullTerminated",
    "NullTerminatedDescriptor",
    "Octet",
    "OneOf",
    "OneOfDescriptor",
    "PaddedString",
    "PaddedStringDescriptor",
    "Padding",
    "PaddingDescriptor",
    "PaddingError",
    "PascalString",
    "PascalStringDescriptor",
    "Pass",
    "PassDescriptor",
    "Peek",
    "PeekDescriptor",
    "Pointer",
    "PointerDescriptor",
    "Prefixed",
    "PrefixedArray",
    "PrefixedArrayDescriptor",
    "PrefixedDescriptor",
    "Probe",
    "ProbeDescriptor",
    "ProcessRotateLeft",
    "ProcessRotateLeftDescriptor",
    "ProcessXor",
    "ProcessXorDescriptor",
    "RangeError",
    "RawCopy",
    "RawCopyDescriptor",
    "Rebuild",
    "RebuildDescriptor",
    "Renamed",
    "RepeatError",
    "RepeatUntil",
    "RepeatUntilDescriptor",
    "RotationError",
    "Seek",
    "SeekDescriptor",
    "Select",
    "SelectDescriptor",
    "SelectError",
    "Sequence",
    "SequenceDescriptor",
    "Short",
    "Single",
    "SizeofError",
    "StopFieldError",
    "StopIf",
    "StopIfDescriptor",
    "StreamError",
    "StringEncoded",
    "StringError",
    "StructMixin",
    "Subconstruct",
    "SubconstructDescriptor",
    "Switch",
    "SwitchDescriptor",
    "SymmetricAdapter",
    "Tell",
    "Terminated",
    "TerminatedDescriptor",
    "TerminatedError",
    "Timestamp",
    "TimestampError",
    "Union",
    "UnionDescriptor",
    "UnionError",
    "UnresolvedReferenceError",
    "ValidationError",
    "Validator",
    "VarInt",
    "VarIntDescriptor",
    "ZigZag",
    "ZigZagDescriptor",
    "field",
    "rfield",
    "wfield",
]


def test_all_is_unique():
    assert len(neoconstruct.__all__) == len(set(neoconstruct.__all__))


def test_every_exported_name_resolves():
    missing = [n for n in neoconstruct.__all__ if not hasattr(neoconstruct, n)]
    assert not missing, missing


# 显式 allowlist：允许出现在包命名空间、但不属于 ``__all__`` 的公共名。
# - ``lib``：parity 子包 ``neoconstruct.lib``（Hex/HexDump 显示类，Rust 按名导入
#   ``neoconstruct.lib.hex``；55a75ef），首次 Hex 导入后作为模块属性出现，不是 API 导出。
# - ``constructors``：构造器族包骨架；import 其 ``_params`` 时 Python 会挂载该子包，
#   它不是顶层 ``__all__`` 导出。
# 任何其它公共名（含未来新增的公共模块）都必须失败：新增导出请走文件头的维护流程。
ALLOWED_PUBLIC_SUBPACKAGES = {"lib", "constructors"}


def _public_names():
    return {n for n in dir(neoconstruct) if not n.startswith("_")}


def test_dir_public_names_equal_all():
    public = _public_names()
    extra = public - set(neoconstruct.__all__)
    # 额外名字只能是 allowlist 中的子包，且它们必须是 module（防止同名非模块属性借道泄漏）。
    assert extra <= ALLOWED_PUBLIC_SUBPACKAGES, (
        "undeclared public names: " + repr(sorted(extra - ALLOWED_PUBLIC_SUBPACKAGES))
    )
    import types

    for name in extra:
        assert isinstance(getattr(neoconstruct, name), types.ModuleType), name
    missing = set(neoconstruct.__all__) - public
    assert not missing, "missing public names: " + repr(sorted(missing))


def test_allowlist_entries_are_known_subpackages_only():
    """自检：allowlist 只含已知子包（compat/lib 与 constructors），均不在 __all__。"""
    import types

    assert ALLOWED_PUBLIC_SUBPACKAGES == {"lib", "constructors"}
    assert "lib" not in neoconstruct.__all__
    assert "constructors" not in neoconstruct.__all__
    # 若 lib 已被导入（Hex 用例先跑时），它必须是 module；未导入时也不得到处出现非模块同名属性。
    lib = getattr(neoconstruct, "lib", None)
    assert lib is None or isinstance(lib, types.ModuleType)
    constructors = getattr(neoconstruct, "constructors", None)
    assert constructors is None or isinstance(constructors, types.ModuleType)


def test_all_matches_expected_snapshot():
    assert sorted(neoconstruct.__all__) == EXPECTED
    assert len(EXPECTED) == 195
