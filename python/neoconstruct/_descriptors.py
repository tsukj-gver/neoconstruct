# 层/职责：L3 描述符 Python 门面 —— 48 个 `*Descriptor` 类、工厂函数与构造器参数的声明期归一化；另重导出 Rust 侧 4 个 pyclass 描述符。
"""描述符的 Python 门面：描述符类、工厂函数与声明期参数归一化（L3）。

本模块定义大部分构造器的 ``*Descriptor`` 类与同名工厂函数（``Array``、
``Padding``、``CString``、``Checksum`` …），在构造器内把参数归一化为规范值
（经 ``_normalize``），编译器（Rust ``src/compile/``）再按类型名读取。
少数描述符的 ``pyclass`` 定义在 Rust 侧（``src/descriptors/``，由
``_neoconstruct_core`` 提供），本模块将其重导出，供 ``__init__.py``
和内部模块使用。

描述符形态：

1. **预定义单例**（无参数原子描述符）：
   - ``Int8ub``, ``Int8ul``, ``Int8sb``, ``Int8sl``
   - ``Int16ub``, ``Int16ul``, ``Int16sb``, ``Int16sl``
   - ``Int32ub``, ``Int32ul``, ``Int32sb``, ``Int32sl``
   - ``Int64ub``, ``Int64ul``, ``Int64sb``, ``Int64sl``
   - ``GreedyBytes``

2. **可实例化描述符**（带参数）：
   - ``Bytes(length)`` — 读取 ``length`` 字节
   - ``BitsInteger(length, signed=False, swapped=False)`` — bit 级整数
      （仅常量 length，表达式 length 编译期拒绝）

3. **StructMixin 子类引用**（嵌套结构）：
   - 直接传 StructMixin 子类作为描述符：``field(Inner)``

4. **纯 Python 描述符（bit 域等）**：
   - ``BitsIntegerDescriptor`` — bit 级整数（由 Rust type-name 识别）
   - ``Bit()`` / ``Nibble()`` / ``Octet()`` — ``BitsInteger(1/4/8)`` 语法糖
"""

# RepeatUntilDescriptor.__init__ 需要的 CompilationError（callable 检查）。
from ._errors import CompilationError

# EnumInteger / EnumIntegerString 规范定义在叶子模块 _internals
# （Rust 编译/运行期也从它加载）；此处导入并重导出以保持旧导入路径与
# 类对象 identity 一致（FR-DESC-15 / AC-DESC-15）。_internals 不依赖本包
# 其它模块，因此不会引入导入环。
from ._internals import EnumInteger, EnumIntegerString
from ._hashalgo import HashAlgo

# BL-03b：声明期输入归一化（L3 职责，设计 §2.3）。int 型参数经 operator.index、
# bytes 型参数经 bytes()、集合复制为精确 dict/frozenset/list、callable 校验，
# 全部在构造器内由 Python 完成；失败直接在构造器抛出（用户协议异常原样
# 传播，类型不支持抛 TypeError）。Rust 编译器因此只会看到精确内置或
# 表达式/opaque 对象，不再对参数对象执行隐式协议。
from ._normalize import (
    Mismatch,
    enum_value,
    safe_repr,
    to_bytes,
    to_float,
    to_int,
    to_mapping,
    to_sequence,
)

# 从 Rust 扩展导入描述符类与单例（BL-06c：扩展缺失在 ``neoconstruct/__init__.py`` 处
# fail-fast，这里普通 import）。
from ._neoconstruct_core import (
        # 描述符 pyclass
        FormatFieldDescriptor,
        BytesDescriptor,
        GreedyBytesDescriptor,
        # 16 个整数格式预定义单例
        Int8ub,
        Int8ul,
        Int8sb,
        Int8sl,
        Int16ub,
        Int16ul,
        Int16sb,
        Int16sl,
        Int32ub,
        Int32ul,
        Int32sb,
        Int32sl,
        Int64ub,
        Int64ul,
        Int64sb,
        Int64sl,
        # GreedyBytes 预定义单例
        GreedyBytes,
)

# BytesDescriptor（Rust pyclass）：已在上方统一导入。公开构造器 ``Bytes(length)`` 是本模块的
# Python 门面（见下方“Bytes / BytesInteger 构造器门面”），对 length 做声明期
# 归一化后再构造 pyclass 实例。


# BytesIntegerDescriptor（Rust pyclass）；公开构造器 ``BytesInteger(length, ...)``
# 同样是本模块的 Python 门面。
from ._neoconstruct_core import BytesIntegerDescriptor

from ._neoconstruct_core import (
        # Float 单例（FormatFieldDescriptor pyclass 实例）
        Float16b,
        Float16l,
        Float32b,
        Float32l,
        Float64b,
        Float64l,
        # Int24 单例（BytesIntegerDescriptor pyclass 实例）
        Int24ub,
        Int24ul,
        Int24sb,
        Int24sl,
)


# ---------------------------------------------------------------------------
# 声明期参数归一化 helper（BL-03b，L3 职责）
#
# 规则：
# - 表达式对象（``_FieldDescriptor`` / ``_ExprRef``）原样透传给表达式编译管线；
#   这里不能导入 _mixin（会形成导入环），按 MRO 上的 ``_ExprMixin`` 标记识别。
# - ``to_int`` / ``to_bytes`` 抛 ``Mismatch``（类型不支持）→ 转为带参数名、
#   期望契约、实际类型与建议的 ``TypeError``；用户协议抛出的其它异常
#   （含 KeyboardInterrupt）不被捕获，原样穿出构造器。
# ---------------------------------------------------------------------------


def _is_expression(value):
    """值是否是表达式节点（``neoconstruct._mixin._ExprMixin`` 的实例）。"""
    for klass in type(value).__mro__:
        if klass.__name__ == "_ExprMixin" and klass.__module__.endswith("._mixin"):
            return True
    return False


def _type_label(value):
    cls = type(value)
    module = getattr(cls, "__module__", "") or ""
    name = getattr(cls, "__qualname__", None) or getattr(cls, "__name__", "?")
    return name if module in ("builtins", "") else "{}.{}".format(module, name)


def _brief(value):
    """诊断用简短 repr（仅用于错误消息；repr 失败时退化为类型名）。"""
    try:
        text = safe_repr(value)
    except Exception:  # noqa: BLE001 - 仅格式化拒绝消息，不改任何控制流
        return "<{}>".format(_type_label(value))
    return text if len(text) <= 60 else text[:57] + "..."


def _reject(owner, name, contract, value, exc, advice):
    raise TypeError(
        "{}: parameter '{}' expects {}, got {} ({}). {}".format(
            owner, name, contract, _type_label(value), _brief(value), advice or exc.reason
        )
    ) from None


def _int_param(value, name, owner, advice=None):
    """int 型参数 → 精确 int；表达式对象原样透传。"""
    if _is_expression(value):
        return value
    try:
        return to_int(value)
    except Mismatch as exc:
        _reject(
            owner, name, "an int (or an int-like object with __index__)", value, exc,
            advice or "Convert explicitly with int(x).",
        )


def _opt_int_param(value, name, owner):
    """int 型参数，``None`` 表示“未设置”。"""
    if value is None:
        return None
    return _int_param(value, name, owner)


def _bytes_param(value, name, owner, allow_none=False):
    """bytes 型参数 → 精确 bytes（bytes/bytearray/memoryview/`__bytes__`/buffer）。"""
    if allow_none and value is None:
        return None
    if _is_expression(value):
        return value
    try:
        return to_bytes(value)
    except Mismatch as exc:
        _reject(
            owner, name,
            "a bytes-like object (bytes/bytearray/memoryview/__bytes__)", value, exc,
            "Pass bytes, e.g. b'\\x00'.",
        )


def _callable_param(value, name, owner):
    """callable 参数校验：只检查 ``callable()``，不调用。"""
    if not callable(value):
        _reject(
            owner, name, "a callable", value,
            Mismatch(value, "Callable", "object is not callable"),
            "Pass a function or callable instance.",
        )
    return value


def _lookup_key(value):
    """查找表键/值归一化：Enum 成员 → value，int-like → int，str 子类 → str；
    其它 opaque 对象原样保留（Mapping 的 key/value 允许任意 hashable）。"""
    try:
        return enum_value(value)
    except Mismatch:
        return value


def _frozenset_param(value, name, owner):
    """集合型参数 → 精确 frozenset（元素按键规则归一化）。"""
    try:
        items = to_sequence(value)
    except Mismatch as exc:
        _reject(
            owner, name, "an iterable of values (list/tuple/set)", value, exc,
            "Pass a list, tuple, set or frozenset.",
        )
    return frozenset(_lookup_key(item) for item in items)


# ---------------------------------------------------------------------------
# Bytes / BytesInteger 构造器门面
#
# ``BytesDescriptor`` / ``BytesIntegerDescriptor`` 是 Rust pyclass；公开构造器
# ``Bytes(length)`` / ``BytesInteger(length, signed, swapped)`` 在这里对 ``length``
# 做声明期归一化（operator.index），再把精确 int / 表达式对象交给 pyclass。
# 这样 ``Bytes(EvilIndex())`` 的 ``__index__`` 在构造器内由 Python 调用，异常
# 原样穿出，编译器不再接触非精确参数对象（设计 §2.2 / M2）。
# ---------------------------------------------------------------------------


def _const_value(value):
    """``Const`` 期望值的声明期归一化（R2 MF-1）。

    Enum 成员 → ``.value``；int-like → 精确 int；bytes-like（含 ``__bytes__`` /
    buffer）→ 精确 bytes；float-like → 精确 float；str 子类 → 精确 str；
    精确内置标量/容器与用户自定义 opaque 对象原样保留。无法归一的**内置**
    类型（complex / set / frozenset / range …）→ ``TypeError``。
    """
    import enum

    # 基于真实类型判定，不读实例 __class__（伪装 Enum 的对象不能冒充成员）。
    while issubclass(type(value), enum.Enum):
        value = value.value
    cls = type(value)
    if cls in (int, float, str, bytes, bool, type(None), list, tuple, dict):
        return value
    if issubclass(cls, str):
        return str(value)
    try:
        if issubclass(cls, (int, bytes, bytearray)) or cls is memoryview:
            return to_int(value) if issubclass(cls, int) else to_bytes(value)
        if _defines_protocol(cls, "__index__"):
            return to_int(value)
        if _defines_protocol(cls, "__bytes__") or _defines_protocol(cls, "__buffer__"):
            return to_bytes(value)
        if _defines_protocol(cls, "__float__"):
            return to_float(value)
    except Mismatch as exc:
        _reject("Const", "value", "a str/int/bytes/float scalar, Enum member or opaque object",
                value, exc, "Convert explicitly, e.g. Const(int(x), subcon).")
    if cls.__module__ == "builtins" and cls is not object:
        _reject("Const", "value", "a str/int/bytes/float scalar, Enum member or opaque object",
                value, Mismatch(value, "Const", "unsupported builtin type"),
                "Use a scalar value or a custom object compared by identity/equality.")
    return value


def _defines_protocol(cls, name):
    for klass in cls.__mro__:
        if name in klass.__dict__:
            return True
    return False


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


# ---------------------------------------------------------------------------
# BitsInteger / Bit / Nibble / Octet 纯 Python 描述符
#
# 这些描述符是纯 Python 类（不需要 Rust pyclass），通过 type name 识别。
# compile_schema 的 build_node_from_descriptor 通过 ``type(desc).__name__``
# 匹配到 "BitsIntegerDescriptor" 字符串，构建对应的 ``Node::BitsInteger``。
# （详见 compile.rs 的 build_bits_integer_node）
#
# 使用方式：必须在 Bitwise/BitStruct 域内使用。
# ---------------------------------------------------------------------------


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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``primitive.bits_integer`` 的唯一事实源派生视图；分派只看此 ID）。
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


