# neoconstruct Benchmark 套件

> 性能基准测试集合：neoconstruct vs Python construct 2.10.70 加速比测量，以及 old→new 的同语义普通路径回归门禁脚本。

## 目录结构

```
bench/
├── _helpers/                      # 公共组件
│   ├── runner.py                  # BenchRunner（统一子进程计时 + 统计）
│   ├── stats.py                   # welch_t / speedup_ratio / ConfidenceInterval
│   └── report.py                  # BenchReport + check_gates + format_results_table
├── bench_struct.py                # Struct B1-B7（用 BenchRunner）
├── bench_expr.py                  # 表达式 E1-E3
├── bench_bitstream.py             # BitStream 场景
├── bench_stages.py                # 分阶段计时（内核开销分解）
├── bench_breakdown.py             # 性能根因验证（full parse / _parse_raw 分解）
├── bench_primitives_strings_adapter.py  # Primitives / Strings / Adapter 集成基准
├── bench_conditional_streams.py   # Conditional / Streams 集成基准
├── bench_adapters_struct_streams.py     # Adapters / Struct / Streams 集成基准
├── perf_gate.py                   # old→new 性能回归门禁（同语义普通路径，点值/CI/退出码）
├── hex_parity_check.py            # Hex/HexDump 显示对象 parity 快检
└── results/                       # 脚本本地生成的输出（已 gitignore，不纳入版本库）
```

## 运行方式

所有 bench 脚本需在能访问两个实现（neoconstruct 与原版 construct）的环境运行：
- **neoconstruct**：通过 `python/` 目录（sys.path 注入）
- **Python construct 2.10.70**：通过 site-packages（pip install construct==2.10.70）

推荐用专门 venv（多数脚本已内置三级 venv 解析，见下节）：

```sh
# bench_struct.py（用 BenchRunner + 专门 venv）
python bench/bench_struct.py
python bench/bench_struct.py --case B1 --case B4
python bench/bench_struct.py --iterations 10

# 集成基准（BenchRunner + 三级 venv 解析）
python bench/bench_primitives_strings_adapter.py
python bench/bench_conditional_streams.py
python bench/bench_adapters_struct_streams.py

# 其余 4 个脚本（bench_expr / bench_bitstream / bench_stages / bench_breakdown
# 保留 sys.executable 逻辑，需主 python 装了两个实现）
python bench/bench_expr.py
python bench/bench_bitstream.py
python bench/bench_stages.py
python bench/bench_breakdown.py
```

## 输出说明

bench 脚本默认把 JSON / Markdown / txt 报告写入 `bench/results/`。
这些是脚本本地生成的输出，不随仓库分发。

## venv 解析（与 conftest.py 一致）

`bench_struct.py` / 集成基准脚本 / 复测脚本的 venv 解析顺序：
1. 环境变量 `CRS_PYTHON` / `PC_PYTHON`（CI 覆盖用）
2. 项目根 venv：`.venv`（扩展）/ `.venv-pc`（原版参考）
3. fallback `sys.executable`（最后手段）

bench_expr / bench_bitstream / bench_stages / bench_breakdown 4 个脚本保留
`sys.executable` 逻辑（要求主 python 同时可导入两个实现）。

## 性能回归门禁（old→new）

`perf_gate.py` 对照**同一代码库的两个版本**（而非性能加速比）：给定两个已安装不同 neoconstruct 版本的解释器，在同一台机器上逐轮交替采样同语义普通热路径，按 [docs/performance.md](../docs/performance.md) 的口径判定——点值 ≤1.05 为达标项，95% CI 上限 ≤1.10 为硬门禁。协议细节（轮次、采样、统计公式、环境要求）见 docs 的“性能回归门禁协议”一节。

```bash
# 两个 venv 需事先各自装好对应版本的包；脚本不负责构建
python bench/perf_gate.py \
  --base-python /path/to/base/.venv/bin/python \
  --after-python /path/to/after/.venv/bin/python \
  --rounds 48 --pin-cpu 2 --json-out bench/results/perf_gate.json

python bench/perf_gate.py --list-cases          # 列出用例（标出默认集合）
python bench/perf_gate.py --case flat10_parse --case nested_build ...   # 只跑指定用例
python bench/perf_gate.py ... --rounds 4 --allow-small-rounds            # 冒烟运行：退出码 2，不作门禁证据
```

| 项 | 说明 |
|----|------|
| 用例 | 默认 11 点：`struct_small`/`flat10`/`nested`/`expr_bytes` 的 parse 与 build，`cond_true_parse`/`cond_false_parse`/`cond_build`；可选 `flat100_*`、`const_bytes_*`、`enum_parse`、`aligned_parse`。类定义、Adapter 回调、错误路径、非精确协议归一化不属于同语义门禁 |
| 采样 | 每轮两个解释器各一个新子进程，顺序逐轮交替；`--warmup`（200）预热、`--repeat`（3）取最小值、`--number 0` 按 `--target-time`（20 ms）自动校准；子进程 `PYTHONHASHSEED=0` |
| 统计 | 点值 = 逐轮 after/base 比值的几何平均；CI = log-ratio 的 t 区间（df = n−1） |
| 正式下限 | 轮次 ≥48、`--repeat` ≥3、`--warmup` ≥1、`--ci-limit` ≤1.10、`--target` ≤1.05、两个环境一致、请求 `--pin-cpu` 时必须真正绑定。任一不满足 → **冒烟/诊断运行**（`gate_evidence=false`，退出码 2）；轮次低于 48 且未带 `--allow-small-rounds` 直接拒绝 |
| 判定 | `target_met`（点值 ≤ `--target`，达标项）与 `gate_ok`（CI 上限 ≤ `--ci-limit`，硬门禁）分开；不互相替代；只有正式运行的结论才是门禁证据 |
| 退出码 | 0 正式运行通过（可能 target miss）；1 正式运行门禁失败；2 其余一切（冒烟/诊断、用法错误、环境不一致、绑核未生效、失败轮次超过 `--max-failed-rounds`、超时、非有限样本） |
| 输出 | stdout Markdown 摘要；JSON 含完整 argv/协议选项/起止时间、每个成功样本的包身份（解释器、Python、机器、neoconstruct 版本与包目录、`__init__.py` 与扩展 SHA256、发行元数据、git 提交与脏状态、亲和性、哈希种子）、每一轮 base/after 原始样本与比值（失败轮次含 stderr）、`gate_evidence`/`smoke_only`/`relaxations`；默认写 `bench/results/perf_gate_<时间>.json`，每次运行的子进程原始输出在唯一 scratch 目录 |
| 环境 | 对所有成功样本逐项检查一致性：同一侧记录必须相同，两侧 Python minor 与机器相同且解析到不同的 neoconstruct 安装；不一致未带 `--allow-env-mismatch` 时报错，带 flag 只降级为诊断运行（退出码 2，不是通过）；`--pin-cpu` 在 Windows 用亲和掩码、Linux 用 `sched_setaffinity`，请求但不支持时该运行不具门禁资格 |

Runner 要求：作为门禁运行时，两个版本需在同一机器、同一 Python minor、同一 release 构建profile 下准备；共享 runner 的噪声未经验证，不应直接作为阈值门禁。当前**没有 CI job 调用本脚本**（nightly 仅记录），激活需固定/专用 runner 与预算决策。决策与统计逻辑的单元测试见 [tests/unit/test_perf_gate.py](../tests/unit/test_perf_gate.py)。
