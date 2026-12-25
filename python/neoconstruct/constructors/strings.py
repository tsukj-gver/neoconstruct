# 层/职责：L3 描述符族——strings。
"""构造器族 ``strings`` 的公开描述符/工厂定义。"""

from ._params import _bytes_param, _int_param


__all__ = [
    "CStringDescriptor",
    "CString",
    "GreedyStringDescriptor",
    "GreedyString",
    "PaddedStringDescriptor",
    "PaddedString",
    "PascalStringDescriptor",
    "PascalString",
    "NullTerminatedDescriptor",
    "NullTerminated",
    "NullStrippedDescriptor",
    "NullStripped",
]

class CStringDescriptor:
    """``CString(encoding, term=None, include=False, consume=True, require=True)`` 描述符。

    C 风格 null 终止字符串。对应 Python construct 的 ``CString``（core.py L1811）。

    Python 原版是 ``StringEncoded(NullTerminated(GreedyBytes, term=...), encoding)``
    macro 嵌套；neoconstruct 独立实现。

    编码字符串在 Rust 编译期解析（``Encoding::from_user_str``）。

    ``_expr_params`` 协议返回空 dict：CString 无表达式参数。

    :param encoding: 编码字符串（如 ``"utf8"`` / ``"utf_16_le"``）。
    :param term: 终止符字节串。默认 ``None`` 表示用编码单元的全零字节串
                  （utf8/ascii = ``b"\\x00"``，utf16 = ``b"\\x00\\x00"``，utf32 = 4 个 0）。
    :param include: 是否将 term 包含在解码数据中。默认 False。
    :param consume: 是否消费 term（True=消费；False=seek 回退 unit 字节）。默认 True。
                     **注意**：当前 CStringNode 实现不暴露 consume（与 Python ``CString``
                     实际行为一致）；此参数仅为兼容性保留。
    :param require: 是否在 EOF 时报错。默认 True。
    """

    __slots__ = ("encoding", "term", "include", "consume", "require")
    #: 构造器 ID：Rust 注册表 strings.cstring 的派生视图；分派只按此 ID。。
    __constructor_id__ = "strings.cstring"

    def __init__(self, encoding, term=None, include=False, consume=True, require=True):
        """初始化 CString 描述符。

        :param encoding: 编码字符串。
        :param term: 终止符字节串（None = 默认）。
        :param include: 是否将 term 包含在解码数据中。
        :param consume: 是否消费 term（保留参数，当前实现忽略）。
        :param require: 是否在 EOF 时报错。
        """
        self.encoding = encoding
        self.term = _bytes_param(term, "term", "CString", allow_none=True)
        self.include = include
        self.consume = consume
        self.require = require

    # 类级别常量：CString 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "CString(encoding={!r}, term={!r}, include={!r}, require={!r})".format(
            self.encoding, self.term, self.include, self.require
        )

def CString(encoding, **kwargs):
    """创建一个 CString 描述符。

    C 风格 null 终止字符串。对应 Python construct 的 ``CString``。

    使用方式::

        @dataclass
        class P(StructMixin):
            name: str = field(CString("utf8"))

        P.parse(b"hello\\x00")  # → P(name="hello")

    支持的编码：``ascii`` / ``utf8`` / ``utf_8`` / ``u8`` /
    ``utf_16_le`` / ``utf_16_be`` / ``utf_32_le`` / ``utf_32_be``。

    **BREAKING CHANGE**：不接受无后缀编码（``utf16`` / ``utf32`` 等），
    会编译期报错引导用户改用显式 ``_le`` / ``_be`` 后缀。

    :param encoding: 编码字符串。
    :param term: 终止符字节串（None = 编码单元全零字节串）。
    :param include: 是否将 term 包含在解码数据中（默认 False）。
    :param consume: 是否消费 term（保留参数，当前实现忽略）。
    :param require: 是否在 EOF 时报错（默认 True）。
    :return: ``CStringDescriptor`` 实例。
    """
    return CStringDescriptor(encoding, **kwargs)