# ---------------------------------------------------------------------------
# Bitwise 描述符
#
# ``Bitwise(subcon)`` 是核心包装器，将字节流转为 bit 流。neoconstruct 通过
# type name "BitwiseDescriptor" 识别，递归编译内部 subcon（bitwise=true 上下文），
# 包装为 ``Node::Bitwise(BitwiseNode)``。
#
# 使用方式：通常用户使用 ``BitStructMixin`` 而非显式 ``Bitwise``。
# 显式 ``Bitwise(subcon)`` 用于：在普通 Struct 中嵌入 bit 域字段。
# ---------------------------------------------------------------------------


class BitwiseDescriptor:
    """``Bitwise(subcon)`` 描述符。

    bit 域包装器：将字节流转为 bit 流，内部 subcon 在 bit 域内编译与执行。
    对应 Python construct 的 ``Bitwise``。

    ``_expr_params`` 协议返回空 dict：Bitwise 无表达式参数（subcon 由递归处理）。
    """

    __slots__ = ("subcon",)
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.bitwise`` 的唯一事实源派生视图；分派只看此 ID）。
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


# ---------------------------------------------------------------------------
# Padding / Bytewise / BitsSwapped / ByteSwapped 描述符
#
# - ``PaddingDescriptor``：根据编译期 ``bitwise`` 上下文编译为 ``BitPaddingNode``
#   （bit 域，pattern 严格 0x00/0x01）或 ``PaddingNode``（字节域）。
# - ``BytewiseDescriptor``：在 bit 域内重建字节流（``BytewiseNode``）。
# - ``BitsSwappedDescriptor`` / ``ByteSwappedDescriptor``：字节级 bit/字节反序变换
#   （``TransformNode`` with BitSwap/ByteSwap）。
# ---------------------------------------------------------------------------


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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.padding`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "wrappers.padding"

    def __init__(self, length, pattern=b"\x00"):
        """初始化 Padding 描述符。

        :param length: 填充长度。
        :param pattern: 填充模式（默认 ``b"\\x00"``）。Python construct 接受 bytes，
                        这里取首字节作为 int pattern。
        """
        self.length = _int_param(length, "length", "Padding")
        # pattern 在 Python construct 中是 bytes；这里取首字节作为 int 保留。
        # BL-03b：bytes-like（含 __bytes__/buffer）→ bytes 后取首字节；其它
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.bytewise`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.bits_swapped`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.byte_swapped`` 的唯一事实源派生视图；分派只看此 ID）。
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


# ---------------------------------------------------------------------------
# Array 描述符
#
# ``Array(count, subcon, discard=False)`` 是固定次数数组描述符，对应 Python
# construct 的 ``Array``。neoconstruct 通过 type name "ArrayDescriptor" 识别，
# 构建 ``Node::Array(ArrayNode)``。
#
# count 支持：
# - int 常量 → ``CountSource::Const``
# - FieldRef/ExprRef → ``CountSource::Expr``（从 expr_programs 取 "count" 键）
#
# 限制：inner subcon 暂不支持含表达式的子描述符
# （如 ``Array(N, Bytes(m))`` 中 ``m`` 是字段引用）。需将 inner 表达式
# 扁平化到字段层级（``m`` 必须是同 Struct 内已声明的 int 字段）。
# ---------------------------------------------------------------------------


class ArrayDescriptor:
    """``Array(count, subcon, discard=False)`` 描述符。

    固定次数数组：解析 ``count`` 个 ``subcon`` 元素到 Python list，
    或从 list 构建 ``count`` 个元素的字节序列。

    对应 Python construct 的 ``Array``。

    ``_expr_params`` 协议：当 ``count`` 是 int 时返回 ``{}``（跳过编译）；
    当 count 是 FieldRef/ExprRef 时返回 ``{"count": self.count}``（编译为 ExprOp 列表）。

    :param count: 元素数量（int 常量或 FieldRef/ExprRef 表达式）。
    :param subcon: 元素子构造器（描述符）。
    :param discard: 若为 True，解析时仍消耗流但不收集结果（返回空 list）。
    """

    __slots__ = ("count", "subcon", "discard")

    #: BL-07a：构造器 ID（Rust 注册表 ``arrays.array`` 的唯一事实源派生视图；仅类属性，
    #: 07b 起用于分派，当前不改编译行为）。
    __constructor_id__ = "arrays.array"

    def __init__(self, count, subcon, discard=False):
        """初始化 Array 描述符。

        :param count: 元素数量。
        :param subcon: 元素子构造器。
        :param discard: 是否丢弃解析结果。
        """
        self.count = _int_param(count, "count", "Array")
        self.subcon = subcon
        self.discard = discard

    @property
    def _expr_params(self):
        """表达式参数协议（与 BytesDescriptor._expr_params 同模式）。

        返回 ``{"count": self.count}``。当 count 是 int 时，
        ``_extract_and_compile_exprs`` 跳过编译；当 count 是 FieldRef/ExprRef 时
        编译为 ExprOp 列表。
        """
        if isinstance(self.count, int):
            return {}
        return {"count": self.count}

    def __repr__(self):
        return "Array(count={!r}, subcon={!r}, discard={!r})".format(
            self.count, self.subcon, self.discard
        )


def Array(count, subcon, discard=False):
    """创建一个 Array 描述符。

    固定次数数组。对应 Python construct 的 ``Array``。

    使用方式（count 为字段引用，``count`` 必须是同 Struct 内已声明的 int 字段）::

        @dataclass
        class Header(StructMixin):
            count: int = field(Int8ub)
            items: list = field(Array(count, Byte))

    运算符重载：``Byte[5]`` 等价于 ``Array(5, Byte)``（Python construct 推荐语法）。

    限制：inner subcon 不支持含表达式的子描述符（如
    ``Array(N, Bytes(m))``）。若需 inner 表达式，请将 inner 扁平化为
    独立字段。

    :param count: 元素数量（int 或 FieldRef/ExprRef 表达式）。
    :param subcon: 元素子构造器。
    :param discard: 若为 True，解析返回空 list 但仍消耗流。
    :return: ``ArrayDescriptor`` 实例。
    """
    return ArrayDescriptor(count, subcon, discard)


# ---------------------------------------------------------------------------
# GreedyRange 描述符
#
# ``GreedyRange(subcon, discard=False)`` 是读到流结束的数组描述符，对应 Python
# construct 的 ``GreedyRange``。neoconstruct 通过 type name "GreedyRangeDescriptor"
# 识别，构建 ``Node::GreedyRange(GreedyRangeNode)``。
#
# parse 终止条件：
# - 子构造器返回错误（EOF、字节不足等）：seek 回 fallback + 正常终止
# - StopField（StopIf 触发）：seek 回 fallback + 正常终止
# ---------------------------------------------------------------------------


class GreedyRangeDescriptor:
    """``GreedyRange(subcon, discard=False)`` 描述符。

    读到流结束的数组：解析零或多个 ``subcon`` 元素到 Python list，
    直到流末尾或子构造器解析失败。对应 Python construct 的 ``GreedyRange``。

    ``_expr_params`` 协议返回空 dict：GreedyRange 无表达式参数（无 count，
    subcon 由递归处理）。

    :param subcon: 元素子构造器（描述符）。
    :param discard: 若为 True，解析时仍消耗流但不收集结果（返回空 list）。
    """

    __slots__ = ("subcon", "discard")
    #: BL-07c-2：构造器 ID（Rust 注册表 ``arrays.greedy_range`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "arrays.greedy_range"

    def __init__(self, subcon, discard=False):
        """初始化 GreedyRange 描述符。

        :param subcon: 元素子构造器。
        :param discard: 是否丢弃解析结果。
        """
        self.subcon = subcon
        self.discard = discard

    # 类级别常量：GreedyRange 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "GreedyRange(subcon={!r}, discard={!r})".format(self.subcon, self.discard)


def GreedyRange(subcon, discard=False):
    """创建一个 GreedyRange 描述符。

    读到流结束的数组。对应 Python construct 的 ``GreedyRange``。

    使用方式::

        @dataclass
        class Packet(StructMixin):
            magic: int = field(Int8ub)
            payload: list = field(GreedyRange(Int8ub))  # 读到 EOF

    parse 行为：
    - 子构造器解析失败（如 EOF、字节不足）：seek 回最后一次成功位置，正常终止
    - StopIf 触发（StopField 哨兵）：正常终止

    限制：

    - sizeof 永远返回 ``SizeofError``（元素数量运行时未知）
    - 嵌套 ``GreedyRange(GreedyRange(...))`` 在 EOF 时会无限循环（与 Python
      construct 行为一致），属用户误用。请改用 ``GreedyRange(Array(N, ...))``
      或 ``Array(N, GreedyRange(...))``。

    :param subcon: 元素子构造器。
    :param discard: 若为 True，解析返回空 list 但仍消耗流。
    :return: ``GreedyRangeDescriptor`` 实例。
    """
    return GreedyRangeDescriptor(subcon, discard)


# ---------------------------------------------------------------------------
# PrefixedArray 描述符
#
# ``PrefixedArray(countfield, subcon)`` 是前缀长度数组描述符，对应 Python
# construct 的 ``PrefixedArray``。neoconstruct 通过 type name "PrefixedArrayDescriptor"
# 识别，构建 ``Node::PrefixedArray(PrefixedArrayNode)``。
#
# 与 Python 原版的关键差异：
# - neoconstruct 不依赖 FocusedSeq/Rebuild，而是独立 Node。
# - ``len_`` 辅助函数不实现。
# ---------------------------------------------------------------------------


class PrefixedArrayDescriptor:
    """``PrefixedArray(countfield, subcon)`` 描述符。

    前缀长度数组：先解析/构建 ``countfield`` 得到元素数量 ``count``，再循环 ``count``
    次 ``subcon`` 的解析/构建。对应 Python construct 的 ``PrefixedArray``。

    neoconstruct 用独立 Node 实现（不依赖 FocusedSeq/Rebuild）。

    ``_expr_params`` 协议返回空 dict：PrefixedArray 自身无表达式参数
    （countfield 与 subcon 内的表达式由编译期递归收集，v0.1.1 起支持）。

    :param countfield: 计数字段（描述符），常见 ``Int8ub`` / ``Int16ub`` / ``VarInt``。
                       build 时取 list 长度作为 countfield 的输入值。
    :param subcon: 元素子构造器（描述符）。
    """

    __slots__ = ("countfield", "subcon")
    #: BL-07c-2：构造器 ID（Rust 注册表 ``arrays.prefixed_array`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "arrays.prefixed_array"

    def __init__(self, countfield, subcon):
        """初始化 PrefixedArray 描述符。

        :param countfield: 计数字段（必须能产生/接收整数）。
        :param subcon: 元素子构造器。
        """
        self.countfield = countfield
        self.subcon = subcon

    # 类级别常量：PrefixedArray 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "PrefixedArray(countfield={!r}, subcon={!r})".format(
            self.countfield, self.subcon
        )


def PrefixedArray(countfield, subcon):
    """创建一个 PrefixedArray 描述符。

    前缀长度数组。对应 Python construct 的 ``PrefixedArray``。

    使用方式::

        @dataclass
        class Packet(StructMixin):
            items: list = field(PrefixedArray(Int8ub, Int32ub))
            # 等价于 Python：PrefixedArray(Byte, Int32ub)

    parse 行为：
    - 先解析 ``countfield`` 得到 count（必须是非负整数，否则 RangeError）
    - 循环 count 次解析 ``subcon``，返回 Python 原生 list（非 ListContainer）

    build 行为：
    - 取 list 长度，先 build ``countfield`` 写入长度
    - 遍历 list build ``subcon``
    限制：

    - sizeof 永远返回 ``SizeofError``（元素数量运行时未知）
    - count 超出 countfield 表示范围时由 countfield 节点自行报错

    :param countfield: 计数字段（描述符）。
    :param subcon: 元素子构造器。
    :return: ``PrefixedArrayDescriptor`` 实例。
    """
    return PrefixedArrayDescriptor(countfield, subcon)


