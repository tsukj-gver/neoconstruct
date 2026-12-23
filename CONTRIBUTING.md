# Contributing to neoconstruct

先阅读 [README.md](README.md) 了解项目定位与快速开始。文档地图见 [docs/README.md](docs/README.md)；接口契约见 [docs/api/README.md](docs/api/README.md)；架构与设计见 [docs/architecture.md](docs/architecture.md)。

## 开发环境

- Python 3.10–3.13（CI 覆盖 3.10 / 3.11 / 3.12 / 3.13）
- Rust stable 工具链
- [maturin](https://github.com/PyO3/maturin)
- Node.js 22.12+（用于 commitlint / npm ci）

## 目录结构

```
.github/          # GitHub Actions：CI 与发布
Cargo.toml        # Rust crate 清单（仓库根即项目根）
pyproject.toml    # maturin / Python 包元数据
src/              # Rust 业务代码（compile / nodes / descriptors / ...）；层→文件地图见 src/README.md
python/           # Python 用户面包（import neoconstruct 入口）；模块地图见 python/neoconstruct/README.md
tests/            # Python 单元 / 集成 / parity / 系统测试 + Rust 测试
bench/            # 性能基准套件（结果本地生成）
docs/             # 文档地图：API 参考、架构/设计、测试/验收、性能/限制
skills/           # 随仓库提交的用户/AI 技能（neoconstruct-usage）
```

> parity 测试对比的参考实现是 `PC_PYTHON` 指向的 venv 中 pip 安装的 `construct==2.10.70`。

## 本地构建与测试

测试分层、运行方式与 CI 门槛见 [docs/testing.md](docs/testing.md)；什么算完成、变更检查清单见 [docs/acceptance-criteria.md](docs/acceptance-criteria.md)。

Windows（PowerShell）：

```powershell
python -m venv .venv
.venv\Scripts\python -m pip install maturin pytest
.venv\Scripts\python -m maturin develop --release
.venv\Scripts\python -m pytest tests/ -q
```

Linux / macOS：

```bash
python -m venv .venv
.venv/bin/python -m pip install maturin pytest
.venv/bin/python -m maturin develop --release
.venv/bin/python -m pytest tests/ -q
```

Rust 检查：

```bash
cargo fmt --all -- --check
cargo clippy --release -- -D warnings
cargo test
```

Python 侧测试：

```bash
python -m pytest tests/ -q
```

CI 配置见 [`.github/workflows/ci.yml`](.github/workflows/ci.yml)。

### 测试环境变量

parity / system 测试需要两个 Python 解释器，通过环境变量指定：

| 变量 | 指向 | 用途 |
|------|------|------|
| `PC_PYTHON` | 安装了 `construct==2.10.70` 的 venv 的 python.exe | parity 测试的参考实现（推荐 `.venv-pc`） |
| `CRS_PYTHON` | 安装了 neoconstruct 扩展的 venv 的 python.exe | system 测试的 neoconstruct 实现（推荐 `.venv`） |

未设置时回退 `sys.executable`（仅当该解释器已装对应包时可用）。换机运行测试前必须设置，否则 system parity 会因找不到参考实现而失败。`CRS_PYTHON` 为历史沿用名，指向 neoconstruct 测试环境；`PC_PYTHON` 指向参考实现 construct 环境。

## 提交信息规范

本仓库采用 [Conventional Commits 1.0.0](https://www.conventionalcommits.org/zh-hans/v1.0.0/)：

```text
<type>[optional scope][!]: <description>

[optional body]

[optional footer(s)]
```

- `type` 必填，使用下面列出的类型之一
- `scope` 可选，用小写名词描述影响范围，例如 `parser`、`descriptors`、`ci`、`release`
- `description` 用简短的一句话描述改动，小写开头，末尾不加句号
- 破坏性变更在 `type`/`scope` 后加 `!`，或在 footer 中写 `BREAKING CHANGE: ...`
- body 与标题之间空一行，用于补充动机和实现说明

### 可用 type

| type | 用途 |
|------|------|
| `feat` | 新增功能（对应 SemVer MINOR） |
| `fix` | 修复 bug（对应 SemVer PATCH） |
| `docs` | 仅文档变更 |
| `style` | 不影响语义的格式/空白调整 |
| `refactor` | 既不修 bug 也不加功能的代码重构 |
| `perf` | 性能改进 |
| `test` | 新增或修改测试 |
| `build` | 构建系统或依赖变更 |
| `ci` | CI 配置或脚本变更 |
| `chore` | 其他维护性变更 |
| `revert` | 回滚之前的提交 |

### 示例

```text
feat(parser): support nested arrays
fix: reject negative array length
docs: clarify python version requirement
refactor(descriptors): simplify compile path
ci: add commitlint validation for commit messages
chore(release): initial public snapshot (v0.1.3)
```

带 scope 和破坏性变更：

```text
feat(api)!: remove deprecated legacy fields
```

或：

```text
feat(api): add batch parsing support

BREAKING CHANGE: `parse_many()` now returns a generator.
```

### 本地校验

```bash
npm ci
npx commitlint --edit            # 校验刚提交的 commit message
npx commitlint --from origin/main --to HEAD --verbose
```

CI 中的 `Commit messages` job 会用 commitlint 校验 push 与 pull request 的提交信息。使用 squash merge 时，请让 PR 标题同样符合上面的格式。

## Pull Request

- 改动尽量聚焦，附上必要的测试与文档
- 提交前运行相关测试与格式化/静态检查
- 不要提交构建产物或本地生成物（见 `.gitignore`；benchmark 结果写入 `bench/results/`，不纳入版本库）
- 除非明确说明，贡献代码按 MIT License 授权

## Commit 示例补充

- 初始/发布类快照：`chore(release): initial public snapshot (v0.1.3)`
- 文档：`docs: add contributing guide`
- CI：`ci: add commitlint validation`
