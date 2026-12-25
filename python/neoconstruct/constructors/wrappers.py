# 层/职责：L3 描述符族——wrappers。
"""构造器族 ``wrappers`` 的公开描述符/工厂定义。"""

from .._normalize import Mismatch, to_bytes
from ._params import (
    _bytes_param,
    _int_param,
    _is_expression,
)


__all__ = [
    "BitwiseDescriptor",
    "Bitwise",
    "PaddingDescriptor",
    "Padding",
    "BytewiseDescriptor",
    "Bytewise",
    "BitsSwappedDescriptor",
    "BitsSwapped",
    "ByteSwappedDescriptor",
    "ByteSwapped",
    "SubconstructDescriptor",
    "Subconstruct",
    "PeekDescriptor",
    "Peek",
    "RawCopyDescriptor",
    "RawCopy",
    "RebuildDescriptor",
    "Rebuild",
    "PassDescriptor",
    "Pass",
    "AlignedDescriptor",
    "Aligned",
    "HexDescriptor",
    "Hex",
    "HexDumpDescriptor",
    "HexDump",
    "ProcessXorDescriptor",
    "ProcessXor",
    "ProcessRotateLeftDescriptor",
    "ProcessRotateLeft",
]

class BitwiseDescriptor:
    """``Bitwise(subcon)`` 描述符。

    bit 域包装器：将字节流转为 bit 流，内部 subcon 在 bit 域内编译与执行。
    对应 Python construct 的 ``Bitwise``。

    ``_expr_params`` 协议返回空 dict：Bitwise 无表达式参数（subcon 由递归处理）。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.bitwise 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.bitwise"

    def __init__(self, subcon):
        """初始化 Bitwise 描述符。

        :param subcon: 被包裹的子构造器（通常是 ``Struct`` 的描述符、``BitsInteger``、
                        或其他 bit 友好的描述符）。
        """
        self.subcon = subcon

    # 类级别常量：Bitwise 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "Bitwise({!r})".format(self.subcon)

def Bitwise(subcon):
    """创建一个 Bitwise 描述符。

    bit 域包装器：将字节流转为 bit 流。对应 Python construct 的 ``Bitwise``。

    使用方式（在普通 Struct 中嵌入 bit 域）::

        @dataclass
        class Header(StructMixin):
            magic: int = field(Int32ub)
            bits: int = field(Bitwise(BitsInteger(8)))  # 1 字节 = 8 bit

    注意：``BitStruct`` 用户通常使用 ``BitStructMixin`` 而非显式 ``Bitwise``。
    ``BitStruct(...)`` 等价于 ``Bitwise(Struct(...))``。

    :param subcon: 被包裹的子构造器。
    :return: ``BitwiseDescriptor`` 实例。
    """
    return BitwiseDescriptor(subcon)

class PaddingDescriptor:
    """``Padding(length, pattern=b"\\x00")`` 描述符。

    单位由编译期 ``bitwise`` 上下文决定：

    - 字节域（普通 Struct 内）：``PaddingNode``，length 单位为字节，pattern 任意 0-255。
    - bit 域（Bitwise/BitStruct 内）：``BitPaddingNode``，length 单位为 bit，
      pattern 严格 ``0x00`` 或 ``0x01``（其他值返回 ``PaddingError``）。

    仅支持常量 length（int）。表达式 length 在 Rust 编译管线
    返回 ``CompilationError``。

    :param length: 填充长度（bit 或字节，由上下文决定）。
    :param pattern: 填充模式。字节域：1 字节 bytes（取首字节）；bit 域：仅 0x00 或 0x01。
    """

    __slots__ = ("length", "pattern")
    #: 构造器 ID：Rust 注册表 wrappers.padding 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.padding"

    def __init__(self, length, pattern=b"\x00"):
        """初始化 Padding 描述符。

        :param length: 填充长度。
        :param pattern: 填充模式（默认 ``b"\\x00"``）。Python construct 接受 bytes，
                        这里取首字节作为 int pattern。
        """
        self.length = _int_param(length, "length", "Padding")
        # pattern 在 Python construct 中是 bytes；这里取首字节作为 int 保留。
        # bytes-like（含 __bytes__/buffer）→ bytes 后取首字节；其它
        # （int / int-like）→ to_int 精确 int。Rust 侧只读取精确 int。
        try:
            data = to_bytes(pattern)
        except Mismatch:
            self.pattern = _int_param(pattern, "pattern", "Padding")
        else:
            self.pattern = data[0] if len(data) > 0 else 0

    @property
    def _expr_params(self):
        """表达式参数协议。

        返回 ``{"length": self.length}``。当 length 是 int 时跳过编译；
        是 FieldRef/ExprRef 时编译为 ExprOp 列表。
        """
        if isinstance(self.length, int):
            return {}
        return {"length": self.length}

    def __repr__(self):
        return "Padding(length={!r}, pattern={!r})".format(self.length, self.pattern)

def Padding(length, pattern=b"\x00"):
    """创建一个 Padding 描述符。

    填充指定长度的字节或 bit（由所在上下文决定）。

    使用方式（字节域）::

        @dataclass
        class Header(StructMixin):
            magic: int = field(Int32ub)
            reserved: int = rfield(Padding(4))  # 4 字节填充

    使用方式（bit 域）::

        @dataclass
        class Bits(BitStructMixin):
            flag: int = field(Bit())               # 1 bit
            reserved: int = rfield(Padding(7))      # 7 bit 填充

    :param length: 填充长度（bit 或字节）。
    :param pattern: 填充模式。bit 域仅接受 ``b"\\x00"`` 或 ``b"\\x01"``。
    :return: ``PaddingDescriptor`` 实例。
    """
    return PaddingDescriptor(length, pattern)

class BytewiseDescriptor:
    """``Bytewise(subcon)`` 描述符。

    bit→byte 适配器：在 bit 域（Bitwise/BitStruct 内）为内部 subcon 重建字节流。
    必须在 Bitwise 域内使用。

    ``_expr_params`` 协议返回空 dict：Bytewise 无表达式参数（subcon 由递归处理）。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.bytewise 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.bytewise"

    def __init__(self, subcon):
        """初始化 Bytewise 描述符。

        :param subcon: 字节级子构造器（通常是 ``Int16ub``、``Bytes(N)``、Struct 等）。
        """
        self.subcon = subcon

    _expr_params = {}

    def __repr__(self):
        return "Bytewise({!r})".format(self.subcon)

