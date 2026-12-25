# 性能

基准套件位于 [`bench/`](../bench/README.md)。运行结果写入 `bench/results/`（本地生成，不纳入版本库）。

以下是此前一轮基准快照的统计（555 个测量点，逐点原始数据不随仓库分发；每点为相对基线 `construct==2.10.70` 的受控 A/B 实测）：

| 指标 | 数值 |
|------|------|
| 总体平均加速比 | **11.98x** |
| parse 平均 | 10.16x |
| build 平均 | 13.99x |
| 达到 ≥4x 目标 | 536 / 555 = **96.6%** |
| 达到 ≥10x 理想 | 354 / 555 = 63.8% |

按构造器平均（节选）：

| 构造器 | 平均 | 测量点数 |
|--------|------|---------|
| GreedyRange / PrefixedArray / Index / Array | 17.5-20.1x | 76 |
| VarInt / Sequence / Union / Int24ub | 14.8-15.2x | 22 |
| Check / FocusedSeq / Subconstruct / ProcessXor | 13.6-14.1x | 18 |
| Enum / PaddedString / NamedTuple / Mapping / Peek | 12.0-12.2x | 44 |
| Switch / Float32/64 / CString / Pointer / Prefixed | 10.2-10.6x | 70 |
| Float16 / FormatField / Bytes / GreedyString | 9.4-10.0x | 53 |
| FlagsEnum / RepeatUntil / Checksum / RawCopy | 6.5-7.6x | 57 |

> **未达 4x 的 19 个测量点**均为已知边界场景：PyCallable 模式 `RepeatUntil`（每元素回调跨 FFI）、`BytesInteger(16)` 慢路径、`RawCopy` 多字段、`Checksum` 显示对象固有税，以及深嵌套场景。

## 阶段 A 性能回归对照（old → new）

本节记录**内部前后对照**（同一代码库的两个提交），与上节“相对 construct 的加速比”是两套口径，不得混用：上节回答“比 construct 快多少”，本节回答“本轮 GC 生命周期、声明协议、常量参数、错误边界、输入契约与 Context 事务改造后，自身比改造前快还是慢”。

### 口径