class GreedyStringDescriptor:
    """``GreedyString(encoding)`` 描述符。

    读到流结束并解码。对应 Python construct 的 ``GreedyString``（core.py L1837）。

    Python 原版是 ``StringEncoded(GreedyBytes, encoding)`` macro 嵌套；
    neoconstruct 独立实现。

    ``_expr_params`` 协议返回空 dict：GreedyString 无表达式参数。

    :param encoding: 编码字符串。
    """

    __slots__ = ("encoding",)
    #: 构造器 ID：Rust 注册表 strings.greedy_string 的派生视图；分派只按此 ID。。
    __constructor_id__ = "strings.greedy_string"

    def __init__(self, encoding):
        """初始化 GreedyString 描述符。

        :param encoding: 编码字符串。
        """
        self.encoding = encoding

    # 类级别常量：GreedyString 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "GreedyString(encoding={!r})".format(self.encoding)

def GreedyString(encoding):
    """创建一个 GreedyString 描述符。

    读到流结束并解码。对应 Python construct 的 ``GreedyString``。

    使用方式::

        @dataclass
        class P(StructMixin):
            tail: str = field(GreedyString("utf8"))

        P.parse(b"hello world")  # → P(tail="hello world")

    **BREAKING CHANGE**：不接受无后缀编码（同 CString）。

    :param encoding: 编码字符串。
    :return: ``GreedyStringDescriptor`` 实例。
    """
    return GreedyStringDescriptor(encoding)

class PaddedStringDescriptor:
    """``PaddedString(length, encoding)`` 描述符。

    固定长度填充字符串。对应 Python construct 的 ``PaddedString``（core.py L1747）。

    Python 原版是 ``StringEncoded(FixedSized(length, NullStripped(...)), encoding)``
    三层 macro 嵌套；neoconstruct 独立实现。

    length 支持：
    - int 常量 → BytesLength::Const
    - FieldRef/ExprRef → BytesLength::Expr（取该描述符的 length 站点程序）

    ``_expr_params`` 协议：当 ``length`` 是 int 时返回 ``{}``（跳过编译）；
    当 length 是 FieldRef/ExprRef 时返回 ``{"length": self.length}``（编译为 ExprOp 列表）。

    :param length: 总长度（含数据 + pad），int 或表达式。
    :param encoding: 编码字符串。
    """

    __slots__ = ("length", "encoding")
    #: 构造器 ID：Rust 注册表 strings.padded_string 的派生视图；分派只按此 ID。。
    __constructor_id__ = "strings.padded_string"

    def __init__(self, length, encoding):
        """初始化 PaddedString 描述符。

        :param length: 总长度（int 或表达式）。
        :param encoding: 编码字符串。
        """
        self.length = _int_param(length, "length", "PaddedString")
        self.encoding = encoding

    @property
    def _expr_params(self):
        """表达式参数协议（与 BytesDescriptor._expr_params 同模式）。

        返回 ``{"length": self.length}``。当 length 是 int 时跳过编译；
        当 length 是 FieldRef/ExprRef 时编译为 ExprOp 列表。
        """
        if isinstance(self.length, int):
            return {}
        return {"length": self.length}

    def __repr__(self):
        return "PaddedString(length={!r}, encoding={!r})".format(self.length, self.encoding)

def PaddedString(length, encoding):
    """创建一个 PaddedString 描述符。

    固定长度填充字符串。对应 Python construct 的 ``PaddedString``。

    使用方式（常量长度）::

        @dataclass
        class P(StructMixin):
            name: str = field(PaddedString(10, "utf8"))

        P.parse(b"hello\\x00\\x00\\x00\\x00\\x00")  # → P(name="hello")

    使用方式（表达式长度，``n`` 必须是同 Struct 内已声明的 int 字段）::

        @dataclass
        class P(StructMixin):
            n: int = field(Int8ub)
            name: str = field(PaddedString(n, "utf8"))

    parse 行为：读 length 字节 → 右剥离 pad（编码单元全零字节串）→ decode。
    build 行为：encode → 若 encoded > length 报 PaddingError，否则补 pad 到 length。

    **BREAKING CHANGE**：不接受无后缀编码（同 CString）。

    :param length: 总长度（int 或表达式）。
    :param encoding: 编码字符串。
    :return: ``PaddedStringDescriptor`` 实例。
    """
    return PaddedStringDescriptor(length, encoding)