def Bytewise(subcon):
    """创建一个 Bytewise 描述符。

    在 bit 域内重建字节流，使内部 subcon 在字节级操作。对应 Python construct 的 ``Bytewise``。

    使用方式（在 BitStruct 中嵌入整字节字段）::

        @dataclass
        class Header(BitStructMixin):
            flag: int = field(Nibble())           # 4 bit
            value: int = field(Bytewise(Int32ub)) # 4 字节（对齐快路径）
            tail: int = field(Nibble())           # 4 bit

    :param subcon: 字节级子构造器。
    :return: ``BytewiseDescriptor`` 实例。
    """
    return BytewiseDescriptor(subcon)

class BitsSwappedDescriptor:
    """``BitsSwapped(subcon)`` 描述符。

    字节内 bit 序翻转：每字节的 8 个 bit 反序（0xF0 → 0x0F）。
    对应 Python construct 的 ``BitsSwapped``（基于 ``swapbitsinbytes`` 变换）。

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.bits_swapped 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.bits_swapped"

    def __init__(self, subcon):
        """初始化 BitsSwapped 描述符。

        :param subcon: 被包裹的子构造器（必须定长，已知限制）。
        """
        self.subcon = subcon

    _expr_params = {}

    def __repr__(self):
        return "BitsSwapped({!r})".format(self.subcon)

def BitsSwapped(subcon):
    """创建一个 BitsSwapped 描述符。

    对每字节的 bit 序进行翻转。对应 Python construct 的 ``BitsSwapped``。

    使用方式::

        d = BitsSwapped(Bitwise(Bytes(8)))
        d.parse(b"\\x01")  # bit 反序后解析

    注意：``TransformNode`` 要求定长 subcon（已知限制）。

    :param subcon: 被包裹的子构造器。
    :return: ``BitsSwappedDescriptor`` 实例。
    """
    return BitsSwappedDescriptor(subcon)

class ByteSwappedDescriptor:
    """``ByteSwapped(subcon)`` 描述符。

    整体字节序翻转：bytes 反序（[0x01, 0x02] → [0x02, 0x01]）。
    对应 Python construct 的 ``ByteSwapped``（基于 ``swapbytes`` 变换）。

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.byte_swapped 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.byte_swapped"

    def __init__(self, subcon):
        """初始化 ByteSwapped 描述符。

        :param subcon: 被包裹的子构造器（必须定长）。
        """
        self.subcon = subcon

    _expr_params = {}

    def __repr__(self):
        return "ByteSwapped({!r})".format(self.subcon)

