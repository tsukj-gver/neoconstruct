# 测试策略

本文说明 neoconstruct 的测试如何分层、如何在本地运行、CI 以哪些检查作为合并门槛，以及编写测试时遵循的原则与当前已知缺口。"什么算完成"的验收标准见 [acceptance-criteria.md](acceptance-criteria.md)；开发环境与提交规范见 [CONTRIBUTING.md](../CONTRIBUTING.md)。

## 1. 测试分层

| 位置 | 职责 | 外部依赖 | 代表文件 |
|------|------|----------|----------|
| `tests/unit/` | Python 用户面单元测试：描述符属性、表达式编译（直接调用 `_mixin` 的编译函数）、`field()` 类型、RepeatUntil 行为、包元数据、构造器 family/模块图/导出快照、计划共享/并发/重入与共享计划 GC | Rust 扩展（缺失时相关用例以 `requires_rust` 跳过） | `test_expr_compile.py`、`test_bytes_expr.py`、`test_bl08_sites.py`（表达式站点/包装器 inner/局部名/Switch 键）、`test_repeat_until_behavior.py`、`test_constructor_families.py`、`test_module_graph.py`、`test_plan_concurrency.py`、`test_plan_shared_gc.py` |
| `tests/integration/` | 跨构造器语义：值语义矩阵、round-trip、条件分支、枚举 / 映射、Union、流 / 指针、变换 / 时间戳、对齐、显示、导入顺序与公开契约回归 | Rust 扩展；`Timestamp` 用例需可选依赖 `arrow`（缺失时 `requires_arrow` 跳过） | `test_value_semantics_matrix.py`、`test_roundtrip.py`、`test_python_contract_regressions.py` |
| `tests/errors/` | 错误类型、错误 `path` 形态、失败后的状态不变量、不可信输入（count）防御 | Rust 扩展 | `test_errors.py`、`test_error_path_quality.py`、`test_error_recovery_invariants.py` |
| `tests/parity/` | 与参考实现 `construct==2.10.70` 对比：parse / build / round-trip 三个维度，外加 rs 侧 loopback | 参考实现解释器（`PC_PYTHON`）与扩展解释器（`CRS_PYTHON`） | `test_primitives_parity.py`、`test_array_parity.py` 等 6 个文件 |
| `tests/system/` | 真实协议端到端：Modbus RTU、CAN 2.0A/B、IEC 60870-5-104、IPv4；每个协议含 parse / build / round-trip 与对参考实现的 parity | 同 `tests/parity/` | `test_modbus_rtu.py`、`test_ipv4.py` 等 |
| `tests/_helpers/` | 测试公共组件（`_` 前缀，pytest 不收集）：parity 子进程 harness 与结果规范化 | — | `parity.py`、`normalize.py` |
| `tests/conftest.py` | `sys.path` 幂等保护、venv fixtures、通用 fixtures | — | — |
| `src/**/*.rs` 内 `#[cfg(test)]` | Rust 单元测试，与被测代码同文件或同目录子文件（`#[cfg(test)] mod tests;` → `tests.rs`）；pyo3 以嵌入模式初始化解释器 | `PYO3_PYTHON`（3.10–3.13 解释器） | `src/context.rs`、`src/error.rs`、`src/compile/tests.rs` |
| `tests/rust/bench_context_ops.rs` | Rust 集成测试目标 `bench_context_ops`：Context 操作微基准，唯一测试标记为 `#[ignore]` | 同上 | 在 `Cargo.toml` 用 `[[test]]` 显式声明（cargo 不递归子目录） |
| `bench/` | 性能基准套件（非 pytest）：对照 `construct==2.10.70`，结果写入 `bench/results/`（不入库） | 两个 venv | 见 [bench/README.md](../bench/README.md) |

## 2. pytest 配置与环境解析

[pyproject.toml](../pyproject.toml) 的 `[tool.pytest.ini_options]` 只有三项：

