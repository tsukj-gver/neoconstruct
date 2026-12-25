# 层/职责：L3 描述符族——primitive。
"""构造器族 ``primitive`` 的公开描述符/工厂定义。"""

from .._neoconstruct_core import (
    BytesDescriptor,
    BytesIntegerDescriptor,
    Float16b,
    Float16l,
    Float32b,
    Float32l,
    Float64b,
    Float64l,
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
    Int24sb,
    Int24sl,
    Int24ub,
    Int24ul,
    Int32sb,
    Int32sl,
    Int32ub,
    Int32ul,
    Int64sb,
    Int64sl,
    Int64ub,
    Int64ul,
)
from ._params import _int_param


__all__ = [
    "FormatFieldDescriptor",
    "BytesDescriptor",
    "GreedyBytesDescriptor",
    "Bytes",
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
    "GreedyBytes",
    "BytesIntegerDescriptor",
    "BytesInteger",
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
    "VarIntDescriptor",
    "VarInt",
    "ZigZagDescriptor",
    "ZigZag",
    "Byte",
    "Short",
    "Int",
    "Long",
    "Half",
    "Single",
    "Double",
    "BitsIntegerDescriptor",
    "BitsInteger",
    "Bit",
    "Nibble",
    "Octet",
]

# 整数/浮点语义别名（与历史模块同一对象）。
Byte = Int8ub
Short = Int16ub
Int = Int32ub
Long = Int64ub
Half = Float16b
Single = Float32b
Double = Float64b

def Bytes(length):
    """创建 ``Bytes(length)`` 描述符（``BytesDescriptor`` 实例）。

    :param length: 读取的字节数：精确 int、int-like（``__index__``，如
        ``IntEnum`` / numpy 标量）或字段表达式（``FieldRef`` / ``ExprRef``）。
        int-like 值在构造器内经 ``operator.index`` 归一化；类型不支持抛
        ``TypeError``；``__index__`` 自身抛出的异常原样传播。
    :return: ``BytesDescriptor`` 实例。
    """
    return BytesDescriptor(_int_param(length, "length", "Bytes"))

def BytesInteger(length, signed=False, swapped=False):
    """创建 ``BytesInteger(length, signed=False, swapped=False)`` 描述符。

    :param length: 字节长度（归一化规则同 :func:`Bytes`）。
    :param signed: 是否有符号（二补码）。
    :param swapped: 是否小端。
    :return: ``BytesIntegerDescriptor`` 实例。
    """
    return BytesIntegerDescriptor(
        _int_param(length, "length", "BytesInteger"), signed, swapped
    )

class VarIntDescriptor:
    """``VarInt()`` 描述符。

    LEB128 无符号变长整数。对应 Python construct 的 ``VarInt``
    （core.py L1601-L1647）。

    编码规则：每字节低 7 位是有效数据，最高位 MSB=1 表示后续还有字节，
    MSB=0 表示终止。小整数（0-127）仅需 1 字节。

    限制：

    - 仅支持非负整数（build 负数返回 ``IntegerError``，与 Python 一致）
    - sizeof 永远返回 ``SizeofError``（变长，无法预知）

    ``_expr_params`` 协议返回空 dict：VarInt 无表达式参数。
    """

    __slots__ = ()
    #: 构造器 ID：Rust 注册表 primitive.varint 的派生视图；分派只按此 ID。。
    __constructor_id__ = "primitive.varint"

    # 类级别常量：VarInt 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "VarInt()"

VarInt = VarIntDescriptor()

