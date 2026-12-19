# 描述符模型与可扩展性设计（目标）

> 表述“某种二进制结构”的描述符，是 Python 门面与 Rust 执行树之间的**编译期协议**。本文定义目标协议、单一元数据源、编译器拆分方式与新增项的端到端检查清单；当前触点与差距见文末。
>
> 相关：[架构总览](../architecture.md)、[表达式设计](expressions.md)、[所有权、GC 与 FFI 边界](ownership-and-ffi.md)、[已知限制](../limitations.md)。

## 1. 目标与非目标

**目标**

- 每个构造器有且只有一份可机读的声明（`ConstructorSpec`）：稳定 `ConstructorId`、参数、表达式站点、子描述符槽位、值策略、所属族与 builder。表达式收集、编译分派、导出检查和测试覆盖都读同一份声明。
- 编译器不按 Python **简单类名**分派，也不靠“有没有某个属性”猜语义。重命名一个 Python 类只应影响该类的定义处（或生成源），不应让编译器静默不认识它。
- 表达式参数由显式的 `ExprSite` 声明（唯一站点 ID、参数名、期望类型），不再由通用递归遍历 `getattr` + 扁平参数名合并来发现。同一字段内多个同类消费者不再冲突。
- `compile.rs` 按构造器族拆分，单个 builder 只关心一个构造器/一小组同构构造器；入口只做校验、调度与计划汇总。
- 新增构造器/op/节点/错误有固定接入点和检查清单；漏接由编译期穷尽检查、注册表覆盖测试或启动校验捕获。
- “值策略”“是否使用表达式”等派生信息由 spec 在编译期产出，不再有 `has_expressions`、`ValueKind` 等手写镜像。

**非目标**

- 本期不追求第三方描述符 ABI 的稳定与沙箱化；扩展点首先服务仓库内构造器，是否对外开放另行设计。
- 不要求每个构造器一个文件或完全数据驱动（复杂构造器仍需手写 builder）；目标是**事实只声明一次**，而不是消灭所有手写代码。
- 不规定具体 codegen 技术；可由构建期生成、运行时注册或手工表加校验实现，只要满足“单一事实源 + 双向覆盖测试”。
- 不重复[表达式设计](expressions.md)中的 VM 细节或[所有权设计](ownership-and-ffi.md)中的引用计数规则。

## 2. 当前触点（先看为什么需要协议）

已核实的规模说明“新增一个构造器”现在为什么会变成多点同步：

- **描述符类**：59 个——55 个 Python 类（`_descriptors.py` 48 个、`_conditional.py` 4 个、`_adapters.py` 的 `AdapterDescriptor`、`_mixin.py` 的 `TellDescriptor`/`ComputedDescriptor`）加 4 个 Rust pyclass（`FormatFieldDescriptor`、`BytesDescriptor`、`GreedyBytesDescriptor`、`BytesIntegerDescriptor`，见 `src/descriptors/mod.rs`）。
- **编译分派**：`src/compile.rs` 先用 4 个 `extract::<Py<...Descriptor>>` 分支识别 Rust pyclass，再对 55 个类名字符串做 `match`。文件约 7,900 行，核心函数 `build_node_from_descriptor` 集中了所有族的分支。
- **执行节点**：`src/nodes/mod.rs` 的 `Node` 有 61 个变体；`Node::has_expressions` 是一个 61 臂的手写 `match`，另有 24 个节点级 `has_expressions` 方法；`ValueKind::classify` 由 `src/nodes/struct_node.rs` 按根节点单点判定并以 `_ =>` 兜底（`src/compile.rs` 调用）。
- **表达式收集**：Python 描述符通过 `_expr_params` 协议暴露表达式参数；`_mixin.py` 的 `_EXPR_SLOT_NAMES` 列出 9 个递归子槽位名（`subcon`/`subcons`/`cases`/`default`/`thensubcon`/`elsesubcon`/`lengthfield`/`countfield`/`checksumfield`），靠 `getattr` 递归；同一字段的表达式程序用扁平 `{param_name: ops}` 合并，同名不同 ops 直接报“无法区分”。
- **opcode**：Python 的 `_OP_TO_EXPROP` 把运算符映射到字符串，Rust 的 `parse_expr_ops_from_py` 再按字符串识别；两侧各自维护一套操作名，另有 `getint` 等命令字面量分散在生成与校验代码中。