- `pythonpath = ["python"]`：把工作区 `python/` 放到 `sys.path` 最前，保证测的是工作区源码，而不是 site-packages 里的同名包（基准环境可能安装了原版 `construct`）。
- `testpaths = ["tests"]`：裸跑 `pytest` 即全量。
- `addopts = "-ra"`：输出摘要（失败 / 跳过原因）。未配置 markers，也没有覆盖率配置。

[tests/conftest.py](../tests/conftest.py) 在此之上做两层幂等保护：再次把 `python/` 插到 `sys.path[0]`；清除已缓存的 `construct` / `construct.*` 模块。随后提供 session 级 venv fixtures：

| Fixture | 解析顺序 | 用途 |
|---------|----------|------|
| `rs_python` | 环境变量 `CRS_PYTHON` → 项目根 `.venv` → `sys.executable` | 安装了 neoconstruct 扩展的解释器（rs 侧子进程） |
| `py_python` | 环境变量 `PC_PYTHON` → 项目根 `.venv-pc` → `sys.executable` | 安装了 `construct==2.10.70` 的解释器（py 侧子进程） |
| `venv_pair` | 聚合上两者与 `crs_python_dir`（`python/` 绝对路径） | 可直接 `run_parity_case(..., **venv_pair)` |

同一套解析顺序在多处实现，必须保持一致：`tests/conftest.py`（pytest fixtures）、`tests/system/_system_helpers.py`（system 测试的轻量 runner）、`bench/` 各基准脚本内的 `_resolve_venv`（如 `bench_struct.py`；`bench/_helpers/runner.py` 的 `BenchRunner` 只接收解析结果）。`CRS_PYTHON` 是历史沿用的名字，指向 neoconstruct 环境；`PC_PYTHON` 指向参考实现环境。

**为什么用子进程**：参考实现与 neoconstruct 是两个不同的包，各自需要不同的 `sys.path` 顺序与模块缓存状态。parity harness 为每个 case × 实现各启动一个解释器，用 JSON 回传结果（模板见 [tests/_helpers/parity.py](../tests/_helpers/parity.py) 的 `PARITY_SCRIPT_TEMPLATE`）。比对前结果经 [tests/_helpers/normalize.py](../tests/_helpers/normalize.py) 规范化：过滤 `_` 前缀键（参考实现容器的内部状态）、`bytes` 转 hex、`float` 取 6 位小数、NaN / ±Inf 转字符串哨兵。这些中间形态只存在于测试子进程，不进入运行时数据路径。

**回退的代价**：环境变量与项目内 venv 都缺失时回退到 `sys.executable`；若该解释器没有安装对应包，parity / system 测试会**失败**而不是跳过。这是有意为之（CI 必须显式配置），本地排错时先确认两个解释器指向正确。

## 3. 本地运行

### 3.1 一次性准备

Windows（PowerShell）：

```powershell
# 扩展环境（CRS）：需 CPython 3.10–3.13
python -m venv .venv
.venv\Scripts\python -m pip install maturin pytest
.venv\Scripts\python -m maturin develop --release
.venv\Scripts\python -m pip install arrow      # 可选：Timestamp 用例

# 参考实现环境（PC）
python -m venv .venv-pc
.venv-pc\Scripts\python -m pip install "construct==2.10.70"
```

Linux / macOS：

```bash
python -m venv .venv && .venv/bin/python -m pip install maturin pytest
.venv/bin/python -m maturin develop --release
.venv/bin/python -m pip install arrow           # 可选：Timestamp 用例
python -m venv .venv-pc && .venv-pc/bin/python -m pip install "construct==2.10.70"
```

> 创建两个 venv 的解释器必须是 CPython 3.10–3.13（`pyproject.toml` 的 `requires-python`，也是 pyo3 0.22 的支持上限）。PATH 上默认 `python` 版本过新时，Windows 用 `py -3.13 -m venv .venv`，Linux / macOS 用 `python3.13 -m venv .venv`。

> pytest 测的是 `.venv` 中**已安装的扩展**加上工作区 `python/` 源码。修改 `src/` 后必须重新执行 `maturin develop`，否则跑的是旧内核。

