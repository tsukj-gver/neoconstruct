# 层/职责：L6a 显示辅助子包入口 —— 复刻 construct `lib/` 路径；Rust 按名导入 `neoconstruct.lib.hex`。
"""neoconstruct.lib 子包。

本子包是 Python construct ``construct/lib/`` 的复刻。当前仅包含
``hex.py``（Hex/HexDump 显示类）。

Rust 端（compile.rs / hex.rs）通过 ``py.import_bound("neoconstruct.lib.hex")``
加载显示类。
"""

from . import hex  # noqa: F401  re-export 子模块供 Rust 端 import 链工作