从现有 `IfThenElse`/`RepeatUntil` 等构造器反推，新增一个带表达式的构造器通常要跨 **7–9 个文件、十余处同步点**（Python 描述符与导出、表达式收集、Rust 的分派与表达式程序读取、节点枚举/`Construct` 实现、`Node::has_expressions`、可能的 `ValueKind` 分支、测试与文档）。其中任何一处漏改都可能只表现为某个组合场景下的运行时错误，而不是编译错误。目标协议就是让这些同步点从“惯例”变成“由类型/注册表强制”。

## 3. 目标模型

### 3.1 ConstructorId 与 ConstructorSpec

```text
ConstructorSpec {
    id: ConstructorId,            // 稳定标识，如 "conditional.if_then_else"；不随 Python 类名变化
    family: Family,               // 编译器分族（primitive/array/stream/conditional/...）
    python_facade: mod + name,    // 用户门面（用于导出/覆盖检查；不用于编译分派）
    params: [ParamSpec],          // 参数名、必填/可选、常量或子描述符或表达式站点
    expr_sites: [ExprSiteSpec],   // 本站点的稳定 SiteId、参数名、期望类型（见表达式设计）
    children: [ChildSlotSpec],    // 子描述符槽位，例如 subcon / cases[*].subcon / lengthfield
    value_policy: ValuePolicy,    // 字段值来源：实例 / 常量补值 / 计算 / 条件透传 / 控制节点 / Index…
    builder: BuilderRef,          // 对应族中的 builder；可从 id 查表得到
}
```

- `ConstructorId` 是语义身份；`python_facade` 只是元数据。编译器只接受注册过的 ID；未知 ID 是编译错误，不会因为“类名恰好匹配”而通过。
- 参数、表达式站点、子槽位与值策略是**声明**；builder 是**实现**。表达式收集器、编译器校验与节点构造都从同一份 spec 取信息。实现上可由构建期从 id 清单生成 Rust/Python 两侧常量，或在模块初始化时做双向校验——关键是同一 ID/站点/子槽位清单不能有第三份手写副本。
- 每个描述符对象在编译期可被问出它的 `ConstructorId`/spec（例如通过一个协议方法）；编译器不读 `type(desc).__name__`，也不遍历未知属性猜测子描述符。

**示意（Python 侧每个构造器声明一次）**：

```python
SPEC = ConstructorSpec(
    id=ConstructorId.IF_THEN_ELSE,
    family=Family.CONDITIONAL,
    params=("cond", "thensubcon", "elsesubcon"),
    expr_sites=(ExprSiteSpec("cond", ExprType.Bool),),
    children=(ChildSlot("thensubcon"), ChildSlot("elsesubcon")),
    value_policy=ValuePolicy.CONDITIONAL,
)

class IfThenElseDescriptor:
    __constructor_spec__ = SPEC
    ...
```

**示意（Rust 侧唯一的分派表，行 = 一个 ID）**：

```rust
static CONSTRUCTORS: &[ConstructorEntry] = &[
    ConstructorEntry::new(ConstructorId::IfThenElse, Family::Conditional, build_if_then_else),
    ConstructorEntry::new(ConstructorId::RepeatUntil, Family::Array, build_repeat_until),
    // ...
];
```

两段是职责示意，不是要求手抄两次：ID/站点/子槽位清单由同一真源生成到两侧，或由启动/覆盖测试断言集合完全一致。

### 3.2 参数、表达式站点与子槽位

| 事实 | 目标声明 | 取代的现状 |
|------|----------|------------|
| 描述符类别 | `ConstructorId` + 注册表 | `type(desc).__name__` 字符串 + `extract::<Py<...>>` 硬编码顺序 |
| 参数 | `ParamSpec`（名字、类型、是否可省/常量） | builder 各自 `getattr`，缺属性在运行时报错 |
| 表达式消费者 | `ExprSiteSpec`（唯一 `SiteId`、参数名、期望类型） | `_expr_params` + 扁平 `{param: ops}` + 同名冲突报错 |
| 子描述符 | `ChildSlotSpec`（固定槽位名或从字段取得） | `_EXPR_SLOT_NAMES` 枚举 9 个属性名 + `getattr` 递归 |
| 值来源 | `ValuePolicy`（编译期声明） | `ValueKind::classify` 按节点类型猜 + `_ =>` 兜底 |
| 节点是否需环境 | builder 返回的 `NodeMeta` 汇总进 `PlanSummary` | 每节点 `has_expressions` + 汇总 `match` + `compile_schema` 两路合成 |