# ---------------------------------------------------------------------------
# Index / StopIf 描述符
#
# - ``Index()``：取当前数组迭代下标（对应 Python construct 的 ``Index``）。
#   neoconstruct 中 IndexNode 是用户访问数组下标的唯一机制，
#   直接调 ``ctx.index()`` 读取，不走 ExprProgram。
#
# - ``StopIf(condfunc)``：早停信号（对应 Python construct 的 ``StopIf``）。
#   条件为 true 时抛 StopFieldError 哨兵，被外层 Struct / GreedyRange 捕获，
#   停止后续字段/迭代。
#   condfunc 支持：
#   - Python bool 常量（True/False）→ StopIfCondition::Always / Never
#   - FieldRef/ExprRef 表达式 → StopIfCondition::Expr
# ---------------------------------------------------------------------------


class IndexDescriptor:
    """``Index()`` 描述符。

    取当前数组迭代下标。对应 Python construct 的 ``Index``。

    必须在 ``Array`` / ``GreedyRange`` / ``RepeatUntil`` / ``PrefixedArray``
    内使用。在数组外使用时 parse 返回 ``None``（对齐 Python
    ``context.get("_index", None)``）。

    ``_expr_params`` 协议返回空 dict：Index 无表达式参数。
    """

    __slots__ = ()
    #: BL-07c-2：构造器 ID（Rust 注册表 ``arrays.index`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "arrays.index"

    # 类级别常量：Index 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "Index()"


def Index():
    """创建一个 Index 描述符。

    取当前数组迭代下标。对应 Python construct 的 ``Index``。

    使用方式::

        @dataclass
        class Item(StructMixin):
            i: int = rfield(Index())      # 当前下标
            v: int = field(Int8ub)

        @dataclass
        class Packet(StructMixin):
            items: list = field(Array(3, Item))

        Packet.parse(b"\\x01\\x02\\x03")
        # items = [Item(i=0, v=1), Item(i=1, v=2), Item(i=2, v=3)]

    在数组外使用时，``Index()`` parse 返回 ``None``：

    ::

        @dataclass
        class Top(StructMixin):
            idx: int = rfield(Index())    # 不在数组内，parse 得到 None

    在表达式中引用下标：先用 Index 字段声明，再用字段名引用::

        @dataclass
        class Item(StructMixin):
            i: int = rfield(Index())
            v: bytes = field(Bytes(i + 1))   # 引用字段名 i，编译为 [GetInt(0), Const(1), Add]

    :return: ``IndexDescriptor`` 实例。
    """
    return IndexDescriptor()


# ---------------------------------------------------------------------------
# Element 描述符
#
# ``Element()`` 是 RepeatUntil 终止表达式中"当前元素"的引用入口。
# 与 Index 字段平行（Index 是 Array 内"当前下标"引用入口）。
# 必须在 ``rfield()`` 中使用（RO 模式），声明在 RepeatUntil 字段之前。
# ---------------------------------------------------------------------------


class ElementDescriptor:
    """``Element()`` 描述符。

    RepeatUntil 终止表达式中"当前元素"的引用入口。无参数。

    必须在 ``rfield()`` 中使用（RO 模式），且必须声明在 RepeatUntil 字段之前。
    Element 字段在 Packet 实例中始终为 None（不持有真实数据）——其值由
    RepeatUntilNode 在迭代时通过 set_field_at 借用设置。

    与 Index 字段平行：用户面形式一致
    （``rfield(<构造器字段>())`` + 字段名引用），表达式系统输入类型保持纯粹
    （仅 ``_FieldDescriptor`` / ``_ExprRef`` / ``int``，不引入新 ExprOp 指令）。

    ``_expr_params`` 协议返回空 dict：Element 无表达式参数。
    """

    __slots__ = ()
    #: BL-07c-2：构造器 ID（Rust 注册表 ``arrays.element`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "arrays.element"

    # 类级别常量：Element 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "Element()"


def Element():
    """创建一个 Element 描述符。

    RepeatUntil 终止表达式中"当前元素"的引用入口。

    使用方式（在 RepeatUntil 终止表达式中引用当前元素）::

        @dataclass
        class Packet(StructMixin):
            e: int = rfield(Element())                # Element 字段
            payload: list = field(RepeatUntil(e > 5, Int8ub))

        Packet.parse(b"\\x01\\x02\\x06\\xAA")
        # Packet(e=None, payload=[1, 2, 6])    # 最后元素 6 满足 e > 5

    Element 字段在 Packet 实例中始终为 None（值由 RepeatUntilNode 借用设置）。

    限制：

    - 必须为 RO 模式（``rfield(Element())``），编译期校验
    - 必须声明在 RepeatUntil 字段之前（前序字段引用约束）
    - 同 Struct 内建议 ≤1 个 Element 字段（多个无意义）

    :return: ``ElementDescriptor`` 实例。
    """
    return ElementDescriptor()


class StopIfDescriptor:
    """``StopIf(condfunc)`` 描述符。

    早停信号：检查条件，条件为真时返回 ``StopFieldError`` 哨兵，
    被外层 ``Struct`` / ``GreedyRange`` 捕获，停止后续字段/迭代。

    对应 Python construct 的 ``StopIf``。

    ``_expr_params`` 协议：当 ``condfunc`` 是 bool 常量时返回 ``{}``（跳过编译）；
    当 condfunc 是 FieldRef/ExprRef 时返回 ``{"cond": self.condfunc}``（编译为 ExprOp 列表）。

    :param condfunc: 条件（``True`` / ``False`` / FieldRef / ExprRef 表达式）。
    """

    __slots__ = ("condfunc",)
    #: BL-07c-2：构造器 ID（Rust 注册表 ``arrays.stop_if`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "arrays.stop_if"

    def __init__(self, condfunc):
        """初始化 StopIf 描述符。

        :param condfunc: 条件。``True`` 永远停止（调试用），``False`` 永远不停止（调试用），
                         或 FieldRef/ExprRef 表达式（如 ``x == 0``）。
        """
        self.condfunc = condfunc

    @property
    def _expr_params(self):
        """表达式参数协议（与 ComputedDescriptor._expr_params 同模式）。

        返回 ``{"cond": self.condfunc}``。当 condfunc 是 bool 时，
        ``_extract_and_compile_exprs`` 跳过编译；当 condfunc 是 FieldRef/ExprRef 时
        编译为 ExprOp 列表。
        """
        if isinstance(self.condfunc, bool):
            return {}
        return {"cond": self.condfunc}

    def __repr__(self):
        return "StopIf({!r})".format(self.condfunc)


def StopIf(condfunc):
    """创建一个 StopIf 描述符。

    早停信号。对应 Python construct 的 ``StopIf``。

    使用方式（在 Struct 中）::

        @dataclass
        class Packet(StructMixin):
            x: int = field(Int8ub)
            stop = rfield(StopIf(x == 0))    # x 为 0 时停止
            y: int = field(Int8ub)           # 仅在 x != 0 时解析

        Packet.parse(b"\\x00")              # x=0, stop 触发，y 不解析
        # Packet(x=0, y=None)
        Packet.parse(b"\\x05\\x99")         # x=5, 不停, y=0x99
        # Packet(x=5, y=0x99)

    使用方式（在 GreedyRange 中）::

        @dataclass
        class Item(StructMixin):
            x: int = field(Int8ub)
            stop = rfield(StopIf(x == 0xFF))   # 0xFF 为终止符

        items = GreedyRange(Item)
        items.parse(b"\\x01\\x02\\xFF")
        # [Item(x=1), Item(x=2), Item(x=0xFF)]

    注：``StopIf`` 在 ``Array`` 内不捕获（Array 是固定次数，
    StopIf 在 Array 内是用户误用，错误向上传播）。

    :param condfunc: 条件（``True`` / ``False`` / 字段名引用表达式）。
    :return: ``StopIfDescriptor`` 实例。
    """
    return StopIfDescriptor(condfunc)


# ---------------------------------------------------------------------------
# RepeatUntil 描述符
#
# 设计约束：
# - 不接收 Python lambda/callable（终止逻辑必须是字段表达式，避免隐藏决策路径）
# - 第一参数 ``terminator``（统一使用"终止表达式"表述）
# - terminator 必须是字段表达式（``_FieldDescriptor`` / ``_ExprRef`` / ``int`` 组合），
#   编译为 ExprProgram，运行时零 FFI 求值
# ---------------------------------------------------------------------------


class RepeatUntilDescriptor:
    """``RepeatUntil(terminator, subcon, discard=False)`` 描述符。

    终止表达式数组：解析元素到 list 直到终止表达式求值非零（最后元素包含在内），
    或从 list 构建字节序列直到某元素满足终止表达式。对应 Python construct 的 ``RepeatUntil``。

    **EOF 行为契约**：终止表达式（哨兵）是组帧契约——必须在流内某元素处
    求值非零。若整流读尽（EOF）仍未出现满足元素，parse 显式报
    ``StreamError``（path 定位到首个失败元素索引）；**不是**像 GreedyRange
    那样在 EOF 优雅停止（"读到 EOF 停"是 GreedyRange 的语义，两者不可混）。
    build 侧对称：遍历完列表无元素满足终止表达式 → ``RepeatError``。

    :param terminator: 终止表达式（``_FieldDescriptor`` / ``_ExprRef`` /
                       ``int`` 组合）。必须引用同 Struct 中已声明的 Element 字段
                       （如 ``e > 5``，其中 ``e`` 是 ``rfield(Element())``）。
                       求值结果非零即终止。不接收 Python lambda / callable。
    :param subcon: 元素子构造器（描述符）。
    :param discard: 若为 True，parse 返回空 list 但仍消耗流。

    ``_expr_params`` 协议：

    - 返回 ``{"terminator": <expr>, "element_field_idx": <int>}``（编译期由
      ``set_compiled_expr_params`` 注入）。
    - ``terminator`` 是终止表达式（由 ``_compile_expr_tree`` 编译为 ExprOp 列表）。
    - ``element_field_idx`` 是终止表达式引用的 Element 字段在 Struct 中的索引
      （由 ``_compile_expr_tree`` 在编译时从表达式中提取的 GetInt 索引推导）。

    与 Python construct 的差异：

    - **不接收 Python lambda / callable**（避免隐藏决策路径）。
      字段表达式 VM 无法描述的终止逻辑（如 list 切片），用户须改用 Adapter
      （显式慢路径）。
    - **discard 语义简化**：discard 仅影响 parse 方向 list 收集；
      build 方向 discard 不影响终止表达式求值（终止表达式不接收 list 参数）。
    """

    __slots__ = ("terminator", "subcon", "discard", "_expr_params", "_element_field_idx")
    #: BL-07c-2：构造器 ID（Rust 注册表 ``arrays.repeat_until`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "arrays.repeat_until"

    def __init__(self, terminator, subcon, discard=False):
        """初始化 RepeatUntil 描述符。

        :param terminator: 终止表达式。
        :param subcon: 元素子构造器。
        :param discard: 是否丢弃解析结果。
        """
        # terminator 不能是 callable。
        # callable 包括 lambda / 函数 / 实现了 __call__ 的类实例。
        if callable(terminator):
            raise CompilationError(
                "RepeatUntil terminator must be a field expression "
                "(_FieldDescriptor / _ExprRef / int), not a Python callable. "
                "Example: RepeatUntil(e > 5, Int8ub) where 'e' is rfield(Element()). "
                "For complex termination logic depending on list/context, "
                "use Adapter (explicit slow path)."
            )
        self.terminator = terminator
        self.subcon = subcon
        self.discard = discard
        # _element_field_idx 由 _compile_expressions 在编译期填充（延迟设置）。
        self._element_field_idx = None
        # _expr_params 初始为 {"terminator": <expr>}，set_compiled_expr_params
        # 会替换为含 element_field_idx 的版本。
        self._expr_params = {"terminator": terminator}

    def set_compiled_expr_params(self, ops, element_field_idx, index_field_indices=None):
        """编译期由 _compile_expressions 调用，注入已编译的 ops 和 Element/Index 字段索引。

        :param ops: 编译后的 ExprOp 元组列表（如 ``[("getint", 0), ("const", 5), ("gt",)]``）。
        :param element_field_idx: Element 字段在 Struct 中的索引。
        :param index_field_indices: Index 字段索引列表（终止表达式中引用的 Index 字段，
                                     不含 element_field_idx）。每次迭代同步为当前下标。
        """
        self._element_field_idx = element_field_idx
        if index_field_indices is None:
            index_field_indices = []
        self._expr_params = {
            "terminator": ops,
            "element_field_idx": element_field_idx,
            "index_field_indices": index_field_indices,
        }

    def __repr__(self):
        return "RepeatUntil(terminator={!r}, subcon={!r}, discard={!r})".format(
            self.terminator, self.subcon, self.discard
        )