- **同语义普通路径必须始终按旧基线验收**：每项给出点值与 95% CI；点值 ≤1.05 为达标，CI 上限 ≤1.10 为门禁；**20–30% 的回退不能以“已记录成本”放过**，必须定位来源或继续修。
- **新语义路径单列**：只读 Adapter 快照（按每回调绝对成本评价）、Python 协议归一化（非精确值）、Select 试错、错误/诊断路径分别列出，不与同语义普通路径混算，也不与旧实现“吞错/不回滚”的版本直接比比值。
- 本轮为**手动对照**。old→new 的可执行门禁脚本与协议见下文[性能回归门禁协议](#性能回归门禁协议可执行脚本ci-阻断未激活)；CI 阻断 job 尚未激活。

### 对照对象与方法

| 项 | 内容 |
|----|------|
| 基线（old） | 提交 `f194b56`（GC 生命周期、声明协议、常量参数、错误边界/输入契约、Context 事务改造之前） |
| 对照（new） | 提交 `3fa1f18`（最终验证提交，含 Enum exact-key 快路径） |
| 环境 | i7-14700F（每进程绑 P 核 CPU2）、CPython 3.13.17、rustc 1.100.1、`maturin develop --release`；独立 worktree + 独立 venv，old/new 各自构建 |
| Harness | 修复版 harness（见下“更正”）；34 用例；16 轮、逐轮反序交错、每轮新进程；200 次预热、3×repeat；中位数 + 95% CI；本轮 MAD ≤1.0%、漂移 ≤1.7% |
| 限制 | 单机单核；跨轮只比比值，不比绝对 ns |

**更正（撤回旧读数）**：此前多轮报告的“扁平 10–100 字段 Struct ≈ +17%”系 harness 延迟绑定 bug——实际测到的是解析 12 字节触发 `StreamError` 的错误路径，而非普通 parse；修正后真实值为 flat10 **+0.7%**、flat100 **−0.7%**。旧的 +14–17% 不再作为当前数据或“已知可接受成本”；相关历史报告保留为已撤回记录。

### 同语义普通路径（old → new）

| 用例 | old ns | new ns | 比值 [95% CI] | 点值 ≤1.05 |
|---|---|---|---|---|
| struct_flat10 | 571 | 575 | **1.007** [0.997, 1.018] | ✓ |
| struct_flat100 | 3841 | 3813 | **0.993** [0.978, 1.001] | ✓ |
| nested_ref_5x2 | 942 | 941 | **1.000** [0.994, 1.004] | ✓ |
| nested_ref_2x5 | 595 | 602 | **1.011** [1.009, 1.017] | ✓ |
| struct_small（3 字段） | 306 | 316 | **1.034** [1.028, 1.039] | ✓ |
| const_bytes(2) | 260 | 251 | **0.965** [0.957, 0.979] | ✓ |
| const_array(2) | 325 | 335 | **1.031** [1.021, 1.040] | ✓ |
| expr_bytes(n+m) | 355 | 369 | **1.041** [1.034, 1.047] | ✓ |
| enum_int8 | 261 | 268 | **1.026** [1.014, 1.032] | ✓ |
| expr_bytes(n) | 308 | 324 | 1.053 [1.044, 1.059] | ✗（+16 ns） |
| cond_if_true | 312 | 329 | 1.057 [1.053, 1.066] | ✗（+17 ns） |
| cond_if_false | 294 | 311 | 1.058 [1.052, 1.066] | ✗（+17 ns） |
| aligned_4x3f | 347 | 369 | 1.063 [1.059, 1.070] | ✗（+22 ns） |

判定：范围 −3.5%～+6.3%，**CI 上限全部 ≤1.07（门禁 CI ≤1.10 全部通过）**；点值 ≤1.05 达标 **9/13**（不是全部）。剩余 4 项为 +16–22 ns 的固定开销（Rust 每次 parse/build 的 WeakClass 升级约 +10 ns、If/Aligned 节点 frame 约 +10 ns、build Python 入口 +8 ns），不随规模放大。Enum parse 节点 +10 ns（exact-key 快路径后；原 +20）。

### 新语义：Adapter 只读快照（每回调成本，单列）

Context 改为只读快照后，每次 Adapter 回调构造 `MappingProxyType` 快照：

| 用例 | old ns | new ns | Δ | 比值 |
|---|---|---|---|---|
| adapter_cb | 427 | 561 | +134 | 1.312 [1.303, 1.319] |
| expr_adapter_cb | 491 | 602 | +111 | 1.225 [1.220, 1.235] |
| adapter3_cb | 667 | 959 | +292 | 1.437（≈ +97/回调边际） |

这类路径**按每回调绝对成本评价/记录（+97–134 ns/回调），不按比值判定**；当前尚无自动阈值或 CI 阻断门禁，阈值方案待建立。它是“回调拿到一致只读 context”这一新语义的代价，不是同语义回退。

### 同语义 Select 试错

默认 `SelectError` 不再保留候选链（只有 base message/path）。Select 路径：first（2/10 候选）**1.033 / 1.034**；retry **1.021**；retry9 **1.020**；all_fail2 **1.049** [1.040, 1.057]；all_fail10 **1.055** [1.046, 1.065]。全部 ≤1.055。残余为公共错误路径 `ConstructError`/`PyErr` 的固定构造成本。

### 新语义：Python 协议归一化（非精确值，单列）

| 用例 | 比值 | 说明 |
|---|---|---|
| IntEnum 成员 / int 子类 build | 1.34 / 1.66 | `enum_value`/`to_int`（`operator.index`）在 Python 侧执行 |
| Enum 成员 build | ≈ +130 ns/字段 | raw 117 → 247；尚未优化（harness 的 enum_int8 只测 parse） |
| 生成器 → 序列 | 1.39 | `list()` 一次物化 |
| Float 非精确值 | 3.5–4.5× | `__float__`/`__index__` 协议路径 |
| bytes-like build | 0.90–0.92（改善） | memoryview/bytearray |
| bytearray 输入 parse | 0.495（改善） | 入口零复制 |

这些是新输入契约（精确内置快路径 + Python 归一化）的正确性成本，按设计在 Python 侧执行；精确内置值零额外成本。

### 新语义：错误/诊断路径（单列）

| 用例 | 比值 | 说明 |
|---|---|---|
| err_type_mismatch_build | **0.918**（低于旧） | 结构化诊断后反而更快 |
| err_stream_truncated_parse | 1.22 | 流截断 |
| err_adapter_callback_build | 1.27 | 回调异常包装（含 `__cause__`/`call_site`） |
| err_int_range_build | 1.14 | 越界 |
| err_array_short_build | 1.06 | 元素不足 |

错误路径不是热路径；成本来自结构化诊断、原因链保真与候选回滚，属新语义成本。

### 与 construct 2.10.70 的对照（单列，供参考）

new 相对 construct：flat10 13.1x、flat100 13.8x、nested 13.1x、struct_small 11.4x、adapter 6.4x、Select 9.4–9.7x、Select 全失败 4.9–6.8x。

### 已做的优化与仍开放项

- 已做：声明协议校验编译期一次 + 类上快路径绑定；`_normalize` 调用句柄缓存；精确内置 int/bytes 快路径与 Enum exact-key 快路径；常量长度/计数静态化；parse 入口对精确 `bytes` 零复制；Select 默认不构造候选链。
- 已知固定成本：同语义普通路径 +16–22 ns（4 项，来源见上）；Adapter 每回调 +97–134 ns（按绝对成本记录）；非精确 int 协议归一化 1.34–1.66×、Enum 成员 build +130 ns/字段。
- 仍开放：**性能门禁的 CI 阻断 job 未激活**（可执行脚本 `bench/perf_gate.py` 已落地，见[性能回归门禁协议](#性能回归门禁协议可执行脚本ci-阻断未激活)；激活需固定/专用 runner 与预算决策）；Enum 成员 build 归一化未优化；Adapter 快照每回调绝对成本的阈值/CI 阻断门禁尚未建立。

## 性能回归门禁协议（可执行脚本；CI 阻断未激活）

`bench/perf_gate.py` 把“同语义普通路径 old→new 对照”做成可执行协议：给定两个已安装不同 neoconstruct 版本的解释器，在同一台机器上逐轮交替采样并按本文口径判定。它不构建、不安装、不修改仓库；当前**没有接入任何 CI 阻断 job**，nightly 仍是 record-only。

### 协议

| 项 | 规定 |
|----|------|
| 用例 | 固定的同语义普通热路径：小 Struct / 扁平 10 字段 / 5 层嵌套 StructRef / 表达式字段 `Bytes(count)` / 条件字段 `If(flag, Bytes(4))` 的 parse 与 build（共 11 点）。类定义、Adapter 只读快照、错误路径与非精确协议归一化**不纳入**同语义门禁；它们按各自口径单列 |
| 正式下限 | 轮次 ≥48、`--repeat` ≥3、`--warmup` ≥1、`--ci-limit` ≤1.10、`--target` ≤1.05、两个环境一致、请求了 `--pin-cpu` 时必须真正绑定。**任一不满足即冒烟/诊断运行**：`gate_evidence=false`，数字只作参考，退出码 2。轮次低于 48 而未带 `--allow-small-rounds` 直接拒绝（用法错误）；不得事后挑选轮次 |
| 采样 | 每轮两个解释器各起一个新子进程运行同一用例，顺序逐轮交替（奇数轮 base 先、偶数轮 after 先）；子进程内预热后 `timeit.repeat`，取最小值作为该轮单次调用耗时，`PYTHONHASHSEED` 固定为 0；`--pin-cpu` 把子进程绑到一个逻辑 CPU（Windows 用亲和掩码，Linux 用 `sched_setaffinity`；请求了但不支持时该运行不具门禁资格） |
| 点值 | 逐轮 after/base 比值的几何平均 |
| 95% CI | 对 log-ratio 做 t 区间：`exp(mean(log r) ± t(0.975, n−1)·sd(log r)/√n)` |
| 判定 | `target_met = point ≤ 1.05`（达标项，不阻塞）；`gate_ok = CI 上限 ≤ 1.10`（硬门禁）。两者不互相替代 |
| 退出码 | 0 = 正式运行且门禁通过（点值可能未达标，输出标 target miss）；1 = 正式运行且任一用例 CI 上限超限；2 = 其余一切：冒烟/诊断运行、用法错误、环境不一致、绑核未生效、失败轮次超过 `--max-failed-rounds`、子进程超时、样本非有限/非正 |
| 环境一致性 | 对**所有成功样本**的环境记录逐项检查：同一侧的全部记录必须相同；两侧 Python major.minor 与机器必须相同，且解析到**不同**的 neoconstruct 安装。不一致且未带 `--allow-env-mismatch` 时报错（退出码 2）；带 flag 只把运行降级为诊断（`gate_evidence=false`，退出码 2），**不会**变成门禁通过 |
| 留档 | `--json-out`（默认 `bench/results/perf_gate_<时间>.json`，目录不入库）记录：完整 argv 与协议选项（两个解释器绝对路径、阈值、轮次/repeat/warmup/number、各 flag）、开始/结束时间；每个成功样本的包身份（解释器路径、Python 版本与实现、机器、neoconstruct 版本、包目录、`__init__.py` 与扩展模块的 SHA256、发行元数据版本、所在 git 仓库的提交与脏状态或不可用原因、亲和性、哈希种子）；每一轮 base/after 原始样本与比值、失败轮次的 stderr；`gate_evidence`/`smoke_only`/`relaxations`。Markdown 摘要打印到 stdout |

### Runner 要求与当前状态

- 作为门禁运行时，base 与 after 必须在同一台机器、同一 Python minor 版本、同一构建 profile（release、相同 Cargo profile）下构建；两个 venv 需事先准备好各自的 wheel/包，脚本不负责构建。
- 共享 GitHub runner 的噪声与硬件差异未经验证，**不得**把它直接当作阈值门禁；激活 CI 阻断 job 需要固定或专用 runner、预注册的 baseline 提交/包与预算，以及把失败样本留档的 artifact 流程。该决策尚未做出，因此当前 CI 没有性能阻断 job。
- 用法、参数与本地冒烟示例见 [bench/README.md](../bench/README.md)；决策与统计的单元测试见 [test_perf_gate.py](../tests/unit/test_perf_gate.py)（不依赖扩展、不做真实计时断言）。

## 局部名表达式支持的性能回归（2026-12-25，e813ff7 → 396540f）

本节记录**新增带类型的局部名表达式（GetLocal）与字段 locals 跟踪**后的同语义普通路径对照；实验仍为手动对照，不替代自动 CI 门禁。old=`f194b56`，base=`e813ff7`，wip=`396540f`；独立 worktree/venv 重建、三变体同场、35 用例、逐轮反序、每轮新进程、200 次预热、3×repeat、中位数 + 95% CI、绑 P 核 CPU2（默认 strip release）。

### 门禁证据与裁决

| 协议 | old→wip `cond_if_false` | old→base 同场 | base→wip 同场 |
|---|---|---|---|
| 16 轮（首轮） | 1.0946 [1.0836, 1.1044] | 1.0622 | +10.2 ns（约 1.033） |
| 48 轮（复核） | **1.0639 [1.0610, 1.0684]** | 1.0300 [1.0259, 1.0332] | 321.0/310.8 ns，**+10.2 ns（1.033）** |

- 16 轮记录保留为 **CI 门禁 FAIL**（上限 1.1044 > 1.10，超线 0.0044），不写成通过。16 轮 old→wip 的结论受 old 基线会话漂移影响、不可重复（三次 16 轮 FAIL、一次 48 轮 PASS）；两次 base→wip 都约 +3.3%。
- 48 轮同场复核（负载 9–10%，MAD ≤0.6%）作为最终门禁裁决：**CI 上限 1.0684 ≤1.10，CI 硬门禁通过**；`cond_false` 的 48 轮点值 1.0639。
- 本裁决不表示点值目标全部达成：old→wip 点值 ≤1.05 为 **11/15**（base 同场 12/15）。未达项为 `expr_bytes(n)` 1.054、`expr_bytes(n+m)` 1.051（各仅高 1–3 ns，base 1.048/1.044）、`cond_if_true` 1.070、`cond_if_false` 1.095、`switch_int` 1.057（base 1.054）；按“点值≤1.05 为达标、CI≤1.10 为门禁”区分，以上作为边缘残余登记，不声称全部达标。
- **协议要求**：未来性能门禁应预先固定足够轮次（建议 N≥48 或先做 power analysis）、三变体同场、所有尝试（含失败轮次）留档；不得事后无协议地挑轮次。当前 CI 自动性能阻断门禁仍未建立。

### base→wip 同场配对（48 轮关键项）

- 无表达式 Struct：flat10/flat100/nested/struct_small/aligned/const_bytes/const_array/enum 的 CI 与 base 重叠；与旧基线相比 flat10 1.009、flat100 0.995、struct_small 1.044、aligned 1.045、const_bytes 0.989、enum 1.049。
- 表达式/条件/分支：expr_bytes(n) +2 ns、expr_bytes(n+m) +3 ns、cond_if_true +4 ns、switch_int +1 ns，均回到 base 的 CI 重叠（此前一轮分别 +6–10 ns）；Select 不慢于 base。
- 仍稳定（CI 不重叠）：`cond_if_false` **+10.2 ns（+3.3%）**，`struct_small` +8 ns 与 `const_bytes` +5 ns 为边缘项。无表达式路径的退化已消除。
- 指令级核查：`IfThenElseNode::parse`、`Context::UndoLog::*`、`get_int_at` 在 base/wip 间基本同构；同一 wip 源码换符号构建时 `cond_false` 残余由 +10 ns 变为 +28–35 ns，说明剩余偏差受构建/代码布局影响；未找到可指认的指令级热点，不再做无收益微调或 Stage 2A 结构隔离。
- 非精确输入归一化、Adapter 只读快照、错误路径成本口径不变；Adapter 仍按每回调绝对成本单列，非精确 int/Enum 成员 build 仍为既有协议成本。
- 仍开放：性能门禁的 CI 阻断 job（脚本已落地、runner 未激活）；局部名表达式语义验收与兼容性登记见 API/兼容文档/测试章节。

## 执行计划共享与入口令牌的性能对照（2026-12-25）

以下为作者本地手动 A/B 记录，**独立 perf 未签、未复测**，不替代 CI 性能阻断门禁。`StructRef` 场景为 2-level nested（各 1 个 `Int8ub`）；每轮独立进程、交替采样、中位数与均值并列。作者本地结果与历史阶段 A 的测量口径分开，不改写旧数据。

- 执行计划共享/epoch 快路径（baseline `6f86d3d` → after `c57dd26`，24 轮）：raw 283.22 → 294.56 ns（**+4.00% 中位 / +4.10% 均值**）；public 349.93 → 357.31 ns（**+2.11% 中位 / +2.84% 均值**）。classdef 4-way 8 轮：after vs `6f86d3d` **+0.92% 中位 / +1.12% 均值**；vs `bba254a` +0.03%/+0.30%；vs `3ebe487` 累计 +2.86%/+2.90%。
- 入口类令牌（baseline `c57dd26` → after `aca338f`，24 轮）：raw（after 显式传类令牌）297.10 → 305.93 ns（**+2.97% 中位 / +3.62% 均值**）；public 360.69 → 372.05 ns（**+3.15% 中位 / +3.10% 均值**）；均满足 ≤+5% 本地约束。classdef 10 轮：min 3242.5 → 3233.5 us（**−0.28%**），med 3385.5 → 3372.0 us（**−0.40%**）；满足 ≤+2%。
- 令牌检查的最终实现使用 owner 弱引用目标地址、句柄自指针与当前 `_construct_compiled` 的同址快路径；未引入可观察的共享计划 Python GC 遍历项。上述数据只覆盖列出的构造器/场景，不代表所有构造器或嵌套深度。原始日志保留在本地工作区；old→new 门禁脚本已落地（见[性能回归门禁协议](#性能回归门禁协议可执行脚本ci-阻断未激活)），CI 阻断 job 未激活（AR-18）。本轮仅测试/文档改动，不改生产热路径，因此不重跑这些 A/B。
