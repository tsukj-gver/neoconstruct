# 验收标准

本文定义 neoconstruct 中“一项变更算完成、一个行为算合格”的标准：契约来源与优先级、每类变更的检查清单、功能验收矩阵的写法，以及目前尚未满足的验收项。测试如何分层与运行见 [testing.md](testing.md)。

## 1. 契约来源与优先级

测试与 docstring 曾在事实上充当规范，并出现过漂移。两个仍然可见的例子都在 `Union` 的 docstring（[python/neoconstruct/_descriptors.py](../python/neoconstruct/_descriptors.py)）里：

- 参数说明写 `parsefrom: None / int / str / 表达式`，但内核只接受 `None` / `int` / `str`；传表达式在类定义时即抛 `CompilationError`（"Union parsefrom as expression not yet supported"）。
- 示例直接在描述符上调用 `d.parse(b"...")`，而 `UnionDescriptor` 没有 `parse` / `build`——构造器只有嵌入 `StructMixin` 字段后才可 parse / build。

这类漂移不能靠"更仔细地写 docstring"解决，而是靠明确契约层级，并让每条契约同时有测试与文档两个锚点。约定如下：

1. **公开契约**——签名、参数取值、parse / build 语义、返回值形态、错误类型——以 [API 参考](api/README.md)（`docs/api/`）和本文为准；[README.md](../README.md)、[features.md](features.md)、[limitations.md](limitations.md) 与之保持一致。
2. **测试锁定契约**：每条契约至少一个测试；测试失败意味着契约变更，必须同步文档，不得只改测试。
3. **docstring 与源码注释**只解释实现，不单独引入契约；与 API 参考冲突时以 API 参考为准并修正 docstring。
4. **与参考实现 `construct==2.10.70` 的差异**必须显式写进 [limitations.md](limitations.md)，不能只存在于测试里。
5. **示例代码是契约的一部分**：写进文档的示例必须能在当前版本运行。

## 2. 完成定义（DoD）

一项变更合并前应满足以下全部适用条目（纯文档变更适用 2.8 与 3.7）。

### 2.1 行为与声明一致

- [ ] 受影响的每个公开构造器 / 参数在 API 参考中有定义：签名、取值范围、parse 行为、build 行为、返回值形态。
- [ ] docstring、README、[features.md](features.md)、[limitations.md](limitations.md) 与实现一致；文档示例可运行。
- [ ] "不支持"的行为有**显式**失败方式：优先编译期 `CompilationError`（类定义时即报），其次运行期专用异常；禁止静默忽略参数、返回错误值或让错值流向下游。

### 2.2 支持与不支持都有定义和测试

- [ ] 支持的输入：parse → build → parse 对称至少一例，断言**字段值**而不只是字节。
- [ ] 不支持的输入：拒绝时机（编译期 / 运行期）、异常类型、是否带 `path`，各有测试。
- [ ] 边界：空输入、恰好长度、差 1 字节、整数上下界（0 / 最大 / 超界）、EOF。

### 2.3 错误契约稳定

- [ ] 异常类型精确：用户 `except <具体子类>` 可捕获。新增错误类型必须同时进入 [_errors.py](../python/neoconstruct/_errors.py) 的层次表、Rust `ConstructError` 变体映射、`__all__` 与 API 参考错误表。
- [ ] `path` 属性形态稳定：`root.<字段链>[<索引>]...`（如 `root.items[2].b`）；编译期错误 `path is None`。
- [ ] `str(e)` 格式：`path` 非 `None` 时为 `"Error in path {path}\n{message}"`，否则为 `message`。消息文本可以改，类型与 `path` 不可随意改。
- [ ] 用户回调中 `raise ExplicitError` / `CancelParsing` 跨内核边界类型保真，不被降级为 `GenericConstructError`。
- [ ] 失败无副作用：parse 失败不修改输入、不残留状态；build 失败不影响其他实例。

### 2.4 边界与回归

- [ ] 修 bug 必须附带"修复前失败、修复后通过"的回归测试。
- [ ] 回归输入越过实现内部阈值（小整数缓存 256、表达式槽位内联容量 16、`PyLong_AsLongLong` 的 `-1` 歧义值等），否则用例可能在阈值内偶然通过。
- [ ] 回归测试放进对应分层目录，文件头写明被测语义与期望值来源（见 [testing.md](testing.md) §6）。

### 2.5 内存安全（Rust 内核）