def RepeatUntil(terminator, subcon, discard=False):
    """创建一个 RepeatUntil 描述符。

    终止表达式数组。对应 Python construct 的 ``RepeatUntil``。

    使用方式（终止表达式引用 Element 字段）::

        @dataclass
        class Packet(StructMixin):
            e: int = rfield(Element())                # 当前元素引用入口
            payload: list = field(RepeatUntil(e > 5, Int8ub))

        Packet.parse(b"\\x01\\x02\\x06\\xAA")
        # Packet(e=None, payload=[1, 2, 6])    # 最后元素 6 满足 e > 5

    限制：

    - **不接收 Python lambda / callable**。如传入 callable,
      ``RepeatUntilDescriptor.__init__`` 立即抛 ``CompilationError``。
    - 终止表达式必须引用 Element 字段（编译期校验，否则 ``terminator must reference
      an Element field`` 错误）。
    - sizeof 永远返回 ``SizeofError``
    - inner subcon 不支持含表达式的子描述符（与 ``Array`` / ``Bitwise`` 同限制）

    字段表达式 VM 无法描述的终止逻辑（如 list 切片、字符串比较），
    用户须改用 Adapter（显式慢路径）。

    :param terminator: 终止表达式（引用 Element 字段）。
    :param subcon: 元素子构造器。
    :param discard: 若为 True，parse 返回空 list 但仍消耗流。
    :return: ``RepeatUntilDescriptor`` 实例。
    """
    return RepeatUntilDescriptor(terminator, subcon, discard)


# ---------------------------------------------------------------------------
# VarInt / ZigZag 描述符
#
# 这些描述符是纯 Python 类（不需要 Rust pyclass），通过 type name 识别。
# compile.rs 的 build_node_from_descriptor 通过 ``type(desc).__name__``
# 匹配到 "VarIntDescriptor" / "ZigZagDescriptor" 字符串，构建对应的 Node 变体。
#
# VarInt: LEB128 无符号变长整数（Google Protocol Buffers 编码）。
# ZigZag: 有符号变长整数（VarInt + ZigZag 数值变换）。
# ---------------------------------------------------------------------------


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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``primitive.varint`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "primitive.varint"

    # 类级别常量：VarInt 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "VarInt()"


# VarInt singleton（无参数，全局共享一个实例）。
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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``primitive.zigzag`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "primitive.zigzag"

    # 类级别常量：ZigZag 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "ZigZag()"


# ZigZag singleton（无参数，全局共享一个实例）。
ZigZag = ZigZagDescriptor()


# ---------------------------------------------------------------------------
# 整数别名（Byte / Short / Int / Long）
#
# 这 4 个是 Python 层别名到现有 FormatField 单例：
#   Byte  = Int8ub   (FormatField(">", "B"))
#   Short = Int16ub  (FormatField(">", "H"))
#   Int   = Int32ub  (FormatField(">", "L") → PythonFormat::UnsignedInt32Big)
#   Long  = Int64ub  (FormatField(">", "Q"))
# 零 Rust 改动，仅在 Python wrapper 模块加 alias。
# ---------------------------------------------------------------------------
try:
    Byte = Int8ub
    Short = Int16ub
    Int = Int32ub
    Long = Int64ub
    # Python construct 兼容别名（Half/Single/Double，可选）
    Half = Float16b
    Single = Float32b
    Double = Float64b
except NameError:  # pragma: no cover - 仅在扩展未构建时触发
    pass


# ---------------------------------------------------------------------------
# Strings 描述符（6 个）
#
# 这些描述符是纯 Python 类（不需要 Rust pyclass），通过 type name 识别。
# compile.rs 的 build_node_from_descriptor 通过 ``type(desc).__name__``
# 匹配到 "CStringDescriptor" / "GreedyStringDescriptor" / ... 字符串，
# 构建对应的 Node 变体（详见 compile.rs 对应分支）。
#
# **编码字符串（encoding）**：用户传入字符串（如 ``"utf8"`` / ``"utf_16_le"``），
# Rust 编译期调 ``Encoding::from_user_str`` 解析为 ``Encoding`` enum。
# 不接受无后缀编码（``utf16``/``utf32`` 等），错误信息引导用户用显式 _le/_be。
#
# **length 字段（PaddedString）**：可为 int 或 FieldRef/ExprRef 表达式，
# 与 BytesDescriptor 同模式（``_expr_params`` 协议）。
#
# 与 Python construct 的差异：
#
# - **StringEncoded 不实现为 Node**：兼容别名一调用即抛 StringError（_errors.py）
# - **无后缀编码拒绝**：``utf16``/``utf_16``/``u16``/``utf32``/``utf_32``/``u32``
#   在编译期被拒绝，引导用户改用 ``utf_16_le`` / ``utf_16_be`` 等
# ---------------------------------------------------------------------------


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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``strings.cstring`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``strings.greedy_string`` 的唯一事实源派生视图；分派只看此 ID）。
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
    - FieldRef/ExprRef → BytesLength::Expr（从 expr_programs 取 "length" 键）

    ``_expr_params`` 协议：当 ``length`` 是 int 时返回 ``{}``（跳过编译）；
    当 length 是 FieldRef/ExprRef 时返回 ``{"length": self.length}``（编译为 ExprOp 列表）。

    :param length: 总长度（含数据 + pad），int 或表达式。
    :param encoding: 编码字符串。
    """

    __slots__ = ("length", "encoding")
    #: BL-07c-1：构造器 ID（Rust 注册表 ``strings.padded_string`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``strings.pascal_string`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``strings.null_terminated`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-1：构造器 ID（Rust 注册表 ``strings.null_stripped`` 的唯一事实源派生视图；分派只看此 ID）。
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


