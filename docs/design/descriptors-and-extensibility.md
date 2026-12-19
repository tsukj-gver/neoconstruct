# 描述符与可扩展性特性设计说明书

| 项 | 内容 |
|----|------|
| 文档编号 | FEAT-DESC-001 |
| 特性名称 | 描述符协议、单一元数据源与扩展性 |
| 文档状态 | 设计基线（规范性正文；实现状态见附录 A） |
| 版本 | 2.1 |
| 负责人 | 架构维护者（协作规则见[贡献指南](../../CONTRIBUTING.md)） |
| 读者 | 实现者、维护者、测试者、评审者、AI 编码代理 |
| 关联架构 | [架构说明书](../architecture.md)（分层 L2/L3/L4/L5b/L6；DEC-03、DEC-07、DEC-08） |
| 关联文档 | [表达式设计](expressions.md)、[所有权设计](ownership-and-ffi.md)、[API 参考](../api/README.md)、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md) |
| 规范用语 | 必须 / 必须不 / 应当 / 不应当 / 可以；附录 A 非规范 |

### 修订记录

| 版本 | 说明 |
|------|------|
| 2.0 | 按特性设计说明书模板重写；增加需求/验收/视点/追溯；规范正文与附录 A 分离 |
| 1.0 | 初版（描述符模型与可扩展性设计、当前差距与迁移） |

## 依据、参考标准与裁剪说明

**本文是什么**：本文是描述符协议与扩展机制的**特性设计说明书**（规范性设计描述）。第 1–14 章定义需求、设计、接口、错误、验证与决策；当前实现、差距、迁移与测量只在**附录 A（非规范）**。架构层级见[架构说明书](../architecture.md)。