- [ ] 新增或修改的 `unsafe` 块带 `SAFETY` 注释：前置条件、借用指针的 owner 与保活窗口、GIL 假设。
- [ ] 涉及借用槽位（`Context` 表达式环境、RepeatUntil 的 Element / Index 同步）的改动，配超过小整数缓存的回归测试与引用计数断言测试。
- [ ] 用户可触发的输入路径不得 `panic!` / `unwrap`；错误一律经 `ConstructError` 映射为 Python 异常。
- [ ] `cargo clippy --release --locked --all-targets -- -D warnings` 零告警。

### 2.6 性能不回归

- [ ] 热路径改动（`src/compile/mod.rs`、`src/context.rs`、`src/nodes/struct_node.rs`、`src/expr.rs`）附 bench 前后对比（`bench/` 脚本或 `bench_context_ops`）；没有对比数据不合并 perf 敏感改动。
- [ ] 新构造器加入 bench 对照场景；目标参考 [performance.md](performance.md)（相对 construct 2.10.70 ≥4x），未达标需在 performance.md 说明原因。
- [ ] 功能测试中不放时间断言。

### 2.7 CI 全部通过

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --release --locked --all-targets -- -D warnings`
- [ ] `cargo test --locked`
- [ ] `pytest tests/ -q` 全量：Python 3.10 / 3.11 / 3.12 / 3.13 × Linux / Windows，含 parity 与 system
- [ ] commitlint（Conventional Commits）
- [ ] Action 以 commit SHA 固定；依赖变更同步 `Cargo.lock`（CI 使用 `--locked`）

### 2.8 文档与示例

- [ ] 行为变更同步：API 参考（主）、[features.md](features.md)（清单）、[limitations.md](limitations.md)（限制）、README（影响安装或快速开始时）。
- [ ] 示例可在当前版本运行；文档只描述当前状态，不写内部过程、日期或任务编号。
- [ ] 破坏性变更：commit 带 `!` 或 `BREAKING CHANGE:` footer，版本号按 SemVer 递增，并在 limitations.md 或迁移说明中记录。

### 2.9 版本与发布

- [ ] 版本号唯一来源是 [Cargo.toml](../Cargo.toml) 的 `[package] version`；`neoconstruct.__version__` 与之一致（`tests/unit/test_package_metadata.py`、发布流程的 `check-version` / `verify`）。
- [ ] 发布 tag 为 `v{version}`；产物在干净 venv 离线安装并通过 smoke（发布流程 `verify`）。

## 3. 变更检查清单（按变更类型）

### 3.1 新增描述符 / 构造器

1. **内核**：`src/nodes/<name>.rs` 实现节点 parse / build，并在同文件写 `#[cfg(test)]`；在 `src/nodes/mod.rs` 注册；Python 描述符声明 `__constructor_id__` 并在 `ConstructorSpec` 注册表登记对应族 builder（`src/constructors/`）；`src/descriptors/mod.rs` 暴露 pyclass，`__module__` 为规范名 `neoconstruct`。
2. **Python 用户面**：Python 侧描述符（如 Conditional 系列）在 `_conditional.py` 或 `_descriptors.py` 定义类与工厂函数，并实现 `_expr_params` 协议。
3. **导出**：[python/neoconstruct/__init__.py](../python/neoconstruct/__init__.py) 的导入块与 `__all__` **两处同步**（工厂函数与 `*Descriptor` 类）。
4. **表达式参数**（length / count / pad 等）：`_mixin.py` 的表达式收集能拿到该参数；编译期拒绝路径（引用 WO 字段、前向引用、float / bool、lambda）有测试。
5. **测试**：
   - unit：描述符属性、`repr`、编译期拒绝；
   - integration：语义矩阵（× `field` / `rfield` / `wfield`、× 嵌套位置、实例化 / parse / build 缺省与显式）与 round-trip；
   - errors：parse 侧与 build 侧各一例错误类型 + `path`；
   - parity：有 construct 对应物时加入对比文件；
   - system：协议常用构造器加入对应协议测试；
   - §4 的验收矩阵新增行。
6. **文档**：API 参考条目（签名、参数、语义、错误、可运行示例）、[features.md](features.md) 清单、[limitations.md](limitations.md)（如有边界）。
7. **性能**：bench 场景与本地结果。
8. **提交**：`feat(<scope>): ...`；破坏性变更按 2.8。

### 3.2 修改表达式语法或编译器（`_mixin.py` 表达式编译、`src/expr.rs` VM）

- 编译期拒绝与运行期错误（除零、溢出、负移位、类型不符）各有类型断言；更新 `test_expr_compile.py`、`test_expression_arithmetic.py`、`test_expression_context_limits.py`；`bench/bench_expr.py` 前后对比；API 参考的表达式章节同步。

