"""表达式 op 表的只读视图（内部模块，不进 ``__all__``）。

唯一事实源是 Rust 的 op 表：名称、元数与 compile-only 名单都经扩展的
``op_table()`` 取回；本模块不维护第二份 op 名称表。属性访问（如
``_ops.ADD`` / ``_ops.GETLOOP``）按规范名称解析为表中字符串。
"""

from types import MappingProxyType

from . import _neoconstruct_core as _core


try:
    _RAW = _core.op_table()
except AttributeError as exc:
    raise ImportError(
        "neoconstruct._ops requires op_table() from the native extension; "
        "rebuild the extension (maturin develop --release)."
    ) from exc

_arity = {}
for _name, _kind in _RAW["ops"]:
    if _kind not in ("nullary", "unary", "binary"):
        raise ImportError(
            "neoconstruct._ops: unknown arity {!r} for op {!r}".format(_kind, _name)
        )
    if _name in _arity:
        raise ImportError("neoconstruct._ops: duplicate op name {!r}".format(_name))
    _arity[_name] = _kind

ARITY = MappingProxyType(_arity)
RUNTIME = frozenset(_arity)
COMPILE_ONLY = frozenset(_RAW["compile_only"])

__all__ = ["ARITY", "RUNTIME", "COMPILE_ONLY"]


def __getattr__(name):
    """按规范名称返回 op 名称字符串（如 ``_ops.ADD`` → ``"add"``）。"""
    op_name = name.lower()
    if op_name in RUNTIME or op_name in COMPILE_ONLY:
        return op_name
    raise AttributeError("module {!r} has no attribute {!r}".format(__name__, name))