# ---------------------------------------------------------------------------
# 内置 Adapter 描述符（Subconstruct / Peek / RawCopy / Rebuild / Pass）
#
# 这些描述符是纯 Python 类（不需要 Rust pyclass），通过 type name 识别。
# compile_schema 的 build_node_from_descriptor 通过 ``type(desc).__name__``
# 匹配到对应的 Node 变体（详见 compile.rs 对应分支）。
#
# 双层分工：
# - **内置 Adapter**（本节 5 个）：Rust Node 变体，性能 ≥10x（用户主动选具体名）
# - **用户面 Adapter**（_adapters.py）：Python 类，用户继承写 _decode/_encode
#   性能不设硬门禁（用户主动接受 Python 层解码开销）
# ---------------------------------------------------------------------------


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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.subconstruct`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.peek`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.raw_copy`` 的唯一事实源派生视图；分派只看此 ID）。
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
    指令列表，存入 expr_programs 的 "func" 键（与 ComputedDescriptor 同模式）。

    限制：func 必须是字段表达式
    （FieldRef/ExprRef/int 组合），**不接收 Python callable/lambda**
    （与 RepeatUntil 同约束）。
    """

    __slots__ = ("subcon", "func")
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.rebuild`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.pass`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "wrappers.pass"

    _expr_params = {}

    def __repr__(self):
        return "Pass()"


# Pass singleton（与 GreedyBytes 单例同模式）。
# Pass 无参数，全局共享一个实例即可。
Pass = PassDescriptor()


# ---------------------------------------------------------------------------
# Streams 描述符（Seek / Pointer / Prefixed）
#
# 这些描述符是纯 Python 类（不需要 Rust pyclass），通过 type name 识别。
# compile.rs 的 build_node_from_descriptor 通过 ``type(desc).__name__``
# 匹配到 "SeekDescriptor" / "PointerDescriptor" / "PrefixedDescriptor" 字符串，
# 构建对应的 Node 变体（详见 compile.rs 对应分支）。
#
# - SeekDescriptor：at（int 或 FieldRef/ExprRef）+ whence（int 0/1/2）
# - PointerDescriptor：offset（int 或表达式）+ subcon + relativeOffset（bool）+ stream（None）
# - PrefixedDescriptor：lengthfield + subcon + includelength（bool）
# ---------------------------------------------------------------------------


class SeekDescriptor:
    """``Seek(at, whence=0)`` 描述符。

    流定位节点：parse/build 执行 ``stream.seek(at, whence)``。
    对应 Python construct 的 ``Seek``（core.py L4594）。

    parse 返回新位置（PyLong）；build 接受任意输入（``flagbuildnone=True`` 兼容）；
    sizeof 永远返回 ``SizeofError``。

    ``_expr_params`` 协议：当 ``at`` 是 int 时返回 ``{}``（跳过编译）；
    当 at 是 FieldRef/ExprRef 时返回 ``{"at": self.at}``（编译为 ExprOp 列表）。

    :param at: 定位偏移（int 常量或 FieldRef/ExprRef 表达式）。可为负（whence=2 时）。
    :param whence: 定位参考点（0=Start / 1=Current / 2=End，默认 0）。
    """

    __slots__ = ("at", "whence")
    #: BL-07c-2：构造器 ID（Rust 注册表 ``streams.seek`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "streams.seek"

    def __init__(self, at, whence=0):
        """初始化 Seek 描述符。

        :param at: 定位偏移。
        :param whence: 0/1/2（默认 0）。
        """
        self.at = _int_param(at, "at", "Seek")
        self.whence = _int_param(whence, "whence", "Seek")

    @property
    def _expr_params(self):
        """表达式参数协议（与 BytesDescriptor._expr_params 同模式）。

        返回 ``{"at": self.at}``。当 at 是 int 时跳过编译；
        当 at 是 FieldRef/ExprRef 时编译为 ExprOp 列表。
        """
        if isinstance(self.at, int) and not isinstance(self.at, bool):
            return {}
        return {"at": self.at}

    def __repr__(self):
        return "Seek(at={!r}, whence={!r})".format(self.at, self.whence)


def Seek(at, whence=0):
    """创建一个 Seek 描述符。

    流定位节点。对应 Python construct 的 ``Seek``。

    使用方式（在 Sequence 内）::

        from neoconstruct import Sequence, Seek, Bytes
        d = Sequence(Bytes(10), Seek(5), Bytes(1))
        # parse 跳到 pos=5，再读 1 字节

    使用方式（whence=2，从 EOF 向前）::

        d = Sequence(Seek(-2, 2), Bytes(1))
        # 从末尾退 2 字节再读

    使用方式（表达式 at，``offset`` 必须是同 Struct 内已声明的 int 字段）::

        @dataclass
        class P(StructMixin):
            offset: int = field(Int8ub)
            pos: int = field(Seek(offset))
            tail: bytes = field(Bytes(1))

    :param at: 定位偏移（int 或 FieldRef/ExprRef 表达式）。
    :param whence: 0=Start / 1=Current / 2=End（默认 0）。
    :return: ``SeekDescriptor`` 实例。
    """
    return SeekDescriptor(at, whence)


class PointerDescriptor:
    """``Pointer(offset, subcon, stream=None, relativeOffset=False)`` 描述符。

    绝对偏移读写节点：seek 到 ``offset`` 处理 ``subcon``，再 seek 回原位置
    （不占主流位置）。对应 Python construct 的 ``Pointer``（core.py L4384）。

    whence 自动计算（对齐 Python ``_pointer_seek``，core.py L4421-4424）：

    - ``relativeOffset=True`` → whence=Current（相对定位）
    - ``relativeOffset=False`` + ``offset >= 0`` → whence=Start（绝对定位）
    - ``relativeOffset=False`` + ``offset < 0`` → whence=End（从 EOF 向前）

    ``_expr_params`` 协议：当 ``offset`` 是 int 时返回 ``{}``；当 offset 是
    FieldRef/ExprRef 时返回 ``{"offset": self.offset}``（编译为 ExprOp 列表）。

    :param offset: 偏移（int 常量或 FieldRef/ExprRef 表达式，可为负）。
    :param subcon: 被偏移处理的子构造器（描述符）。
    :param stream: 换流参数。**不支持**（非 None 编译期拒绝，已知限制）。
    :param relativeOffset: 若 True，offset 解释为相对当前位置；否则绝对（默认 False）。
    """

    __slots__ = ("offset", "subcon", "stream", "relativeOffset")
    #: BL-07c-2：构造器 ID（Rust 注册表 ``streams.pointer`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "streams.pointer"

    def __init__(self, offset, subcon, stream=None, relativeOffset=False):
        """初始化 Pointer 描述符。

        :param offset: 偏移。
        :param subcon: 子构造器。
        :param stream: 换流（不支持，必须 None）。
        :param relativeOffset: 是否相对当前位置。
        """
        self.offset = _int_param(offset, "offset", "Pointer")
        self.subcon = subcon
        self.stream = stream
        self.relativeOffset = relativeOffset

    @property
    def _expr_params(self):
        """表达式参数协议（与 BytesDescriptor._expr_params 同模式）。

        返回 ``{"offset": self.offset}``。当 offset 是 int 时跳过编译；
        当 offset 是 FieldRef/ExprRef 时编译为 ExprOp 列表。
        """
        if isinstance(self.offset, int) and not isinstance(self.offset, bool):
            return {}
        return {"offset": self.offset}

    def __repr__(self):
        return "Pointer(offset={!r}, subcon={!r}, relativeOffset={!r})".format(
            self.offset, self.subcon, self.relativeOffset
        )


def Pointer(offset, subcon, stream=None, relativeOffset=False):
    """创建一个 Pointer 描述符。

    绝对偏移读写节点。对应 Python construct 的 ``Pointer``。

    使用方式（正 offset 绝对定位）::

        from neoconstruct import Pointer, Bytes
        d = Pointer(8, Bytes(1))
        d.parse(b"abcdefghijkl")  # → b"i"（位置 8 的字节）
        d.build(b"Z")             # → b'\\x00'*8 + b'Z'（零填充到位置 8）

    使用方式（负 offset 从 EOF）::

        d = Pointer(-2, Bytes(1))
        d.parse(b"abcdefgh")      # → b"g"（倒数第 2 字节）

    使用方式（relativeOffset=True）::

        from neoconstruct import Sequence
        ds = Sequence(Bytes(3), Pointer(2, Bytes(1), relativeOffset=True))
        # Bytes(3) 后 tell=3，Pointer 相对 +2 → pos=5

    使用方式（Struct 内 Pointer 不占主流位置，原版 construct 写法）::

        from construct import Struct
        d = Struct("ptr"/Pointer(5, Bytes(1)), "direct"/Bytes(1))
        result = d.parse(b"01234Xy")
        # result.ptr == b"X"（位置 5）
        # result.direct == b"0"（Pointer 已 seek 回 0）

    限制：

    - **stream 参数不支持**（换流）。非 None 编译期拒绝。
    - **在 Bitwise 域内行为未定义**（bit API 不感知 pos）。

    :param offset: 偏移（int 或 FieldRef/ExprRef 表达式）。
    :param subcon: 子构造器。
    :param stream: 换流（不支持，必须 None）。
    :param relativeOffset: 是否相对当前位置（默认 False）。
    :return: ``PointerDescriptor`` 实例。
    """
    return PointerDescriptor(offset, subcon, stream, relativeOffset)


class PrefixedDescriptor:
    """``Prefixed(lengthfield, subcon, includelength=False)`` 描述符。

    长度前缀子流节点：``lengthfield`` 给出字节数，``subcon`` 在该子流上处理。
    对应 Python construct 的 ``Prefixed``（core.py L4862）。

    parse 行为：lengthfield.parse → 得 length → ``stream.read(length)`` 取子切片 →
    ``subcon.parse(子流)``。
    build 行为：创建 temp BuildStream → subcon.build → ``lengthfield.build(len)`` →
    写 data 到主流。

    ``_expr_params`` 协议返回空 dict：Prefixed 自身无表达式参数
    （lengthfield 与 subcon 内的表达式由编译期递归收集，v0.1.1 起支持）。

    与 ``PrefixedArray`` 的区别：PrefixedArray 的 lengthfield 是**元素计数**，
    parse 循环 N 次 inner.parse；Prefixed 的 lengthfield 是**字节计数**，
    parse 读 N 字节作为子流。

    :param lengthfield: 长度字段（描述符），常见 ``VarInt`` / ``Int16ub`` / ``Byte``。
    :param subcon: 子构造器（在子流上 parse/build）。
    :param includelength: 若 True，length 含 lengthfield 自身大小（默认 False）。
    """

    __slots__ = ("lengthfield", "subcon", "includelength")
    #: BL-07c-2：构造器 ID（Rust 注册表 ``streams.prefixed`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "streams.prefixed"

    def __init__(self, lengthfield, subcon, includelength=False):
        """初始化 Prefixed 描述符。

        :param lengthfield: 长度字段。
        :param subcon: 子构造器。
        :param includelength: 是否包含 lengthfield 自身大小。
        """
        self.lengthfield = lengthfield
        self.subcon = subcon
        self.includelength = includelength

    # 类级别常量：Prefixed 无表达式参数（lengthfield/subcon 由递归处理）。
    _expr_params = {}

    def __repr__(self):
        return "Prefixed(lengthfield={!r}, subcon={!r}, includelength={!r})".format(
            self.lengthfield, self.subcon, self.includelength
        )


def Prefixed(lengthfield, subcon, includelength=False):
    """创建一个 Prefixed 描述符。

    长度前缀子流节点。对应 Python construct 的 ``Prefixed``。

    使用方式（基本）::

        from neoconstruct import Prefixed, Byte, Bytes
        d = Prefixed(Byte, Bytes(3))
        d.parse(b"\\x03abc")    # → b"abc"
        d.build(b"abc")         # → b"\\x03abc"

    使用方式（includelength=True）::

        from neoconstruct import Prefixed, Int16ub, GreedyBytes
        d = Prefixed(Int16ub, GreedyBytes, includelength=True)
        d.parse(b"\\x00\\x05abc")   # lengthfield=5，减 Int16ub sizeof=2 → 子流 3 字节

    使用方式（VarInt 前缀）::

        from neoconstruct import Prefixed, VarInt, GreedyRange, Int32ul
        d = Prefixed(VarInt, GreedyRange(Int32ul))

    与 ``PrefixedArray`` 的区别：

    - ``PrefixedArray(Byte, Item)``：Byte 是**元素计数**，循环 N 次 Item.parse
    - ``Prefixed(Byte, Item)``：Byte 是**字节计数**，读 N 字节作为子流

    限制：

    - sizeof = lengthfield.sizeof + subcon.sizeof（subcon 必须 static size）

    :param lengthfield: 长度字段（描述符）。
    :param subcon: 子构造器。
    :param includelength: 是否包含 lengthfield 自身大小（默认 False）。
    :return: ``PrefixedDescriptor`` 实例。
    """
    return PrefixedDescriptor(lengthfield, subcon, includelength)


# ---------------------------------------------------------------------------
# Const / Default / Check 描述符
#
# 这些描述符是纯 Python 类（不需要 Rust pyclass），通过 type name 识别。
# compile.rs 的 build_node_from_descriptor 通过 ``type(desc).__name__``
# 匹配到 "ConstDescriptor" / "DefaultDescriptor" / "CheckDescriptor" 字符串，
# 构建对应的 Node 变体（详见 compile.rs 对应分支）。
#
# - ConstDescriptor：value（任意 Python 对象，常为 int/bytes/str）+ subcon
#   subcon 缺省时若 value 是 bytes，自动推断为 Bytes(len(value))。
# - DefaultDescriptor：value（FieldRef/ExprRef/int）+ subcon
#   value 编译为 ExprProgram（与 Rebuild func 同模式）。
# - CheckDescriptor：func（FieldRef/ExprRef/int，编译为 ExprProgram）
#   约定作为 RO 字段使用（rfield 包装）。
# ---------------------------------------------------------------------------


class ConstDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``readonly.const`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "readonly.const"
    """``Const(value, subcon=None)`` 描述符。

    常量字段：parse 校验子解析结果 == value；build 用 value（忽略 obj）。

    对应 Python construct 的 ``Const``（core.py L2808）。Python 中
    ``Const(b"IHDR")`` 会自动用 ``Bytes(4)`` 作为 subcon（针对 bytes value）。

    - parse：inner.parse → ``obj == value`` 检查 → 不等抛 ``ConstError``
    - build：obj is None 或 obj == value → inner.build(value)；否则 ``ConstError``
    - sizeof：转发 inner.sizeof

    ``_expr_params`` 协议返回空 dict：Const 自身无表达式参数
    （value 是常量对象，subcon 由递归处理）。

    :param value: 期望值（int / bytes / str 等任意 Python 对象）。
    :param subcon: 子构造器（描述符）。None 时根据 value 类型推断。
    """

    __slots__ = ("value", "subcon")

    _expr_params = {}

    def __init__(self, value, subcon=None):
        """初始化 Const 描述符。

        :param value: 期望值。
        :param subcon: 子构造器。None 时根据 value 推断（bytes → Bytes(len)）。
        """
        value = _const_value(value)
        if subcon is None:
            # value 是 bytes 但 subcon 缺省 → Bytes(len(value))
            if isinstance(value, bytes):
                subcon = Bytes(len(value))
            else:
                # value 非 bytes 且 subcon 缺省 → 编译期错误
                raise CompilationError(
                    "Const requires explicit subcon when value is not bytes, "
                    "e.g. Const(255, Int32ub)"
                )
        self.value = value
        self.subcon = subcon

    def __repr__(self):
        return "Const({!r}, subcon={!r})".format(self.value, self.subcon)


def Const(value, subcon=None):
    """创建一个 Const 描述符。

    常量字段。对应 Python construct 的 ``Const``（core.py L2808）。

    使用方式（bytes value，subcon 自动推断）::

        from neoconstruct import Const

        # 等价于 Const(b"IHDR", Bytes(4))
        c = Const(b"IHDR")
        c.parse(b"IHDR")   # → b"IHDR"
        c.parse(b"JPEG")   # → ConstError

    使用方式（int value，显式 subcon）::

        from neoconstruct import Const, Int32ub

        c = Const(255, Int32ub)
        c.build(None)      # → b'\\xff\\x00\\x00\\x00'
        c.build(255)       # → b'\\xff\\x00\\x00\\x00'
        c.build(256)       # → ConstError

    使用方式（Struct 内 magic header）::

        @dataclass
        class PNG(StructMixin):
            magic: bytes = field(Const(b"\\x89PNG\\r\\n\\x1a\\n"))

    :param value: 期望值（任意 Python 对象）。
    :param subcon: 子构造器（None 时根据 value 类型推断）。
    :return: ``ConstDescriptor`` 实例。
    """
    return ConstDescriptor(value, subcon=subcon)


class DefaultDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``readonly.default`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "readonly.default"
    """``Default(subcon, value)`` 描述符。

    默认值字段：build 时 obj 为 None 则用 value 表达式求值；parse 转发 inner。

    对应 Python construct 的 ``Default``（core.py L3030）。

    - parse：转发 inner.parse
    - build：obj is None → 求值 value ExprProgram → inner.build；否则 inner.build(obj)
    - sizeof：转发 inner.sizeof

    ``_expr_params`` 协议返回 ``{"value": self.value}``：编译期将 value 翻译为
    ExprOp 列表（int 常量也包装为单条 Const，与 Rebuild func 同模式）。

    限制：value 必须是字段表达式
    （FieldRef/ExprRef/int 组合），**不接收 Python callable/lambda**
    （与 Rebuild 同约束）。

    :param subcon: 子构造器（描述符）。
    :param value: 默认值（int 常量或 FieldRef/ExprRef 表达式，**不接受 callable**）。
    """

    __slots__ = ("subcon", "value")

    def __init__(self, subcon, value):
        """初始化 Default 描述符。

        :param subcon: 子构造器。
        :param value: 默认值（int 或 FieldRef/ExprRef）。
        """
        self.subcon = subcon
        self.value = value

    @property
    def _expr_params(self):
        """表达式参数协议（与 RebuildDescriptor._expr_params 同模式）。

        返回 ``{"value": self.value}``。int 常量也走表达式路径（包装为 Const）。
        """
        return {"value": self.value}

    def __repr__(self):
        return "Default({!r}, {!r})".format(self.subcon, self.value)


def Default(subcon, value):
    """创建一个 Default 描述符。

    默认值字段。对应 Python construct 的 ``Default``（core.py L3030）。

    使用方式（常量默认值）::

        from neoconstruct import Default, Byte

        d = Default(Byte, 0)
        d.build(None)    # → b'\\x00'（用默认值 0）
        d.build(5)       # → b'\\x05'（用 obj）

    使用方式（字段引用表达式）::

        @dataclass
        class P(StructMixin):
            count: int = field(Byte)
            padded: int = field(Default(Byte, count))   # padded 默认 = count

        P(count=5).build()         # → b'\\x05\\x05'（padded 用 count）
        P(count=5, padded=9).build()  # → b'\\x05\\x09'（padded 用 obj）

    限制：

    - **不接收 Python callable / lambda**（同 Rebuild）。如传入 callable，
      编译期无法转换为 ExprOp，会报 CompilationError。

    :param subcon: 子构造器。
    :param value: 默认值（int 或 FieldRef/ExprRef 表达式）。
    :return: ``DefaultDescriptor`` 实例。
    """
    return DefaultDescriptor(subcon, value)


class CheckDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``readonly.check`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "readonly.check"
    """``Check(func)`` 描述符。

    断言检查：parse/build 求值表达式，非真抛 ``CheckError``。sizeof 恒为 0。

    对应 Python construct 的 ``Check``（core.py L3081）。

    **必须作为 RO 字段使用**（``rfield(Check(...))``，与 Computed 同类）。

    ``_expr_params`` 协议返回 ``{"func": self.func}``：编译期将 func 翻译为 ExprOp 列表
    （与 ComputedDescriptor / RebuildDescriptor 同模式）。

    限制：func 必须是字段表达式
    （FieldRef/ExprRef/int 组合），**不接收 Python callable/lambda**
    （与 Rebuild 同约束）。

    :param func: 断言表达式（int 或 FieldRef/ExprRef 组合，**不接受 callable**）。
    """

    __slots__ = ("func",)

    def __init__(self, func):
        """初始化 Check 描述符。

        :param func: 断言表达式（int 或 FieldRef/ExprRef）。
        """
        self.func = func

    @property
    def _expr_params(self):
        """表达式参数协议（与 ComputedDescriptor._expr_params 同模式）。"""
        return {"func": self.func}

    def __repr__(self):
        return "Check({!r})".format(self.func)


def Check(func):
    """创建一个 Check 描述符。

    断言检查。对应 Python construct 的 ``Check``（core.py L3081）。

    使用方式（必须作为 RO 字段，用 ``rfield`` 包装；func 是字段表达式）::

        @dataclass
        class P(StructMixin):
            width: int = field(Byte)
            height: int = field(Byte)
            _check: None = rfield(Check(width * height > 0))

        P.parse(b"\\x02\\x03")   # → P(width=2, height=3)
        # Check(width == 0) 表达式不满足 → CheckError

    限制：

    - **不接收 Python callable / lambda**（同 Computed）。如传入 callable，
      编译期无法转换为 ExprOp，会报 CompilationError。
    - 必须作为 RO 字段使用（``rfield(Check(...))``）。

    :param func: 断言表达式（int 或 FieldRef/ExprRef 组合）。
    :return: ``CheckDescriptor`` 实例。
    """
    return CheckDescriptor(func)


# ---------------------------------------------------------------------------
# Terminated / Probe 描述符
#
# - TerminatedDescriptor：singleton，无参数。parse 时校验 stream EOF。
# - ProbeDescriptor：into（None 或字段名 str）+ lookahead（None 或 int）。
#   into 用字段名（FieldName）而非 ExprProgram。
# ---------------------------------------------------------------------------


class TerminatedDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``readonly.terminated`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "readonly.terminated"
    """``Terminated`` 描述符（singleton）。

    EOF 断言：parse 时若 stream 未到 EOF 抛 ``TerminatedError``。
    对应 Python construct 的 ``Terminated``（core.py L4727）。

    主要用于 Struct 末尾校验已消费所有字节（防止解析漏字节）。

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ()

    _expr_params = {}

    def __repr__(self):
        return "Terminated()"