def ByteSwapped(subcon):
    """创建一个 ByteSwapped 描述符。

    对字节序进行整体翻转。对应 Python construct 的 ``ByteSwapped``。

    使用方式::

        Int24ul <--> ByteSwapped(Int24ub) <--> BytesInteger(3, swapped=True)

    注意：``TransformNode`` 要求定长 subcon。

    :param subcon: 被包裹的子构造器。
    :return: ``ByteSwappedDescriptor`` 实例。
    """
    return ByteSwappedDescriptor(subcon)

class SubconstructDescriptor:
    """``Subconstruct(subcon)`` 描述符。

    单子构造器包装：parse/build/sizeof 全部转发给 subcon。对应 Python
    construct 的 ``Subconstruct``（core.py L787）。

    Python 中 Subconstruct 是抽象基类（Adapter/RawCopy/Peek/Rebuild 等的父类），
    neoconstruct 把它实现为**具体节点**，主要供未来 Pointer/Prefixed 复用，
    以及作为其他内置 Adapter 的实现基础。

    ``_expr_params`` 协议返回空 dict：Subconstruct 自身无表达式参数
    （inner subcon 的表达式由递归处理）。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.subconstruct 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.subconstruct"

    _expr_params = {}

    def __init__(self, subcon):
        """初始化 Subconstruct 描述符。

        :param subcon: 被包装的子构造器。
        """
        self.subcon = subcon

    def __repr__(self):
        return "Subconstruct({!r})".format(self.subcon)

def Subconstruct(subcon):
    """创建一个 Subconstruct 描述符（纯转发包装）。

    使用方式::

        @dataclass
        class P(StructMixin):
            x: int = field(Subconstruct(Int8ub))

    :param subcon: 被包装的子构造器。
    :return: ``SubconstructDescriptor`` 实例。
    """
    return SubconstructDescriptor(subcon)

class PeekDescriptor:
    """``Peek(subcon)`` 描述符。

    预读节点：parse 子解析后回退 stream 到入口位置（不消费字节）。
    对应 Python construct 的 ``Peek``（core.py L4486）。

    - parse：返回 subcon.parse 结果（不消费字节，seek 回入口位置）；
      子解析失败时吞掉错误返回 None
    - build：no-op
    - sizeof：0

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.peek 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.peek"

    _expr_params = {}

    def __init__(self, subcon):
        """初始化 Peek 描述符。

        :param subcon: 被预读的子构造器。
        """
        self.subcon = subcon

    def __repr__(self):
        return "Peek({!r})".format(self.subcon)

def Peek(subcon):
    """创建一个 Peek 描述符。

    使用方式::

        @dataclass
        class P(StructMixin):
            a: int = field(Peek(Int8ub))      # 不消费字节
            b: int = field(Int8ub)            # 读同一字节

        P.parse(b"\\x10")  # → P(a=16, b=16)

    :param subcon: 被预读的子构造器。
    :return: ``PeekDescriptor`` 实例。
    """
    return PeekDescriptor(subcon)

