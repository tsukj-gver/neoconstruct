# 层/职责：L1 用户 API 门面 —— 公开导入与 `__all__`（195 项；导出门禁见 tests/unit/test_public_exports.py）；解析/构建方法本体在 `_mixin.py`。
"""neoconstruct: 高性能二进制解析/构建库（Python 包层）。

本包是 ``neoconstruct`` 的用户可见入口，提供声明式二进制结构定义 API。

用户 API 总览::

    from dataclasses import dataclass
    from neoconstruct import StructMixin, field, Int8ub, GreedyBytes

    @dataclass
    class MyMsg(StructMixin):
        address: int = field(Int8ub)
        data: bytes = field(GreedyBytes)

    # build：从实例构造字节
    msg = MyMsg(address=1, data=b'\\x00\\x01')
    built = msg.build()

    # parse：从字节构造实例
    parsed = MyMsg.parse(built)
"""

from ._errors import (
    CancelParsing,
    CheckError,
    ChecksumError,
    CompilationError,
    ConstError,
    ConstructError,
    ExplicitError,
    FieldLengthError,
    FieldValueMissingError,
    FormatFieldError,
    GenericConstructError,
    IndexFieldError,
    IntegerError,
    MappingError,
    NamedTupleError,
    PaddingError,
    RangeError,
    RepeatError,
    RotationError,
    SelectError,
    SizeofError,
    StopFieldError,
    StreamError,
    StringError,
    StringEncoded,
    TerminatedError,
    TimestampError,
    UnionError,
    UnresolvedReferenceError,
    ValidationError,
)

# ---------------------------------------------------------------------------
# Rust 扩展导入（唯一的 fail-fast 点；BL-06c / DEC-08）
# ---------------------------------------------------------------------------


def _import_native():
    """导入 Rust 内核扩展 ``neoconstruct._neoconstruct_core``，缺失时给出可操作的诊断。

    必须在 ``_mixin``/``_descriptors`` 之前调用（它们依赖扩展）。按完整模块名
    ``importlib.import_module`` 导入：真实缺扩展时解释器抛
    ``ModuleNotFoundError(name="neoconstruct._neoconstruct_core")``；只对这种情况改写为带
    wheel / ``maturin develop --release`` / Python 版本 / 平台提示的 ``ImportError``
    （``from e``）。其它 ``ModuleNotFoundError``（扩展内部缺模块）与普通 ``ImportError``
    （如异常类初始化失败）原样传播，不伪装成“未安装”。
    """
    import importlib as _importlib  # 函数内导入：不泄漏公共名
    import platform as _platform

    _MODULE = __name__ + "._neoconstruct_core"
    try:
        return _importlib.import_module(_MODULE)
    except ModuleNotFoundError as e:
        if e.name != _MODULE:
            raise
        raise ImportError(
            "neoconstruct requires its native extension '{module}', which is not installed "
            "for Python {py} ({impl}) on {plat}.\n"
            "Fix: install a matching wheel, or build in place from the repository root with "
            "'pip install maturin && maturin develop --release'.\n"
            "Original error: {err}".format(
                module=_MODULE,
                py=_platform.python_version(),
                impl=_platform.python_implementation(),
                plat=_platform.platform(),
                err=e,
            ),
            name=_MODULE,
        ) from e


_native = _import_native()

#: BL-04a：Adapter ``context`` 的只读快照类型（= ``types.MappingProxyType``；核心模块导出同名别名）。
ContextView = _native._ContextView

# 版本号与 Rust 内核（Cargo.toml [package] version，经
# env!("CARGO_PKG_VERSION") 编译进扩展）同源，避免双处硬编码漂移。
__version__ = _native.__version__

from ._mixin import StructMixin, BitStructMixin, field, rfield, wfield, Tell, Computed