### 3.3 修改错误类型或 `path`

- 类型变化按破坏性变更处理；`path` 形态变化需更新 `tests/errors/test_error_path_quality.py` 与 API 参考错误表；`_errors.py` 层次表与 Rust 变体映射同步。消息可以改，但不得让既有的"类型 + path"断言失效。

### 3.4 修改 `field()` / `rfield()` / `wfield()` 或值语义

- 影响面：`_mixin.py`、`src/nodes/struct_node.rs`、`src/context.rs`、`src/instance.rs`。必须全量通过 `test_value_semantics_matrix.py`、`test_field_value_regressions.py`、`test_field_types*.py`；隐式 `default=None` + `kw_only=True` 的行为与 [limitations.md](limitations.md) 一致。

### 3.5 修改 `unsafe` 或借用槽位（`context.rs`、`repeat_until.rs`、`element.rs`、`instance.rs`、`strings/encoding.rs`）

- 更新 SAFETY 注释与 owner 生命周期说明；超过 256 的回归、引用计数断言；`cargo test --locked` 通过且 clippy 零告警；`bench_context_ops` 前后对比。

### 3.6 修改 CI 或发布流程

- Action 以 SHA 固定；Rust 命令保持 `--locked`、`--all-targets`、`-D warnings`；Python 矩阵保持 3.10–3.13 四个版本（与 [pyproject.toml](../pyproject.toml) 的 classifiers 一致）；tag 流程的 `needs` 链完整（check-version → artifacts → verify → tests → publish）。

### 3.7 仅文档变更

- 相对链接可达；示例可运行；不写内部过程；与 [testing.md](testing.md)、API 参考之间用链接代替重复叙述。

## 4. 功能验收矩阵

### 4.1 模板

| 编号 | 行为 | 输入 | 预期 | 错误类型 / `path` | 测试位置 | 文档位置 |
|------|------|------|------|-------------------|----------|----------|
| X-1 | 一个可观察行为 | 具体字节 / 值 | 具体字节 / 字段值 | 正常路径写 `—` | 测试文件 | 文档章节 |

填写规则：

- 每行只写一个可观察行为；输入具体到字节或值，预期写到字节或字段值。
- 错误行写明异常类型与 `path`；编译期错误写 `path is None`。
- 测试位置写到文件，文档位置写到章节。某列暂时为空就是缺口，要在 §5 登记。
- 有意不支持的输入也要成行，"错误类型"列写拒绝方式。

### 4.2 现有行为示例

以下各行均在当前版本上核对过；"API 参考"指 [docs/api/](api/README.md) 中对应构造器的条目。

