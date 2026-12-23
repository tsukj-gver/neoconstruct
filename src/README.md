# `src/` 开发者地图（Rust 内核）

本目录是 Python 包 `neoconstruct._neoconstruct_core` 的 Rust 源码。层号（L1–L7）按
[架构说明书 §5](../docs/architecture.md) 的定义；值契约与两扇门见
[接口契约设计](../docs/design/interface-contract.md)。每个源文件的第一行模块注释
都标有 `层/职责：…`，本页只给目录级对照。

| 目录 / 文件 | 主层 | 职责 |
|---|---|---|
| `lib.rs` | L5a | pymodule 注册：`version`/`call_sites`、`compile_schema`、`CompiledSchema`、描述符 pyclass 与预定义单例 |
| `schema.rs` | L5a | `CompiledSchema`：编译产物句柄、`_parse_raw`/`_build_raw` 入口 |
| `compile/` | L5b | `mod.rs`：`compile_schema` 入口 + 描述符 → Node 的全部 `build_*_node`；`tests.rs`：该模块的单元测试（`#[cfg(test)] mod tests;`） |
| `descriptors/mod.rs` | L3 | 4 个 frozen 描述符 pyclass（`FormatFieldDescriptor`、`BytesDescriptor`、`GreedyBytesDescriptor`、`BytesIntegerDescriptor`），仅作编译输入 |
| `nodes/` | L6a / L6b | 执行树节点，一文件一节点，文件名对应 `Node` 变体；`nodes/mod.rs` 定义 `Construct` trait 与 `Node` 枚举；`nodes/strings/` 为字符串族（`encoding.rs` 是共享 helper，非节点）；`nodes/common.rs` 仅 Array 族共用 |
| `expr.rs` | L6c | 表达式 VM：`ExprOp` 指令集与栈式求值 |
| `stream.rs`、`context.rs`、`path.rs` | L6d | 流游标、调用期上下文（owned 槽位）、错误路径栈 |
| `call_user.rs`、`value_gate.rs`、`instance.rs`、`lifecycle.rs` | L7 | 宿主互操作：显式回调端口 `call_user` + 错误分类表、`normalize` 归一化门 + 精确内置快路径、CPython 实例/dict 辅助、GC 弱引用 |
| `error.rs` | 共享契约 + L7 | `ConstructError`（各层共享的错误契约）与异常类缓存 / `PyErr` 映射（L7） |

## 阅读时需要知道的事

- **同一文件可承载多个责任单元**，层号只标主层。`compile/mod.rs` 同时含 L5a 的
  FFI 入口与 L5b 的 builder；`error.rs` 同时含共享契约与 L7 映射；`path.rs` 是
  L6d/L7 共享叶子值。
- **依赖向下**：`nodes/` 不 import `compile`/`schema`（`struct_ref.rs` 例外，见架构
  证据 G-ARCH-07）；节点对 Python 值只经 `value_gate.rs` 的 `exact_*`/`normalize`
  与 `call_user.rs` 访问。`scripts/check_boundary.py` 以路径界定这一边界：
  `src/nodes/**` 与 `src/compile/**` 受 R-a 约束，`call_user.rs`/`value_gate.rs`
  是豁免的两扇门；`#[cfg(test)] mod X;` 声明的兄弟文件按测试代码跳过。
  **移动或拆分这些路径时必须同步更新该脚本。**
- Rust 侧按模块名字符串导入 Python 模块（`neoconstruct._errors`、`_normalize`、
  `_internals`、`_mixin`、`lib.hex`），cargo 不会发现改名；改动 Python 模块名时需
  `git grep 'import_bound("neoconstruct'`。
