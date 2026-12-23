# `python/neoconstruct/` 开发者地图（Python 包）

本目录是用户导入的 `neoconstruct` 包。层号（L1–L7）按
[架构说明书 §5](../../docs/architecture.md) 的定义。每个模块第一行注释都标有
`层/职责：…`；除 `__all__` 列出的名字外，`_` 前缀模块与名字都是内部实现，
不保证稳定。

| 模块 | 主层 | 职责 |
|---|---|---|
| `__init__.py` | L1 | 公开导入与 `__all__`（194 项） |
| `_mixin.py` | L1 / L2a / L3 / L4 / L5a | `StructMixin`/`BitStructMixin` 与 `parse`/`build`（L1）；`field`/`rfield`/`wfield`、dataclass 配置与声明协议校验（L2a）；`Tell`/`Computed` 描述符（L3）；表达式前端与站点程序编译（L4）；`_compile_schema_for_class` 调用 Rust 入口（L5a） |
| `_descriptors.py` | L3 | 大部分构造器的 `*Descriptor` 类与工厂函数，构造器内完成参数归一化；重导出 Rust 侧 4 个 pyclass 描述符 |
| `_conditional.py` | L3 | `IfThenElse`/`Switch`/`Select`/`FocusedSeq` 描述符（与 `_descriptors.py` 同层） |
| `_adapters.py` | L2c | 用户面 `Adapter`/`SymmetricAdapter`/`Validator`：`_decode`/`_encode` 协议 |
| `_macros.py` | L2b | `AlignedStruct`/`Timestamp` 宏 |
| `_hashalgo.py` | L3 | 内置哈希算法 enum（`Checksum` 参数词汇） |
| `_errors.py` | 共享契约 + L7 | Python 异常层次；`CALL_SITES` 表与 Rust `CallSite` 对账 |
| `_normalize.py` | L7 | 归一化门的 Python 侧实现；L1/L3 也直接复用（共享叶子模块） |
| `_internals.py` | 运行期值类型 | `EnumInteger`/`EnumIntegerString` |
| `lib/hex.py` | L6a 显示辅助 | Hex/HexDump 显示类，Rust `nodes/hex.rs` 运行期加载 |

## 阅读时需要知道的事

- **同一模块可承载多层**（典型是 `_mixin.py`），层号只标主层；Rust 侧对应关系见
  [`src/README.md`](../../src/README.md)。
- **扩展模块名固定**：`neoconstruct._neoconstruct_core`（`pyproject.toml` 的
  `module-name`），`__init__.py` 在扩展缺失时仍可导入，首次编译类时才失败。
- **Rust 按模块名导入本包**：`_errors`、`_normalize`、`_internals`、`_mixin`、
  `lib.hex` 的模块路径被 Rust 字符串字面量引用，改名不会被 cargo 发现。
- **测试会直接导入内部模块**（`neoconstruct._descriptors`、`_mixin` 等）；拆分内部
  模块时需在旧模块名保留重导出。