class PascalStringDescriptor:
    """``PascalString(lengthfield, encoding)`` 描述符。

    长度前缀字符串。对应 Python construct 的 ``PascalString``（core.py L1778）。

    Python 原版是 ``StringEncoded(Prefixed(lengthfield, GreedyBytes), encoding)``
    macro 嵌套；neoconstruct 独立实现，不依赖 Prefixed。

    ``_expr_params`` 协议返回空 dict：PascalString 自身无表达式参数
    （lengthfield 由递归处理，与 PrefixedArrayDescriptor 同限制：lengthfield
    不支持含表达式的子描述符）。

    :param lengthfield: 长度字段（描述符），常见 ``VarInt`` / ``Int16ub`` / ``Byte``。
    :param encoding: 编码字符串。
    """

    __slots__ = ("lengthfield", "encoding")
    #: 构造器 ID：Rust 注册表 strings.pascal_string 的派生视图；分派只按此 ID。。
    __constructor_id__ = "strings.pascal_string"

    def __init__(self, lengthfield, encoding):
        """初始化 PascalString 描述符。

        :param lengthfield: 长度字段（必须能产生/接收整数）。
        :param encoding: 编码字符串。
        """
        self.lengthfield = lengthfield
        self.encoding = encoding

    # 类级别常量：PascalString 无表达式参数（lengthfield 由递归处理）。
    _expr_params = {}

    def __repr__(self):
        return "PascalString(lengthfield={!r}, encoding={!r})".format(
            self.lengthfield, self.encoding
        )

def PascalString(lengthfield, encoding):
    """创建一个 PascalString 描述符。

    长度前缀字符串。对应 Python construct 的 ``PascalString``。

    使用方式::

        @dataclass
        class P(StructMixin):
            name: str = field(PascalString(Byte, "utf8"))

        P.parse(b"\\x05hello")  # → P(name="hello")
        P(name="hi").build()    # → b"\\x02hi"

    parse 行为：解析 lengthfield → 读 N 字节 → decode。
    build 行为：encode → 取 encoded.len() build lengthfield → 写 encoded。

    **BREAKING CHANGE**：不接受无后缀编码（同 CString）。

    :param lengthfield: 长度字段（描述符）。
    :param encoding: 编码字符串。
    :return: ``PascalStringDescriptor`` 实例。
    """
    return PascalStringDescriptor(lengthfield, encoding)

class NullTerminatedDescriptor:
    """``NullTerminated(subcon, term=b"\\x00", include=False, consume=True, require=True)`` 描述符。

    null 终止包装器（持有任意 inner subcon）。对应 Python construct 的
    ``NullTerminated``（core.py L5050）。

    与 ``CStringDescriptor`` 共享扫描算法，但 inner 不限于 GreedyBytes，
    可以是 Byte / Bytes(n) / Struct 等。

    ``_expr_params`` 协议返回空 dict（inner subcon 由递归处理，与
    BitwiseDescriptor / PrefixedArrayDescriptor 同限制）。

    :param subcon: 内层子构造器（默认 ``GreedyBytes``，但可传其他）。
    :param term: 终止符字节串。默认 ``b"\\x00"``。
    :param include: 是否将 term 包含在累积数据中（默认 False）。
    :param consume: 是否消费 term（True=消费；False=seek 回退 unit 字节，默认 True）。
    :param require: 是否在 EOF 时报错（默认 True）。
    """

    __slots__ = ("subcon", "term", "include", "consume", "require")
    #: 构造器 ID：Rust 注册表 strings.null_terminated 的派生视图；分派只按此 ID。。
    __constructor_id__ = "strings.null_terminated"

    def __init__(self, subcon, term=b"\x00", include=False, consume=True, require=True):
        """初始化 NullTerminated 描述符。

        :param subcon: 内层子构造器。
        :param term: 终止符字节串。
        :param include: 是否将 term 包含在累积数据中。
        :param consume: 是否消费 term。
        :param require: 是否在 EOF 时报错。
        """
        self.subcon = subcon
        self.term = _bytes_param(term, "term", "NullTerminated")
        self.include = include
        self.consume = consume
        self.require = require

    # 类级别常量：NullTerminated 自身无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "NullTerminated(subcon={!r}, term={!r}, include={!r}, consume={!r}, require={!r})".format(
            self.subcon, self.term, self.include, self.consume, self.require
        )