# Terminated singleton（与 GreedyBytes / Pass 同模式）。
Terminated = TerminatedDescriptor()


class ProbeDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``readonly.probe`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "readonly.probe"
    """``Probe(into=None, lookahead=None)`` 描述符。

    调试探针：parse/build/sizeof 时打印 path + 可选 stream peek + 可选 context dump。
    对应 Python construct 的 ``Probe``（debug.py L6）。

    ``_expr_params`` 协议返回空 dict：Probe 无表达式参数
    （into 是字段名引用而非 FieldRef/ExprRef 表达式）。

    :param into: 可选字段名（任意类型字段），None 表示打印整个 context。
    :param lookahead: 可选 peek 字节数（int），None 表示不 peek。
    """

    __slots__ = ("into", "lookahead")

    _expr_params = {}

    def __init__(self, into=None, lookahead=None):
        """初始化 Probe 描述符。

        :param into: 可选字段名（str）。
        :param lookahead: 可选 peek 字节数（int）。
        """
        self.into = into
        self.lookahead = _opt_int_param(lookahead, "lookahead", "Probe")

    def __repr__(self):
        return "Probe(into={!r}, lookahead={!r})".format(self.into, self.lookahead)


def Probe(into=None, lookahead=None):
    """创建一个 Probe 描述符。

    调试探针。对应 Python construct 的 ``Probe``（debug.py L6）。

    使用方式（无参数，打印整个 context）::

        @dataclass
        class P(StructMixin):
            a: int = field(Byte)
            _probe: None = rfield(Probe())     # parse 时打印 {a: ...}
            b: int = field(Byte)

    使用方式（指定字段名，打印该字段值）::

        Probe(into="a")    # parse 时打印 P.a 的值

    使用方式（peek stream）::

        Probe(lookahead=4)    # parse 时额外 hex 打印下 4 字节

    与 Python construct 的差异：

    - Python ``Probe(lambda ctx: expr)`` 支持任意 callable。neoconstruct 仅支持
      字段名（``Probe(into="field_name")``），不支持 callable。
    - 用户需要打印复杂表达式结果时，应先用 ``Computed(expr)`` 字段，再 ``Probe(into=...)``。

    :param into: 可选字段名（str），None 表示打印整个 context。
    :param lookahead: 可选 peek 字节数（int），None 表示不 peek。
    :return: ``ProbeDescriptor`` 实例。
    """
    return ProbeDescriptor(into=into, lookahead=lookahead)


# ---------------------------------------------------------------------------
# Aligned 描述符
#
# AlignedDescriptor：modulus（int 或 FieldRef/ExprRef）+ subcon + pattern（1-byte bytes）。
# modulus 表达式路径走 ExprProgram（与 SeekDescriptor at 同模式）。
# pattern 编译期校验 len == 1。
# ---------------------------------------------------------------------------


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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.aligned`` 的唯一事实源派生视图；分派只看此 ID）。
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


# ---------------------------------------------------------------------------
# Hex / HexDump 描述符
#
# Hex/HexDump 是 construct 核心库内置 Adapter（非用户自定义），在 neoconstruct 中
# 实现为 Rust Node（非 AdapterCallbackNode）。
# ---------------------------------------------------------------------------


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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.hex`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.hex_dump`` 的唯一事实源派生视图；分派只看此 ID）。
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


# ---------------------------------------------------------------------------
# Checksum 描述符
#
# ChecksumDescriptor 双轨方案：
#
# - hashfunc：``HashAlgo`` enum（零拷贝）或 Python callable（兼容）
# - bytes_source：start/end 表达式（StreamRange）或 bytesfunc_name 字段引用（ContextBytes）
#
# compile.rs 通过 ``type(hashfunc).__name__ == "HashAlgo"`` 识别 enum 类型，
# 按 ``.name`` 取算法名编译为 ``BuiltinHash`` 变体。
# ---------------------------------------------------------------------------


class ChecksumDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``readonly.checksum`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "readonly.checksum"
    """``Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)`` 描述符。

    校验和节点：parse 校验 hash，build 计算 hash。
    对应 Python construct 的 ``Checksum``（core.py L5532）。

    neoconstruct 扩展双轨方案：

    - **内置哈希路径**（推荐零拷贝）：``HashAlgo`` enum + ``start/end`` 表达式
    - **Python callable 路径**（Python 原版兼容）：callable + ``bytesfunc`` 字段引用

    parse 行为：

    1. ``checksumfield.parse(stream)`` 得到 ``hash1``
    2. 根据 bytes_source 取数据：
       - StreamRange：``stream.slice(start, end)`` 零拷贝切片
       - ContextBytes：``context[bytesfunc]`` 取 bytes 字段
    3. 根据 hashfunc 计算：
       - BuiltinHash：Rust crate 计算（零拷贝）
       - Python callable：FFI 回调计算
    4. ``hash1 == hash2``？等则返回 ``hash1``，不等抛 ``ChecksumError``

    build 行为：计算 ``hash2`` → ``checksumfield.build(hash2)``。

    ``_expr_params`` 协议：StreamRange 模式返回 ``{"start": ..., "end": ...}``；
    ContextBytes 模式返回 ``{}``（bytesfunc 是字段名引用，不需要表达式编译）。

    :param checksumfield: 校验字段（描述符，通常 ``Bytes(32)`` / ``Bytes(64)``）。
    :param hashfunc: ``HashAlgo`` enum（推荐）或 Python callable（兼容）。
    :param bytesfunc: ContextBytes 模式的字段名（str）。
    :param start: StreamRange 模式的起始偏移（int 或 FieldRef/ExprRef）。
    :param end: StreamRange 模式的结束偏移（int 或 FieldRef/ExprRef）。
    """

    __slots__ = ("checksumfield", "hashfunc", "bytesfunc", "start", "end")

    def __init__(self, checksumfield, hashfunc, bytesfunc=None, start=None, end=None):
        """初始化 Checksum 描述符。

        :param checksumfield: 校验字段描述符。
        :param hashfunc: HashAlgo enum 或 callable。
        :param bytesfunc: ContextBytes 字段名（str）。
        :param start: StreamRange 起始偏移。
        :param end: StreamRange 结束偏移。
        """
        self.checksumfield = checksumfield
        # BL-03b：hashfunc 必须是 HashAlgo 成员或 callable（不调用）。
        if not isinstance(hashfunc, HashAlgo):
            _callable_param(hashfunc, "hashfunc", "Checksum")
        self.hashfunc = hashfunc
        self.bytesfunc = bytesfunc
        self.start = start
        self.end = end

        # 校验：bytesfunc 与 start/end 必须二选一
        if bytesfunc is None and (start is None or end is None):
            raise CompilationError(
                "Checksum requires either bytesfunc (ContextBytes mode) "
                "or both start and end (StreamRange mode)"
            )
        if bytesfunc is not None and (start is not None or end is not None):
            raise CompilationError(
                "Checksum bytesfunc and start/end are mutually exclusive"
            )

    @property
    def _expr_params(self):
        """表达式参数协议。

        StreamRange 模式：返回 ``{"start": ..., "end": ...}`` 编译为 ExprOp 列表。
        ContextBytes 模式：返回 ``{}``（bytesfunc 是字段名引用，不编译）。
        """
        if self.start is not None and self.end is not None:
            return {"start": self.start, "end": self.end}
        return {}

    @property
    def bytesfunc_name(self):
        """ContextBytes 模式：返回字段名（供 compile.rs 读取）。"""
        return self.bytesfunc

    @property
    def start_expr(self):
        """StreamRange 模式：返回 start 表达式（供 compile.rs hasattr 检测）。"""
        return self.start

    @property
    def end_expr(self):
        """StreamRange 模式：返回 end 表达式（供 compile.rs hasattr 检测）。"""
        return self.end

    def __repr__(self):
        return "Checksum(checksumfield={!r}, hashfunc={!r})".format(
            self.checksumfield, self.hashfunc
        )


def Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None):
    """创建一个 Checksum 描述符。

    校验和节点。对应 Python construct 的 ``Checksum``（core.py L5532）。

    使用方式（HashAlgo + StreamRange，零拷贝推荐）::

        from neoconstruct import (
            StructMixin, Bytes, Tell, Checksum, HashAlgo, rfield, field
        )
        from dataclasses import dataclass

        @dataclass
        class Packet(StructMixin):
            start: int = rfield(Tell())                       # 标记起始
            data: bytes = field(Bytes(16))                    # 被校验数据
            end: int = rfield(Tell())                         # 标记结束
            checksum: bytes = rfield(Checksum(Bytes(32), HashAlgo.SHA256, start, end))

    使用方式（Python callable + ContextBytes 兼容）::

        import hashlib
        from neoconstruct import RawCopy

        @dataclass
        class Packet(StructMixin):
            fields: dict = field(RawCopy(Bytes(16)))
            checksum: bytes = field(Checksum(
                Bytes(32),
                lambda d: hashlib.sha256(d).digest(),
                bytesfunc="fields",   # 引用 RawCopy dict 的 "data" 字段
            ))

    限制：

    - **bytesfunc 不支持 lambda**（与 Rebuild 同约束）。
    - **HashAlgo 未知值编译期拒绝**。
    - **CRC32/Adler32 返回 big-endian 4 字节**（对齐 ``to_bytes(4, 'big')`` 习惯）。

    :param checksumfield: 校验字段描述符。
    :param hashfunc: ``HashAlgo`` enum（推荐）或 Python callable（兼容）。
    :param bytesfunc: ContextBytes 模式的字段名（str）。
    :param start: StreamRange 模式的起始偏移（int 或 FieldRef/ExprRef）。
    :param end: StreamRange 模式的结束偏移（int 或 FieldRef/ExprRef）。
    :return: ``ChecksumDescriptor`` 实例。
    """
    return ChecksumDescriptor(
        checksumfield, hashfunc, bytesfunc=bytesfunc, start=start, end=end
    )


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
    # Primitives 补充与别名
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
    # bit 域描述符
    "BitsIntegerDescriptor",
    "BitsInteger",
    "Bit",
    "Nibble",
    "Octet",
    # Bitwise
    "BitwiseDescriptor",
    "Bitwise",
    # Padding / Bytewise / BitsSwapped / ByteSwapped
    "PaddingDescriptor",
    "Padding",
    "BytewiseDescriptor",
    "Bytewise",
    "BitsSwappedDescriptor",
    "BitsSwapped",
    "ByteSwappedDescriptor",
    "ByteSwapped",
    # Array / GreedyRange / PrefixedArray
    "ArrayDescriptor",
    "Array",
    "GreedyRangeDescriptor",
    "GreedyRange",
    "PrefixedArrayDescriptor",
    "PrefixedArray",
    # Index / StopIf / RepeatUntil
    "IndexDescriptor",
    "Index",
    "StopIfDescriptor",
    "StopIf",
    "RepeatUntilDescriptor",
    "RepeatUntil",
    # Element
    "ElementDescriptor",
    "Element",
    # Strings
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
    # 内置 Adapter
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
    # Streams
    "SeekDescriptor",
    "Seek",
    "PointerDescriptor",
    "Pointer",
    "PrefixedDescriptor",
    "Prefixed",
    # Const / Default / Check
    "ConstDescriptor",
    "Const",
    "DefaultDescriptor",
    "Default",
    "CheckDescriptor",
    "Check",
    # Terminated / Probe
    "TerminatedDescriptor",
    "Terminated",
    "ProbeDescriptor",
    "Probe",
    # Aligned
    "AlignedDescriptor",
    "Aligned",
    # Hex / HexDump
    "HexDescriptor",
    "Hex",
    "HexDumpDescriptor",
    "HexDump",
    # Checksum
    "ChecksumDescriptor",
    "Checksum",
    # Enum / FlagsEnum / Mapping / OneOf / NoneOf / Union / Sequence
    # / ProcessXor / ProcessRotateLeft / NamedTuple
    "EnumDescriptor",
    "Enum",
    "FlagsEnumDescriptor",
    "FlagsEnum",
    "MappingDescriptor",
    "Mapping",
    "OneOfDescriptor",
    "OneOf",
    "NoneOfDescriptor",
    "NoneOf",
    "UnionDescriptor",
    "Union",
    "SequenceDescriptor",
    "Sequence",
    "Renamed",
    "ProcessXorDescriptor",
    "ProcessXor",
    "ProcessRotateLeftDescriptor",
    "ProcessRotateLeft",
    "NamedTupleDescriptor",
    "NamedTuple",
]


# ---------------------------------------------------------------------------
# Enum / FlagsEnum / Mapping / OneOf / NoneOf / Union / Sequence /
# ProcessXor / ProcessRotateLeft / NamedTuple 描述符
# （含 EnumInteger/EnumIntegerString 内部类）
#
# 这些描述符是纯 Python 类（通过 type name 识别），与 compile.rs 中的分支对应。
# 编译期把 mapping/flags/valids 等 Python 对象物化为 Rust 端 Py<PyDict>/Py<PyFrozenSet>。
#
# 共通特性：
# - 嵌入 Struct 时作为字段描述符；描述符没有独立 parse/build 入口（DEC-12）
# ---------------------------------------------------------------------------


__all__ = list(__all__) + ["EnumInteger", "EnumIntegerString"]


class EnumDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``lookup.enum`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "lookup.enum"
    """``Enum(subcon, *merge, **mapping)`` 描述符。

    枚举映射：subcon 整数 ↔ label 字符串（int-convertible）。对应 Python construct
    ``Enum``（core.py L1920）。在 neoconstruct 中实现为 Rust Node（非 AdapterCallback）。

    - parse：inner.parse → decmapping 查 label；命中返回 label（EnumIntegerString），
      未命中返回 EnumInteger(obj)（int 子类，**不报错**）
    - build：obj is int → 直接用；否则查 encmapping；命中 inner.build(raw)，
      未命中 MappingError

    ``_expr_params`` 协议返回空 dict：Enum 自身无表达式参数
    （inner subcon 的表达式由递归处理）。

    :param subcon: 子构造器（描述符，通常是 Int*）。
    :param merge: 合并的 enum.IntEnum 实例（展开为 keyword mapping）。
    :param mapping: label=value 关键字参数（如 one=1, two=2）。
    """

    __slots__ = ("subcon", "decmapping", "encmapping")

    _expr_params = {}

    def __init__(self, subcon, *merge, **mapping):
        """初始化 Enum 描述符。

        :param subcon: 子构造器。
        :param merge: 合并的 enum.IntEnum（展开为 name=value 对）。
        :param mapping: label=value 关键字。
        """
        self.subcon = subcon
        # 展开 merge（enum.IntEnum）到 mapping
        for m in merge:
            if isinstance(m, type) and issubclass(m, int) and hasattr(m, "_member_map_"):
                # enum.IntEnum 类
                for name, val in m._member_map_.items():
                    mapping[name] = int(val)
            elif isinstance(m, dict):
                mapping.update(m)
        # BL-03b：值归一化为精确 int（IntEnum / int-like 经 __index__），表为精确
        # dict。decmapping 键因此是精确 int，Rust 侧可直接 C 级查找。
        # 构造 decmapping（int → EnumIntegerString）+ encmapping（str → int）
        # 预构造 EnumIntegerString 避免 parse 时调 factory
        self.encmapping = {
            k: _int_param(v, "mapping[{!r}]".format(k), "Enum") for k, v in mapping.items()
        }
        self.decmapping = {
            v: EnumIntegerString.new(v, k) for k, v in self.encmapping.items()
        }

    def __repr__(self):
        return "Enum(subcon={!r}, mapping={!r})".format(
            self.subcon, self.encmapping
        )


def Enum(subcon, *merge, **mapping):
    """创建一个 Enum 描述符。

    枚举映射。对应 Python construct 的 ``Enum``（core.py L1920）。

    使用方式::

        from neoconstruct import Enum, Byte

        e = Enum(Byte, one=1, two=2)
        e.parse(b"\\x01")   # → 'one'（EnumIntegerString，int(obj)==1）
        e.parse(b"\\xff")   # → 255（EnumInteger fallback，不报错）
        e.build("one")     # → b"\\x01"
        e.build(99)        # → b"\\x63"（int 直接用）

    :param subcon: 子构造器（如 ``Byte``、``Int32ub``）。
    :param merge: 合并的 enum.IntEnum 类。
    :param mapping: label=value 关键字参数。
    :return: ``EnumDescriptor`` 实例。
    """
    return EnumDescriptor(subcon, *merge, **mapping)


class FlagsEnumDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``lookup.flags_enum`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "lookup.flags_enum"
    """``FlagsEnum(subcon, *merge, **flags)`` 描述符。

    标志位枚举：subcon 整数 → dict（每 flag 一 bool）。对应 Python construct
    ``FlagsEnum``（core.py L2018）。

    ``_expr_params`` 协议返回空 dict。

    :param subcon: 子构造器。
    :param merge: 合并的 enum.IntEnum（展开）。
    :param flags: name=value 关键字参数（如 one=1, two=2, four=4）。
    """

    __slots__ = ("subcon", "flags", "encmapping")

    _expr_params = {}

    def __init__(self, subcon, *merge, **flags):
        """初始化 FlagsEnum 描述符。"""
        self.subcon = subcon
        for m in merge:
            if isinstance(m, dict):
                flags.update(m)
        # BL-03b：值归一化为精确 int，表为精确 dict。
        self.flags = {
            k: _int_param(v, "flags[{!r}]".format(k), "FlagsEnum") for k, v in flags.items()
        }
        self.encmapping = dict(self.flags)

    def __repr__(self):
        return "FlagsEnum(subcon={!r}, flags={!r})".format(self.subcon, self.flags)


def FlagsEnum(subcon, *merge, **flags):
    """创建一个 FlagsEnum 描述符。

    使用方式::

        from neoconstruct import FlagsEnum, Byte

        fe = FlagsEnum(Byte, one=1, two=2, four=4, eight=8)
        fe.parse(b"\\x03")
        # → dict(one=True, two=True, four=False, eight=False)
        #   （全键形态，无内部标记键——与 build 接受的部分键 dict 形态对称）
        fe.build(dict(one=True, two=True))   # → b"\\x03"
        fe.build("one|two")                  # → b"\\x03"
        fe.build(3)                          # → b"\\x03"

    :param subcon: 子构造器。
    :param merge: 合并的 enum.IntEnum。
    :param flags: name=value 关键字。
    :return: ``FlagsEnumDescriptor`` 实例。
    """
    return FlagsEnumDescriptor(subcon, *merge, **flags)


class MappingDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``lookup.mapping`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "lookup.mapping"
    """``Mapping(subcon, mapping)`` 描述符。

    通用对象映射：subcon 对象 ↔ 任意对象（key/value 任意 hashable）。对应 Python
    construct ``Mapping``（core.py L2112）。与 EnumDescriptor 结构同，但 key/value
    任意，且**无映射时报错**（与 Enum 的"返回 EnumInteger"不同）。

    :param subcon: 子构造器。
    :param mapping: dict（key→value 双向；decmapping 用正向，encmapping 用反向）。
    """

    __slots__ = ("subcon", "decmapping", "encmapping")

    _expr_params = {}

    def __init__(self, subcon, mapping):
        """初始化 Mapping 描述符。

        :param subcon: 子构造器。
        :param mapping: dict（key 是 raw value，value 是 mapped object）。
        """
        self.subcon = subcon
        # BL-03b：复制为精确 dict（dict 子类 / Mapping 协议 → dict()），
        # 查找键归一化（Enum 成员 → value、int-like → int、str 子类 → str）。
        try:
            mapping = to_mapping(mapping)
        except Mismatch as exc:
            _reject(
                "Mapping", "mapping", "a dict (or a Mapping)", mapping, exc,
                "Pass a dict, e.g. {0: 'a'}.",
            )
        self.decmapping = {_lookup_key(k): v for k, v in mapping.items()}
        # encmapping 反向（mapped object → raw value）
        self.encmapping = {v: _lookup_key(k) for k, v in mapping.items()}

    def __repr__(self):
        return "Mapping(subcon={!r}, decmapping={!r})".format(
            self.subcon, self.decmapping
        )


