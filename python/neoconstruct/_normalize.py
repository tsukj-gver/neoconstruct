# 层/职责：L7 Python 侧 helper —— 归一化门调用的协议实现（L1/L3/L7 共享叶子模块，Rust 按模块名导入）。
"""Python 输入归一化层（L7 ``normalize`` 门的协议实现，叶子模块）。

设计依据：``.dsh/notes/bl03-boundary-redesign.md`` §1–§2（输入类型契约）。
核心原则：**Python 数据模型的隐式协议（``__index__`` / ``__float__`` /
``__buffer__`` / ``__bytes__`` / ``__iter__`` / ``__getitem__`` / ``__repr__``）
只在本模块用纯 Python 执行**；Rust 侧只对精确内置对象做 C 级转换，非精确值
一律交给这里的函数，不在 Rust 里识别协议、不判断“是否执行用户代码”。

本模块是叶子模块：只依赖标准库，不得导入包内其它模块。

契约（每个函数三步）：

1. **精确内置快路径**：``type(v) is int/float/bytes/list/tuple/dict`` 直接返回，
   零协议调用。
2. **类型级协议探测**：沿 ``type(v).__mro__`` 查 ``__dict__`` 判断协议是否
   *定义*（只读类型对象，不触发实例代码；元类级 ``__getattr__`` 不在支持
   范围——D5）。协议不存在 → 抛 :class:`Mismatch`（“类型不支持”哨兵，
   Rust 侧映射为节点自己的 DataMismatch，可被 Select/Peek 重试）。
3. **执行协议**：``operator.index(v)`` / ``float(v)`` / ``bytes(v)`` /
   ``list(v)`` / ``dict(v)``。用户代码在此处运行，**任何异常（含
   ``KeyboardInterrupt`` / ``SystemExit`` / ``ExplicitError``）原样传播**，
   由 L7 按 Host / Control / User 分类——绝不包装、绝不吞、绝不转 Mismatch。

Mismatch 与用户异常的区分因此是**结构性的**：只有第 2 步（类型上无协议）
会产生 Mismatch；第 3 步抛出的一切都不是 Mismatch。

词表（设计 §2.1）：

===============  ==========================================================
术语             可执行定义
===============  ==========================================================
``ExactInt``     ``type(v) is int``
``Int``          ``ExactInt``，或 ``operator.index(v)``（仅 ``__index__``；
                 不走 ``__int__`` / ``__trunc__``，与 CPython 索引语义一致）
``Float``        精确 ``float``；精确 ``int``；或类型定义 ``__float__`` /
                 ``__index__``（顺序同内置 ``float()``）
``BytesLike``    精确 ``bytes`` / ``bytearray`` / ``memoryview``；或类型定义
                 ``__bytes__`` / ``__buffer__``（或旧式 C buffer）
``Sequence``     精确 ``list`` / ``tuple``；其它可迭代对象 → ``list(v)``
                 （``str`` / ``bytes`` / ``dict`` 不算序列）
``Mapping``      精确 ``dict``；dict 子类或 Mapping 协议 → ``dict(v)`` 拷贝
``Bool``         精确 ``bool``；否则 ``bool(v)``（无 Mismatch）
===============  ==========================================================
"""

import enum
import operator

__all__ = [
    "Mismatch",
    "to_int",
    "to_float",
    "to_bytes",
    "to_sequence",
    "to_mapping",
    "to_bool",
    "enum_value",
    "safe_repr",
]


