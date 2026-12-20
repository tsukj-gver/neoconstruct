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

本节记录一次**内部前后对照**（同一代码库的两个提交），与上节“相对 construct 的加速比”是两套口径，不得混用：上节回答“比 construct 快多少”，本节回答“本轮 GC 生命周期、声明协议、常量参数、错误边界与输入契约改造后，自身比改造前快还是慢”。

### 对照对象与方法

| 项 | 内容 |
|----|------|
| 基线（old） | 提交 `f194b56`（GC 生命周期、声明协议、常量参数、错误边界/输入契约改造之前） |
| 对照（new） | 提交 `79cd96b`（主要验证提交）；后续 `9a68723` 仅修正 mixin override 的首次绑定判断，不改热路径，未单独复测 |
| 环境 | i7-14700F（每进程绑 P 核 CPU2）、CPython 3.13.17、rustc 1.100.1、`maturin develop --release`（lto fat，codegen-units=1）；独立 worktree + 独立 venv，old/new 各自构建 |
| Harness | 同一 harness/同一 numbers.json；27 用例；16 轮、逐轮反序交错、每轮新进程；200 次预热、3×repeat；中位数 + MAD% + bootstrap 95% CI + Mann–Whitney U |
| 限制 | 单机单核；两遍完整运行期间存在背景负载/频率漂移（MAD 1.5–4%），因此**绝对 ns 与比值以绑核 micro（min-of-5，安静时）为准**，harness 两遍作为区间；跨轮只比比值，不比绝对 ns。CI 性能门禁/阈值仍未建立（见下） |

### 普通 Struct parse/build（old → new 比值，run1 / run2）

| 用例 | old ns（run1/run2） | new ns | 比值 run1 [95% CI] | 比值 run2 |
|---|---|---|---|---|
| struct_small（3 字段） | 329 / 308 | 329 / 331 | **1.00** [0.99, 1.05] | 1.08 [1.01, 1.18] |
| struct_flat10 | 1108 / 1035 | 1176 / 1208 | 1.06 [1.02, 1.18] | 1.17 [1.07, 1.28] |
| struct_flat100 | 1094 / 1030 | 1191 / 1186 | 1.09 [1.05, 1.19] | 1.15 [1.03, 1.27] |
| nested_ref_5x2（深层嵌套） | 965 / 952 | 1084 / 1080 | **1.12** [1.09, 1.19] | 1.13 [1.05, 1.22] |
| nested_ref_2x5 | 620 / 601 | 650 / 657 | 1.05 | 1.09 |
| aligned_4x3f | 374 / 352 | 378 / 379 | **1.01** | 1.08 |
| adapter_cb | 498 / 448 | 487 / 466 | **0.98**（p=0.7） | 1.04 |
| expr_bytes(n) | 339 / 316 | 353 / 350 | **1.04** | 1.10 |
| expr_bytes(n+m) | 388 / 362 | 394 / 397 | 1.02 | 1.10 |
| cond_if_true / false | 343/327 / 320/302 | 356/335 / 357/336 | 1.04 / 1.02 | 1.12 / 1.11 |
| const_bytes(2) | 285 / 264 | 272 / 276 | **0.96**（n.s.） | 1.05 |
| const_array(2) | 356 / 334 | 367 / 373 | 1.03 | 1.12 |
| enum_int8 | 292 / 268 | 303 / 307 | 1.04 | 1.15 |

判定：普通路径多数用例 ≤~1.10，安静 micro 下 struct_small/aligned/adapter/const_bytes/expr 为 0.98–1.04，**基本回到基线**；唯一稳定 >1.10 的是深层嵌套（≈1.12–1.13）。这是“基本恢复”，不是“无回退”。

### 残余来源（绑核 micro，min-of-5，n=200k）

