# 层/职责：L3 声明期参数归一化/校验 helper；表达式识别经 _expr 的真实类型身份。
"""构造器声明期参数归一化 helper。

int/bytes 参数先经 _normalize 转为精确内置值，表达式节点原样透传；
校验失败的消息使用稳定类型标签与实际值摘要。
"""

from .._expr import is_expression as _is_expression
from .._normalize import (
    Mismatch,
    enum_value,
    safe_repr,
    to_bytes,
    to_int,
    to_sequence,
)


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