class Mismatch(Exception):
    """哨兵异常：*类型*不支持所请求的契约（协议在类型上未定义）。

    不是用户错误，也不是数据错误以外的任何东西：Rust ``normalize`` 门捕获
    本类后映射为当前节点的 DataMismatch（``Select`` / ``Peek`` 可重试）。
    任何由用户协议代码抛出的异常都**不会**是本类。

    :param value: 被拒绝的值（原样保留，供诊断）。
    :param contract: 请求的契约名（``"Int"`` / ``"Float"`` / ``"Bytes"`` /
                     ``"Sequence"`` / ``"Mapping"`` / ``"EnumValue"``）。
    :param reason: 人类可读原因（协议缺失 / 类型被明确排除）。
    """

    def __init__(self, value, contract, reason):
        self.value = value
        self.contract = contract
        self.reason = reason
        super().__init__(
            "cannot normalize {} to {}: {}".format(_type_name(value), contract, reason)
        )


def _type_name(value):
    cls = type(value)
    name = getattr(cls, "__qualname__", None) or getattr(cls, "__name__", "?")
    module = getattr(cls, "__module__", None)
    return "<{}>".format(name) if not module or module == "builtins" else "<{}.{}>".format(module, name)


def _exact_int(value):
    """``operator.index`` 后保证精确 ``int``。

    CPython 的 ``operator.index`` 对 int 子类（``bool`` 之外的 ``int`` 子类，
    如 ``EnumInteger`` / 用户 int 子类）可能原样返回子类实例；Rust 侧只对
    ``type(v) is int`` 做 C 级转换/查找，因此这里统一 ``int()`` 一次
    （对 int 子类 ``int()`` 不执行用户代码）。
    """
    result = operator.index(value)
    return result if type(result) is int else int(result)


def _defines(cls, name):
    """``cls`` 的 MRO 上是否有类在自己的 ``__dict__`` 里定义了 ``name``。

    只读类型对象的 ``__dict__``，不触发描述符、不调用元类 ``__getattr__``。
    不缓存：用户类可动态增删协议，缓存会改变语义；内置类型 MRO 很短，扫描
    本身已快于带键的字典查找。
    """
    for klass in cls.__mro__:
        if name in klass.__dict__:
            return True
    return False


# ---------------------------------------------------------------------------
# Int / Float
# ---------------------------------------------------------------------------


def to_int(value):
    """``Int`` 契约：返回精确 ``int``。

    精确 ``int`` 直接返回；``bool`` / ``IntEnum`` / numpy 整数标量 / 自定义
    ``__index__`` 对象经 ``operator.index`` 归一化（用户 ``__index__`` 抛出
    的异常原样传播）。类型上无 ``__index__``（``str`` / ``float`` /
    ``object()`` …）→ :class:`Mismatch`。

    :param value: 待归一化的值。
    :return: 精确 ``int``。
    :raises Mismatch: 类型不支持。
    """
    if type(value) is int:
        return value
    # 快路径：int 子类（bool / IntEnum / 用户 int 子类）必然继承 __index__，
    # 跳过 MRO 扫描；用户覆写的 __index__ 仍由 operator.index 执行，异常原样传播。
    # 用 type(value) 判定而不读实例 __class__：伪装 __class__ = int 的对象不能入快路径。
    if issubclass(type(value), int):
        return _exact_int(value)
    if not _defines(type(value), "__index__"):
        raise Mismatch(value, "Int", "type defines no __index__ (use int(x) explicitly)")
    return _exact_int(value)


def to_float(value):
    """``Float`` 契约：返回精确 ``float``。

    精确 ``float`` / 精确 ``int`` 直接转换；其它类型按内置 ``float()`` 的顺序：
    先 ``__float__``（若定义），再 ``__index__``。两者皆无（``str`` /
    ``bytes`` …）→ :class:`Mismatch`。

    :param value: 待归一化的值。
    :return: 精确 ``float``。
    :raises Mismatch: 类型不支持。
    """
    cls = type(value)
    if cls is float:
        return value
    if cls is int:
        return _builtin_float(value, value)
    # 快路径：int / float 子类必然定义（可覆写的）__float__，语义同下方 __float__ 分支。
    # 基于真实类型判定，不读实例 __class__。
    if issubclass(cls, (int, float)):
        return float(value)
    if _defines(cls, "__float__"):
        return float(value)
    if _defines(cls, "__index__"):
        # ``__index__`` 内的用户异常原样传播；之后的 float(精确 int) 溢出属内置转换不支持。
        return _builtin_float(_exact_int(value), value)
    raise Mismatch(value, "Float", "type defines neither __float__ nor __index__ (use float(x) explicitly)")