class ZigZagDescriptor:
    """``ZigZag()`` 描述符。

    有符号变长整数。对应 Python construct 的 ``ZigZag``
    （core.py L1651-L1686）。

    ZigZag 将有符号整数映射为无符号整数后再用 LEB128 编码：
    0 → 0, -1 → 1, 1 → 2, -2 → 3, 2 → 4, ...

    sizeof 永远返回 ``SizeofError``（变长）。

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ()
    #: 构造器 ID：Rust 注册表 primitive.zigzag 的派生视图；分派只按此 ID。。
    __constructor_id__ = "primitive.zigzag"

    # 类级别常量：ZigZag 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "ZigZag()"

ZigZag = ZigZagDescriptor()

class BitsIntegerDescriptor:
    """``BitsInteger(length, signed=False, swapped=False)`` 描述符。

    bit 级整数描述符，对应 Python construct 的 ``BitsInteger``。
    必须在 Bitwise（或 BitStruct）域内使用。

    仅支持常量 length（int）。表达式 length（``FieldRef``/``ExprRef``）
    在 Rust 编译管线（``compile_schema``）返回 ``CompilationError``。

    ``_expr_params`` 协议返回 ``{"length": <value>}``（仅当 length 是 FieldRef/ExprRef
    时被 _extract_and_compile_exprs 编译，常量 int 跳过编译）。

    :param length: bit 宽度（正整数，<=64）。
    :param signed: 是否有符号（二补码），默认 False。
    :param swapped: 是否做字节序反序（要求 length 是 8 的倍数），默认 False。
    """

    __slots__ = ("length", "signed", "swapped")
    #: 构造器 ID：Rust 注册表 primitive.bits_integer 的派生视图；分派只按此 ID。。
    __constructor_id__ = "primitive.bits_integer"

    def __init__(self, length, signed=False, swapped=False):
        """初始化 BitsInteger 描述符。

        :param length: bit 宽度。
        :param signed: 是否有符号。
        :param swapped: 是否做字节序反序。
        """
        self.length = _int_param(length, "length", "BitsInteger")
        self.signed = signed
        self.swapped = swapped

    @property
    def _expr_params(self):
        """表达式参数协议。

        返回 ``{"length": self.length}``。当 length 是 int 时，
        ``_extract_and_compile_exprs`` 跳过编译（保留在描述符中供 Rust 侧读取）。
        当 length 是 ``_FieldDescriptor``/``_ExprRef`` 时，编译为 ExprOp 列表。
        """
        return {"length": self.length}

    def __repr__(self):
        return "BitsInteger(length={!r}, signed={!r}, swapped={!r})".format(
            self.length, self.signed, self.swapped
        )

def BitsInteger(length, signed=False, swapped=False):
    """创建一个 BitsInteger 描述符。

    使用方式（在 Bitwise 域内）::

        # BitStruct 字段
        @dataclass
        class Header(BitStructMixin):
            flag: int = field(Bit())
            value: int = field(BitsInteger(10))
            reserved: int = field(BitsInteger(8, swapped=True))

    :param length: bit 宽度（正整数，<=64）。
    :param signed: 是否有符号（二补码），默认 False。
    :param swapped: 是否做字节序反序（要求 length 是 8 倍数），默认 False。
    :return: ``BitsIntegerDescriptor`` 实例。
    """
    return BitsIntegerDescriptor(length, signed, swapped)

def Bit():
    """1-bit 整数描述符（等价于 ``BitsInteger(1)``）。

    对应 Python construct 的 ``Bit``。必须在 Bitwise/BitStruct 域内使用。

    :return: ``BitsIntegerDescriptor(1, False, False)``。
    """
    return BitsIntegerDescriptor(1, False, False)

def Nibble():
    """4-bit 整数描述符（等价于 ``BitsInteger(4)``）。

    对应 Python construct 的 ``Nibble``。必须在 Bitwise/BitStruct 域内使用。

    :return: ``BitsIntegerDescriptor(4, False, False)``。
    """
    return BitsIntegerDescriptor(4, False, False)

def Octet():
    """8-bit 整数描述符（等价于 ``BitsInteger(8)``）。

    对应 Python construct 的 ``Octet``。必须在 Bitwise/BitStruct 域内使用。

    :return: ``BitsIntegerDescriptor(8, False, False)``。
    """
    return BitsIntegerDescriptor(8, False, False)


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
Bytes.__module__ = "neoconstruct._descriptors"
BytesInteger.__module__ = "neoconstruct._descriptors"
VarIntDescriptor.__module__ = "neoconstruct._descriptors"
ZigZagDescriptor.__module__ = "neoconstruct._descriptors"
BitsIntegerDescriptor.__module__ = "neoconstruct._descriptors"
BitsInteger.__module__ = "neoconstruct._descriptors"
Bit.__module__ = "neoconstruct._descriptors"
Nibble.__module__ = "neoconstruct._descriptors"
Octet.__module__ = "neoconstruct._descriptors"