### 3.2 pytest

```powershell
# Windows：显式指定两个解释器（与 CI 一致）
$env:CRS_PYTHON = (Resolve-Path .venv\Scripts\python.exe).Path
$env:PC_PYTHON  = (Resolve-Path .venv-pc\Scripts\python.exe).Path
.venv\Scripts\python -m pytest tests/ -q
```

```bash
# Linux / macOS
CRS_PYTHON="$PWD/.venv/bin/python" PC_PYTHON="$PWD/.venv-pc/bin/python" \
  .venv/bin/python -m pytest tests/ -q
```

按依赖拆分运行：

```bash
.venv/bin/python -m pytest tests/unit tests/integration tests/errors -q   # 不需要参考实现
.venv/bin/python -m pytest tests/parity tests/system -q                   # 需要参考实现
```

### 3.3 Rust

```bash
cargo fmt --all -- --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --locked
```

- `cargo test` 需要链接 Python 解释器（pyo3 嵌入模式），解释器由 `PYO3_PYTHON` 指定，默认取 PATH 上的 `python`。pyo3 0.22 最高支持 CPython 3.13：本机默认 `python` 若是 3.14，构建配置会直接拒绝。此时把 `PYO3_PYTHON` 指向任意 3.10–3.13 解释器（例如 `.venv`）：

  ```powershell
  $env:PYO3_PYTHON = (Resolve-Path .venv\Scripts\python.exe).Path   # Windows
  ```

  ```bash
  PYO3_PYTHON=.venv/bin/python cargo test --locked                   # Linux / macOS
  ```

- [Cargo.toml](../Cargo.toml) 默认**不**启用 `pyo3/extension-module`，正是为了让 `cargo test` 能链接 libpython；maturin 打包时由 `pyproject.toml` 显式启用。
- `--locked` 与 CI 一致：依赖变更必须同步提交 `Cargo.lock`。

### 3.4 性能基准

```bash
# Rust 微基准（默认 ignored，需显式开启）
cargo test --release --test bench_context_ops -- --nocapture --ignored

# Python 基准套件（neoconstruct vs construct 2.10.70）
.venv/bin/python bench/bench_struct.py              # 其余脚本与参数见 bench/README.md

# old→new 同语义普通路径回归门禁（两个 venv 需事先装好对应版本；协议见 performance.md）
python bench/perf_gate.py --base-python <base>/.venv/bin/python --after-python <after>/.venv/bin/python --rounds 48
```

结果写入 `bench/results/`（已 gitignore，不随仓库分发）。基准需要同时访问两个实现：`bench_struct.py` 与各集成基准脚本使用与 conftest 相同的 venv 解析顺序；`bench_expr` / `bench_bitstream` / `bench_stages` / `bench_breakdown` 仍要求主解释器同时安装两个实现。

### 3.5 提交信息

```bash
npm ci
npx commitlint --from origin/main --to HEAD --verbose
```

## 4. CI 如何验收

[ci.yml](../.github/workflows/ci.yml) 在 push 到 `main`、pull request 以及被复用（`workflow_call`）时触发；同一分支的新一轮运行会取消进行中的旧运行。所有 Action 以 commit SHA 固定。

| Job | 矩阵 | 检查内容 |
|-----|------|----------|
| `commitlint`（Commit messages） | ubuntu | Node 24 + `npm ci`；按事件取提交范围（PR：`base..head`，push：`before..after`，新分支回退到 tip 提交）运行 commitlint。tag 触发时脚本直接成功退出，job 保持 success，以便被发布流程复用时 `needs` 结果不失败 |
| `rust-checks` | ubuntu, windows | Python 3.13（供 pyo3 链接）+ rust stable（rustfmt、clippy）：`cargo fmt --all -- --check` → `cargo clippy --release --locked --all-targets -- -D warnings` → `cargo test --locked`（`PYO3_PYTHON=python`） |
| `python-tests` | ubuntu, windows × Python 3.10 / 3.11 / 3.12 / 3.13 | `.venv` 安装 maturin + pytest 并 `maturin develop --release`；`.venv-pc` 安装 `construct==2.10.70`；设置 `CRS_PYTHON` / `PC_PYTHON` 后 `pytest tests/ -q`（全量，含 parity 与 system） |