def _builtin_float(exact_int, original):
    """精确 int → float；溢出（如 ``10**400``）是内置转换不支持 → :class:`Mismatch`。"""
    try:
        return float(exact_int)
    except OverflowError:
        raise Mismatch(original, "Float", "exact int too large for float") from None


def to_bool(value):
    """``Bool`` 契约：返回精确 ``bool``。

    精确 ``bool`` 直接返回；否则 ``bool(value)``（执行 ``__bool__`` / ``__len__``，
    异常原样传播；无真值协议时 ``bool()`` 自身抛 ``TypeError``，属用户类型错误，
    不是 Mismatch）。不抛 :class:`Mismatch`。

    :param value: 待归一化的值。
    :return: 精确 ``bool``。
    """
    if type(value) is bool:
        return value
    return bool(value)


# ---------------------------------------------------------------------------
# Bytes
# ---------------------------------------------------------------------------


def to_bytes(value):
    """``BytesLike`` 契约：返回精确 ``bytes``（非精确类型一次拷贝）。

    精确 ``bytes`` 直接返回；``bytearray`` / ``memoryview`` 拷贝为 ``bytes``；
    类型定义 ``__bytes__`` / ``__buffer__`` 时执行 ``bytes(value)``（用户
    代码异常原样传播）；旧式 C buffer（无 ``__buffer__`` 的 <3.12 扩展类型）
    经 ``memoryview`` 探测，``TypeError`` 视为不支持。``str`` 与其它类型 →
    :class:`Mismatch`。

    :param value: 待归一化的值。
    :return: 精确 ``bytes``。
    :raises Mismatch: 类型不支持。
    """
    cls = type(value)
    if cls is bytes:
        return value
    if issubclass(cls, bytes):
        # bytes 子类必然定义（可覆写的）__bytes__，语义同下方协议分支。
        return bytes(value)
    if cls is bytearray or cls is memoryview:
        return bytes(value)
    if _defines(cls, "__bytes__") or _defines(cls, "__buffer__"):
        # 用户协议：返回值类型由 bytes() 自行校验，异常不拦。
        return bytes(value)
    try:
        return bytes(memoryview(value))
    except TypeError:
        raise Mismatch(value, "Bytes", "type defines no __bytes__/__buffer__ and exposes no buffer protocol") from None


# ---------------------------------------------------------------------------
# Sequence / Mapping
# ---------------------------------------------------------------------------

# 这些可迭代类型不是“值序列”：str/bytes 是标量，dict 是映射。
_NON_SEQUENCE_TYPES = (str, bytes, bytearray, memoryview, dict)


def to_sequence(value):
    """``Sequence`` 契约：返回精确 ``list`` 或 ``tuple``（原样，不拷贝）。

    其它可迭代对象（生成器 / set / ``array.array`` / list 或 tuple 的子类 /
    自定义 ``__iter__``）经 ``list(value)`` 一次物化（``__iter__`` / ``__next__``
    异常原样传播）。``str`` / ``bytes`` / ``bytearray`` / ``memoryview`` / ``dict``
    **及其子类**被明确排除；类型上无 ``__iter__`` → :class:`Mismatch`。

    :param value: 待归一化的值。
    :return: 精确 ``list`` 或 ``tuple``。
    :raises Mismatch: 类型不支持或被明确排除。
    """
    cls = type(value)
    if cls is list or cls is tuple:
        return value
    # str/bytes/bytearray/memoryview/dict 及其子类都不是“值序列”。
    if issubclass(cls, (str, bytes, bytearray, memoryview, dict)):
        raise Mismatch(value, "Sequence", "str/bytes/dict (or subclasses) are not accepted as a value sequence (pass a list/tuple)")
    if not _defines(cls, "__iter__"):
        raise Mismatch(value, "Sequence", "type defines no __iter__ (pass a list/tuple)")
    return list(value)