| 编号 | 行为 | 输入 | 预期 | 错误类型 / `path` | 测试位置 | 文档位置 |
|------|------|------|------|-------------------|----------|----------|
| S-1 | `StructMixin` parse / build 对称（README 快速开始的 `Header`：`Int16ub` + `Int8ub` + `Bytes(4)`） | `Header(magic=0xCAFE, version=1, payload=b"ABCD").build()`；再 `Header.parse(...)` | `b"\xCA\xFE\x01ABCD"`；parse 结果等于原实例 | `—` | `tests/integration/test_roundtrip.py`、`test_example.py`；发布流程 `verify` 的 smoke | README「快速开始」；API 参考 StructMixin |
| S-2 | 同上，parse 字节不足 | `Header.parse(b"\xCA\xFE\x01AB")` | 拒绝 | `StreamError`，`root.payload` | `tests/errors/test_error_path_quality.py`、`test_errors.py` | API 参考错误表 |
| S-3 | 同上，build 长度不符 / 字段缺值 | `Header(magic=1, version=1, payload=b"ABC").build()`；`payload=None` | 拒绝 | `FieldLengthError`，`root.payload`；`FieldValueMissingError`，`root.payload` | `tests/errors/test_errors.py`、`test_error_path_quality.py` | API 参考错误表 |
| B-1 | `Bytes` 长度表达式（字段引用 + 算术） | `count: int = field(Int8ub)`，`data: bytes = field(Bytes(count * 2))`；`parse(b"\x03ABCDEF")` | `count == 3`，`data == b"ABCDEF"`；build 写回同字节 | `—` | `tests/unit/test_bytes_expr.py` | [features.md](features.md)「字段名直接引用」；API 参考 Bytes |
| B-2 | `Bytes` build 长度与表达式不符 | `Msg(count=3, data=b"AB").build()` | 拒绝 | `FieldLengthError`，`root.data` | `tests/unit/test_bytes_expr.py`、`tests/errors/test_errors.py` | API 参考 Bytes |
| B-3 | `Bytes` 长度引用 WO 字段 / 后序字段 | `count: int = wfield(Int8ub)`，`data: bytes = field(Bytes(count))`；或被引用字段声明在 `data` 之后 | 类定义即拒绝 | `CompilationError`，`path is None` | `tests/unit/test_bytes_expr.py`、`test_compile_errors.py` | API 参考表达式约束 |
| R-1 | `RepeatUntil` + `Element`：哨兵包含在结果中 | `e: int = rfield(Element())`，`items: list = field(RepeatUntil(e > 200, Int8ub))`；`parse(bytes([1, 2, 3, 201, 9]))` | `items == [1, 2, 3, 201]`；`P(items=[1, 2, 201]).build() == b"\x01\x02\xc9"` | `—` | `tests/unit/test_repeat_until_behavior.py`、`tests/errors/test_error_path_quality.py` | [features.md](features.md) Array 清单；API 参考 RepeatUntil / Element |
| R-2 | 同上，读到 EOF 仍未出现哨兵 | `P.parse(bytes([1, 2, 3]))` | 拒绝（EOF 不是终止条件） | `StreamError`，`root.items[3]` | `tests/errors/test_error_path_quality.py` | API 参考 RepeatUntil |
| R-3 | 同上，build 时无元素满足终止表达式 | `P(items=[1, 2, 3]).build()` | 拒绝 | `RepeatError`，`root.items` | `tests/errors/test_repeat_generic_adapter_errors.py`、`tests/unit/test_repeat_until_behavior.py` | API 参考 RepeatUntil |
| R-4 | 同上，terminator 传 lambda / 函数 | `RepeatUntil(lambda x, l, c: x > 5, Int8ub)` | 类定义即拒绝 | `CompilationError`，`path is None` | `tests/unit/test_repeat_until_descriptor.py` | API 参考 RepeatUntil |
| U-1 | `Union` 的 `parsefrom` 接受 `None` / `int` / `str` | `Union(0, raw=Bytes(2), num=Int32ub)`；`parse(b"ABCD")` | `u["raw"] == b"AB"`，流前进到 `forwards[0]` | 索引越界：`UnionError` | `tests/integration/test_union_semantics.py`、`tests/errors/test_mapping_union_errors.py` | API 参考 Union |
| U-2 | `Union` 的 `parsefrom` 传表达式 | `Union(n, Int8ub, Int16ub)`（`n` 为前序字段） | 类定义即拒绝 | `CompilationError`，`path is None` | **缺**（仅 Rust 编译分支有单测） | **缺**（docstring 反而声称支持，见 §1） |
| F-1 | `field(..., context=...)` 未实现 | `x: int = field(Int8ub, context={"k": 1})` | 类定义即拒绝 | `CompilationError`，`path is None` | `tests/integration/test_value_semantics_matrix.py` | [limitations.md](limitations.md) |

## 5. 已知验收缺口与补齐路线

| 缺口 | 不满足的条目 | 补齐路线 |
|------|--------------|----------|
| 文档示例不可运行、参数说明与实现不符（`Union` docstring 两处） | §1 第 1 / 5 条、2.1、2.8 | 修正 docstring；API 参考为 `Union` 写明 `parsefrom` 仅接受 `None` / `int` / `str`；所有示例改为嵌入 `StructMixin` 的可运行形式，并接入示例执行 harness（见 [testing.md](testing.md) §7） |
| `Union` `parsefrom` 表达式被拒绝但无 Python 侧专项测试 | 2.2 | 在 `tests/unit` 或 `tests/errors` 增加"类定义即 `CompilationError`"用例（矩阵 U-2） |
| `__all__` / 导出面无漂移校验 | 2.1 | 导出快照测试；与 API 参考互相校验 |
| Python 侧无 lint / type gate | 2.7 | ruff + mypy 进 CI（见 [testing.md](testing.md) §7） |
| 无 CHANGELOG | 2.8 破坏性变更记录 | 新增 CHANGELOG 或在发布说明中维护；在此之前以 `BREAKING CHANGE` footer + [limitations.md](limitations.md) 为准 |
| parity 有意跳过的 build-only 用例未进矩阵 | 2.2 | 在矩阵中登记"parse 不比对"的原因与依据 |
| 性能回归无门禁 | 2.6 | bench 报告带版本 / commit；CI 定时运行子集（见 [testing.md](testing.md) §7） |