三个 job 全部通过才算 CI 通过；矩阵内 `fail-fast: false`，一个组合失败不取消其他组合。

除 [ci.yml](../.github/workflows/ci.yml) 外，还有两个独立 workflow：

- [gates.yml](../.github/workflows/gates.yml)（**P0 regression gates**）包含两个 job：其一是**静态边界门禁**（`scripts/check_boundary.py`，stdlib 实现，无需构建）：扫描 `src/` 及 `src/constructors/**` 执行规则——R-a：`src/nodes/**`、`src/compile/**`、`src/constructors/**` 不得对非精确对象使用 `extract`/`repr`/协议性 `getattr`/`PyBuffer`/`RichCompare` 等（精确内置门与 L7 两扇门只允许在 `src/value_gate.rs`、`src/call_user.rs`）；R-b：禁止 `impl From<PyErr> for ConstructError` 隐式折叠与 `src/nodes/**` 中丢弃 PyErr 的 `map_err(|_|`；R-c：禁止协议名字符串字面量探测；R-d：`src/compile/**` 与 `src/constructors/**` 禁止按类型名/字符串分派和 `extract::<*Descriptor>` 分派（仅允许精确 `boundary-allow(R-d)` 的 family pyclass 字段读取）；R-e：生产 `Node::*`/`*Node::new` 仅 family builder 可构造（节点自身 impl 只处理自身，cfg(test)/模式位置不误报；allow=0）；R-g：`CompiledSchema {` 仅允许 `src/schema.rs` 的 `fn new_owner` 体内唯一字面量。例外必须为固定文件清单或行内 `boundary-allow(R-x)` 注释（R-g 不接受行内豁免）；其二是 `p0-regression-gates` job 的具名 P0 回归 step：GC weakref、声明协议、EnumInteger 单源、常量整数参数、异常边界、Context 权威/回滚、执行计划 owner/token/recompile/并发重入/共享 GC、Python 模块图/导出 identity、表达式 VM 编译/op/对象栈语义。这些测试文件与全量 `python-tests` 重叠——该 job 的价值是把 P0 回归呈现为独立、具名的门禁结果，而不是淹没在全量矩阵里；平台覆盖仍由全量矩阵承担（gate job 只跑 ubuntu）。并发/重入测试仅覆盖 GIL 约束（不是 free-threaded 安全证明）；性能回归阻断门禁、parity 分歧统一登记仍未实现，此处不伪造。
- [nightly.yml](../.github/workflows/nightly.yml)（**Nightly benchmarks**）：每日定时（UTC 21:30）+ 手动触发，做基准**记录**而非阈值门禁：Rust Context 微基准（`cargo test --release --locked --test bench_context_ops -- --nocapture --ignored`）与两个无 gate 逻辑的记录型脚本（`bench_stages.py`、`bench_breakdown.py`），结果作为 artifact 上传。没有已批准、与版本绑定的共享 runner 性能预算，因此不设阈值；带加速比 gate 的 bench 脚本（`bench_struct.py` 等）因阈值针对本地/专用硬件、未在共享 runner 上验证，不接入 CI。parity / system 不在此重复——`python-tests` 每次 push/PR 已全量运行。

发布流程（[release.yml](../.github/workflows/release.yml)，tag `v*` 触发）把 CI 作为发布前的门禁之一：

1. `check-version`：tag 必须等于 `v` + `Cargo.toml` 的 `[package] version`，否则不构建。
2. `sdist` + `wheels`：5 个平台（linux x86_64 / aarch64、macOS x86_64 / arm64、Windows x86_64）× 4 个 Python 版本，共 20 个 wheel。
3. `verify`：在干净 venv 中 `pip install --no-index --find-links dist neoconstruct`，校验 tag、`neoconstruct.__version__`、已安装发行版本三者一致，导入路径位于 `sys.prefix`（而非源码树），并用 `StructMixin` 做一次最小 parse / build round-trip smoke。
4. `tests`：复用 ci.yml（Rust checks + Python 矩阵）。
5. `publish`：以上全部成功后以 Trusted Publishing 发布到 PyPI。