def to_mapping(value):
    """``Mapping`` 契约：返回精确 ``dict``。

    精确 ``dict`` 直接返回（不拷贝）；dict 子类或定义 ``keys`` + ``__getitem__``
    的映射对象经 ``dict(value)`` 拷贝为精确 ``dict``（查找不再触发用户的
    ``__missing__`` / ``__getitem__``）。其它类型 → :class:`Mismatch`。

    :param value: 待归一化的值。
    :return: 精确 ``dict``。
    :raises Mismatch: 类型不支持。
    """
    cls = type(value)
    if cls is dict:
        return value
    if issubclass(cls, dict) or (_defines(cls, "keys") and _defines(cls, "__getitem__")):
        return dict(value)
    raise Mismatch(value, "Mapping", "type is not a dict and defines no keys/__getitem__ mapping protocol")


# ---------------------------------------------------------------------------
# Enum / 查找键
# ---------------------------------------------------------------------------

_EXACT_LOOKUP_TYPES = (int, str, bytes, float, bool, type(None))


def enum_value(value, enum_cls=None):
    """``EnumValue`` 契约：把查找键归一化为精确内置值。

    Enum 成员（``IntEnum`` / ``enum.Enum`` 子类实例，或 ``enum_cls`` 的成员）
    → 其 ``.value``；``EnumInteger``（int 子类）→ 精确 ``int``；
    ``EnumIntegerString`` / 其它 str 子类 → 精确 ``str``；其它 ``__index__``
    对象 → 精确 ``int``。精确内置标量原样返回；其它 opaque 对象 →
    :class:`Mismatch`（Rust 侧不对其做 C 级比较/查找）。

    :param value: 待归一化的查找键。
    :param enum_cls: 可选，值必须是该 Enum 类的成员（否则按通用规则处理）。
    :return: 精确内置值（``int`` / ``str`` / ``bytes`` / ``float`` / ``bool`` / ``None``）。
    :raises Mismatch: 类型不支持。
    """
    cls = type(value)
    # 全部基于真实类型判定，不读实例 __class__（伪装对象不能冒充 Enum 成员/int）。
    if enum_cls is not None and issubclass(cls, enum_cls):
        value = value.value
        cls = type(value)
    if cls in _EXACT_LOOKUP_TYPES:
        return value
    if issubclass(cls, enum.Enum):
        value = value.value
        cls = type(value)
        if cls in _EXACT_LOOKUP_TYPES:
            return value
        raise Mismatch(value, "EnumValue", "enum member value is not an exact builtin scalar")
    if issubclass(cls, str):
        return str(value)
    # 快路径：int 子类（EnumInteger / 用户 int 子类）→ 精确 int，跳过 MRO 扫描。
    if issubclass(cls, int):
        return _exact_int(value)
    if _defines(cls, "__index__"):
        return _exact_int(value)
    raise Mismatch(value, "EnumValue", "type is neither an exact builtin scalar, an Enum member, nor int-like")


# ---------------------------------------------------------------------------
# 诊断 repr
# ---------------------------------------------------------------------------


def safe_repr(value):
    """诊断用 ``repr(value)``：不吞任何异常。

    D3：诊断中的 ``repr`` 保留，但由 Python 执行。``repr`` 抛出的普通异常
    原样传播（L7 分类为 User，带 ``call_site="value_normalize"`` 与 path），
    ``BaseException`` 直通；本函数**不做** ``ok()`` / ``unwrap_or_default()``
    式的静默降级。

    :param value: 要显示的对象。
    :return: ``repr(value)`` 字符串。
    """
    return repr(value)