| 测量 | old | new | 说明 |
|---|---|---|---|
| `Small.parse` 公开入口 − `_parse_raw`（Python 包装层） | 57 ns | 69 ns | **+12 ns**（已无每次调用的声明协议检查；余为 `type(data) is not bytes` 分支与类属性绑定方法调用） |
| `Small._parse_raw`（Rust） | 208 | 224 | **+16 ns**：每个 StructNode parse 一次 WeakClass upgrade（GC 安全代价） |
| `obj.build` 公开入口 − `_build_raw` | 34 ns | 37 ns | **+3 ns**（build 包装层已接近零） |
| `_build_raw`（Rust） | 151 | 170 | **+18 ns** |
| 嵌套每层 parse 成本（L=1→10 线性拟合） | 181 ns/层 | 235 ns/层 | **+54 ns/层**：每个嵌套 StructNode 都做 WeakClass upgrade → nested_ref_5x2 约 +270 ns |
| `Int8ub`/`Int32ub` build 每字段 | 18.5 / 20.2 | 24.7 / 25.7 | +5 ns/字段（精确 int 快路径残余） |
| `Bytes(2)` build 每字段 | 62.6 | 26.6 | 常量长度静态化带来的改善（−58%） |
| `Array(2, Int8ub)` build 每字段 | 84.8 | 92.4 | +8% |

### 非精确协议归一化（norm_*）

| 用例 | 比值 run1 / run2 | 说明 |
|---|---|---|
| norm_enum_build_int | 1.06 / 1.07 | 精确 int 经 Enum |
| norm_enum_build_myint | 1.76 / 1.78 | `IntEnum` 成员 → Python `_normalize.enum_value` |
| norm_int_subclass_build | 2.23 / 2.22 | `int` 子类 → Python `_normalize.to_int`（`operator.index`） |
| norm_array_gen_build | 1.47 / 1.44 | 生成器 → `list()` 一次物化 |
| norm_array_tuple_build | 1.04 / 1.02 | tuple 原样 |
| norm_bytes memoryview / bytearray build | **0.84 / 0.91** | 0.77 / 0.90（改善） |
| norm_parse_bytearray_input | **0.44**（改善） | 0.49：parse 入口不再复制整段输入 |

非精确 int 协议归一化 1.8–2.2× 是**设计代价**：协议语义按规范在 Python 侧执行，Rust 不探测/执行隐式协议。精确内置值走零额外成本快路径。

### 错误路径

| 用例 | 比值 run1 / run2 | 说明 |
|---|---|---|
| err_select_fail_parse | **2.73** / 2.87 | 全部候选失败：候选链构造 + 每候选错误格式化（+1.76 µs） |
| err_type_mismatch_build | **2.38** / 2.43 | `repr` 经 Python `safe_repr` + 消息 + `__cause__` 链（+1.97 µs） |
| err_stream_truncated_parse | 1.15 / 1.25 | +222 ns 固定，深 5 层约 +165 ns/路径段 |
| err_adapter_callback_build | 1.22 / 1.25 | CI 含 1 |
| err_array_short_build | 1.02 / 1.14 | — |
| err_int_range_build | 1.13 / 1.27 | — |

错误路径不是热路径；成本来自候选链、结构化诊断与原因链保真，属已知开销。若需优化，候选为候选链惰性格式化与 `safe_repr` 失败路径去重复包装。

### 与 construct 2.10.70 的对照（单列，供参考）

new（run1 → run2）相对 construct：struct_small 11.0x / 10.9x，flat10 6.5x / 6.1x，flat100 45x，nested 11.5x，aligned 12.0x，adapter 7.4x / 7.7x，expr 8.5x / 8.4x，const_bytes 8.1x，enum 8.1x；norm_int_subclass 2.6x / 2.7x；err_select 1.7x / 2.0x；**err_type_mismatch 0.7x / 0.8x（该错误路径仍慢于 construct）**；err_adapter 1.5x。

### 已做的优化与仍开放项

- 已做：声明协议校验改为编译期一次 + 类上快路径绑定（不再每次 parse/build 检查）；`_normalize` 调用句柄缓存；精确内置 int/bytes 快路径；常量长度/计数静态化（`Bytes(2)` build −58%）；parse 入口对精确 `bytes` 零复制。
- 已知成本：GC 安全的每调用 +16–18 ns（Rust）与每嵌套层 +54 ns；非精确 int 协议归一化 1.8–2.2×；Select 全失败/type mismatch 等错误路径 2.4–2.9×。
- 仍开放：深层嵌套（≥5 层）若要求 ≤1.10，需在编译产物上缓存“已升级类”并只在不存活时重做（需评估与 GC 语义的一致性）；**CI 性能回归阻断门禁与阈值仍未建立**，本轮为手动对照，不能替代门禁。

