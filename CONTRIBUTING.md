# Contributing to neoconstruct

先阅读 [README.md](README.md) 了解项目定位与 API。

## 开发环境

- Python 3.10+（CI 覆盖 3.10 / 3.12 / 3.13）
- Rust stable 工具链
- [maturin](https://github.com/PyO3/maturin)

## 本地构建与测试

Windows（PowerShell）：

```powershell
cd neoconstruct
python -m venv .venv
.venv\Scripts\python -m pip install maturin pytest
.venv\Scripts\python -m maturin develop --release
.venv\Scripts\python -m pytest tests/ -q
```

Linux / macOS：

```bash
cd neoconstruct
python -m venv .venv
.venv/bin/python -m pip install maturin pytest
.venv/bin/python -m maturin develop --release
.venv/bin/python -m pytest tests/ -q
```

Rust 检查：

```bash
cd neoconstruct
cargo fmt --all -- --check
cargo clippy --release -- -D warnings
cargo test
```

parity / system 测试需要 `PC_PYTHON`（安装了 `construct==2.10.70` 的参考环境）与 `CRS_PYTHON`（安装了 neoconstruct 的测试环境），详见 README 的“测试环境变量”一节。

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
- 不要提交构建产物或本地生成物（见 `.gitignore`；benchmark 结果写入 `neoconstruct/bench/results/`，不纳入版本库）
- 除非明确说明，贡献代码按 MIT License 授权

## Commit 示例补充

- 初始/发布类快照：`chore(release): initial public snapshot (v0.1.3)`
- 文档：`docs: add contributing guide`
- CI：`ci: add commitlint validation`