class RawCopyDescriptor:
    """``RawCopy(subcon)`` 描述符。

    原始字节捕获节点：parse 返回 ``dict(data, value, offset1, offset2, length)``。
    对应 Python construct 的 ``RawCopy``（core.py L4761）。

    - parse：记录 offset1 → subcon.parse → offset2 → seek 回 offset1 重读 raw bytes
    - build：含 ``'data'`` 键直接 write；含 ``'value'`` 键调 subcon.build；否则错误
    - sizeof：subcon.sizeof

    ``_expr_params`` 协议返回空 dict。

    已知差异：neoconstruct 的 build 不返回值，
    用户无法拿到 build 出的 raw bytes。需要 raw bytes 应走 parse 路径。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.raw_copy 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.raw_copy"

    _expr_params = {}

    def __init__(self, subcon):
        """初始化 RawCopy 描述符。

        :param subcon: 被捕获原始字节的子构造器。
        """
        self.subcon = subcon

    def __repr__(self):
        return "RawCopy({!r})".format(self.subcon)

def RawCopy(subcon):
    """创建一个 RawCopy 描述符。

    使用方式::

        @dataclass
        class P(StructMixin):
            x: dict = field(RawCopy(Int8ub))

        parsed = P.parse(b"\\xff")
        # parsed.x == {"data": b"\\xff", "value": 255, "offset1": 0,
        #              "offset2": 1, "length": 1}

    :param subcon: 被捕获原始字节的子构造器。
    :return: ``RawCopyDescriptor`` 实例。
    """
    return RawCopyDescriptor(subcon)

class RebuildDescriptor:
    """``Rebuild(subcon, func)`` 描述符。

    build 时基于表达式重算字段。对应 Python construct 的 ``Rebuild``（core.py L2975）。

    - parse：转发 subcon.parse
    - build：忽略传入 obj，求值 func 表达式 → subcon.build(value)
    - sizeof：subcon.sizeof

    v0.1.1 起 RW/WO 字段可用：``field(Rebuild(...))`` 获隐式
    ``default=None``（+ ``kw_only=True``），实例化不强制实参，build 时传入的
    实例值被忽略（用表达式值）；``rfield(Rebuild(...))`` 行为不变（RO，
    ``init=False``，parse 后有值）。

    ``_expr_params`` 协议返回 ``{"func": <expr>}``：编译期将 expr 翻译为 ExprOp
    指令列表，作为该描述符的 func 站点程序传给 Rust（与 ComputedDescriptor 同模式）。

    限制：func 必须是字段表达式
    （FieldRef/ExprRef/int 组合），**不接收 Python callable/lambda**
    （与 RepeatUntil 同约束）。
    """

    __slots__ = ("subcon", "func")
    #: 构造器 ID：Rust 注册表 wrappers.rebuild 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.rebuild"

    def __init__(self, subcon, func):
        """初始化 Rebuild 描述符。

        :param subcon: 被包装的子构造器（用于 parse/sizeof，以及 build 的最终写入）。
        :param func: build 时求值的表达式（FieldRef/ExprRef/int 组合，**不接受 callable**）。
        """
        self.subcon = subcon
        self.func = func

    @property
    def _expr_params(self):
        """表达式参数协议。

        返回 ``{"func": self.func}``。当 func 是 FieldRef/ExprRef 时编译为 ExprOp；
        int 常量也走表达式路径（ExprProgram 包装 Const）。
        """
        return {"func": self.func}

    def __repr__(self):
        return "Rebuild({!r}, {!r})".format(self.subcon, self.func)

def Rebuild(subcon, func):
    """创建一个 Rebuild 描述符。

    使用方式（func 是字段表达式；RO 用 ``rfield``，v0.1.1 起 RW 也可用）::

        @dataclass
        class P(StructMixin):
            x: int = field(Int8ub)
            y: int = rfield(Rebuild(Int8ub, x + 1))   # build 时 y = x + 1

        P.parse(b"\\x03\\x04")  # → P(x=3, y=4)        # parse 转发 subcon
        P(x=5).build()          # → b"\\x05\\x06"      # build 时 y 由 x+1 计算

    v0.1.1 起 ``field(Rebuild(...))``（RW）可用：隐式 ``default=None`` +
    ``kw_only=True``，``PR(n=3)`` 可无参实例化，build 时传入值被忽略
    （用表达式值）。

    限制：

    - **不接收 Python callable / lambda**（同 RepeatUntil）。如传入 callable，
      编译期无法转换为 ExprOp，会报 CompilationError。

    :param subcon: 被包装的子构造器。
    :param func: build 时求值的表达式（FieldRef/ExprRef/int 组合）。
    :return: ``RebuildDescriptor`` 实例。
    """
    return RebuildDescriptor(subcon, func)

class PassDescriptor:
    """``Pass`` 描述符（singleton）。

    No-op 节点：parse 返回 None；build 不写字节；sizeof=0。
    对应 Python construct 的 ``Pass``（core.py L4687）。

    主要用于 ``If``/``Switch`` 的默认值（如 ``If(cond, then)`` 等价于
    ``IfThenElse(cond, then, Pass)``）。

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ()
    #: 构造器 ID：Rust 注册表 wrappers.pass 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.pass"

    _expr_params = {}

    def __repr__(self):
        return "Pass()"