- **子槽位必须显式**。`Switch` 的 `cases` 各自带 subcon、`IfThenElse` 的 `thensubcon`/`elsesubcon`、`Prefixed` 的 `lengthfield` 等由 spec 列出“哪个属性、是单个还是列表、列表元素如何取 subcon”。表达式收集器不再用一份全局属性名列表递归所有描述符；某个构造器新增子槽位时，必须写进自己的 spec。
- **表达式站点按站点编号**。同一字段内两个 `Switch` 各有一个 `key` 站点，各自有 `SiteId`；程序按站点绑定，不按参数名合并，所以不需要“拆字段/提升字段”的规避方法。
- **builder 可以继续写针对参数的提取逻辑**（有些参数是 enum/常量/回调）；至少应通过 spec 声明的参数视图读取必填/可选/默认值，缺少或类型错误时在编译期集中报错，而不是散落成运行期 `getattr` 失败。

### 3.3 节点元数据与值策略

- builder 在构造 `Node` 时同时产出 `NodeMeta`（或在一个每节点实现的方法中返回它）：包含该节点直接消费的表达式站点、子节点（用于汇总）、值策略/特例。Struct 的 `PlanSummary` 由此汇总一次，包含 `uses_expr`、环境需求、静态大小等。
- `ValuePolicy` 是构造器 spec 的一部分：普通值节点为“来自实例”；`Const`/`Default`/`Rebuild`/`Computed`/`Tell`/`Void`/`Control`/`Conditional`/`Index` 等特殊语义显式声明，或由 builder 返回明确策略。编译期据此产生 `FieldPlan` 与 `InitDefault`，不再由一个带通配的 `classify` 决定。
- 这样“是否要初始化表达式环境”是计划摘要的字段；“这个字段 build 时值从哪来”是字段计划的字段。它们都不需要运行期递归询问节点，也不需要维护单独的 `Node::has_expressions` 大清单。

### 3.4 op 表：单一来源

- Rust 侧应有唯一 op 定义表（`ExprOp` 变体 + 元数据：编码/名称、元数、栈效应、类型规则、求值函数指针或穷尽 `match`）。求值、编译期 `max_stack` 校验、Python 侧的 AST 降级都消费它。
- Python 不再手写第二份字符串表：可由扩展导出 op 名称/ID 常量，构建期从同一清单生成，或在模块初始化时把两侧表做一致性校验（缺少/多出/重名都失败）。线的编码只在一处定义，`getint` 这类命令字面量不散落在校验逻辑里。
- 新增 op 的检查项见第 5 节。

### 3.5 编译器按族拆分（目标布局）

```text
src/compile/
  mod.rs             入口：compile_schema、SchemaSpec 校验、字段循环、PlanSummary、错误上下文
  primitive.rs       FormatField / Bytes / GreedyBytes / BytesInteger / VarInt / ZigZag …
  string.rs          CString / PaddedString / PascalString / NullTerminated / NullStripped …
  array.rs           Array / GreedyRange / PrefixedArray / RepeatUntil / Index / Element …
  stream.rs          Seek / Pointer / Prefixed / RawCopy / Aligned …
  conditional.rs     IfThenElse / Switch / Select / FocusedSeq / StopIf …
  adapter.rs         Const / Default / Rebuild / Computed / Check / Enum / FlagsEnum / Mapping /
                     OneOf / NoneOf / Union / Sequence / Checksum / NamedTuple / Process* / …
```

族名可按内聚性调整；约束是：入口不含 55 个类名分支；每个族通过注册表的 builder 被调用；一个 builder 只读取自己 spec 声明的参数与子槽位。拆分是纯重构，先按族搬移再加注册表，避免同时改变行为。

### 3.6 Python 侧模块拆分（`_descriptors.py` 的去向）

Rust 拆分之后，Python 侧也不应让 `_descriptors.py` 继续充当“事实源 + 杂物间”（当前约 3,600 行、48 个描述符类）。目标布局：