## 阶段 A 性能回归对照（old → new）

本节记录一次**内部前后对照**（同一代码库的两个提交），与上节“相对 construct 的加速比”是两套口径，不得混用：上节回答“比 construct 快多少”，本节回答“本轮 GC 生命周期、声明协议、常量参数、错误边界与输入契约改造后，自身比改造前快还是慢”。

### 对照对象与方法

| 项 | 内容 |
|----|------|
| 基线（old） | 提交 `f194b56`（GC 生命周期、声明协议、常量参数、错误边界/输入契约改造之前） |
| 对照（new） | 提交 `79cd96b`（主要验证提交）；后续 `9a68723` 仅修正 mixin override 的首次绑定判断，不改热路径，未单独复测 |
| 环境 | i7-14700F（每进程绑 P 核 CPU2）、CPython 3.13.17、rustc 1.100.1、`maturin develop --release`（lto fat，codegen-units=1）；独立 worktree + 独立 venv，old/new 各自构建 |
| Harness | 同一 harness/同一 numbers.json；27 用例；16 轮、逐轮反序交错、每轮新进程；200 次预热、3×repeat；中位数 + MAD% + bootstrap 95% CI + Mann–Whitney U |
| 限制 | 单机单核；两遍完整运行期间存在背景负载/频率漂移（MAD 1.5–4%），因此**绝对 ns 与比值以绑核 micro（min-of-5，安静时）为准**，harness 两遍作为区间；跨轮只比比值，不比绝对 ns。CI 性能门禁/阈值仍未建立（见下） |

### 普通 Struct parse/build（old → new 比值，run1 / run2）

| 用例 | old ns（run1/run2） | new ns | 比值 run1 [95% CI] | 比值 run2 |
|---|---|---|---|---|
| struct_small（3 字段） | 329 / 308 | 329 / 331 | **1.00** [0.99, 1.05] | 1.08 [1.01, 1.18] |
| struct_flat10 | 1108 / 1035 | 1176 / 1208 | 1.06 [1.02, 1.18] | 1.17 [1.07, 1.28] |
| struct_flat100 | 1094 / 1030 | 1191 / 1186 | 1.09 [1.05, 1.19] | 1.15 [1.03, 1.27] |
| nested_ref_5x2（深层嵌套） | 965 / 952 | 1084 / 1080 | **1.12** [1.09, 1.19] | 1.13 [1.05, 1.22] |
| nested_ref_2x5 | 620 / 601 | 650 / 657 | 1.05 | 1.09 |
| aligned_4x3f | 374 / 352 | 378 / 379 | **1.01** | 1.08 |
| adapter_cb | 498 / 448 | 487 / 466 | **0.98**（p=0.7） | 1.04 |
| expr_bytes(n) | 339 / 316 | 353 / 350 | **1.04** | 1.10 |
| expr_bytes(n+m) | 388 / 362 | 394 / 397 | 1.02 | 1.10 |
| cond_if_true / false | 343/327 / 320/302 | 356/335 / 357/336 | 1.04 / 1.02 | 1.12 / 1.11 |
| const_bytes(2) | 285 / 264 | 272 / 276 | **0.96**（n.s.） | 1.05 |
| const_array(2) | 356 / 334 | 367 / 373 | 1.03 | 1.12 |
| enum_int8 | 292 / 268 | 303 / 307 | 1.04 | 1.15 |

判定：普通路径多数用例 ≤~1.10，安静 micro 下 struct_small/aligned/adapter/const_bytes/expr 为 0.98–1.04，**基本回到基线**；唯一稳定 >1.10 的是深层嵌套（≈1.12–1.13）。这是“基本恢复”，不是“无回退”。

### 残余来源（绑核 micro，min-of-5，n=200k）

