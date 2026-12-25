# 层/职责：L2c Adapter 兼容重导出层 —— 定义归 constructors.adapter；保留旧导出/identity。
"""Adapter 兼容重导出层（旧 ``neoconstruct._adapters`` 路径）。"""

from .constructors.adapter import (
    Adapter,
    SymmetricAdapter,
    Validator,
    AdapterDescriptor,
)

__all__ = ['Adapter', 'SymmetricAdapter', 'Validator', 'AdapterDescriptor']