Pass = PassDescriptor()

class AlignedDescriptor:
    """``Aligned(modulus, subcon, pattern=b"\\x00")`` 描述符。

    对齐包装节点：inner 解析/构建后，填充字节到 modulus 的整数倍。
    对应 Python construct 的 ``Aligned``（core.py L4261）。

    - parse：inner.parse 后，``pad = -(tell_after - tell_before) % modulus``，
    - build：inner.build 后写 ``pattern * pad`` 字节
    - sizeof：modulus 表达式时返回 Err（对齐 Python SizeofError）

    ``_expr_params`` 协议：当 ``modulus`` 是 int 时返回 ``{}``（跳过编译）；
    当 modulus 是 FieldRef/ExprRef 时返回 ``{"modulus": self.modulus}``。

    :param modulus: 对齐模数（int >= 2 或 FieldRef/ExprRef 表达式）。
    :param subcon: 子构造器。
    :param pattern: 填充字节模式（1-byte bytes，默认 ``b"\\x00"``）。
    """

    __slots__ = ("modulus", "subcon", "pattern")
    #: 构造器 ID：Rust 注册表 wrappers.aligned 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.aligned"

    def __init__(self, modulus, subcon, pattern=b"\x00"):
        """初始化 Aligned 描述符。

        :param modulus: 对齐模数。
        :param subcon: 子构造器。
        :param pattern: 1-byte bytes（默认 b"\\x00"）。
        """
        self.modulus = _int_param(modulus, "modulus", "Aligned")
        self.subcon = subcon
        self.pattern = _bytes_param(pattern, "pattern", "Aligned")

    @property
    def _expr_params(self):
        """表达式参数协议（与 BytesDescriptor._expr_params 同模式）。

        返回 ``{"modulus": self.modulus}``。当 modulus 是 int 时跳过编译；
        当 modulus 是 FieldRef/ExprRef 时编译为 ExprOp 列表。
        """
        if isinstance(self.modulus, int) and not isinstance(self.modulus, bool):
            return {}
        return {"modulus": self.modulus}

    def __repr__(self):
        return "Aligned(modulus={!r}, subcon={!r}, pattern={!r})".format(
            self.modulus, self.subcon, self.pattern
        )