| 测量 | old | new | 说明 |
|---|---|---|---|
| `Small.parse` 公开入口 − `_parse_raw`（Python 包装层） | 57 ns | 69 ns | **+12 ns**（已无每次调用的声明协议检查；余为 `type(data) is not bytes` 分支与类属性绑定方法调用） |
| `Small._parse_raw`（Rust） | 208 | 224 | **+16 ns**：每个 StructNode parse 一次 WeakClass upgrade（GC 安全代价） |
| `obj.build` 公开入口 − `_build_raw` | 34 ns | 37 ns | **+3 ns**（build 包装层已接近零） |
| `_build_raw`（Rust） | 151 | 170 | **+18 ns** |
| 嵌套每层 parse 成本（L=1→10 线性拟合） | 181 ns/层 | 235 ns/层 | **+54 ns/层**：每个嵌套 StructNode 都做 WeakClass upgrade → nested_ref_5x2 约 +270 ns |
| `Int8ub`/`Int32ub` build 每字段 | 18.5 / 20.2 | 24.7 / 25.7 | +5 ns/字段（精确 int 快路径残余） |
| `Bytes(2)` build 每字段 | 62.6 | 26.6 | 常量长度静态化带来的改善（−58%） |
| `Array(2, Int8ub)` build 每字段 | 84.8 | 92.4 | +8% |

### 非精确协议归一化（norm_*）

| 用例 | 比值 run1 / run2 | 说明 |
|---|---|---|
| norm_enum_build_int | 1.06 / 1.07 | 精确 int 经 Enum |
| norm_enum_build_myint | 1.76 / 1.78 | `IntEnum` 成员 → Python `_normalize.enum_value` |
| norm_int_subclass_build | 2.23 / 2.22 | `int` 子类 → Python `_normalize.to_int`（`operator.index`） |
| norm_array_gen_build | 1.47 / 1.44 | 生成器 → `list()` 一次物化 |
| norm_array_tuple_build | 1.04 / 1.02 | tuple 原样 |
| norm_bytes memoryview / bytearray build | **0.84 / 0.91** | 0.77 / 0.90（改善） |
| norm_parse_bytearray_input | **0.44**（改善） | 0.49：parse 入口不再复制整段输入 |

非精确 int 协议归一化 1.8–2.2× 是**设计代价**：协议语义按规范在 Python 侧执行，Rust 不探测/执行隐式协议。精确内置值走零额外成本快路径。

### 错误路径

| 用例 | 比值 run1 / run2 | 说明 |
|---|---|---|
| err_select_fail_parse | **2.73** / 2.87 | 全部候选失败：候选链构造 + 每候选错误格式化（+1.76 µs） |
| err_type_mismatch_build | **2.38** / 2.43 | `repr` 经 Python `safe_repr` + 消息 + `__cause__` 链（+1.97 µs） |
| err_stream_truncated_parse | 1.15 / 1.25 | +222 ns 固定，深 5 层约 +165 ns/路径段 |
| err_adapter_callback_build | 1.22 / 1.25 | CI 含 1 |
| err_array_short_build | 1.02 / 1.14 | — |
| err_int_range_build | 1.13 / 1.27 | — |

错误路径不是热路径；成本来自候选链、结构化诊断与原因链保真，属已知开销。若需优化，候选为候选链惰性格式化与 `safe_repr` 失败路径去重复包装。

### 与 construct 2.10.70 的对照（单列，供参考）

new（run1 → run2）相对 construct：struct_small 11.0x / 10.9x，flat10 6.5x / 6.1x，flat100 45x，nested 11.5x，aligned 12.0x，adapter 7.4x / 7.7x，expr 8.5x / 8.4x，const_bytes 8.1x，enum 8.1x；norm_int_subclass 2.6x / 2.7x；err_select 1.7x / 2.0x；**err_type_mismatch 0.7x / 0.8x（该错误路径仍慢于 construct）**；err_adapter 1.5x。

### 已做的优化与仍开放项

- 已做：声明协议校验改为编译期一次 + 类上快路径绑定（不再每次 parse/build 检查）；`_normalize` 调用句柄缓存；精确内置 int/bytes 快路径；常量长度/计数静态化（`Bytes(2)` build −58%）；parse 入口对精确 `bytes` 零复制。
- 已知成本：GC 安全的每调用 +16–18 ns（Rust）与每嵌套层 +54 ns；非精确 int 协议归一化 1.8–2.2×；Select 全失败/type mismatch 等错误路径 2.4–2.9×。
- 仍开放：深层嵌套（≥5 层）若要求 ≤1.10，需在编译产物上缓存“已升级类”并只在不存活时重做（需评估与 GC 语义的一致性）；**CI 性能回归阻断门禁与阈值仍未建立**，本轮为手动对照，不能替代门禁。