## 5. 当前规模

以实际运行输出为准，本文不维护精确计数。参考量级：

- pytest 全量约 2.3k 用例。跳过项只应来自两类：parity 中有意不做的 build-only 用例（`test_adapter_parity.py`，8 个）与缺少 `arrow` 时的 `Timestamp` 用例。parity / system 每个子进程都要启动一次解释器，全量耗时以十秒计。
- `cargo test --locked` 约 1.5k 个 Rust 单测（lib 目标）+ `bench_context_ops` 的 1 个 ignored；doc-tests 目前为空。

若本地出现上述两类之外的跳过或失败，先检查环境（§3.1）而不是改测试。

## 6. 测试原则

1. **按被测语义组织与命名。** 文件头 docstring 写明"被测语义 / 期望值来源 / 核心语义约定"（范例：`tests/integration/test_value_semantics_matrix.py`、`test_transform_semantics.py`）；测试类按"构造器 × 模式"分组，函数名描述"条件 → 预期"。每个用例 docstring 末尾标注期望值来源：`[文档]`（API 契约或文档承诺）、`[基线]`（实测绿灯行为锚定）、`[自然]`（最小惊讶 / 语义自然性）。
2. **状态隔离。** dataclass 一律定义在测试函数体内（独立编译，避免类名冲突与编译缓存串扰）；parity 与 bench 走子进程；conftest 清除模块缓存。"失败后无残留状态"本身是被测不变量（`tests/errors/test_error_recovery_invariants.py`）。
3. **parity 是回归网，不是正确性的唯一来源。** parity 表示"与 `construct==2.10.70` 的观测行为一致"；neoconstruct 的自主语义（声明式 dataclass API、编译期 fail-fast、显式错误）由 integration / errors 测试锁定；与参考实现的有意差异写进 [limitations.md](limitations.md)。有意不比的维度用 `pytest.skip` 并写明原因；用 `check_parse=False` 之类的开关关闭某个维度时必须留下说明。
4. **错误断言优先类型与 `path`，其次才是消息。** 用 `pytest.raises(StreamError)` 加 `exc_info.value.path == "root.items[2].b"`；消息子串只用于补充核对关键数值（如 `expected 4, got 3`），**不得**作为判断错误类型的依据。此前的教训：曾按消息子串（"unresolved" / "未解析"）猜测前向引用未解析来安装延迟编译桩，造成误判；已改为按 `UnresolvedReferenceError` 类型分派，并由 `tests/integration/test_python_contract_regressions.py` 锁定。消息文本不是稳定契约。
5. **回归测试要越过实现内部的阈值。** 只在阈值内取值的用例可能"偶然通过"：CPython 小整数缓存上限 256 → 用 301 次迭代（`test_index_terminator_beyond_small_int_cache_parse_and_build`）；表达式槽位内联容量 16 → 用 20 个槽位；`PyLong_AsLongLong` 返回 `-1` 的歧义 → 单独用例；整数边界 0 / 最大值 / 超界各一。
6. **性能与功能分开。** pytest 中不放时间断言；性能验证走 `bench/`（相对 construct 的加速比：多次采样取中位数、Welch t 检验）与 ignored 的 Rust 微基准，old→new 回归用 `bench/perf_gate.py` 的门禁协议（逐轮交替、几何平均点值、log-ratio t 区间）；perf 敏感改动附前后对比。`tests/integration/test_checksum_bench.py` 是开发自检脚本，pytest 不会从中收集用例，属历史遗留位置（见 §7）。
7. **Rust 侧约定。** `#[cfg(test)]` 与被测代码同文件；错误映射同时覆盖 fast path 与 slow path（`src/error.rs`）；每个 `unsafe` 块带 `SAFETY` 注释写明前置条件与借用对象的 owner / 保活窗口；涉及借用槽位的改动必须配第 5 条要求的回归。