| 依据 | 类型 | 本特性的采纳与裁剪 |
|------|------|----------------------|
| [ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html) | 正式国际标准 | 采用架构说明书的利益相关者/关注点、视点/视图与 DEC 结构；本文定位在 L2/L3/L4/L5b/L6 的扩展边界。 |
| [IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/) | 正式标准 | 采用设计视点组织详细设计；7.0 给出视点落点与不适用项（state dynamics 不适用于本特性）。 |
| [ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html) | 正式标准 | FR/NFR 唯一编号、可验证陈述、理由/来源、验证方式；AC 与 §12 建立需求→设计→验证追溯。 |
| [ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/) | 正式标准 | 测试策略/计划/设计/用例/结果以[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)为唯一事实源；本文只定义验证类别与追溯。 |
| [arc42](https://arc42.org/) / [C4 model](https://c4model.com/) / [SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf) | 广泛采用的实践模型 | 组件/分层/上下文视图由架构说明书承载；本文引用其 L 层与视点，不重画系统上下文/部署图；取舍见 §6.2、§13。 |
| ADR（Architecture Decision Record）实践 | 广泛采用的实践方法 | 本特性的取舍在 §6.2；架构级决策见架构说明书 DEC-03/07/08。 |

**裁剪说明**：本特性是构造器/描述符的编译期组织，不定义运行时状态机（该视点不适用，生命周期归[所有权设计](ownership-and-ffi.md)与[表达式设计](expressions.md)）；没有独立服务/持久化/部署拓扑（由架构第 7 章覆盖）。构造器目录的具体数量、当前类名分派与迁移记录属于实现现状，放附录 A。

## 1. 背景与问题

neoconstruct 的构造器（`Bytes`、`Sequence`/`Array`、`IfThenElse`、`Switch`、`Union`、`Adapter` 等）既面向用户，又要被编译成 Rust 节点。一个构造器至少涉及以下事实：如何识别它、接受哪些参数、哪些参数是表达式及表达式消费点、有哪些子描述符槽位、build 时字段值从哪里来、如何降级为节点，以及它如何出现在用户导出与测试中。

如果这些事实分散在 Python 类名、编译器的一串 `if/match`、表达式收集器的 `getattr` 猜测、节点层的 `has_expressions` 清单、值来源分类与导出列表里，那么：
- 新增一个构造器会变成多点同步，任何漏改可能只在某个组合场景下暴露为运行期错误；
- 重命名/移动 Python 类可能让编译器静默不认识它；同名表达式参数可能互相覆盖；
- 值与表达式元数据的镜像清单与真实节点行为漂移；
- Python/Rust 两侧的 opcode 名称/顺序不一致；
- 导入顺序与 `__all__` 可能因模块依赖/循环导入而破坏。

本特性用**单一 `ConstructorSpec` 元数据 + 注册表分派 + 按族拆分 + 覆盖测试/穷尽约束**解决这些问题，使“新增一个构造器”主要写它自己的声明/实现，而不是维护全局镜像。

## 2. 目标与非目标

### 2.1 目标
- 每个构造器有且只有一份可机读声明（`ConstructorSpec`）：稳定 `ConstructorId`、参数、表达式站点、子描述符槽位、值策略、所属族与 builder。
- 编译器按 `ConstructorId` 注册表分派；不按 Python 简单类名、不靠 `getattr` 探测语义；重命名类不改变编译行为。
- 表达式参数由显式 `ExprSite` 声明（唯一站点 ID、参数名、期望类型）；同一字段内多个同名消费者不冲突；子槽位显式声明。
- 值来源由 `ValuePolicy` 声明并派生字段计划/默认值；`NodeMeta`/`PlanSummary` 由节点构造产生；不维护手写镜像。
- `ExprOp` 与 opcode 名称/语义有单一表（生成或校验）；`compile` 按族拆分；Python 描述符模块按族拆分且保留兼容导入路径。
- 新增描述符/op/节点/错误有固定检查清单与覆盖测试；漏接应当使编译或测试失败。

### 2.2 非目标
- 本期不追求第三方描述符 ABI 的稳定与沙箱化；协议先服务仓库内构造器。
- 不要求每个构造器一个文件或完全数据驱动；复杂构造器仍需手写 builder。目标是“事实只声明一次”，而非消灭手写代码。
- 不规定具体 codegen 技术；可由构建期生成、运行时注册或手工表加校验实现。
- 不重复[表达式设计](expressions.md)的 VM 细节或[所有权设计](ownership-and-ffi.md)的引用计数/GC 规则。
- 不改变公开 Python API、线格式和错误类别；内部 `ConstructorSpec`/伪代码不是稳定第三方 ABI。

## 3. 范围与术语

### 3.1 范围
- 包含：构造器身份/注册表、`ConstructorSpec` 与参数/表达式站点/子槽位/值策略、节点元数据、编译分派与按族拆分、Python 描述符模块布局、opcode 表单一来源、导出/覆盖测试与迁移检查清单。层归属：**L3 描述符库、L4 表达式前端与编译、L5b Schema 编译、L6 节点元数据**；`ConstructorSpec` 是 L3 的叶子协议。
- 不包含：具体构造器的完整参数/语义（见[API 参考](../api/README.md)）、表达式 VM 算法（[表达式设计](expressions.md)）、所有权/GC（[所有权设计](ownership-and-ffi.md)）、部署构建（架构第 7 章）。

### 3.2 术语

| 术语 | 定义 |
|------|------|
| 描述符 / 构造器 | 声明二进制结构或值变换的 Python 对象；`field(subcon)` 的参数或子构造器。描述符是门面，`ConstructorSpec` 是其编译期元数据。 |
| `ConstructorId` | 构造器的稳定语义 ID（如 `conditional.if_then_else`），不随 Python 类名变化。 |
| `ConstructorSpec` | 构造器的单一机读声明：ID、族、参数、表达式站点、子槽位、值策略、builder/门面元数据。 |
| `ParamSpec` | 参数声明：名字、类型/形态（常量、子描述符、表达式站点等）、必填/可选/默认。 |
| `ExprSiteSpec` | 表达式站点声明：唯一 `SiteId`、参数名、期望类型；与表达式子系统的 `ExprSite` 对应。 |
| `ChildSlotSpec` | 子描述符槽位声明：属性名/路径、单个或列表、元素访问方式（如 `cases[*].subcon`）。 |
| `ValuePolicy` | build 值来源策略（实例/常量补值/计算/透传/控制/Index 等）。 |
| `NodeMeta` / `PlanSummary` | 节点构造时产出的元数据 / Struct 计划汇总（`uses_expr`、环境摘要、静态大小等）。 |
| 族（Family） | 编译器/描述符模块的同构构造器分组（primitive、strings、array、stream、conditional、adapter 等）。 |
| 注册表（Registry） | `ConstructorId` → builder/门面/spec 的权威映射；也可由生成代码实现。 |

## 4. 需求

### 4.1 功能需求

| 编号 | 系统必须/应当满足的要求 | 理由/来源 | 优先级 | 验证方式 |
|------|--------------------------|-----------|--------|----------|
| FR-DESC-01 | 每个构造器必须有且只有一条 `ConstructorSpec`：稳定 `ConstructorId`、族、参数、表达式站点、子槽位、值策略、builder/门面元数据；表达式收集、编译分派、导出检查和覆盖测试必须读取同一份声明。 | 单一事实源；避免多处手抄漂移 | 高 | 注册表双向覆盖测试；spec 审查 |
| FR-DESC-02 | 编译器必须按 `ConstructorId` 经注册表分派到 builder；不得以 Python 简单类名、`getattr` 探测或属性存在性决定语义；未知 ID/未注册构造器必须是编译错误。 | 重命名/移动类不应改变编译行为 | 高 | 类重命名/别名测试；未知 ID 负例；代码检查 |
| FR-DESC-03 | 构造器参数与子描述符槽位必须按 spec 显式声明；builder 只能读取 spec 声明的参数/子槽位；参数缺失/类型错误/非法组合必须是编译期错误（带字段与站点）。收集器不得依赖全局属性名清单或未知属性递归。 | 消除 `_expr_params`/`_EXPR_SLOT_NAMES` 式的猜测与漏接 | 高 | spec 负例测试；子槽位增删测试；收集器覆盖 |
| FR-DESC-04 | 每个表达式消费点必须声明唯一 `ExprSiteSpec`（唯一站点 ID、参数名、期望类型）；每个站点恰好一份程序；同一字段内多个同名参数/同类消费者不得互相覆盖；站点 ID 重复/缺失/多余必须是编译错误。 | 站点错误定位、消除扁平参数冲突 | 高 | 双 `Switch` 同字段测试；站点完整性负例 |
| FR-DESC-05 | 每个构造器的 build 值来源必须由 `ValuePolicy` 声明并在编译期生成 `FieldPlan`/`InitDefault`；不得用带通配分支的 `classify` 猜测值策略；每种策略的 build 解析与默认值推导必须有确定语义。 | 值语义可预测、默认值单一来源 | 高 | 值策略/默认值矩阵测试；通配审查 |
| FR-DESC-06 | builder 在构造节点时必须产出/登记 `NodeMeta`（直接消费的站点、子节点、值策略）；Struct 计划必须汇总为 `PlanSummary`（`uses_expr`、环境需求、静态大小等）；不得维护独立的手写 `has_expressions` 镜像或语义性通配兜底。 | 漏接可检测、运行期不依赖扫描/猜测 | 高 | 元数据覆盖测试；新节点漏登记失败；穷尽检查 |
| FR-DESC-07 | opcode 名称/编码/语义必须来自单一表（Rust `ExprOp` 定义 + 元数据）；求值、编译期栈/类型校验、Python 表达式降级必须消费同一表（生成或初始化/测试一致性校验）；Python 侧不得另写第二份手写字符串表。 | 防止 Python/Rust opcode 漂移 | 高 | op 表一致性测试；未知 op 编译错误；代码检查 |
| FR-DESC-08 | `compile` 必须按构造器族拆分：入口只做校验/调度/摘要；每个族 builder 只处理该族构造器；入口不得包含所有构造器的类名/ID 大分派分支。 | 可维护、可并行演进、隔离变化 | 高 | 模块/代码检查；族 builder 单元测试；评审清单 |
| FR-DESC-09 | Python 描述符定义必须按族拆分到 `constructors/`（或等价模块）；`StructMixin`/表达式模块不得 import 具体构造器；旧导入路径保留兼容重导出；不得存在 `_descriptors` ↔ `_conditional` 式的模块循环。 | 导入顺序稳定、无环、便于演进 | 高 | 导入顺序/旧路径测试；依赖环检查 |
| FR-DESC-10 | 必须建立并保持漂移防护：注册表双向覆盖（公开描述符 ↔ spec ↔ 导出）、`__all__` 覆盖、op 名称一致性、节点元数据覆盖、错误类别→Python 异常映射覆盖、重复 ID 拒绝。 | 漏接/漂移可检测 | 高 | 覆盖测试；初始化测试；负例/重复 ID 测试 |
| FR-DESC-11 | 新增描述符/表达式 op/节点/错误类别必须按统一检查清单接入；不得同时修改全局 `has_expressions`/`ValueKind`/`_EXPR_SLOT_NAMES`/opcode 镜像清单（目标中这些镜像不存在）。 | 让新增功能“只写它自己” | 高 | 检查清单评审；扩展干跑测试 |
| FR-DESC-12 | **类型前向引用（开放条款）**：是否支持及用户语法由 DEC-11 决策。在决定支持前，系统不得把 lazy/延迟编译机制作为规范性义务或已承诺能力（公开语法也没有表达入口）；若支持，必须先定义用户可表达的惰性语法、单管线与验收标准；若不支持，必须删除延迟机制/测试并修正文档。无论决定如何，已发布计划不可变、不得发布半成品计划。 | 先决策后定义，避免把不可达机制当目标 | 高 | DEC-11 决策记录；lazy/前向引用可达性/失败不发布测试；代码/文档检查 |
| FR-DESC-13 | 构造器参数中的**编译期整型常量**（如 `Bytes(2)`、`Array(2, X)`）是静态参数，不是 `ExprSite`：不得生成 `ExprProgram`/站点，不得置 `uses_expr`/`expr_derived`，不得把字段从 Required 变为 Optional/`kw_only/default=None`，也不得让整 Struct 走表达式路径；只有字段引用/表达式 AST 才构成站点。 | 防止常量参数意外改变实例化/热路径（DEC-13） | 高 | 常量/字段引用默认值矩阵；`Bytes(2)` 计划摘要/无表达式路径测试 |
| FR-DESC-14 | 系统必须在编译期（或最迟首次 parse/build 前）校验声明协议：类必须被 `@dataclass` 正确装饰；`InitVar`、带参数的 `__post_init__`、不支持的 `@dataclass(slots=True)` 等必须以带原因的编译错误拒绝；不得静默产生没有正常 `__init__` 的可用类；parse 绕过 `__init__`、只调用无参 `__post_init__` 必须写入契约。 | 声明错误尽早可诊断（DEC-14） | 高 | 缺失/错误装饰器、InitVar、带参 post-init、slots 的负例测试 |
| FR-DESC-15 | 同一内部辅助类型（如 `EnumInteger`/`EnumIntegerString` 与相关映射类型）必须只有一处定义/一个类型对象 identity；不得在多个 Python 模块重复定义同一领域类型导致类型判断/文档漂移。 | 消除重复类型导致的身份/映射不一致 | 中 | `is` 身份断言；import 路径一致性测试；文档/类型审查 |
| FR-DESC-16 | 描述符对象不提供独立 `parse`/`build`：唯一受支持的执行入口是 `StructMixin`/`BitStructMixin` 的 `parse`/`build`；用户 `Adapter` 只在嵌入结构编译后经 L7 回调端口调用。描述符 docstring/示例/错误信息必须与此一致，不得暗示独立执行（DEC-12）。 | 消除 Adapter 独立/嵌入两套语义与不存在的示例 | 中 | API 文档/docstring 审查；独立调用错误测试；嵌入 Adapter 调用测试 |

### 4.2 非功能需求

| 编号 | 质量属性 | 要求（可度量） | 验证方式 |
|------|----------|----------------|----------|
| NFR-DESC-01 | 可扩展性/可维护性 | 新增带表达式构造器的预期改动面：spec + 族 builder + Node + Python 门面 + 测试；不得触碰全局镜像清单；每个事实只声明一次。 | 检查清单/扩展干跑；代码审查 |
| NFR-DESC-02 | 性能 | 描述符识别、站点收集、opcode 解析只发生在编译期；运行期节点执行不得按类名查找、遍历 Python 描述符属性或反射元数据；注册表 lookup 为常数级/编译期。 | 基准/剖析；入口审查 |
| NFR-DESC-03 | 可诊断性 | 未知 ID/参数/站点/子槽位/op 的错误必须带字段、构造器和站点；错误类别/文案不作逐字契约但类别稳定。 | 负例错误测试；诊断断言 |
| NFR-DESC-04 | 兼容性 | 公开 Python API、构造器名字/别名、`__all__`、导入路径与错误类别保持；内部 spec/伪代码不是稳定第三方 ABI；有意变更（常量参数/声明校验/独立调用不支持）须按 API/验收评审并登记 parity 分歧。 | [API 参考](../api/README.md)、[验收标准](../acceptance-criteria.md)、回归/导入测试 |
| NFR-DESC-05 | 可测试性 | 注册表/spec/op/节点/错误映射可被机械枚举与双向覆盖；缺失/重复条目使测试失败。 | 覆盖测试；CI 门槛 |

## 5. 验收标准

| 编号 | Given / When / Then | 关联需求 |
|------|----------------------|----------|
| AC-DESC-01 | Given 公共导出的描述符集合与 spec 集合，When 运行注册表覆盖测试，Then 二者双向一一对应；存在未登记或重复 ID 时测试失败。 | FR-DESC-01、FR-DESC-10 |
| AC-DESC-02 | Given 将某描述符 Python 类重命名/移动到其他模块（保留 ID/门面别名），When 编译并执行 parse/build，Then 行为不变，无按类名的分派依赖。 | FR-DESC-02、FR-DESC-09 |
| AC-DESC-03 | Given 同一字段内有两个同名参数的表达式消费者，或缺少/多出站点程序，When 编译，Then 前者各用自己站点、后者在编译期报告字段/站点。 | FR-DESC-03、FR-DESC-04 |
| AC-DESC-04 | Given 一个新增的显式子描述符槽位（如 cases 元素），When 更新 spec 并编译，Then 表达式收集器读到该槽位；未在 spec 声明的槽位不会被猜测遍历。 | FR-DESC-03 |
| AC-DESC-05 | Given `Const`/`Default`/`Rebuild`/`Computed`/`Tell`/`Void`/`Control`/`Conditional`/`Index` 字段，When build/实例化，Then 值解析、回写与 `InitDefault` 三态符合各自 `ValuePolicy`；无 `_ =>` 兜底改变语义。 | FR-DESC-05 |
| AC-DESC-06 | Given 一个带表达式的节点未登记站点/元数据，When 运行覆盖/编译检查，Then 失败；合法 Schema 的 `PlanSummary.uses_expr` 与实际环境需求一致。 | FR-DESC-06、FR-DESC-10 |
| AC-DESC-07 | Given 新增一个 op，When 只更新单一 op 表及其求值/降级，Then Python/Rust 名称/编码一致性测试通过；未知 op 为编译错误；不存在第二份手写名称表。 | FR-DESC-07 |
| AC-DESC-08 | Given 编译器入口与各族 builder，When 代码检查/评审，Then 入口不含全部类名的单一大分派；每个 builder 只处理自己族；族测试通过。 | FR-DESC-08 |
| AC-DESC-09 | Given 旧的模块导入路径与公开导出名，When 执行导入顺序/公开 API 测试，Then 旧路径可用、无循环导入、`__all__` 一致；`StructMixin`/表达式模块不依赖具体构造器。 | FR-DESC-09、FR-DESC-10 |
| AC-DESC-10 | Given 所有 `ConstructError` 变体与节点元数据变体，When 运行覆盖测试，Then 每个错误变体有 Python 异常映射、每个节点变体有元数据/注册；缺失条目失败。 | FR-DESC-06、FR-DESC-10 |
| AC-DESC-11 | Given 仅按扩展检查清单新增一个最小测试构造器（spec + builder + Node + 门面 + 测试），When 编译并运行覆盖测试，Then 不需改全局镜像清单，旧测试不回归。 | FR-DESC-11、NFR-DESC-01 |
| AC-DESC-12 | Given DEC-11 尚未决策或选择不支持，When 检查用户文档/代码路径，Then 不宣传/不依赖 lazy 延迟编译；现有仅靠 monkeypatch 可达的前向引用测试不作为证明。若 DEC-11 选择支持，Then 必须先有用户可表达的惰性语法、单管线与失败不发布半成品计划的 AC，并有可复现测试。 | FR-DESC-12 |
| AC-DESC-13 | Given `Bytes(2)`/`Array(2, X)` 常量参数与 `Bytes(count)` 字段引用，When 编译并检查字段计划/默认值/摘要，Then 常量参数不是站点、不产生 `ExprProgram`、不置 `uses_expr`，字段保持静态路径/Required；字段引用才产生站点并影响默认值推导。 | FR-DESC-13 |
| AC-DESC-14 | Given 缺少 `@dataclass`、使用 `InitVar`、带参 `__post_init__` 或 `@dataclass(slots=True)` 的类，When 类定义/首次使用，Then 在编译期或首次使用前得到带原因的明确错误；不静默产生无正常 `__init__` 的类。 | FR-DESC-14 |
| AC-DESC-15 | Given `EnumInteger`/`EnumIntegerString` 及相关内部类型，When 通过公开/内部路径取得类型并比较，Then 同一语义类型只有一个类对象（`is` 成立），映射/文档/测试与之一致。 | FR-DESC-15 |
| AC-DESC-16 | Given 任意描述符对象（含 `Adapter`、`Enum`、`FocusedSeq` 等）被直接调用 `parse`/`build`，When 执行，Then 得到明确的“不支持独立调用”错误（不是偶然 AttributeError 或部分可用），且 docstring/示例不展示不存在的调用；嵌入 `StructMixin` 的 Adapter 仍正常。 | FR-DESC-16 |

## 6. 总体设计

### 6.1 方案概述

```text
Python 用户面/描述符（L1–L3）             Rust 编译/执行（L5–L6）
  descriptor 对象 + ConstructorSpec   ──►  L5a 编译入口（接收数据）
        │ ExprSite / ChildSlot / ValuePolicy       │
        ▼                                           ▼
  L4 表达式前端/编译 ── 站点程序数据 ──► L5b 校验/查注册表/族 builder
                                                     │ Node + NodeMeta
                                                     ▼
                                           ExecutionPlan（Node 树/FieldPlan/PlanSummary）
                                                     ▲
                                           L6 节点（原子/复合）；运行期不读描述符
```

- **Python 域（L1–L4）**：门面/字段声明/构造器库/表达式前端各自按变化轴分工；`ConstructorSpec` 是 L3 的叶子协议，被 L4、L5 与导出/覆盖测试消费。Python 用户门面保留别名/旧导入路径；`StructMixin` 不依赖具体构造器。
- **Rust 域（L5–L6）**：L5a 接收编译输入并转换所有权；L5b 按 ID 注册表分派到族 builder，产出 Node 树/元数据/摘要；L6 只执行 Node，不识别描述符。

### 6.2 备选方案与取舍

| 方案 | 思路 | 优点 | 代价/风险 | 结论 |
|------|------|------|-----------|------|
| A 类名字符串分派 + 通用 `getattr` 收集 | 编译器按 `type(desc).__name__` 分支；表达式收集器递归所有属性、合并扁平参数 | 初期实现快 | 重命名/新增参数静默漂移；同名参数冲突；新增构造器跨多处修改 | 不采用 |
| B 全 Rust 描述符/全数据驱动 codegen | 所有构造器都是 Rust 类型/声明生成 | 类型强、一致性好 | 失去 Python 声明式体验/用户扩展；复杂参数/回调生成困难；维护成本高 | 不作为基线；可作未来可选优化 |
| C Python spec + Rust 注册表 builder（选定） | 每个构造器一条 `ConstructorSpec`；Rust 侧 builder 按 ID 注册 | 保留 Python 表达力；单一 ID 分派；可增量迁移 | 需注册表/覆盖测试/生成或校验设施；builder 仍需手写 | **采用（设计基线）** |
| D 仅按 Python 类名映射表 | 维护 `类名 -> builder` 表 | 比 if 链集中 | 类名仍是身份，重命名/别名/子类风险；不能表达站点/子槽位元数据 | 不采用 |
| E 单一 op 表 vs 双表 | 一份表 + 生成/校验 vs Python/Rust 各手写一份 | 单源防漂移 | 需要生成步骤或启动校验；一次性成本 | **采用单一表**（生成或校验实现方式可后定） |

### 6.3 组件与数据流

| 组件（层） | 职责 | 输入/输出 |
|------------|------|-----------|
| 描述符门面/构造器库（L3） | 构造器参数校验/描述符对象；声明 `ConstructorSpec`；导出分组 | 用户参数/字段引用 → 描述符对象 + spec 元数据 |
| 表达式前端与编译（L4） | 读 `ExprSiteSpec`/`ChildSlotSpec`；AST→站点程序；源码级静态检查 | 描述符参数中的 AST → 站点程序数据 |
| 编译入口（L5a） | 接收 Python 编译输入、转换所有权、调用 L5b、返回句柄 | 类/字段/描述符/程序数据 → `CompiledSchema` |
| Schema 编译（L5b） | 校验、按 `ConstructorId` 查注册表、族 builder、Node+NodeMeta、FieldPlan/PlanSummary | `SchemaSpec` → `ExecutionPlan` |
| 节点（L6） | 执行语义；不再读 spec/类名 | 计划中的 Node/元数据 → parse/build 行为 |
| Python 模块/导出（L1–L3） | 按族组织描述符定义与 `__all__`；保留兼容重导出 | 用户 import → 描述符门面/工厂 |

## 7. 详细设计

### 7.0 设计视点映射（IEEE 1016）

| 视点 | 适用性 | 本文落点 |
|------|--------|----------|
| context | 适用 | 第 1、3 章；架构 L2/L3/L4/L5b/L6 与 DEC-03/07 |
| composition | 适用 | 6.1、6.3：spec/registry/builder/node meta/op table/模块布局 |
| logical | 适用 | 7.1 `ConstructorSpec`/`ParamSpec`/`ExprSiteSpec`/`ChildSlotSpec`/`ValuePolicy`/`NodeMeta` |
| dependency | 适用 | 6.1/7.3：Python 侧叶子 spec、L3→L4→L5b、L5b→L6；禁止反向/循环 |
| information | 适用 | 7.1 元数据、值策略、`InitDefault`、`PlanSummary` |
| interface | 适用 | 7.2 注册表 lookup、builder 签名、编译输入、导出/覆盖校验 |
| structure | 适用 | 7.3/7.7 族模块、Python 模块布局、注册表/生成结构 |
| interaction | 适用 | 7.3 编译流程与注册表分派；`Module/Builder` 交互 |
| state dynamics | 不适用（由[所有权设计](ownership-and-ffi.md)与[表达式设计](expressions.md)覆盖） | 本特性在编译后不再保留可变状态；构造器/描述符不参与运行期状态机 |
| algorithm | 适用 | 7.3/7.4：ID 分派、值策略/默认值推导、校验/覆盖算法 |
| resource | 适用 | 第 10 章：编译期内存、注册表/表大小、运行期无描述符识别 |

### 7.1 数据结构与类型

```text
ConstructorSpec {
    id: ConstructorId,             // 稳定标识，如 "conditional.if_then_else"；不随 Python 类名变化
    family: Family,                // primitive / strings / arrays / streams / conditional / adapters …
    python_facade: mod + name,     // 用户门面元数据（用于导出/覆盖检查；不用于编译分派）
    params: [ParamSpec],           // 参数名、必填/可选、形态（常量/子描述符/表达式站点）
    expr_sites: [ExprSiteSpec],    // 站点 ID、参数名、期望类型
    children: [ChildSlotSpec],     // 子描述符槽位（单个/列表/路径）
    value_policy: ValuePolicy,     // 字段值来源策略
    builder: BuilderRef            // 对应族 builder（可由 id 从注册表查得）
}
```

- **`ConstructorId` 是语义身份**：编译器只接受注册过的 ID；未知 ID 是编译错误。Python 类名/模块名仅作为门面元数据用于覆盖/导出检查。
- **参数与子槽位**：`ParamSpec` 声明参数名/类型/必填/默认；`ChildSlotSpec` 声明“哪个属性、单个还是列表、列表元素如何取 subcon”（如 `subcon`、`cases[*].subcon`、`lengthfield`）。表达式收集器不再用全局 9 个槽位名列表递归 `getattr`。
- **站点**：`ExprSiteSpec` 的唯一 `SiteId` 在构造器内唯一；同一字段内两个 `Switch` 的 `key` 站点互不冲突。站点与程序一一对应。
- **值策略**：`ValuePolicy` 为编译期声明；`FieldPlan`/`InitDefault` 从它派生；具体语义见 7.4。
- **节点元数据**：builder 构造 Node 时产出 `NodeMeta`（直接站点、子节点、值策略特殊项）；Struct 计划汇总为 `PlanSummary { uses_expr, envs, static_size, … }`。运行期是否初始化表达式环境只读摘要，不再递归扫树或维护独立 `has_expressions`。
- **单一 op 表**：`ExprOp` 变体 + 元数据（稳定编码/名称、元数、栈效应、类型规则、求值实现）。求值/编译校验/Python 降级消费同一表；实现可以是构建期生成或初始化/测试双向校验。

**Python 侧声明示意（每构造器一次）**：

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

**Rust 侧注册表示意（行 = 一个 ID；不是要求手抄第二份元数据）**：

```rust
static CONSTRUCTORS: &[ConstructorEntry] = &[
    ConstructorEntry::new(ConstructorId::IfThenElse, Family::Conditional, build_if_then_else),
    ConstructorEntry::new(ConstructorId::RepeatUntil, Family::Array, build_repeat_until),
    // ...
];
```

两段只是职责示意：ID/站点/子槽位/op 清单应由同一真源生成，或在启动/覆盖测试中双向校验集合完全一致；同一事实不得出现第三份手写副本。

### 7.2 接口签名

```rust
// L5b：按稳定 ID 分派；禁止按 Python 类名/属性探测
fn lookup(id: ConstructorId) -> Option<&'static ConstructorEntry>;
fn build_node(cx: &mut Compiler, id: ConstructorId, desc: &DescriptorInput)
    -> Result<(Node, NodeMeta), CompileError>;

// 编译入口（L5a）把 Python 输入转换后交给 L5b；不把描述符对象带入运行期
fn compile_schema(schema: SchemaInput) -> Result<ExecutionPlan, CompileError>;
```

- **编译输入**：字段声明（名字、模式、默认）、描述符/spec 标识、按站点组织的表达式程序数据、子槽位结构、bitwise 等上下文。L5a 负责把这些 Python 对象/数据转换为 owned 编译输入；L5b 只消费编译数据。
- **builder 契约**：builder 按 spec 声明的参数/子槽位读取输入；验证缺失/类型/非法组合；返回 `Node + NodeMeta` 或带字段/站点的编译错误；不得直接改计划之外的全局状态，不得调用用户代码，不得按类名字符串分派。
- **导出/覆盖校验接口**：`all_public_constructors()`/注册表枚举/`__all__` 覆盖测试；运行时不需要这些接口，属于开发/测试/初始化期设施。
- **节点/计划摘要**：`NodeMeta { expr_sites, children_expr_requirements, value_policy_meta, … }`；`PlanSummary` 由 L5b 汇总并缓存到计划。具体字段名可调整，语义约束是“派生而非镜像”。

### 7.3 流程与时序

**编译流程（L1→L2a→L3/L4→L5a→L5b→L6 节点类型）**

1. 用户类体产生 `FieldSpec`（名字、模式、默认、描述符/表达式参数）。
2. L3 描述符暴露 `ConstructorSpec` 与参数/站点/子槽位/值策略；L4 按站点把表达式 AST 降级为站点程序数据并做静态检查（见[表达式设计](expressions.md)）。
3. L5a 把 Python 输入转换为 owned 的 `SchemaInput`（描述符标识、参数、站点程序数据、子槽位/模式），调用 L5b。
4. L5b 校验字段/模式/站点完整性；按 `ConstructorId` 查注册表；取对应族 builder；builder 读 spec 声明的参数/子槽位，构造 `(Node, NodeMeta)`；L5b 生成 `FieldPlan`/`InitDefault`/`PlanSummary` 并返回 `ExecutionPlan`。
5. L5a 包装句柄/绑定类并返回；L2a 用计划导出的默认值配置 `@dataclass` 字段。运行期不再识别描述符。
6. 声明协议校验（DEC-14）：在类定义/首次使用前校验 `@dataclass`、`InitVar`、带参 `__post_init__`、不支持的 `slots=True` 等；违反协议必须给出带原因的编译错误，不得发布半成品计划，也不得让无正常 `__init__` 的类静默可用。
7. 类型前向引用按 DEC-11 处理：在决策前不得把 lazy/延迟编译当作规范义务；若支持，须先定义用户可表达的惰性语法、编译/解析规则与单管线 AC。无论决策如何，计划失败不得发布半成品。

**Python 侧模块与依赖时序（目标布局）**

```text
python/neoconstruct/
  _mixin.py               StructMixin/BitStructMixin、field/rfield/wfield、表达式 AST（不含具体构造器）
  constructors/
    __init__.py           由注册表/清单驱动的公开重导出（含兼容别名）
    _spec.py              ConstructorSpec/ParamSpec/ExprSiteSpec/ChildSlotSpec/ValuePolicy（叶子协议）
    primitives.py strings.py arrays.py streams.py conditional.py adapters.py ...
  _adapters.py            用户 Adapter 运行时与 AdapterDescriptor 兼容导出
  _conditional.py         兼容重导出层（迁移期）
  _descriptors.py         兼容重导出层（保留旧 import 路径）
```

- `_spec.py` 等叶子协议不导入任何构造器；各族模块只依赖叶子协议；`StructMixin`/表达式模块不 import 具体构造器；`__init__.py` 汇总导出；旧路径由重导出层保留。这样避免 `_descriptors`↔`_conditional` 式的模块环。

**Rust 侧编译器目标布局**

```text
src/compile/
  mod.rs             入口：SchemaInput 校验、字段循环、PlanSummary、错误上下文
  primitive.rs       FormatField / Bytes / GreedyBytes / BytesInteger / VarInt / ZigZag …
  string.rs          CString / PaddedString / PascalString / NullTerminated / NullStripped …
  array.rs           Array / GreedyRange / PrefixedArray / RepeatUntil / Index / Element …
  stream.rs          Seek / Pointer / Prefixed / RawCopy / Aligned …
  conditional.rs     IfThenElse / Switch / Select / FocusedSeq / StopIf …
  adapter.rs         Const / Default / Rebuild / Computed / Check / Enum / FlagsEnum / Mapping /
                     OneOf / NoneOf / Union / Sequence / Checksum / NamedTuple / Process* / Hex* …
```

族名/分组可按内聚性调整；入口不含全构造器类名/ID 单一大分派；每个族通过注册表 builder 被调用；builder 只读自己 spec 参数/子槽位。

### 7.4 值策略与默认值（算法视点）

| `ValuePolicy` | build 值解析（概要） | `InitDefault` 推导（概要） |
|---------------|----------------------|-----------------------------|
| `Instance` | 从实例属性取值；缺失/`None` → 缺值错误（`BuildValueMissing`，在值使用点报错） | 子构造树含表达式消费者 (`expr_derived`) → `Optional`；否则 `Required` |
| `Const` | 实例值 `None`/缺省时补编译期常量；节点负责相等校验/编码 | 常量是不可变标量（int/bytes/str/bool/float）→ `Value(v)`；可变对象 → `Optional` |
| `Default` | 实例值 `None`/缺省时求值表达式；否则使用显式值 | 程序可常量折叠为单 `Const(c)` → `Value(c)`；否则 `Optional` |
| `Rebuild` | 忽略实例值，用表达式求值写入有效值 | 同上（单 `Const` → `Value(c)`；否则 `Optional`） |
| `Computed` | 求值表达式作为有效值；build 的节点本身不写/不校验 | 同上 |
| `Tell` | 值来自当前流位置；build 节点 no-op | `Optional` |
| `Void` | 哑值 `None`（Padding/Pass 节点写 pattern/空） | `Optional` |
| `Control` | 透传实例/解析值，缺省 `None`；Peek/Seek/Checksum/Probe/Check/Terminated/Element/StopIf 等节点自理 | `Optional` |
| `Conditional` | 条件根（IfThenElse/Switch/Select）的 `None`/缺省透传，分支自治；实值分支收到 `None` 由分支节点自然报错 | `Optional` |
| `Index` | 值来自 `ctx.index()`（循环构建状态） | `Optional` |

- `InitDefault` 三态：`Required`（必填 positional）、`Optional`（可省 `kw_only=True` + 默认 `None`）、`Value(v)`（`kw_only=True` + 默认值 `v`）；用户显式 `default=` 优先于计划推导。
- 有效值（补值/计算后的值）必须回写 owned 槽位，使后续表达式消费者读到节点实际使用的值；节点保留自己的校验/编码语义（如 Const 校验、Rebuild/Computed 行为）。
- 不得用带通配分支的 `classify` 作为最终语义；若 builder 需要特例，必须明确在 `ValuePolicy`/spec 或 builder 返回的元数据中。
- **常量参数不是 `ExprSite`**：整数常量（如 `Bytes(2)`/`Array(2, X)`）是静态参数，不产生表达式站点/程序、不置 `expr_derived`、不改变字段的 `InitDefault`/Required 语义；只有字段引用/表达式 AST 才令子构造树“含表达式消费者”，才可把 `Instance` 的默认值降为 `Optional`（DEC-13）。

### 7.5 边界条件
- **注册表**：重复 `ConstructorId`、未知 ID、spec 与门面集合不匹配、同一描述符多条 spec → 启动/测试失败；旧导出别名不产生第二条 spec（别名属于门面元数据）。
- **参数/站点**：缺参、类型不符、未知参数、站点缺失/多出/重复、错误期望类型、缺少/多余子槽位 → 编译错误（带字段/构造器/站点）；同一字段多个同名站点必须各自绑定。
- **常量参数/站点边界**：整型字面量参数不得生成站点或 `ExprProgram`；`Bytes(2)` 字段必须保持静态路径与 Required 默认，不因常量被设为 `kw_only/default=None`，整 Struct 也不因这类常量进入表达式路径（DEC-13）。
- **声明协议**：缺少 `@dataclass`、`InitVar`、带参 `__post_init__`、不支持的 `slots=True` → 编译期或首次使用前的带原因错误；不得静默编译出无正常 `__init__` 的类（DEC-14）。
- **op 表**：未知/重复/编码不一致/缺失求值实现/栈效应或元数不符 → 编译或初始化/测试失败；Python 侧不得自行发明编码。
- **节点元数据**：新增 Node 变体没有被 builder/注册表覆盖、缺少 `NodeMeta`、`PlanSummary` 与实际需求不一致 → 覆盖测试失败；语义性 `match` 不得有默认分支。
- **Python 模块/导入**：循环导入、`__all__` 与门面不一致、旧路径失效、`StructMixin` 间接 import 具体构造器 → 导入/覆盖测试失败。
- **类型前向引用**：是否支持/语法由 DEC-11 决定；决策前不得把 lazy/延迟解析当规范义务或公开能力；不支持时删除相关机制并修正文档，支持时先定义语法与单管线 AC。
- **内部类型 identity**：`EnumInteger*` 等内部辅助类型只能有一处定义/一个类对象；不得出现同名双定义导致 `is`/映射不一致。
- **描述符独立调用**：描述符对象无独立 `parse`/`build`；docstring/示例不得展示不存在的调用；`Adapter` 只在 Struct 嵌入路径生效（DEC-12）。
- **错误映射**：新增 `ConstructError` 变体没有 Python 异常类映射/节点元数据映射 → 覆盖测试失败。

### 7.6 不变量

| 编号 | 不变量 | 执行点/验证 |
|------|--------|-------------|
| INV-DESC-01 | 每个构造器的事实只声明一次；ID/参数/站点/子槽位/值策略由 `ConstructorSpec` 单源产生，其他模块读取或生成。 | 注册表覆盖测试；代码审查 |
| INV-DESC-02 | 编译分派按 `ConstructorId`；运行期不按 Python 类名/属性查找；未知 ID 是编译错误。 | 类名重命名测试；分派实现审查 |
| INV-DESC-03 | 每个表达式站点唯一且恰好一个程序；子槽位显式声明；不存在全局属性名猜测。 | 站点/子槽位测试；负例 |
| INV-DESC-04 | 值策略/默认值/节点元数据由 spec/builder 派生，不是独立手写清单；语义性 `match` 穷尽，无通配兜底。 | 覆盖测试；穷尽检查 |
| INV-DESC-05 | opcode 名称/编码/语义来自单一表；Python 与 Rust 一致；无第二份手写表。 | op 表一致性测试；代码检查 |
| INV-DESC-06 | 公开描述符/导出/错误映射与 spec/注册表/节点元数据双向覆盖；旧导入路径保留。 | 覆盖/导入测试；CI |
| INV-DESC-07 | 计划发布后不重新编译、不发布半成品；类型前向引用支持与否按 DEC-11（开放），决策前不把 lazy/延迟当义务。 | 失败不发布/Pipeline 测试；DEC-11 记录 |
| INV-DESC-08 | 常量整数参数不是 `ExprSite`：不生成程序、不置 `expr_derived`、不改变默认值/必填性/表达式路径。 | 常量/字段引用矩阵；`Bytes(2)` 测试 |
| INV-DESC-09 | 声明协议（`@dataclass`/`InitVar`/`__post_init__`/slots）在编译或首次使用前被校验；不静默产生不可用类。 | 负例测试；声明检查 |
| INV-DESC-10 | 同一内部辅助类型只有一个定义/类 identity；不出现同名双类型。 | `is` 断言；导入路径测试 |
| INV-DESC-11 | 描述符对象不提供独立 `parse`/`build`；唯一执行入口是 StructMixin，Adapter 仅嵌入调用。 | 独立调用错误测试；docstring/示例审查 |

### 7.7 扩展检查清单（规范性）

**新增描述符/构造器**

1. 在构造器清单/注册表加一条 `ConstructorSpec`：稳定 ID、族、参数（必填/可选/默认）、表达式站点（`SiteId` + 期望类型）、子槽位、值策略、门面导出名。
2. 定义用户可见门面/工厂（参数使用 spec 声明；从导出入口暴露）；若需要宏，只在 Python 层组合，不产生隐藏节点。
3. 在对应族 builder 中实现：只读 spec 参数/子槽位；校验缺参/类型/非法组合，错误带字段/站点；构造 Node 并返回 `NodeMeta`。
4. 在 `Node` 加变体并实现 `Construct`（parse/build/sizeof）；只通过 Stream/Context/Path；不持有用户类；用户回调只经 `call_user`；持有 Python 引用时遵循[所有权设计](ownership-and-ffi.md)；builder 登记节点元数据，由统一汇总生成 `PlanSummary`（不手写 `has_expressions`）。
5. 表达式：只为字段引用/表达式 AST 声明 `ExprSite`；常量整数参数不建站点、不生成程序；每个站点写清类型与消费方式，从站点拿程序，不按参数名查找。
6. 测试与文档：注册表/导出/默认值（`InitDefault`）与值策略测试；parse/build 往返 + parity + 固定字节；每个站点的正常/同层前向/WO/缺槽/错误类型；常量 `Bytes(2)` 与字段引用 `Bytes(count)` 的默认值/路径矩阵；若回调覆盖 `ExplicitError`/`CancelParsing`（含子类、BaseException、cause）；若持有引用/缓存补 GC 生命周期；性能敏感路径跑基准；更新[API 参考](../api/README.md)及必要的[限制](../limitations.md)/[技能说明](../../skills/neoconstruct-usage/SKILL.md)。
7. 确认不需要修改 op 表（除非新增 op）、全局 `has_expressions`/`ValueKind`/`_EXPR_SLOT_NAMES`/类名字符串分派（目标中这些镜像不存在）；如必须改，按架构决策处理而不是私自加一条。
8. 声明/文档：验证 `@dataclass`/`InitVar`/`__post_init__`/slots 的协议检查；docstring/示例不得展示描述符独立 `parse`/`build`；内部辅助类型不重复定义。

**新增表达式 op**

1. 在唯一 op 表加定义：稳定编码/名称、元数、栈效应、类型规则、溢出/错误语义与求值实现。
2. 若由 Python AST 生成：从同一表取得名称/编码并生成降级逻辑；不得另写第二份手写字符串表；若是 codegen，提交生成物/生成命令/测试。
3. 编译器做栈深/类型校验；明确错误阶段（编译期 vs 运行期）。
4. 测试：正常值、边界/溢出/除零/类型错、`max_stack`；若改变 Python 侧公开语义，更新 API 参考；兼容性按[验收标准](../acceptance-criteria.md)。

**新增节点（无新门面时）**

- 加节点变体 + `Construct` 实现 + 构造器元数据（`NodeMeta`/值策略）；有子节点/表达式站点时登记到统一遍历/汇总；运行期/编译期穷尽检查必须通过。
- 不在 `Node::has_expressions` 这类手写汇总中加分支（目标已删除）；迁移期若它仍存在，新增分支只是临时债务，必须伴随覆盖测试和删除计划。

**新增错误类别**

- `ConstructError` 加变体 → 在 `_errors.py` 定义公开 Python 异常类 → 在唯一错误映射补类 → 用户回调边界按语义使用（不要直接 `map_err` 成 Generic）→ 测试异常类/path/cause 保留 → 更新 API 参考。

## 8. 错误处理与诊断

| 条件 | 检测阶段 | 错误类别/表现 | 必须包含的诊断信息 |
|------|----------|----------------|--------------------|
| 未知/重复 `ConstructorId`，spec 与导出不匹配 | 初始化/测试/编译 | 初始化失败或编译错误；重复 ID 不允许 | ID、描述符/门面名称 |
| 缺参/类型不符/未知参数/未知子槽位 | L5b 编译 | `CompilationError`（带字段/站点） | 字段、构造器、参数/槽位 |
| 站点缺失/多出/重复、期望类型不符 | L4/L5b 编译 | `CompilationError` | 字段、构造器、`SiteId` |
| 未知 op/重复编码/栈深或类型不符 | L5b 编译 | `CompilationError` | 站点、op/程序位置 |
| 节点缺少元数据/未登记；错误变体缺映射 | 覆盖测试/编译期 | 测试失败/编译错误（不静默） | 节点/错误变体、缺失项 |
| 类型前向引用（若 DEC-11 支持） | 编译/解析 | 仅在 DEC-11 决定支持并定义语法后确定；当前不作为能力承诺 | 类型/字段/引用点 |
| 声明协议违反（缺 `@dataclass`/`InitVar`/带参 post-init/slots） | 编译期或首次使用前 | 带原因的编译错误；不静默产生可用类 | 类名、声明位置、原因 |
| 常量参数被误建为站点/改变默认值 | 编译/计划检查 | 编译错误/测试失败；`Bytes(2)` 必须为静态路径 | 字段、参数、`ExprSite` |
| 内部辅助类型重复定义（`EnumInteger*`） | 导入/测试 | 覆盖/身份测试失败 | 类型名、模块、两个身份 |
| 用户代码错误（仅经由构造器回调） | 运行期 L7 | 按[所有权设计](ownership-and-ffi.md)统一分类 | `CallSite`、path、原因链 |

- 错误信息必须可定位到字段/构造器/站点；不要求错误文案逐字稳定，但错误类别与 path/站点字段是契约。
- 所有编译期校验失败不得发布半成品计划；错误不得通过 panic/未初始化数据表达。
- 错误类别与 Python 异常类的映射是唯一表，新增变体必须补映射/测试；具体异常层次以[API 参考](../api/README.md)为准。

## 9. 兼容性、迁移与配置
- **兼容性**：公开 Python API、构造器名字/别名、`__all__`、旧模块导入路径（如 `_descriptors`、`_conditional` 对外可见的名字）与错误类别必须保持；`ConstructorSpec`/伪代码不是稳定第三方 ABI。保留旧路径为兼容重导出层，用户无需修改 import。DEC-13 的常量参数语义、DEC-14 的声明校验、DEC-12 的独立调用不支持属于有意变更，必须在 API/限制文档与唯一 parity 分歧登记中说明并评审；不得静默改变。
- **迁移/弃用**：先盘点并建立防漂移覆盖测试（不改行为），再并行引入 `ConstructorSpec`/注册表，按族迁移；每族迁完删除对应旧分支，禁止长期双源。表达式元数据接入与元数据派生按[表达式设计](expressions.md)协同。迁移的当前状态/步骤见附录 A。
- **配置**：描述符/编译器没有用户可配置开关；构造器可用性或行为由代码/API 版本决定。开发期迁移开关如存在，应在发布前移除，不得长期作为运行时配置。

## 10. 性能与资源
- 描述符识别、站点收集、opcode 解析只发生在编译期；运行期节点/VM 不得读 Python 描述符/类名、反射元数据或遍历属性。注册表 lookup 为常数级/由生成表在编译期消解。
- 元数据在构造时产生一次、`PlanSummary` 缓存于计划；运行期只读摘要，不递归扫描节点树（避免额外分支/遍历）。
- 注册表/op 表/生成代码应保持合理大小（不会因生成导致编译时间/二进制不可接受增长）；生成式实现必须可复现并提交/校验。
- 编译期校验/覆盖/测试设施只属于开发/初始化阶段，不进入热路径。
- 常量整数参数不得触发表达式路径/额外槽位初始化或改变字段默认值（DEC-13）；这既防止热路径退化，也避免 `Bytes(2)` 这类声明被误判为表达式派生。元数据/注册表/op 表只做编译期工作。
- 性能门槛/测量口径见[性能](../performance.md)、[基准套件](../../bench/README.md)。

## 11. 安全与可靠性
- **信任边界**：描述符/构造器是仓库内可信代码（非第三方 ABI）；用户输入/回调仍按[所有权设计](ownership-and-ffi.md)与表达式错误处理。生成/注册表初始化不得执行任意用户代码。
- **失败安全**：注册表/spec 不一致、重复 ID、op 未登记、节点缺元数据必须失败（初始化/编译/覆盖测试），不得让未定义状态进入运行期；任何编译失败都不发布半计划；类型前向引用按 DEC-11 决策处理。
- **避免猜测**：禁止以 `getattr` 探测、异常消息子串、简单类名或通配 `match` 决定语义；所有语义入口由显式元数据/ID/枚举穷尽覆盖。
- **导入稳定性**：叶子协议层不导入具体构造器；兼容重导出不声明业务规则；加载顺序不决定语义；导入失败 fail-fast 且诊断清楚。
- **变更安全**：迁移期新旧路径必须等价测试；公共导出/错误映射改动必须经过 API/验收评审；删旧分支前确认无调用。

## 12. 测试与验收

测试策略/计划/设计/用例/结果见[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)（ISO/IEC/IEEE 29119-3 文档集的唯一事实源）；本节定义验证类别与追溯。以下验证类别必须进入 CI 或固定 nightly 自动门禁（DEC-17）；没有门禁的验证不算已满足（当前缺口见附录 A）。

| 测试类别 | 覆盖内容 | 对应 AC |
|----------|----------|---------|
| 注册表/覆盖 | spec 双向覆盖、重复/未知 ID、公开导出/旧路径、op 名称/编码一致性、节点/错误映射覆盖 | AC-DESC-01/07/09/10 |
| 编译/分派 | 按 ID 分派、类重命名/别名、未知 ID、按族 builder、入口无类名大分派 | AC-DESC-02/08 |
| 元数据/站点 | `ExprSite` 唯一性/同名字段、子槽位增删、值策略/InitDefault、NodeMeta/PlanSummary | AC-DESC-03/04/05/06 |
| 常量参数/站点边界 | `Bytes(2)`/`Array(2,X)` 不建站点/不改变默认值；`Bytes(count)` 才建站点；默认值/路径矩阵 | AC-DESC-13 |
| 声明协议/内部类型/独立调用 | 缺 `@dataclass`、`InitVar`、带参 `__post_init__`、`slots=True`；`EnumInteger*` 单一 identity；描述符独立 `parse`/`build` 被明确拒绝且 docstring 一致 | AC-DESC-14/15/16 |
| 扩展干跑 | 按检查清单新增最小构造器/op/节点/错误，不改全局镜像；覆盖测试自动发现遗漏 | AC-DESC-11 |
| 导入/兼容 | 旧 `_descriptors`/`_conditional` 路径、`__all__`、导入顺序/无环、`StructMixin` 不依赖具体构造器 | AC-DESC-09 |
| 类型前向引用（开放） | DEC-11 决策、用户可表达语法（若支持）、无 monkeypatch 证明；不支持则机制/测试删除 | AC-DESC-12 |
| 性能/回归 | 运行期无描述符识别/元数据递归扫描；编译期成本可接受；现有 parity/system 不回归 | NFR-DESC-02；性能文档 |

**需求→设计→验证追溯矩阵**

| 需求 | 验收标准 | 设计落点 | 验证类别/来源 |
|------|----------|----------|----------------|
| FR-DESC-01 | AC-DESC-01/10 | 7.1–7.3、7.6 | 注册表覆盖/审查 |
| FR-DESC-02 | AC-DESC-02/08 | 7.1–7.3 | 分派/重命名测试 |
| FR-DESC-03 | AC-DESC-03/04 | 7.1–7.3、7.7 | spec/子槽位/收集器测试 |
| FR-DESC-04 | AC-DESC-03 | 7.1–7.3 | 站点完整性测试 |
| FR-DESC-05 | AC-DESC-05 | 7.1、7.4 | 值策略/默认值矩阵 |
| FR-DESC-06 | AC-DESC-06/10 | 7.1–7.3、7.6 | 元数据覆盖/穷尽检查 |
| FR-DESC-07 | AC-DESC-07 | 7.1、7.3、7.7 | op 表一致性测试 |
| FR-DESC-08 | AC-DESC-08 | 7.3、7.7 | 代码检查/族测试 |
| FR-DESC-09 | AC-DESC-02/09 | 7.3 | 导入顺序/旧路径测试 |
| FR-DESC-10 | AC-DESC-01/06/09/10 | 7.3–7.7 | 覆盖测试/CI |
| FR-DESC-11 | AC-DESC-11 | 7.7 | 扩展干跑/评审 |
| FR-DESC-12 | AC-DESC-12 | 7.3、13 | DEC-11 决策/可达性测试/文档审查 |
| FR-DESC-13 | AC-DESC-13 | 7.4、7.5、10 | 常量/字段引用默认值矩阵 |
| FR-DESC-14 | AC-DESC-14 | 7.3、7.5、8 | 声明协议负例测试 |
| FR-DESC-15 | AC-DESC-15 | 7.1、7.5、8 | 类型 identity/导入一致性测试 |
| FR-DESC-16 | AC-DESC-16 | 7.7、8、9 | 独立调用错误/docstring 审查 |
| NFR-DESC-01..05 | AC-DESC 对应项 | 第 8、10、11 章 | 测试/基准/API 契约 |

## 13. 风险与未决问题

| 编号 | 风险/未决问题 | 影响 | 处置/需谁决策 | 触发条件 |
|------|----------------|------|----------------|----------|
| R-DESC-01 | 迁移期新旧路径并存造成双源漂移 | 行为差异/静默错误 | 按族迁移，迁完即删旧分支；一致性与等价测试；禁止长期双改 | 迁移期间 |
| R-DESC-02 | 生成式注册表/op 表 vs 手工表 + 校验的取舍未定 | 维护成本/构建复杂度 | 先满足单源声明 + 双向校验；生成作为可选优化，由架构/构建评审决定 | 新增条目成本显著时 |
| R-DESC-03 | spec 与 builder 对参数名/子槽位的重复声明 | 可能再次漂移 | builder 通过 spec 参数视图读取并校验；覆盖测试；逐步消除重复 | 实现时 |
| R-DESC-04 | 第三方描述符 ABI 不开放，外部扩展诉求 | 生态扩展受限 | 非目标；第三方扩展通过 `Adapter`/用户回调；未来另行设计 | 外部需求提出时 |
| R-DESC-05 | 元数据/op 表/生成设施复杂度高 | 交付/维护成本 | 分阶段落地；先覆盖测试/单源声明，后生成；有专门评审 | 迁移计划 |
| R-DESC-06 | 公共导出/错误映射的兼容性变化 | 用户代码破坏 | API/验收流程、旧路径重导出、回归/导入测试 | 发布前评审 |
| R-DESC-07 | 类型前向引用是开放决策；现有 lazy 死代码/测试与生产入口不匹配，容易被当承诺 | 误导/维护负担 | 按 DEC-11 先决策；不支持则删机制/测试，支持则先定义语法与单管线 AC | DEC-11 决策 |
| R-DESC-08 | 常量参数从表达式路径改为静态路径会改变 `Bytes(2)` 的默认值/热路径；与旧行为/上游差异 | 兼容性/默认值 | DEC-13；默认值/路径矩阵；API/限制文档与 parity 登记 | 迁移/发布 |
| R-DESC-09 | 声明协议校验（缺 `@dataclass`/InitVar/带参 post-init/slots）可能拒绝历史上“碰巧可用”的类 | 兼容性/可用性 | DEC-14；明确错误信息/迁移说明；负例测试与 API 文档评审 | 发布前 |
| R-DESC-10 | 描述符独立调用从“隐含/示例存在”改为明确不支持，可能影响外部预期 | 兼容性/文档 | DEC-12；清理 docstring/示例与错误信息；独立调用错误测试 | 文档/发布 |
| R-DESC-11 | 内部辅助类型重复（`EnumInteger*`）导致 identity/映射不一致 | 中低一致性/维护 | FR-DESC-15 单源化；identity 断言/导入测试；文档同步 | 相关模块重构时 |
| R-DESC-12 | 注册表/节点/op 覆盖测试和声明/常量门禁未建立 | 漂移/漏接不能自动发现 | DEC-17 + 覆盖测试进 CI；先建清单/基线再迁移 | 阶段 1/每个发布 |

## 14. 参考与修订记录

### 14.1 参考文档
- 架构与相邻特性：[架构说明书](../architecture.md)、[表达式设计](expressions.md)、[所有权设计](ownership-and-ffi.md)。
- 公开契约/验证：[API 参考](../api/README.md)（尤其 `descriptors.md`/`macros.md`）、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md)、[性能](../performance.md)、[基准套件](../../bench/README.md)、[已知限制](../limitations.md)。
- 参考标准/模型：[ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html)、[IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/)、[ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html)、[ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/)、[arc42](https://arc42.org/)、[C4 model](https://c4model.com/)、[SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf)。

### 14.2 修订记录

| 版本 | 变更说明 | 作者/评审 |
|------|----------|-----------|
| 2.1 | 回灌独立审视：类型前向引用开放条款、常量参数边界、声明协议校验、内部类型 identity、独立调用语义、CI 覆盖/证据 | 架构维护者 |
| 2.0 | 按特性设计说明书模板重写；FR/NFR/AC、IEEE 1016 视点映射、标准与追溯、规范正文/附录 A 分离 | 架构维护者 |
| 1.0 | 初版（描述符模型与可扩展性设计、当前差距与迁移） | 架构维护者 |

## 附录 A（非规范）：现状差距与迁移

> 本附录不属于规范性要求；记录当前实现、差距、迁移步骤与验证/测量。实现变化时同步本附录。

### A.1 已落地基线
- `Node::has_expressions` 已去掉通配并覆盖 `Bytes(Expr)`/`Computed` 等变体（仍为手写汇总）；`Sequence`/`Union`/`FocusedSeq` 已能读取外层字段。
- `_descriptors` ↔ `_conditional` 的循环导入已通过移动 `Renamed` 解除；`__post_init__`/Adapter 的错误分类已有参考实现；owned 表达式槽位已落地（详见[所有权设计](ownership-and-ffi.md)附录 A）。
- 目前没有 `ConstructorSpec`/`ConstructorId` 注册表、`ExprSite` 显式站点、按族拆分后的 `compile/` 与 Python `constructors/` 模块；没有常量参数/声明协议/内部类型单一 identity 的校正，也没有描述符独立调用语义的清理。

### A.2 与规范正文的差距

| 差距 | 当前实现（已核实） | 目标 |
|------|--------------------|------|
| 无单一注册表 | 描述符按 Python 简单类名字符串分派（4 个 Rust pyclass 走 `extract`，其余走类名）；`hasattr("_construct_compiled")`/`_decode/_encode` 做 duck typing；无关同名类可被劫持，描述符子类反被拒；`_descriptors`/`_conditional`/`_mixin` 分散定义（`src/compile.rs`、`src/nodes/struct_node.rs`、`_mixin.py` 等） | `ConstructorId`/`ConstructorSpec` 注册表 + 族 builder；类名仅作元数据；描述符按族拆分、旧路径重导出 |
| 编译分派集中且庞大 | `src/compile.rs` 是大型单文件，入口与全部族 builder 混居；`build_node_from_descriptor` 含全部族分支（结构测量见 A.4） | 按族拆分，入口只做校验/调度/汇总 |
| 表达式收集靠协议猜测 | `_expr_params` 属性 + `_EXPR_SLOT_NAMES` 递归 `getattr`；扁平 `{param: ops}` 合并、同名冲突报错；Rust 侧 `Enum/FlagsEnum/Mapping/OneOf/NoneOf/NamedTuple` 的 inner 编译传 `&[]`，Python 已收集的表达式被丢弃并误报“未提供表达式程序”；Python/Rust 各一份 opcode 名称表（`_mixin.py`、`src/compile.rs` 的 `parse_expr_ops_from_py`） | `ExprSiteSpec`/`ChildSlotSpec` 显式声明；站点唯一；包装器按 spec 透传；单一 op 表/生成校验 |
| 节点元数据镜像 | `Node::has_expressions` 为手写全变体 `match` + 节点级方法；`ValueKind::classify` 用 `_ =>` 兜底；`compile_schema` 按 `expr_programs` 与树扫描合成 `has_expressions`；`try_eval_simple_cmp` 复制 VM 语义；`InitDefault` 0/1/2 魔数（`src/nodes/mod.rs`、`src/nodes/struct_node.rs`、`src/compile.rs`；结构测量见 A.4） | builder 产出 `NodeMeta`；`PlanSummary`/`ValuePolicy` 从 spec 派生；语义性 `_` 分支/镜像消失 |
| 新构造器成本高 | 从现有构造器反推，新增带表达式构造器需跨多个文件、多处同步点（Python 描述符/导出、表达式收集、编译分派与程序读取、节点与 `has_expressions`、可能的 `ValueKind` 分支、测试/文档；测量见 A.4） | 按 7.7 清单只改“声明 + 族 builder + 节点 + 门面 + 测试”；不改全局镜像 |
| 覆盖测试缺失 | 现有测试主要是行为/parity；没有“描述符 ↔ 注册表 ↔ 节点 ↔ op”双向覆盖测试，也没有按公开构造器枚举的冒烟测试 | 先建立这些覆盖；新增项漏登记即失败 |
| 模块导入的隐性依赖 | `_descriptors` ↔ `_conditional` 循环已解；但描述符类仍分散在多个模块，加载顺序与 `__all__` 需要人工保持同步 | 注册/导出从清单派生或校验；模块只做门面分组，不再决定协议 |
| 类型前向引用/lazy | `compile_schema` 生产路径不产生 `UnresolvedReference`；公开语法无前向引用入口；lazy 桩/`_retry_compile` 只用 `_cached_descriptors` 重跑且测试靠 monkeypatch；`__init__.py` 多处 `try/except ImportError` 不构成真实降级，扩展缺失在深栈以 `ConstructError` 失败 | DEC-11 先决策；不支持则删机制/测试并修文档，支持则先定义语法与单管线 AC；扩展按 DEC-08 fail-fast |
| 常量参数副作用 | `Bytes(2)` 等整型常量被编为 `Const` 程序：字段被 `expr_derived` 视为表达式派生，`dataclasses.fields` 显示 `kw_only=True, default=None`，`P(n=1).build()` 报缺值，整 Struct 走表达式路径（A.5 AR-16；A.4 测量） | FR-DESC-13/DEC-13：常量参数为静态路径，不是 `ExprSite`，不改变默认值/表达式路径 |
| 声明协议缺口 | 缺 `@dataclass` 仍可静默编译/parse/build；`InitVar` + 带参 `__post_init__` 只在 parse 时 TypeError；无编译期校验 | FR-DESC-14/DEC-14：编译或首次使用前校验并明确拒绝；parse 只调用无参 `__post_init__` |
| 内部类型重复 | `EnumInteger`/`EnumIntegerString` 在 `_internals.py` 与 `_descriptors.py` 各定义/使用一套，类对象 identity 不一致；文档/映射可能漂移 | FR-DESC-15：单一类型定义/identity；映射与文档一致 |
| 独立执行语义 | 描述符/Adapter 无完整独立 `parse`/`build` 上下文；历史 docstring/示例给出不存在的 `d.parse()`；API 文档限制独立调用；嵌入 Struct 才可用 | FR-DESC-16/DEC-12：本基线明确不支持独立调用，清理 docstring/示例/错误信息，统一到 StructMixin + 嵌入 Adapter |

### A.3 迁移步骤与出口标准

1. **盘点与防漂移先行（不改行为）**：把当前隐式的描述符 → builder → Node 关系整理成机读清单（可先放测试辅助）；建立注册表双向覆盖测试、`__all__` 覆盖测试、op 名称一致性测试。此时旧分派仍是执行路径；清单只让“新增/漏接”可测。
2. **并行引入 ConstructorId/ConstructorSpec**：新增协议字段与注册表；`compile_schema` 先尝试按 spec/ID 找新 builder，未迁移族回落旧类名 `match`；每族只迁一次，迁移后用等价性测试确认，再删除该族旧分支。禁止长期双源。
3. **表达式元数据接入**：把 `_expr_params`/`_EXPR_SLOT_NAMES` 的收集改用 spec 的 `ExprSite`/`ChildSlot`；测试全绿后删除旧的递归猜测代码；与[表达式设计](expressions.md)的 `ExprEnv` 迁移协同（站点优先、作用域其次）。
4. **派生元数据取代镜像**：builder 产出/登记 `NodeMeta`；`PlanSummary` 取代 `has_expressions` 汇总与 `compile_schema` 双路合成；`ValuePolicy` 取代 `ValueKind::classify` 通配；删除旧查询前先加覆盖测试。
5. **拆分 `compile.rs` 与 Python 描述符模块**：先搬族（纯移动 + 重导出），再引入注册表 builder 引用；把 `_descriptors.py` 定义按族搬到 `constructors/`，旧路径保留兼容重导出；保持公共 API 与编译错误字段/站点信息不变。
6. **单一 op 表/可选 codegen**：在表达式 op 扩充前完成，否则每加一个 op 都会新增两套手抄表。
7. **类型前向引用、单管线与 fail-fast 导入**：按 DEC-11 先决策（不支持则删除 lazy 桩/测试并修文档，支持则先定义语法与单管线 AC）；扩展/异常类初始化失败在导入时明确报错（与[所有权设计](ownership-and-ffi.md)协同）。
8. **常量参数、声明协议、内部类型与独立调用**：按 DEC-13 将常量整型参数改为静态路径（不建站点、不改默认值）；按 DEC-14 加 `@dataclass`/`InitVar`/`__post_init__`/slots 校验；按 FR-DESC-15 单源化 `EnumInteger*` 等内部类型；按 DEC-12 明确不支持独立调用并清理 docstring/示例。
9. **门禁与覆盖**：DEC-17 的注册表/站点/声明/默认值/独立调用覆盖测试与错误映射测试必须在 CI 执行；未建立门禁不算验证（见[验收标准](../acceptance-criteria.md)）。

**顺序与依赖**：第 1 步可立即做；第 2–4 步依赖[所有权设计](ownership-and-ffi.md)的阶段 A（错误边界与槽位所有权稳定）；第 5 步是纯结构重构，可与前几步并行但不要跨越未迁移族；第 6–9 步分别服务表达式、导入契约、声明/常量与治理。DEC-11/12/13/14 的决策/变更须先评审再实现；每阶段出口是覆盖测试 + 现有 parity/system 测试 + 基准无回退；测试导航见[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)。

### A.4 验证与测量记录
- 结构/行为测量（独立审视快照，不作规范常量）：描述符类 59 个（55 个 Python 类 + 4 个 Rust pyclass）；`_descriptors.py` 内 48 个 `*Descriptor` 类；`compile.rs` 约 7,896 行；`Node` 61 个变体；`Node::has_expressions` 为 61 臂全变体 match + 24 个节点级方法（加汇总共 25 个实现）；`ConstructError` 34 个变体；新增带表达式构造器的经验改动面约 7–9 个文件/十余处同步点；`src/compile.rs` 4 个 `extract` 分支 + 55 个类名字符串分支。
- 独立审视探针（失败基线）：`Bytes(2)` 字段为 `kw_only=True, default=None`；缺 `@dataclass` 仍可编译/parse/build；`InitVar` + 带参 `__post_init__` 在 parse 抛 TypeError；`_internals.EnumIntegerString` 与 `_descriptors` 使用类型 `is` 为假；`Select/Enum/FocusedSeq/Hex(...).parse` 无独立执行；类型前向引用只有在手工篡改类属性/monkeypatch 时才出现 `UnresolvedReference`；错误分类/GC/Context 证据见[架构说明书](../architecture.md) A.5/A.6。
- 当前测试/验收状态见[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)；owned 槽位微基准 `set_field_at` 约 8.5ns → 20.5ns 的记录见[所有权设计](ownership-and-ffi.md)附录 A。性能数据见[性能](../performance.md)与[基准套件](../../bench/README.md)。相关覆盖/声明/常量/门禁测试目前未建立，属差距与路线。