def Mapping(subcon, mapping):
    """创建一个 Mapping 描述符。

    使用方式::

        from neoconstruct import Mapping, Byte

        x = object()
        m = Mapping(Byte, {0: x})
        m.parse(b"\\x00")     # → x
        m.parse(b"\\xff")     # → MappingError（无映射，与 Enum 不同）
        m.build(x)           # → b"\\x00"

    :param subcon: 子构造器。
    :param mapping: dict（key=raw value，value=mapped object，任意 hashable）。
    :return: ``MappingDescriptor`` 实例。
    """
    return MappingDescriptor(subcon, mapping)


class OneOfDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``lookup.one_of`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "lookup.one_of"
    """``OneOf(subcon, valids)`` 描述符。

    单值校验：parse/build 校验 inner 结果 ∈ valids。对应 Python construct
    ``OneOf``（core.py L6320）。

    ``_expr_params`` 协议返回空 dict。

    :param subcon: 子构造器。
    :param valids: 合法值集合（list/set/frozenset）。编译期统一转 frozenset 物化。
    """

    __slots__ = ("subcon", "valids")

    _expr_params = {}

    def __init__(self, subcon, valids):
        """初始化 OneOf 描述符。"""
        self.subcon = subcon
        # BL-03b：编译期统一物化为精确 frozenset（元素归一化），compile.rs
        # 直接复用；原值不再保留（Rust 侧只接受精确集合）。
        self.valids = _frozenset_param(valids, "valids", "OneOf")

    def __repr__(self):
        return "OneOf(subcon={!r}, valids={!r})".format(self.subcon, self.valids)


def OneOf(subcon, valids):
    """创建一个 OneOf 描述符。

    使用方式::

        from neoconstruct import OneOf, Byte

        v = OneOf(Byte, [1, 2, 3])
        v.parse(b"\\x01")   # → 1
        v.parse(b"\\xff")   # → ValidationError

    :param subcon: 子构造器。
    :param valids: 合法值集合（推荐 set/frozenset 以获得最佳性能）。
    :return: ``OneOfDescriptor`` 实例。
    """
    return OneOfDescriptor(subcon, valids)


class NoneOfDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``lookup.none_of`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "lookup.none_of"
    """``NoneOf(subcon, invalids)`` 描述符。

    排除值校验：parse/build 校验 inner 结果 ∉ invalids。对应 Python construct
    ``NoneOf``（core.py L6342）。

    :param subcon: 子构造器。
    :param invalids: 非法值集合。
    """

    __slots__ = ("subcon", "invalids")

    _expr_params = {}

    def __init__(self, subcon, invalids):
        """初始化 NoneOf 描述符。"""
        self.subcon = subcon
        self.invalids = _frozenset_param(invalids, "invalids", "NoneOf")

    def __repr__(self):
        return "NoneOf(subcon={!r}, invalids={!r})".format(self.subcon, self.invalids)


def NoneOf(subcon, invalids):
    """创建一个 NoneOf 描述符。

    使用方式::

        from neoconstruct import NoneOf, Byte

        v = NoneOf(Byte, [1, 2, 3])
        v.parse(b"\\xff")   # → 255（不在 invalids）
        v.parse(b"\\x01")   # → ValidationError

    :param subcon: 子构造器。
    :param invalids: 非法值集合。
    :return: ``NoneOfDescriptor`` 实例。
    """
    return NoneOfDescriptor(subcon, invalids)


# ---------------------------------------------------------------------------
# Renamed：命名字段包装器（Union / Sequence / FocusedSeq 共用）
# ---------------------------------------------------------------------------
#
# 无内部依赖的叶子类，放在本模块（而非 _conditional）以消除
# _descriptors ⇄ _conditional 的循环依赖。_conditional 顶层从本模块导入
# Pass、Renamed；``neoconstruct._conditional.Renamed`` 作为重导出保持可用。


class Renamed:
    """命名包装器：为匿名 subcon 添加字段名（用于 Union / Sequence / FocusedSeq）。

    对应 Python construct 的 ``Renamed``（core.py L2014），但 neoconstruct 中
    仅用于 Union / Sequence / FocusedSeq 的字段命名（不作为通用 Adapter）。

    通过 ``Renamed(name, subcon)`` 直接创建（Sequence 也可用关键字参数
    ``Sequence(name=subcon)``，内部等价包装为 Renamed）。

    :param name: 字段名（str）。
    :param subcon: 被包装的子构造器。
    """
    #: BL-07d：构造器 ID（Rust 注册表 ``struct.renamed`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "struct.renamed"

    __slots__ = ("name", "subcon")

    def __init__(self, name, subcon):
        """初始化 Renamed 包装器。

        :param name: 字段名（str）。
        :param subcon: 被包装的子构造器。
        """
        self.name = name
        self.subcon = subcon

    def __repr__(self):
        return "{!r} / {!r}".format(self.name, self.subcon)


class UnionDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``struct.union`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "struct.union"
    """``Union(parsefrom, *subcons, **subconskw)`` 描述符。

    联合体：多视角 parse（每 subcon 独立 parse 后回退到 fallback）。对应 Python
    construct ``Union``（core.py L3641）。

    :param parsefrom: None / int / str / 表达式（不支持 callable）。
    :param subcons: 位置 subcons（匿名，按顺序）。
    :param subconskw: 关键字 subcons（命名，写入 obj dict）。
    """

    __slots__ = ("parsefrom", "subcons")

    _expr_params = {}

    def __init__(self, parsefrom, *subcons, **subconskw):
        """初始化 Union 描述符。

        BL-03b：``parsefrom`` 为 None / str / 表达式时原样保留；否则按 int 归一化。
        """
        if isinstance(parsefrom, (str, type(None))) or _is_expression(parsefrom):
            self.parsefrom = parsefrom
        else:
            self.parsefrom = _int_param(parsefrom, "parsefrom", "Union")
        # 合并位置 + 关键字（关键字 subcon 用 Renamed 包装标记）
        merged = list(subcons)
        for name, sc in subconskw.items():
            merged.append(Renamed(name, sc))
        self.subcons = merged

    def __repr__(self):
        return "Union(parsefrom={!r}, subcons={!r})".format(self.parsefrom, self.subcons)


def Union(parsefrom, *subcons, **subconskw):
    """创建一个 Union 描述符。

    使用方式::

        from neoconstruct import Union, Bytes, Int32ub

        d = Union(None, raw=Bytes(8), ints=Int32ub[2])
        d.parse(b"12345678")
        # → dict(raw=b"12345678", ints=[825373492, 892745528])
        # stream 留在 fallback（位置 0）

        d2 = Union(0, raw=Bytes(8))
        d2.parse(b"12345678")  # stream seek 到 forwards[0]=8

    :param parsefrom: None / int / str / 表达式（不支持 callable）。
    :param subcons: 位置 subcons。
    :param subconskw: 命名 subcons（关键字）。
    :return: ``UnionDescriptor`` 实例。
    """
    return UnionDescriptor(parsefrom, *subcons, **subconskw)


class SequenceDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``struct.sequence`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "struct.sequence"
    """``Sequence(*subcons, **subconskw)`` 描述符。

    位置序字段序列：parse 产出 list（按 subcons 顺序）。对应 Python construct
    ``Sequence``（core.py L2329）。

    :param subcons: 位置 subcons。
    :param subconskw: 命名 subcons（以 Renamed 包装，名字写入 child_ctx）。
    """

    __slots__ = ("subcons",)

    _expr_params = {}

    def __init__(self, *subcons, **subconskw):
        """初始化 Sequence 描述符。"""
        merged = list(subcons)
        for name, sc in subconskw.items():
            merged.append(Renamed(name, sc))
        self.subcons = merged

    def __repr__(self):
        return "Sequence(subcons={!r})".format(self.subcons)


def Sequence(*subcons, **subconskw):
    """创建一个 Sequence 描述符。

    使用方式::

        from neoconstruct import Sequence, Byte, Bytes, GreedyBytes

        d = Sequence(Byte, Bytes(2))
        d.parse(b"\\x01AB")   # → [1, b"AB"]
        d.build([1, b"AB"])   # → b"\\x01AB"

        # 命名字段（写入 child_ctx）
        d2 = Sequence(count=Byte, data=GreedyBytes)
        d2.parse(b"\\x03ABC")   # → [3, b"ABC"]

    **RO 字段 build 输入约定**：含 RO 字段（Check/Computed/Tell 等）的 build，
    RO 字段不从 list 取值（走 ValueKind resolve），list 不含 RO 字段占位。

    :param subcons: 位置 subcons。
    :param subconskw: 命名 subcons。
    :return: ``SequenceDescriptor`` 实例。
    """
    return SequenceDescriptor(*subcons, **subconskw)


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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.process_xor`` 的唯一事实源派生视图；分派只看此 ID）。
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
    #: BL-07c-3：构造器 ID（Rust 注册表 ``wrappers.process_rotate_left`` 的唯一事实源派生视图；分派只看此 ID）。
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


class NamedTupleDescriptor:
    #: BL-07c-4：构造器 ID（Rust 注册表 ``struct.named_tuple`` 的唯一事实源派生视图；分派只看此 ID）。
    __constructor_id__ = "struct.named_tuple"
    """``NamedTuple(tuplename, tuplefields, subcon)`` 描述符。

    NamedTuple 包装：把 inner（Struct/Sequence/Array/GreedyRange）结果转为
    collections.namedtuple 实例。对应 Python construct ``NamedTuple``（core.py L3381）。

    **inner 容器校验（编译期 fail-fast）**：inner 非 Struct/Sequence/Array/
    GreedyRange 类容器时，类创建（``__init_subclass__``）阶段即抛
    ``CompilationError``——非容器 inner 无法按名/按位提取字段，属静态可
    判定的误用，不延迟到 parse 期。

    :param tuplename: namedtuple 名称（str）。
    :param tuplefields: 字段名（str 空格分隔 或 list）。
    :param subcon: 子构造器（必须是 Struct/Sequence/Array/GreedyRange）。
    """

    __slots__ = ("tuplename", "tuplefields", "subcon")

    _expr_params = {}

    def __init__(self, tuplename, tuplefields, subcon):
        """初始化 NamedTuple 描述符。"""
        self.tuplename = tuplename
        self.tuplefields = tuplefields
        self.subcon = subcon

    def __repr__(self):
        return "NamedTuple(tuplename={!r}, tuplefields={!r}, subcon={!r})".format(
            self.tuplename, self.tuplefields, self.subcon
        )


def NamedTuple(tuplename, tuplefields, subcon):
    """创建一个 NamedTuple 描述符。

    使用方式（原版 construct 写法，Struct 作 subcon）::

        from construct import NamedTuple, Struct, Int8ub

        coord = NamedTuple("coord", "x y", Struct(x=Int8ub, y=Int8ub))
        coord.parse(b"\\x01\\x02")   # → coord(x=1, y=2)
        coord.build(coord_nt)       # → b"\\x01\\x02"

    **已知 parity 差异**：NamedTuple over Struct 时，neoconstruct 只传
    tuplefields 命名的字段（忽略实例 __dict__ 中其他字段）；Python ``factory(**obj)``
    传 Container 所有字段，多余字段报 TypeError。neoconstruct 更宽松。

    :param tuplename: namedtuple 名称。
    :param tuplefields: 字段名（str 空格分隔或 list）。
    :param subcon: 子构造器（Struct/Sequence/Array/GreedyRange）。
    :return: ``NamedTupleDescriptor`` 实例。
    """
    return NamedTupleDescriptor(tuplename, tuplefields, subcon)