## 7. 已知缺口与改进优先级

与 construct 的已知差异（有意/非有意）统一登记在 [api/parity-divergences.md](api/parity-divergences.md)，由 [tests/unit/test_parity_divergences.py](../tests/unit/test_parity_divergences.py) 校验表结构、DEC/FR/AC 引用、链接/锚点与跳过集合覆盖；该测试只读文档/源码，不依赖 Rust 扩展，并作为 `gates.yml` “Python module graph and public export gates” 的具名 step 运行。

| 优先级 | 缺口 | 现状 | 建议 |
|--------|------|------|------|
| 高 | 文档示例没有执行守卫 | `python/`、`src/` 的 docstring 与 README / docs 中的示例代码从不运行；已出现示例不可运行、参数说明与实现不符的情况（见 [acceptance-criteria.md](acceptance-criteria.md) §1） | 为 [API 参考](api/README.md)的代码块建立执行 harness（提取为 pytest 用例）；README 快速开始纳入 pytest；存量 docstring 清理后再考虑 `--doctest-modules` |
| 高 | 公开 API 与文档漂移校验 | `test_public_exports.py`/`test_module_graph.py` 已有顶层 195、family/兼容层精确导出、identity、旧路径与导入顺序门禁；docs/api 与 `__all__` 仍无自动互相校验 | 补 docs/api 与 `__all__` 导出对照；旧兼容路径变更时同步更新模块图 allowed-edge 表 |
| 中 | Python 侧无 lint / type gate | 无 ruff / mypy / pyright 配置，CI 不运行 | 引入 ruff 与 mypy（或 pyright）检查 `python/`，加入 CI |
| 中 | parity / system 环境缺失时不跳过 | 回退 `sys.executable` 后以失败收场，本地易误判为回归 | conftest 探测参考实现可导入性，缺失时 skip 并醒目提示；CI 用开关禁止 skip |
| 中 | 无覆盖率度量 | 无 coverage 配置或上报 | 本地 `pytest-cov` 报告；新节点的覆盖率作为评审参考 |
| 中 | 性能回归门禁的 CI 阻断 job 未激活 | old→new 同语义普通路径的门禁脚本 `bench/perf_gate.py` 已落地（固定用例、逐轮交替、点值/CI、JSON 审计留档；只有满足正式协议下限（轮次 ≥48 等）且环境一致/绑核生效的运行才是门禁证据，冒烟/诊断/错误一律退出码 2；决策与统计由 `tests/unit/test_perf_gate.py` 覆盖），但**没有 CI job 调用它**；`bench/results/` 不入库；[performance.md](performance.md) 的数字为手动对照快照；nightly.yml 仅记录 Rust 微基准与 `bench_stages` / `bench_breakdown`（见 §4）：共享 runner 上无已批准预算，带加速比 gate 的 bench 脚本未在共享 runner 上验证，不接入 | 在专用/固定环境 runner 上预注册 baseline 包并验证 `perf_gate.py` 的噪声与阈值后，接入阻断 job（需维护者决策）；报告作为 artifact 留档 |
| 中 | 并发/重入与共享计划 GC 无独立 CI job | 已有 `tests/unit/test_plan_concurrency.py`、`test_plan_shared_gc.py`，随全量 `python-tests` 运行；仅覆盖 GIL 约束、非 free-threaded | 如需阻断，将两个文件纳入 `gates.yml` 具名 step |
| 低 | 测试文件位置 / 自述不一致 | `test_checksum_bench.py` 是脚本却位于 `tests/integration/`；`test_repeat_until_descriptor.py` 自述"无 pytest"但由 pytest 收集 | 迁移到 `bench/` 或更正说明 |
| 低 | Rust doc-tests 为空 | 仅一个 `sh` 代码块被忽略 | 为 Rust 公开 API 的 `///` 示例补 doctest |