# 导入类型描述符单例与类，供用户通过 ``from neoconstruct import Int8ub`` 使用。
from ._descriptors import (
    Bytes,
    BytesDescriptor,
    FormatFieldDescriptor,
    GreedyBytes,
    GreedyBytesDescriptor,
    Int8sb,
    Int8sl,
    Int8ub,
    Int8ul,
    Int16sb,
    Int16sl,
    Int16ub,
    Int16ul,
    Int32sb,
    Int32sl,
    Int32ub,
    Int32ul,
    Int64sb,
    Int64sl,
    Int64ub,
    Int64ul,
    # bit 域描述符
    Bit,
    BitsInteger,
    BitsIntegerDescriptor,
    Nibble,
    Octet,
    # Bitwise
    Bitwise,
    BitwiseDescriptor,
    # Padding / Bytewise / BitsSwapped / ByteSwapped
    Padding,
    PaddingDescriptor,
    Bytewise,
    BytewiseDescriptor,
    BitsSwapped,
    BitsSwappedDescriptor,
    ByteSwapped,
    ByteSwappedDescriptor,
    # Array / GreedyRange / PrefixedArray
    Array,
    ArrayDescriptor,
    GreedyRange,
    GreedyRangeDescriptor,
    PrefixedArray,
    PrefixedArrayDescriptor,
    # Index / StopIf / RepeatUntil
    Index,
    IndexDescriptor,
    StopIf,
    StopIfDescriptor,
    RepeatUntil,
    RepeatUntilDescriptor,
    # Element
    Element,
    ElementDescriptor,
    # Primitives 补充与别名
    BytesInteger,
    BytesIntegerDescriptor,
    Float16b,
    Float16l,
    Float32b,
    Float32l,
    Float64b,
    Float64l,
    Int24ub,
    Int24ul,
    Int24sb,
    Int24sl,
    VarInt,
    VarIntDescriptor,
    ZigZag,
    ZigZagDescriptor,
    Byte,
    Short,
    Int,
    Long,
    Half,
    Single,
    Double,
    # Strings
    CString,
    CStringDescriptor,
    GreedyString,
    GreedyStringDescriptor,
    PaddedString,
    PaddedStringDescriptor,
    PascalString,
    PascalStringDescriptor,
    NullTerminated,
    NullTerminatedDescriptor,
    NullStripped,
    NullStrippedDescriptor,
    # 内置 Adapter
    Subconstruct,
    SubconstructDescriptor,
    Peek,
    PeekDescriptor,
    RawCopy,
    RawCopyDescriptor,
    Rebuild,
    RebuildDescriptor,
    Pass,
    PassDescriptor,
    # Streams (Seek / Pointer / Prefixed)
    Seek,
    SeekDescriptor,
    Pointer,
    PointerDescriptor,
    Prefixed,
    PrefixedDescriptor,
    # Const / Default / Check
    Const,
    ConstDescriptor,
    Default,
    DefaultDescriptor,
    Check,
    CheckDescriptor,
    # Terminated / Probe
    Terminated,
    TerminatedDescriptor,
    Probe,
    ProbeDescriptor,
    # Aligned
    Aligned,
    AlignedDescriptor,
    # Hex / HexDump
    Hex,
    HexDescriptor,
    HexDump,
    HexDumpDescriptor,
    # Checksum
    Checksum,
    ChecksumDescriptor,
    # Enum / FlagsEnum / Mapping / OneOf / NoneOf / Union / Sequence
    # / ProcessXor / ProcessRotateLeft / NamedTuple
    Enum,
    EnumDescriptor,
    FlagsEnum,
    FlagsEnumDescriptor,
    Mapping,
    MappingDescriptor,
    OneOf,
    OneOfDescriptor,
    NoneOf,
    NoneOfDescriptor,
    Union,
    UnionDescriptor,
    Sequence,
    SequenceDescriptor,
    ProcessXor,
    ProcessXorDescriptor,
    ProcessRotateLeft,
    ProcessRotateLeftDescriptor,
    NamedTuple,
    NamedTupleDescriptor,
)

# AlignedStruct / Timestamp 宏。
from ._macros import AlignedStruct, Timestamp

# HashAlgo Python enum。
from ._hashalgo import HashAlgo

# 用户面 Adapter 基类。
from ._adapters import Adapter, AdapterDescriptor, SymmetricAdapter, Validator

# Conditional 构造器（If / IfThenElse / Switch / Select / FocusedSeq）。
from ._conditional import (
    If,
    IfThenElse,
    IfThenElseDescriptor,
    Switch,
    SwitchDescriptor,
    Select,
    SelectDescriptor,
    FocusedSeq,
    FocusedSeqDescriptor,
    Renamed,
)

# CompiledSchema 编译产物类型（用户通常不直接使用，但导出供类型注解与调试）。
from ._neoconstruct_core import CompiledSchema

