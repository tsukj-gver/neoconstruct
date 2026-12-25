# 层/职责：L3 Conditional 兼容重导出层 —— 定义归 constructors.conditional；保留旧导入路径/identity。
"""Conditional 兼容重导出层（旧 ``neoconstruct._conditional`` 路径）。"""

from .constructors.conditional import (
    IfThenElseDescriptor,
    IfThenElse,
    If,
    SwitchDescriptor,
    Switch,
    SelectDescriptor,
    Select,
    FocusedSeqDescriptor,
    FocusedSeq,
)
from ._expr import _FieldDescriptor, _ExprRef
from .constructors.struct import Renamed
from .constructors.wrappers import Pass

__all__ = [
    "IfThenElseDescriptor",
    "IfThenElse",
    "If",
    "SwitchDescriptor",
    "Switch",
    "SelectDescriptor",
    "Select",
    "FocusedSeqDescriptor",
    "FocusedSeq",
    "Renamed",
]