def Aligned(modulus, subcon, pattern=b"\x00"):
    """创建一个 Aligned 描述符。

    对齐包装节点。对应 Python construct 的 ``Aligned``（core.py L4261）。

    使用方式（基本）::

        from neoconstruct import Aligned, Int16ub

        d = Aligned(4, Int16ub)
        d.parse(b"\\x00\\x01\\x00\\x00")   # → 1（消费 4 字节，2 数据 + 2 填充）
        d.build(1)                          # → b"\\x00\\x01\\x00\\x00"

    使用方式（pattern）::

        Aligned(4, Int16ub, pattern=b"\\xff").build(1)  # → b"\\x00\\x01\\xff\\xff"

    使用方式（字段引用 modulus）::

        @dataclass
        class P(StructMixin):
            width: int = field(Byte)
            data: int = field(Aligned(width, Byte))   # modulus = width 字段值

    限制：

    - **modulus 必须 >= 2**。编译期或运行期 PaddingError。
    - **pattern 必须是 1-byte bytes**。编译期 PaddingError。
    - **sizeof 不支持 modulus 表达式**（对齐 Python SizeofError）。

    :param modulus: 对齐模数（int >= 2 或 FieldRef/ExprRef 表达式）。
    :param subcon: 子构造器。
    :param pattern: 填充字节模式（1-byte bytes，默认 ``b"\\x00"``）。
    :return: ``AlignedDescriptor`` 实例。
    """
    return AlignedDescriptor(modulus, subcon, pattern=pattern)