```text
python/neoconstruct/
  _mixin.py          StructMixin/BitStructMixin、field/rfield/wfield、表达式 AST（不含具体构造器）
  constructors/
    __init__.py      由注册表/清单驱动地重导出公开名字（可加兼容别名）
    primitives.py    FormatField 单例重导出、Bytes/BytesInteger/GreedyBytes/VarInt/ZigZag…
    strings.py       CString、PaddedString、PascalString、NullTerminated、NullStripped…
    arrays.py        Array、GreedyRange、PrefixedArray、RepeatUntil、Index、Element…
    streams.py       Seek、Pointer、Prefixed、RawCopy、Aligned…
    conditional.py   If/IfThenElse、Switch、Select、FocusedSeq、StopIf…
    adapters.py      Const/Default/Rebuild/Computed/Check/Enum/FlagsEnum/Mapping/OneOf/NoneOf/
                     Union/Sequence/Checksum/NamedTuple/Process*/Hex*/…
  _adapters.py       保留用户 Adapter/SymmetricAdapter/Validator 的运行时与 AdapterDescriptor 的兼容导出
  _conditional.py    兼容重导出层（或空壳）；不再是另一个定义源
  _descriptors.py    兼容重导出层（保留旧 import 路径）；描述符定义按族迁出
```

- **`ConstructorSpec` 等协议类型放在更低的叶子模块**（只依赖类型/枚举，不导入任何构造器）；各族构造器模块只依赖它。`StructMixin` 通过注册表/编译器接口工作，不 import 具体构造器；`__init__.py` 负责汇总导出，避免 `_descriptors` ↔ `_conditional` 这类导入环再次出现。
- **兼容导入路径是产品契约**：`neoconstruct._descriptors.X`、`neoconstruct._conditional.X` 若已有用户/测试依赖，拆分后由重导出层保留，不要求用户改 import。但重导出层不再声明任何 spec 或业务规则。
- **先按族搬运并保留重导出，再删除旧定义**；每步运行 `tests/integration/test_import_order_regressions.py` 与完整 API 导出测试，确保导入顺序和 `__all__` 不变。

## 4. 漂移防护

| 漂移风险 | 失败形态（若没有防护） | 目标防护 |
|----------|------------------------|----------|
| 描述符重命名/移到别的模块 | 编译器按类名找不到，到了类定义才报未知描述符；测试可能没覆盖 | 分派用稳定 `ConstructorId`；注册表双向覆盖测试：公开导出的每个描述符有 spec，反之每个 spec 有门面 |
| 新增参数但没有对应表达式站点/收集逻辑 | 写法能编译但表达式被忽略，或运行时报缺槽 | `ExprSiteSpec` 唯一站点、参数类型/默认值检查；覆盖测试对所有带表达式的构造器做编译/求值冒烟 |
| 表达式参数重名 | 扁平 `{param: ops}` 冲突，被迫拆字段 | 站点以 `SiteId` 唯一化；表达式设计中的站点模型 |
| Python/Rust op 名称不一致 | 运行期才在程序解析处失败，或误落入错误分支 | 单一 op 表/生成/启动双向校验；未知 op 是编译错误且带名称 |
| 新增节点未提供元数据 | `has_expressions` 漏判 → 运行期 `expr_values not initialized`；`ValueKind` 落入通配 → 取值策略错误 | builder 同时产出 `NodeMeta`；构造器注册表覆盖 `Node` 变体；编译期穷尽检查；禁止语义性 `_ =>` |
| `__all__`/门面与实现不同步 | 用户能 import 但编译失败，或新构造器不可见 | 由注册表/清单驱动导出并加覆盖测试（允许生成） |
| 错误类别缺少映射 | 某构造错误落到错误 Python 类或泛化为 Generic | `ConstructError` → Python 异常映射穷尽，并由覆盖测试检查每个变体有类 |
| 已删除的旧入口仍被调用 | 行为分叉、测试覆盖不到 | 每个族迁移后删除旧分派；CI 禁止新增按简单类名的分派（评审/静态检查） |

这些防护不是一次性的“大测试”；其中覆盖类测试可以自动枚举公开描述符/注册表条目，新增项若未登记会直接失败。

## 5. 端到端检查清单（目标）

### 5.1 新增描述符/构造器