__all__ = [
    "ContextView",
    # 核心 API
    "StructMixin",
    "BitStructMixin",
    "field",
    "rfield",
    "wfield",
    # RO 节点描述符
    "Tell",
    "Computed",
    # 类型描述符
    "Bytes",
    "GreedyBytes",
    "Int8ub",
    "Int8ul",
    "Int8sb",
    "Int8sl",
    "Int16ub",
    "Int16ul",
    "Int16sb",
    "Int16sl",
    "Int32ub",
    "Int32ul",
    "Int32sb",
    "Int32sl",
    "Int64ub",
    "Int64ul",
    "Int64sb",
    "Int64sl",
    "FormatFieldDescriptor",
    "BytesDescriptor",
    "GreedyBytesDescriptor",
    # bit 域描述符
    "Bit",
    "Nibble",
    "Octet",
    "BitsInteger",
    "BitsIntegerDescriptor",
    # Bitwise
    "Bitwise",
    "BitwiseDescriptor",
    # Padding / Bytewise / BitsSwapped / ByteSwapped
    "Padding",
    "PaddingDescriptor",
    "Bytewise",
    "BytewiseDescriptor",
    "BitsSwapped",
    "BitsSwappedDescriptor",
    "ByteSwapped",
    "ByteSwappedDescriptor",
    # Array / GreedyRange / PrefixedArray
    "Array",
    "ArrayDescriptor",
    "GreedyRange",
    "GreedyRangeDescriptor",
    "PrefixedArray",
    "PrefixedArrayDescriptor",
    # Index / StopIf / RepeatUntil
    "Index",
    "IndexDescriptor",
    "StopIf",
    "StopIfDescriptor",
    "RepeatUntil",
    "RepeatUntilDescriptor",
    # Element
    "Element",
    "ElementDescriptor",
    # Primitives 补充与别名
    "BytesInteger",
    "BytesIntegerDescriptor",
    "Float16b",
    "Float16l",
    "Float32b",
    "Float32l",
    "Float64b",
    "Float64l",
    "Int24ub",
    "Int24ul",
    "Int24sb",
    "Int24sl",
    "VarInt",
    "VarIntDescriptor",
    "ZigZag",
    "ZigZagDescriptor",
    "Byte",
    "Short",
    "Int",
    "Long",
    "Half",
    "Single",
    "Double",
    # Strings
    "CString",
    "CStringDescriptor",
    "GreedyString",
    "GreedyStringDescriptor",
    "PaddedString",
    "PaddedStringDescriptor",
    "PascalString",
    "PascalStringDescriptor",
    "NullTerminated",
    "NullTerminatedDescriptor",
    "NullStripped",
    "NullStrippedDescriptor",
    # 内置 Adapter
    "Subconstruct",
    "SubconstructDescriptor",
    "Peek",
    "PeekDescriptor",
    "RawCopy",
    "RawCopyDescriptor",
    "Rebuild",
    "RebuildDescriptor",
    "Pass",
    "PassDescriptor",
    # Streams
    "Seek",
    "SeekDescriptor",
    "Pointer",
    "PointerDescriptor",
    "Prefixed",
    "PrefixedDescriptor",
    # Const / Default / Check
    "Const",
    "ConstDescriptor",
    "Default",
    "DefaultDescriptor",
    "Check",
    "CheckDescriptor",
    # Terminated / Probe
    "Terminated",
    "TerminatedDescriptor",
    "Probe",
    "ProbeDescriptor",
    # Aligned / AlignedStruct
    "Aligned",
    "AlignedDescriptor",
    "AlignedStruct",
    "Timestamp",
    # Hex / HexDump
    "Hex",
    "HexDescriptor",
    "HexDump",
    "HexDumpDescriptor",
    # Checksum / HashAlgo
    "Checksum",
    "ChecksumDescriptor",
    "HashAlgo",
    # Enum / FlagsEnum / Mapping / OneOf / NoneOf / Union / Sequence
    # / ProcessXor / ProcessRotateLeft / NamedTuple
    "Enum",
    "EnumDescriptor",
    "FlagsEnum",
    "FlagsEnumDescriptor",
    "Mapping",
    "MappingDescriptor",
    "OneOf",
    "OneOfDescriptor",
    "NoneOf",
    "NoneOfDescriptor",
    "Union",
    "UnionDescriptor",
    "Sequence",
    "SequenceDescriptor",
    "ProcessXor",
    "ProcessXorDescriptor",
    "ProcessRotateLeft",
    "ProcessRotateLeftDescriptor",
    "NamedTuple",
    "NamedTupleDescriptor",
    # 用户面 Adapter 基类
    "Adapter",
    "AdapterDescriptor",
    "SymmetricAdapter",
    "Validator",
    # Conditional 构造器
    "If",
    "IfThenElse",
    "IfThenElseDescriptor",
    "Switch",
    "SwitchDescriptor",
    "Select",
    "SelectDescriptor",
    "FocusedSeq",
    "FocusedSeqDescriptor",
    "Renamed",
    # 编译产物
    "CompiledSchema",
    # 异常
    "ConstructError",
    "StreamError",
    "FormatFieldError",
    "FieldLengthError",
    "SizeofError",
    "CompilationError",
    "UnresolvedReferenceError",
    "GenericConstructError",
    "FieldValueMissingError",
    "IntegerError",
    "PaddingError",
    "RangeError",
    "RepeatError",
    "StopFieldError",
    "IndexFieldError",
    "StringError",
    "ExplicitError",
    "SelectError",
    "StringEncoded",
    "ConstError",
    "CheckError",
    "ChecksumError",
    "TerminatedError",
    "CancelParsing",
    "MappingError",
    "ValidationError",
    "UnionError",
    "RotationError",
    "NamedTupleError",
    "TimestampError",
]