class HexDescriptor:
    """``Hex(subcon)`` 描述符。

    Hex 显示包装节点：根据 inner.parse 结果类型分派到对应 Python 显示类。

    对应 Python construct 的 ``Hex``（core.py L3523）。

    - parse：
        - int → ``HexDisplayedInteger.new(obj, fmtstr)``
        - bytes → ``HexDisplayedBytes(obj)``
        - dict → ``HexDisplayedDict(obj)``
        - else → 透传
    - build：透传 inner.build
    - sizeof：转发 inner.sizeof

    ``_expr_params`` 协议返回空 dict（Hex 自身无表达式参数；subcon 由递归处理）。

    :param subcon: 子构造器（描述符）。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.hex 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.hex"

    _expr_params = {}

    def __init__(self, subcon):
        """初始化 Hex 描述符。

        :param subcon: 子构造器。
        """
        self.subcon = subcon

    def __repr__(self):
        return "Hex({!r})".format(self.subcon)

def Hex(subcon):
    """创建一个 Hex 描述符。

    Hex 显示包装节点。对应 Python construct 的 ``Hex``（core.py L3523）。

    使用方式（int 字段）::

        from neoconstruct import Hex, Int32ub

        d = Hex(Int32ub)
        result = d.parse(b"\\x00\\x00\\x01\\x02")   # → HexDisplayedInteger(258)
        print(result)                                # 输出 "0x00000102"
        int(result)                                  # → 258（int 子类）

    使用方式（bytes 字段）::

        from neoconstruct import Hex, Bytes

        d = Hex(Bytes(4))
        result = d.parse(b"\\x00\\x00\\x01\\x02")
        print(result)   # 输出 "unhexlify('00000102')"

    使用方式（Struct 内）::

        @dataclass
        class P(StructMixin):
            magic: int = field(Hex(Int32ub))

    :param subcon: 子构造器。
    :return: ``HexDescriptor`` 实例。
    """
    return HexDescriptor(subcon)

class HexDumpDescriptor:
    """``HexDump(subcon)`` 描述符。

    HexDump 显示包装节点：与 ``Hex`` 同模式，仅显示类不同（仅 bytes/dict 两种）。
    int 类型不包装（透传 PyLong）。

    对应 Python construct 的 ``HexDump``（core.py L3583）。

    - parse：
        - bytes → ``HexDumpDisplayedBytes(obj)``
        - dict → ``HexDumpDisplayedDict(obj)``
        - else → 透传
    - build：透传 inner.build
    - sizeof：转发 inner.sizeof

    ``_expr_params`` 协议返回空 dict。

    :param subcon: 子构造器。
    """

    __slots__ = ("subcon",)
    #: 构造器 ID：Rust 注册表 wrappers.hex_dump 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.hex_dump"

    _expr_params = {}

    def __init__(self, subcon):
        """初始化 HexDump 描述符。

        :param subcon: 子构造器。
        """
        self.subcon = subcon

    def __repr__(self):
        return "HexDump({!r})".format(self.subcon)

def HexDump(subcon):
    """创建一个 HexDump 描述符。

    HexDump 显示包装节点。对应 Python construct 的 ``HexDump``（core.py L3583）。

    使用方式（bytes 字段）::

        from neoconstruct import HexDump, Bytes

        d = HexDump(Bytes(16))
        result = d.parse(b"\\x00" * 16)
        print(result)   # 输出 hexdump 格式（hexundump('''...''')）

    使用方式（Struct 内）::

        @dataclass
        class P(StructMixin):
            payload: bytes = field(HexDump(Bytes(16)))

    :param subcon: 子构造器。
    :return: ``HexDumpDescriptor`` 实例。
    """
    return HexDumpDescriptor(subcon)

class ProcessXorDescriptor:
    """``ProcessXor(padfunc, subcon)`` 描述符。

    XOR 字节变换：parse 读至 EOF → XOR pad → 子流 → inner.parse。对应 Python
    construct ``ProcessXor``（core.py L5357）。

    ``_expr_params`` 协议：当 padfunc 是 int/bytes 时返回 ``{}``（编译期物化）；
    是 FieldRef/ExprRef 时返回 ``{"pad": padfunc}``。

    :param padfunc: XOR pad（int/bytes/FieldRef/ExprRef 表达式）。
                    **不接受 callable**（parity 差异）。
    :param subcon: 子构造器。
    """

    __slots__ = ("padfunc", "subcon")
    #: 构造器 ID：Rust 注册表 wrappers.process_xor 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.process_xor"

    def __init__(self, padfunc, subcon):
        """初始化 ProcessXor 描述符。

        BL-03b：int / int-like pad → 精确 int；bytes-like pad → 精确 bytes；
        表达式对象原样透传。
        """
        if _is_expression(padfunc):
            self.padfunc = padfunc
        else:
            try:
                self.padfunc = to_bytes(padfunc)
            except Mismatch:
                self.padfunc = _int_param(padfunc, "padfunc", "ProcessXor")
        self.subcon = subcon

    @property
    def _expr_params(self):
        """表达式参数协议。

        padfunc 是 int/bytes → 空 dict（编译期物化为 XorPad::Int/Bytes）。
        是 FieldRef/ExprRef → ``{"pad": padfunc}``（编译为 ExprProgram，运行期求值）。
        """
        if isinstance(self.padfunc, (int, bytes, bytearray)):
            return {}
        return {"pad": self.padfunc}

    def __repr__(self):
        return "ProcessXor(padfunc={!r}, subcon={!r})".format(
            self.padfunc, self.subcon
        )

def ProcessXor(padfunc, subcon):
    """创建一个 ProcessXor 描述符。

    使用方式::

        from neoconstruct import ProcessXor, Int16ub

        d = ProcessXor(0xf0, Int16ub)
        d.parse(b"\\x00\\xff")   # XOR 后 0xf00f
        d.build(0xf00f)         # → b"\\x00\\xff"（XOR 对合）

        # bytes pad
        ProcessXor(b"\\xf0\\xf1", Int16ub).parse(b"\\x00\\xff")   # → 0xf00e

        # 表达式 pad（引用字段）
        ProcessXor(pad, Int16ub)   # pad 来自 pad 字段

    :param padfunc: XOR pad（int/bytes/FieldRef/ExprRef）。
    :param subcon: 子构造器。
    :return: ``ProcessXorDescriptor`` 实例。
    """
    return ProcessXorDescriptor(padfunc, subcon)

class ProcessRotateLeftDescriptor:
    """``ProcessRotateLeft(amount, group, subcon)`` 描述符。

    位旋转左移：parse 读至 EOF → 按 amount/group 位旋转 → 子流 → inner.parse。
    对应 Python construct ``ProcessRotateLeft``（core.py L5424）。

    :param amount: 旋转位数（int 或表达式，不接受 callable）。
    :param group: 字节组大小（int 或表达式，>=1）。
    :param subcon: 子构造器。
    """

    __slots__ = ("amount", "group", "subcon")
    #: 构造器 ID：Rust 注册表 wrappers.process_rotate_left 的派生视图；分派只按此 ID。。
    __constructor_id__ = "wrappers.process_rotate_left"

    def __init__(self, amount, group, subcon):
        """初始化 ProcessRotateLeft 描述符。"""
        self.amount = _int_param(amount, "amount", "ProcessRotateLeft")
        self.group = _int_param(group, "group", "ProcessRotateLeft")
        self.subcon = subcon

    @property
    def _expr_params(self):
        """表达式参数协议：amount/group 都可能是 int 或表达式。"""
        params = {}
        if not isinstance(self.amount, int):
            params["amount"] = self.amount
        if not isinstance(self.group, int):
            params["group"] = self.group
        return params

    def __repr__(self):
        return "ProcessRotateLeft(amount={!r}, group={!r}, subcon={!r})".format(
            self.amount, self.group, self.subcon
        )

def ProcessRotateLeft(amount, group, subcon):
    """创建一个 ProcessRotateLeft 描述符。

    使用方式::

        from neoconstruct import ProcessRotateLeft, Int16ub

        d = ProcessRotateLeft(4, 1, Int16ub)
        d.parse(b"\\x0f\\xf0")   # → 0xf00f（每字节旋转 4 位）
        d.build(0xf00f)         # → b"\\x0f\\xf0"（取负 4 位）

        # group=2 走分支 4（通用 bit rotate）
        ProcessRotateLeft(4, 2, Int16ub).parse(b"\\x0f\\xf0")   # → 0xff00

    :param amount: 旋转位数。
    :param group: 字节组大小（>=1）。
    :param subcon: 子构造器。
    :return: ``ProcessRotateLeftDescriptor`` 实例。
    """
    return ProcessRotateLeftDescriptor(amount, group, subcon)


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
BitwiseDescriptor.__module__ = "neoconstruct._descriptors"
Bitwise.__module__ = "neoconstruct._descriptors"
PaddingDescriptor.__module__ = "neoconstruct._descriptors"
Padding.__module__ = "neoconstruct._descriptors"
BytewiseDescriptor.__module__ = "neoconstruct._descriptors"
Bytewise.__module__ = "neoconstruct._descriptors"
BitsSwappedDescriptor.__module__ = "neoconstruct._descriptors"
BitsSwapped.__module__ = "neoconstruct._descriptors"
ByteSwappedDescriptor.__module__ = "neoconstruct._descriptors"
ByteSwapped.__module__ = "neoconstruct._descriptors"
SubconstructDescriptor.__module__ = "neoconstruct._descriptors"
Subconstruct.__module__ = "neoconstruct._descriptors"
PeekDescriptor.__module__ = "neoconstruct._descriptors"
Peek.__module__ = "neoconstruct._descriptors"
RawCopyDescriptor.__module__ = "neoconstruct._descriptors"
RawCopy.__module__ = "neoconstruct._descriptors"
RebuildDescriptor.__module__ = "neoconstruct._descriptors"
Rebuild.__module__ = "neoconstruct._descriptors"
PassDescriptor.__module__ = "neoconstruct._descriptors"
AlignedDescriptor.__module__ = "neoconstruct._descriptors"
Aligned.__module__ = "neoconstruct._descriptors"
HexDescriptor.__module__ = "neoconstruct._descriptors"
Hex.__module__ = "neoconstruct._descriptors"
HexDumpDescriptor.__module__ = "neoconstruct._descriptors"
HexDump.__module__ = "neoconstruct._descriptors"
ProcessXorDescriptor.__module__ = "neoconstruct._descriptors"
ProcessXor.__module__ = "neoconstruct._descriptors"
ProcessRotateLeftDescriptor.__module__ = "neoconstruct._descriptors"
ProcessRotateLeft.__module__ = "neoconstruct._descriptors"