1. **声明**：在构造器清单/注册表中加一条 `ConstructorSpec`：稳定 ID、族、参数（必填/可选/默认）、表达式站点（`SiteId` + 期望类型）、子描述符槽位、值策略、门面导出名。
2. **前端门面**：定义用户可见类/工厂与文档字符串；使用声明中的参数；从现有模块的 `__all__`/包导出处暴露。若需要宏（展开为已有构造器）只在 Python 层组合，不产生隐藏节点。
3. **builder**：在对应族的编译模块中实现，只读取 spec 声明的参数/子槽位；校验缺参/类型/非法组合，错误带字段和站点；构造 `Node` 并返回 `NodeMeta`（不得另写一份 `has_expressions`/`ValueKind` 镜像）。
4. **节点**：在 `Node` 加变体并实现 `Construct`（parse/build/sizeof）；只通过 Stream/Context/Path 交互；不持有用户类；用户回调只经 `call_user` 边界；若持有 Python 引用，按[所有权设计](ownership-and-ffi.md)确认 GC/所有权。
5. **表达式**：为每个 `ExprSite` 写清消费点的类型与求值方式；由站点拿到 `ExprProgram`，不按参数名重新查找程序。
6. **测试与文档**：
   - 注册表双向覆盖、`__all__`、默认值推导（`InitDefault`）与值策略测试；
   - parse/build 往返 + parity（如有对应构造器）+ 固定字节测试；
   - 每个表达式的站点（正常、前向/WO/缺槽/错误类型）；边界/错误路径；
   - 若有回调：`ExplicitError`/`CancelParsing` 保真与普通异常包装；
   - 若持有新的 Python 引用/缓存：GC 生命周期与丢弃测试；
   - 性能敏感路径跑基准；更新[API 参考](../api/README.md)与必要的[限制](../limitations.md)/[技能说明](../../skills/neoconstruct-usage/SKILL.md)。
7. **检查**：确认不需要修改 op 表、全局 `has_expressions` 清单、`_EXPR_SLOT_NAMES`、类名字符串分派；如果必须修改，说明是哪个架构决定而不是偷偷加一条。

### 5.2 新增表达式 op

1. 在唯一 op 表加定义：稳定编码/名称、元数、栈效应、类型规则、溢出/错误语义与求值实现。
2. 若由 Python AST 生成：从同一表取得名称/编码并生成降级逻辑；不得另写一份手写字符串表。若是 codegen，提交生成物和生成命令/测试。
3. 在编译器做栈深/类型校验；错误属于编译期还是运行期要明确。
4. 测试：正常值、边界/溢出/除零/类型错、`max_stack` 计算；若改变 Python 侧公开语义，更新 API 参考；兼容性变更按[验收标准](../acceptance-criteria.md)处理。

### 5.3 新增节点（不新增门面时）

- 加节点变体 + `Construct` 实现 + 构造器元数据（`NodeMeta`/值策略）；若节点有子节点或表达式站点，登记到统一遍历/汇总中；运行期/编译期穷尽检查必须通过。
- 不在 `Node::has_expressions` 这类手写汇总中加分支（目标已删除它）；迁移期若它仍存在，新增分支只是临时债务，必须伴随覆盖测试和删除计划。

### 5.4 新增错误类别

- 在 `ConstructError` 加变体 → 在 `_errors.py` 定义公开 Python 异常类 → 在唯一的 `ConstructError → PyErr` 映射中补类 → 在用户回调边界按语义使用（不要直接 `map_err` 成 Generic）→ 测试异常类、path 与 cause 保留 → 更新 API 参考。

## 6. 迁移路线

1. **盘点与防漂移先行（不改行为）**：把目前隐式的 59 个描述符 → builder → Node 关系整理成机读清单（可先放在测试辅助中），建立注册表双向覆盖测试、`__all__` 覆盖测试、op 名称一致性测试。此时旧分派仍是实际执行路径；清单只是让“新增/漏接”能被测出来。
2. **并行引入 ConstructorId/ConstructorSpec**：新增协议字段与注册表；`compile_schema` 先尝试按 spec/ID 找新 builder，未迁移的族回落到旧类名 `match`。每个族只迁移一次；迁移后用等价性测试（同描述符产出的节点/行为）确认，再删除该族旧分支。禁止让新路径与旧路径长期各自维护一份元数据。
3. **表达式元数据接入**：把 `_expr_params`/`_EXPR_SLOT_NAMES` 的收集改用 spec 的 `ExprSite`/`ChildSlot`；先把现有测试全部跑绿，再删除旧的递归猜测代码。与[表达式设计](expressions.md)的 `ExprEnv` 迁移协同（站点优先，作用域其次）。
4. **派生元数据取代镜像**：builder 产出/登记 `NodeMeta`；`PlanSummary` 取代 `has_expressions` 汇总与 `compile_schema` 的双路合成；`ValuePolicy` 取代 `ValueKind::classify` 的通配分支。删除旧查询前先加覆盖测试。
5. **拆分 `compile.rs` 与 Python 描述符模块**：先把 Rust 按族搬移（纯移动 + 重导出），再引入注册表 builder 引用；同时把 `_descriptors.py` 中的定义按族搬到 `constructors/`，旧路径保留兼容重导出。拆分期间保持公共 API 与编译错误字段/站点信息不变；每搬一族跑完整测试与基准抽查。
6. **单一 op 表/可选 codegen**：在表达式 op 扩充前完成，否则每加一个 op 都会新增两套手抄表。