def NullTerminated(subcon, term=b"\x00", include=False, consume=True, require=True):
    """创建一个 NullTerminated 描述符。

    null 终止包装器。对应 Python construct 的 ``NullTerminated``。

    使用方式（默认 term + GreedyBytes inner）::

        @dataclass
        class P(StructMixin):
            data: bytes = field(NullTerminated(GreedyBytes))

        P.parse(b"hello\\x00")  # → P(data=b"hello")

    使用方式（自定义 inner）::

        @dataclass
        class P(StructMixin):
            value: int = field(NullTerminated(Int32ub, term=b"\\xff\\xff"))

    与 ``CString`` 的区别：``NullTerminated`` 返回 inner 的解析结果
    （通常是 bytes，inner=GreedyBytes 时）；``CString`` 直接返回 str。

    :param subcon: 内层子构造器。
    :param term: 终止符字节串。
    :param include: 是否将 term 包含在累积数据中（默认 False）。
    :param consume: 是否消费 term（默认 True）。
    :param require: 是否在 EOF 时报错（默认 True）。
    :return: ``NullTerminatedDescriptor`` 实例。
    """
    return NullTerminatedDescriptor(subcon, term, include, consume, require)

class NullStrippedDescriptor:
    """``NullStripped(subcon, pad=b"\\x00")`` 描述符。

    null 剥离包装器（持有任意 inner subcon）。对应 Python construct 的
    ``NullStripped``（core.py L5123）。

    parse 行为：读流中剩余所有字节 → 右剥离 pad → 用剥离后字节构造子流调 inner.parse。
    build 行为：直接调 inner.build（不补 pad；pad 补全由外层 PaddedStringNode 内联实现）。

    ``_expr_params`` 协议返回空 dict（inner subcon 由递归处理）。

    :param subcon: 内层子构造器。
    :param pad: pad 字节串。默认 ``b"\\x00"``。
    """

    __slots__ = ("subcon", "pad")
    #: 构造器 ID：Rust 注册表 strings.null_stripped 的派生视图；分派只按此 ID。。
    __constructor_id__ = "strings.null_stripped"

    def __init__(self, subcon, pad=b"\x00"):
        """初始化 NullStripped 描述符。

        :param subcon: 内层子构造器。
        :param pad: pad 字节串。
        """
        self.subcon = subcon
        self.pad = _bytes_param(pad, "pad", "NullStripped")

    # 类级别常量：NullStripped 自身无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "NullStripped(subcon={!r}, pad={!r})".format(self.subcon, self.pad)

def NullStripped(subcon, pad=b"\x00"):
    """创建一个 NullStripped 描述符。

    null 剥离包装器。对应 Python construct 的 ``NullStripped``。

    使用方式::

        @dataclass
        class P(StructMixin):
            data: bytes = field(NullStripped(GreedyBytes))

        # 假设流为 b"hello\\x00\\x00"
        P.parse(b"hello\\x00\\x00")  # → P(data=b"hello")

    多字节 pad（utf16）::

        NullStripped(GreedyBytes, pad=b"\\x00\\x00")

    :param subcon: 内层子构造器。
    :param pad: pad 字节串。
    :return: ``NullStrippedDescriptor`` 实例。
    """
    return NullStrippedDescriptor(subcon, pad)


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
CStringDescriptor.__module__ = "neoconstruct._descriptors"
CString.__module__ = "neoconstruct._descriptors"
GreedyStringDescriptor.__module__ = "neoconstruct._descriptors"
GreedyString.__module__ = "neoconstruct._descriptors"
PaddedStringDescriptor.__module__ = "neoconstruct._descriptors"
PaddedString.__module__ = "neoconstruct._descriptors"
PascalStringDescriptor.__module__ = "neoconstruct._descriptors"
PascalString.__module__ = "neoconstruct._descriptors"
NullTerminatedDescriptor.__module__ = "neoconstruct._descriptors"
NullTerminated.__module__ = "neoconstruct._descriptors"
NullStrippedDescriptor.__module__ = "neoconstruct._descriptors"
NullStripped.__module__ = "neoconstruct._descriptors"