**顺序与依赖**：第 1 步可立即做；第 2–4 步依赖[所有权设计](ownership-and-ffi.md)的 P0（至少错误边界与槽位所有权稳定），因为 builder/节点迁移时不应同时改变值生命周期。第 5 步是纯结构重构，可与前几步并行但不要跨越未迁移族。每阶段出口是覆盖测试 + 现有 parity/system 测试 + 基准无回退；测试导航见[测试](../testing.md)与[验收标准](../acceptance-criteria.md)。

## 7. 当前实现与差距（已核实）

| 差距 | 现状 | 目标 |
|------|------|------|
| 无单一注册表 | 59 个描述符类靠 `type(desc).__name__` 的 55 个字符串分支 + 4 个 Rust pyclass `extract` 识别；48 个 Python 类集中在一个约 3,600 行的 `_descriptors.py` 中，其余分散在 `_conditional.py`/`_adapters.py`/`_mixin.py`；每个构造器的事实还散落在 `_expr_params`、编译分派、节点与元数据中（`src/compile.rs`、`python/neoconstruct/_descriptors.py`、`src/descriptors/mod.rs`） | `ConstructorId`/`ConstructorSpec` 注册表 + 族 builder；类名仅作元数据；描述符按族拆分、旧路径重导出 |
| 编译分派集中且庞大 | `src/compile.rs` 约 7,900 行；`build_node_from_descriptor` 含全部族分支；4 个 `extract` + 55 个类名 arm | 按族拆分，入口只做校验/调度/汇总；旧 arm 按族删除 |
| 表达式收集靠协议猜测 | `_expr_params` 属性 + `_EXPR_SLOT_NAMES`（9 个槽位名）递归 `getattr`；扁平 `{param: ops}` 合并，同名冲突报错；Python/Rust 各有一份 opcode 名称表（`python/neoconstruct/_mixin.py`、`src/compile.rs` 的 `parse_expr_ops_from_py`） | `ExprSiteSpec`/`ChildSlotSpec` 显式声明；站点唯一；单一 op 表/生成校验 |
| 节点元数据镜像 | `Node` 61 个变体；`Node::has_expressions` 61 臂汇总 + 24 个节点级方法；`ValueKind::classify` 用 `_ =>` 兜底；`compile_schema` 按 `expr_programs` 与树扫描合成 `has_expressions`（`src/nodes/mod.rs`、`src/nodes/struct_node.rs`、`src/compile.rs`） | builder 产出 `NodeMeta`；`PlanSummary`/`ValuePolicy` 从 spec 派生；语义性 `_` 分支消失 |
| 新构造器成本高 | 从现有构造器反推，新增带表达式构造器要跨 7–9 个文件、十余处同步点（Python 描述符/导出、表达式收集、编译分派与程序读取、节点与 `has_expressions`、可能的 `ValueKind` 分支、测试/文档） | 新增项按第 5 节清单只改“声明 + 族 builder + 节点 + 门面 + 测试”；不再改全局清单 |
| 覆盖测试缺失 | 现有测试主要是行为/parity；没有“描述符 ↔ 注册表 ↔ 节点 ↔ op”双向覆盖测试，也没有按公开构造器枚举的冒烟测试 | 第 6 节第 1 步先建立这些覆盖；新增项漏登记即失败 |
| 模块导入的隐性依赖 | `_descriptors` ↔ `_conditional` 的循环导入已通过移动 `Renamed` 解除；但描述符类仍分散在多个模块，加载顺序与 `__all__` 需要人工保持同步 | 注册/导出从清单派生或校验；模块只做门面分组，不再决定协议 |

**已经走对的方向**：`Node::has_expressions` 去掉通配并补齐 `Bytes(Expr)`/`Computed`；`_descriptors` ↔ `_conditional` 循环导入已移除；`__post_init__`/Adapter 的错误分类已有参考实现；owned 表达式槽位已使“循环写槽位”不再引入悬空。目标是把这些局部修复替换为协议层约束，让下一个构造器不必重复同样的排错过程。
