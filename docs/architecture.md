# neoconstruct 架构说明书

| 项 | 内容 |
|----|------|
| 文档编号 | ARCH-NEO-001 |
| 文档状态 | 设计基线（规范性目标架构） |
| 版本 | 2.9 |
| 负责人 | 架构维护者（协作规则见[贡献指南](../CONTRIBUTING.md)） |
| 读者 | 维护者、贡献者、架构评审者、AI 编码代理 |
| 关联文档 | [表达式设计](design/expressions.md)、[所有权、GC 与 FFI 边界设计](design/ownership-and-ffi.md)、[描述符与可扩展性设计](design/descriptors-and-extensibility.md)、[公共输入类型与接口契约设计](design/interface-contract.md)、[实现证据](architecture-evidence.md)（非规范）、[API 参考](api/README.md)、[测试策略](testing.md)、[验收标准](acceptance-criteria.md) |
| 规范用语 | 必须 / 必须不 / 应当 / 不应当 / 可以；附录 B 非规范 |

> **规范性原则**：本文是 neoconstruct 的**目标架构与规范基线**。实现、测试、实现证据与后续设计必须遵循本文及本文委托的特性设计，而不是让架构说明书反向依赖或翻译实现。当前实现相对目标的符合性、差距、测量与审计证据单独见[架构与设计实现证据](architecture-evidence.md)（非规范）；证据只用于评估实现，**不能从证据反推规范**；变更目标须先经 DEC/评审。

### 修订记录

| 版本 | 说明 |
|------|------|
| 2.9 | DEC-09 修订：默认 `SelectError` 不保留候选链（仅 base message/path/类别）；同步 XC-01/XC-06、6.5、QA-05、AC-ARCH-04 |
| 2.8 | 新增 DEC-18 值契约与归一化门（L5 只接收规范值、L6 不执行隐式协议、L7 两扇门一表）；L3/L5/L6/L7 层卡、5.4 数据形态、D-14、ST-09、AC-ARCH-11；登记第四篇特性设计（接口契约） |
| 2.7 | 精简 L5a/L7 的说明：以层定义与分层理由表达入口/句柄与宿主适配职责 |
| 2.6 | 明确 L5a 引擎入口/句柄（入站端口）与 L7 宿主互操作（出站端口）的职责与变化轴 |
| 2.5 | 修复精简搬迁残留：恢复 G/C 逐条 ID、补 5.3 分层理由、清理旧层标签与旧章节引用、完善命名空间与自查记录 |
| 2.4 | 拆分目标架构与实现/审计证据：实现现状、测量与审视表迁出到 architecture-evidence.md；本文精简为规范性目标架构 |
| 2.3 | 修复 42010 静态复核项：S/ST 命名空间、S↔CN↔VP↔V 闭环、L2b/L2c 层标签、L3 容器例外、V-07 组件、证据状态与引用 |
| 2.2 | 补齐视点规格、model kinds、视图登记、COR、关注点覆盖与 42010 文档自查；校准标准角色 |
| 2.0 | 按架构说明书模板重写；规范正文与非规范材料分离 |

## 依据、参考标准与裁剪说明

**架构与架构描述的区别**：架构是被描述系统的根本组织——构建块、关系与约束这些关系的原则；本文是架构描述（利益相关者、视点/视图、对应关系、决策与理由），不是系统本身。本文的目标架构与 [architecture-evidence.md](architecture-evidence.md) 的现状证据必须分开维护。

| 依据 | 类型 | 本文的采纳与裁剪 |
|------|------|------------------|
| [ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html) | 正式国际标准（本文自查框架） | 采纳其架构描述概念与结构要素（利益相关者/关注点、视点规格、视图/视图组件、模型种类、对应关系、决策与理由、范围/环境/约束）；逐项自查见附录 B。42010 不规定固定模板或媒体；本文采用 Markdown 表格与 ASCII 图为约定。裁剪：不采用正式交换模型、工具链或独立元模型；不复制标准全文。 |
| [arc42](https://arc42.org/) | 实践模板（非标准） | 采用 1–12 章的实用骨架；不强制其全部可选小节。 |
| [C4 model](https://c4model.com/) | 实践模型（非标准） | 采用 Context、Container、Component、Dynamic 的层级思想；是 C4 风格，不是严格 C4 图。 |
| [SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf) | 实践方法（非标准） | 用模块、组件-连接件、分配视图组织对应内容；beyond views 的理由见第 4、9 章。 |
| [IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/) | 历史参考标准（inactive/reserved；非当前合规依据） | 其设计视点分类仅作特性设计的历史参考；不把它作为当前架构合规声明。 |
| [ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html) | 正式标准 | 需求编号、可验证陈述、理由/来源与追溯；质量需求与验收场景见第 10 章。 |
| [ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/) | 正式标准 | 测试策略/计划/设计/用例/结果以[测试策略](testing.md)与[验收标准](acceptance-criteria.md)为唯一事实源；本文只定义验证方式。 |
| ADR（Architecture Decision Record）实践 | 实践方法（非标准） | 第 9 章以决策/理由/备选/后果/状态记录 DEC；不单独建 ADR 文件。 |

**标准角色**：只有 ISO/IEC/IEEE 42010:2022、ISO/IEC/IEEE 29148:2018、ISO/IEC/IEEE 29119-3:2021 是正式标准。arc42 是实践模板、C4 model 是实践模型、SEI Views and Beyond 是实践方法、ADR 是实践做法，均非合规标准；IEEE 1016-2009 处于 inactive/reserved 状态，仅作历史设计视点参考。本描述只对 42010 做设计基线文档层面的结构自查（附录 B）：**不是第三方认证，不复制标准全文，也不声称覆盖全部规范条款**。

**裁剪与理由**
- 本系统是嵌入 CPython 的进程内库：没有独立服务、网络、数据库或持久化；不建立物理部署冗余、容灾、网络拓扑或运维 SLA 视图。部署与构建视图（第 7 章）覆盖实际存在的 Python 包、原生扩展、wheel 与安装。
- C4 落点：Context=3.1，Container=7.1，Component=5.1–5.2，Dynamic=6.1–6.5，Code=特性设计（V-08）。C4 只用于“先整体、后局部”，不作为图型清单。
- SEI 落点：模块视图≈V-03，组件-连接件视图≈V-04，分配视图≈V-02 并引用 V-03 的责任单元映射；SEI 是实践方法而非标准。
- 常见关注点覆盖见 1.3：隐私只裁剪其“收集/持久化/传输”部分（本库只在调用内存中处理值）；合规/合同/监管、可用性/运维/容灾因无外部合同、独立服务、网络或持久化而不设专门视点。若产品化、受监管或新增服务形态，须重新评估并新增视点或决策。
- 第 1–12 章与前置的视点/裁剪说明是规范性描述；实现现状、差距、测量与审计证据只在[architecture-evidence.md](architecture-evidence.md)（非规范）。附录 B 是 42010 文档自查（非规范）。

### 42010 视点规格、模型种类与视图登记

> **VP-x** 是视点规格（约定），**V-x** 是按该约定产生的现有视图，**MK-x** 是视图使用的模型种类，**CN-x** 是关注点，**S-x** 是利益相关者（均见 1.3）。视点/模型/视图之间的约束见 COR-xx；逐项自查见附录 B。视图内容均为**目标设计基线**；当前实现证据只在 evidence 文档，不是目标已被实现的证明。42010 不规定固定模板或媒体；Markdown 表格/ASCII 图是本文选择。

#### 视点规格（viewpoint specification，VP-01–VP-08）

| VP | 名称 | 目的与选择理由（rationale） | Framed concerns | 对应利益相关者 | Model kinds | 视图语言/约定/表示法 | 构造与分析方法 | 对应 view(s) | 已知限制 |
|----|------|------------------------------|-----------------|------------------|-------------|-----------------------|------------------|----------------|----------|
| VP-01 | 上下文视点 | 界定库、外部参与者、平台与构建/测试系统边界；后续职责与接口依赖稳定边界 | CN-01、CN-08 | S-01、S-03、S-04、S-06 | MK-01、MK-09 | C4 风格上下文图（ASCII 框与带方向动词箭头）+ 外部接口表 | 从 1.2、第 2 章约束与 API 边界识别参与者；核对方向、契约与约束 | V-01（3.1–3.3） | 不展开 API 签名/协议；构建/测试系统不等于运行时依赖 |
| VP-02 | 容器/部署与构建视点 | 说明 Python 包、原生扩展、wheel、构建发布与平台约束；区别于服务部署 | CN-02、CN-08、CN-09 | S-03、S-04 | MK-02、MK-09 | C4 Container 风格块图 + 构建/发布流水线 + 支持矩阵 | 从 C-01、C-04、DEC-16 识别 CPython 宿主、Python 包（L1、L2a–L2c、L3 的 Python 部分、L4、L7 的 Python helper `_normalize`）、扩展（L3 数据载体、L5–L7）、wheel；核对平台/导入契约 | V-02（7.1–7.3；5.6 交叉） | 不建网络/多节点/HA；不列 CI 命令；不建运维 SLA |
| VP-03 | 模块/分层视点 | 层与子层职责和依赖是主要变化与所有权边界；支持扩展、评审和测试 | CN-03、CN-06 | S-02、S-03、S-06 | MK-03、MK-09 | L1–L7 层块图、层卡、D 规则表、责任单元映射 | 按变化轴划分层；每条边界写允许/禁止依赖；检查静态环、反向依赖和层覆盖 | V-03（5.1–5.2、5.4–5.6） | 非类级设计；不列全部实现边；现状证据另见 evidence |
| VP-04 | 组件-连接件/动态视点 | 字节、对象、控制流与回调跨层移动；错误与回滚是横切语义 | CN-04、CN-05、CN-07、CN-08 | S-01、S-02、S-05 | MK-04、MK-05、MK-09 | 编号流程、回调流水线、数据形态表、错误/回滚分支 | 从类定义/编译/parse/build 抽取端到端序列；核对层标签、L7 回调、异常分类和 Select/Peek 回滚 | V-04（5.4、6.1–6.5、第 8 章） | 非逐构造器时序；不测时间/吞吐；并发/重入与共享计划 GC 已有 GIL 约束测试（非 free-threaded），见 evidence |
| VP-05 | 信息/数据与所有权视点 | 长期持有 Python 值；GC、槽位、实例映射与回调 context 的权威/生命周期是核心风险 | CN-04、CN-05、CN-06 | S-02、S-03、S-05 | MK-05、MK-09 | 数据形态/所有权表、类型表、GC 边与不变量表 | 对每类跨边界数据声明所有者与生命周期；检查强环、借用、投影和回滚 | V-05（5.2、5.4、第 12 章；共享：所有权设计 §7.1、§7.5、§8；接口契约设计 §7.1、§7.5、§8） | 不展开内存布局/ABI 细节；不代替 evidence 的 GC 证据 |
| VP-06 | 质量、安全与验证视点 | 质量属性、验收、风险与证据决定设计是否可评审、可回归 | CN-03、CN-04、CN-05、CN-07、CN-08 | S-01、S-03、S-05、S-06 | MK-06、MK-09 | QA/AC、风险登记、横切规则、门禁与证据表 | 从关注点/目标/约束导出 QA→AC；每项验证须有自动门禁或明确人工审查 | V-06（第 8、10、11 章；测试/验收；证据见 evidence） | 不是第三方认证或测试报告；门禁现状见 evidence |
| VP-07 | 决策与理由视点（beyond views） | 记录选型、备选、后果和状态，使变更与评审可追溯 | CN-03、CN-06、CN-08、CN-10 | S-03、S-06 | MK-07、MK-09 | DEC 记录（决策/理由/备选/后果/状态）+ DEC 追溯表 | 从约束、质量目标与备选比较推导；检查每个 DEC 的受影响 AD 元素、CN、QA/AC | V-07（第 4、9 章、DEC 追溯表） | 非过程日志；开放 DEC-11 非义务；evidence 与附录 B 不是目标组件 |
| VP-08 | 代码/详细设计视点（IEEE 1016 历史参考） | 代码级结构变化快，留在特性设计；架构保留稳定边界与索引 | CN-06、CN-07 | S-02、S-05 | MK-08、MK-09 | 四篇特性设计：视点映射、类型/接口/流程/不变量表 | FR/NFR→AC→设计→验证追溯；与架构层、DEC、QA/AC 交叉引用 | V-08（四篇特性设计；各文首“架构视图对应”+§7.x） | 细节随实现；IEEE 1016-2009 仅为历史参考；不保证 as-built |

#### 模型种类（MK-01–MK-09）

| MK | 名称与用途 | 元素与关系类型 | 表示法/约定 | 适用 views | 局限 |
|----|------------|----------------|-------------|------------|------|
| MK-01 | 系统上下文模型：界定库、外部参与者/运行时/构建测试系统 | 系统、参与者/外部系统、平台；uses/provides/loads/builds/imports | C4 风格 ASCII 上下文图 + 外部接口表 | V-01 | 不展开 API 协议；构建/测试系统不是运行时依赖 |
| MK-02 | 容器、制品与构建模型：运行容器、wheel、流水线 | 容器、制品、步骤；loads/builds/packages/imports/hosts | Container 风格块图 + 流水线 + 支持矩阵 | V-02 | 无网络/HA/SLA；不列完整 CI 命令 |
| MK-03 | 分层模块与依赖模型：层/子层、模块、接口、依赖规则、责任单元映射 | 层 L1–L7、子层、组件；allowed/forbidden 依赖、静态调用、映射 | 层块图 + 层卡 + D 规则表 + 责任单元映射 | V-03 | 非类级设计；不列全部实现边；实际违规见 evidence |
| MK-04 | 运行时交互与数据流模型：入口、节点、VM、流、回调、错误/回滚 | 层内步骤、入口、节点、VM、Context/Stream/Path、回调；invoke/return/produce/consume/callback/rollback | 编号流程 + 回调流水线 + 数据形态表 + 错误/回滚分支 | V-04 | 非逐构造器时序；不测时间/吞吐；并发/重入已有 GIL 约束测试（非 free-threaded） |
| MK-05 | 信息、数据与所有权模型：值、槽位、映射、句柄、生命周期、GC | 值/槽位/实例映射/流/句柄/Context；owns/borrows/clones/releases/weak/strong/projection/rollback | 类型/所有权表 + 生命周期/GC 边表 + 不变量表 | V-04、V-05 | 不展开完整内存布局/ABI；实际 GC 证据见 evidence |
| MK-06 | 质量、安全、验收与风险模型：QA/AC、门禁、证据、风险 | QA、AC、验证方法/门禁、证据、风险、横切规则；verifies/traces/mitigates/blocks | 需求/验收/风险表 + 追溯矩阵 + 证据说明 | V-06 | 不是测试报告/认证；缺口在 evidence |
| MK-07 | 决策与理由模型：DEC、备选、后果、状态、追溯 | DEC、备选、后果、状态、层/AD 元素、CN、QA/AC；decides/affects/mitigates/supersedes | DEC 表（含状态、理由与备选）+ DEC 追溯列 | V-07 | 无时间顺序/提交史；开放决策不是义务 |
| MK-08 | 代码/详细设计模型：特性级结构、接口、算法、状态、不变量 | 特性 FR/NFR/AC、类型/接口/流程/不变量/边界；refines/realizes/traces | 特性设计结构 + 视点映射表 + 签名/流程/不变量表 | V-08 | 细节随实现演变；IEEE 1016 仅历史参考 |
| MK-09 | 术语模型：术语、定义、别名、代码符号 | 术语、定义、别名、代码标识符；defines/refers/aliases | 第 12 章术语表 | 所有 views | 非形式化本体；术语以本文定义为准 |

#### 视图登记（V-01–V-08）

> 视图组件是 views 中实际的图、表与模型段落；下表最后一列指向所在章节/主要组件。V-01–V-08 是既有内容的登记，不新增虚构图。状态均为**目标设计（规范正文）**；实现/as-built 证据只放 evidence。

| View | 名称 | 遵循 viewpoint | 回答的 concerns / 利益相关者 | Model kinds | 所在章节 / 主要 view components | 状态 |
|------|------|----------------|------------------------------|-------------|----------------------------------|------|
| V-01 | 系统上下文视图 | VP-01 | CN-01、CN-08 / S-01、S-03、S-04、S-06 | MK-01、MK-09 | 3.1–3.3：上下文图、外部接口表、边界说明 | 目标设计 |
| V-02 | 容器、构建与部署视图 | VP-02 | CN-02、CN-08、CN-09 / S-03、S-04 | MK-02、MK-09 | 7.1–7.3：容器块、构建流水线、支持矩阵；5.6 交叉 | 目标设计 |
| V-03 | 分层模块与依赖视图 | VP-03 | CN-03、CN-06 / S-02、S-03、S-06 | MK-03、MK-09 | 5.1–5.2、5.4–5.6：层卡、D 规则、责任单元映射 | 目标设计 |
| V-04 | 运行时交互/动态视图 | VP-04 | CN-04、CN-05、CN-07、CN-08 / S-01、S-02、S-05 | MK-04、MK-05、MK-09 | 5.4、6.1–6.5、第 8 章：流程、数据形态、回调与错误分支 | 目标设计 |
| V-05 | 信息、数据与所有权视图 | VP-05 | CN-04、CN-05、CN-06 / S-02、S-03、S-05 | MK-05、MK-09 | 5.2、5.4（含所有权/GC 摘要表）、第 12 章；共享：所有权设计 §7.1、§7.5、§8；接口契约设计 §7.1、§7.5、§8 | 目标设计 |
| V-06 | 质量、安全与风险视图 | VP-06 | CN-03、CN-04、CN-05、CN-07、CN-08 / S-01、S-03、S-05、S-06 | MK-06、MK-09 | 第 8、10、11 章：QA/AC/XC/风险；证据与现状见 evidence | 目标设计（证据另见 evidence） |
| V-07 | 决策与理由视图 | VP-07 | CN-03、CN-06、CN-08、CN-10 / S-03、S-06 | MK-07、MK-09 | 第 4、9 章、DEC 追溯表 | 目标设计（evidence 与 AD 自查元数据不计作组件） |
| V-08 | 代码/详细设计视图 | VP-08 | CN-06、CN-07 / S-02、S-05 | MK-08、MK-09 | 四篇特性设计：文首“架构视图对应”+§7.0/§7.x/§12 | 目标设计（详细设计） |

- **V-07 的组件边界**：目标组件仅为第 4、9 章与 DEC 追溯表；实现证据、风险处理证据与 42010 自查元数据不是决策视图组件。
- **V-05** 的 5.4 所有权/GC 摘要表、所有权设计 §7.1/§7.5/§8 与接口契约设计 §7.1/§7.5/§8（公共类型词汇、不变量、输入错误分类）是共享 view components；**V-08** 的实际组件在四篇特性设计文首“架构视图对应”中登记。
- SEI 映射（方法映射，不是新增视图）：Module≈V-03，C&C≈V-04，Allocation≈V-02；SEI 是实践方法，不是合规标准。

### 视图间对应关系（COR-01–COR-11）

| COR | 参与 AD 元素/视图 | 关系/规则（必须保持一致） | 检查方法与证据 | 维护触发 |
|-----|------------------|---------------------------|----------------|----------|
| COR-01 | V-03（L1–L7、D 规则）↔ V-04（6.1–6.5 流程、5.4 回调端口） | 6.1–6.3 的编号流程步骤均标注层 ID；6.1–6.5 的层标签/条目至少覆盖 L1–L7 主层与 L2a/L2b/L2c、L5a/L5b、L6a–L6d；静态依赖遵守 D-01–D-14 向下方向；反向运行时边只有 5.4 的两扇门（L6→L7 回调端口与归一化门→Python），它们是依赖倒置，不是静态 L6→L2c 依赖。 | 对照 6.1–6.5 的层标签与 5.5 规则；静态枚举/架构评审；evidence 记录 as-built 违规边。自动门禁未建。 | 新增/删除层、子层、流程、回调点或依赖边。 |
| COR-02 | V-03（责任单元与依赖）↔ V-02（7.1 容器、7.2 流水线） | 每个**源码责任单元**（实现中的一项层职责）必须有唯一主层/子层；同一实现文件可承载多个责任单元，必须分别归主层并在实现映射中列出例外；不能声称“每个文件恰一层”。Python 包含 L1、L2a–L2c、L3 的 Python 部分、L4 以及 L7 的 Python helper（`_normalize`）；原生扩展包含 L3 的 Rust pyclass 数据载体与 L5–L7。移动/新增责任单元必须同步 5.6 与 7.1。 | 对照 5.6 责任单元映射、7.1 容器职责；检查责任单元是否有主层、例外是否登记；证据文档保存当前文件级映射与差距。 | 源码/模块/责任单元/容器/构建步骤变化。 |
| COR-03 | V-05（5.4 数据形态）↔ V-03（5.2 接口、5.5 规则）↔ V-04（6.x 流程） | 5.4 列出主要数据形态与边界；编译内部过渡（L3→L4 元数据、L5a→L5b SchemaSpec）由 6.1 步骤定义；6.x 步骤只使用已定义形态；5.2 接口不传递未说明的内部对象。FFI 的编译/执行数据面入口仅经 L5a 的编译入口、`CompiledSchema` 的 parse/build 与句柄（L5a）；显式例外是 L3 的 Rust pyclass 数据载体（仅描述符数据/编译输入，构造/属性读取可跨 FFI，不执行编译/节点行为）；异常与所有权边界按 L7/L5a 处理。 | 对照数据形态表、接口与流程；检查未定义形态/内部对象泄漏；FFI 入口清单（FR-OWN-07）评审；逐项列出 L3 数据载体与 `CompiledSchema` 句柄两类例外。 | 接口、数据形态、FFI 或流程变化。 |
| COR-04 | V-06（QA/AC、门禁）↔ V-07（DEC）↔ V-03/V-04/V-05 | 每个 QA 至少对应一个 AC；每个 QA 有自动门禁或明确人工审查；每个 DEC 说明其对层/AD 元素、质量属性或验收场景的影响；未建门禁或现状差距只能记入 evidence，不能算已满足。 | 第 10 章 QA→AC 追溯；DEC 追溯列；门禁/验证方式评审；evidence 的失败基线与未验证项。 | QA/AC/DEC/门禁/关注点变化。 |
| COR-05 | V-03/V-04/V-05/V-06 ↔ V-08 四篇特性设计 | 每篇特性设计引用相关层、DEC、QA/AC 与架构不变量；特性 FR/NFR→AC→设计→验证可追溯；影响架构层、接口、QA 或 DEC 的特性变更必须回写本架构，而不是只留特性文档。 | 对照设计第 7 章视点映射、第 12 章追溯与架构层/DEC/QA/AC；链接/ID 检查；评审。 | 特性设计或架构层/QA/接口变更。 |
| COR-06 | S-xx/CN-xx（1.3）↔ VP-xx（视点规格）↔ V-xx（视图登记） | **pair 级**：对 S 表声明的每个 (S,CN) 对，至少存在一个 VP 同时在其 framed concerns 中列出 CN、在对应利益相关者中列出 S；每个适用 CN 至少被一个 VP 框定并有一个对应 view；每个 VP 至少框定一个 CN；不适用 CN 保留裁剪理由；V 的 S/CN 集合必须等于其遵循 VP 的集合（见 COR-09）。 | 静态 ID/集合检查或逐对人工表：S×CN→至少一个 VP；V↔VP 的 S/CN 集合相等；CN 覆盖表与 VP 一致；新 ID 必须闭环。 | 新增/删除/改名 S、CN、VP 或 V；S 表 CN 变化。 |
| COR-07 | 本文目标 V-01–V-08/QA/DEC ↔ [architecture-evidence.md](architecture-evidence.md) | 规范正文不得把 as-built 现状写成目标事实；确认问题/失败证据/测量只在 evidence；开放决策不构成义务；目标变更先经 DEC/评审，再更新 evidence，不能反向由证据改写目标。 | evidence 的确认项/失败探针对照本文章节、DEC、FR/AC；评审检查无“正文已证实现状”；链接检查。 | 实现/证据更新；决策或关注项变更。 |
| COR-08 | DEC-01–DEC-18 ↔ 受影响 AD 元素/层/视图 ↔ CN ↔ QA/AC | 每个 DEC 有决策、理由、备选、后果与状态；DEC 表追溯到受影响层/AD 元素、相关 CN、QA/AC；待决策在 evidence 跟踪；理由在 DEC 行内，不另设重复表。 | 逐行核对 DEC 与追溯列；确认 18 个 DEC 均有闭环；开放 DEC-11 与 evidence 对账；评审。 | 新增/修改/废弃 DEC；层/QA/AC/关注点变化。 |
| COR-09 | VP-xx ↔ V-xx ↔ MK-xx | 每个 view 恰好登记一个遵循的 viewpoint；V 的 concerns 与 stakeholders 集合必须等于该 VP 规格；只使用该 VP 声明的 model kinds；每个 MK 至少用于一个 view；每个 VP 至少有一个 view；每个 view 有状态与所在章节。 | 对照 VP 规格、MK 表与 V 登记；检查 VP↔V 的 S/CN/MK 集合相等与一一覆盖；评审表格。 | 新增/重命名视点、视图、model kind，或 VP 的 S/CN/MK 变化。 |
| COR-10 | 结构元素（层/子层/容器/流程）↔ 5.1–5.2、5.4–5.6、6.x、10、11 | 新增/删除层或子层必须同步职责/变化轴、D 规则、责任单元映射、流程标注、QA/AC 与 COR；只改措辞/视角而不改系统结构不新增层；ID 唯一并稳定。 | 维护清单；本地链接/锚点/表列/围栏校验；评审；附录 B 自查。 | 任何层/结构/视图关系结构变化；每轮评审/发布。 |
| COR-11 | V-05 术语（第 12 章、MK-09）↔ 所有 views 与特性设计 | 术语与第 12 章定义一致；代码标识符与中文名对应；新术语进入术语表；不同视图/特性设计不得出现冲突定义。 | 术语表对照正文/特性设计；术语审查；链接检查；评审。 | 术语/词汇/代码接口命名变化。 |

## 1. 引言与目标

### 1.1 目的与范围
neoconstruct 是一个 Python 库：用户用 `@dataclass` 风格声明二进制结构，`parse` 把字节解析为对象，`build` 把对象编码为字节。本文定义该系统的逻辑结构、运行时行为、构建与部署方式、横切规则和架构决策。

本文不重复 API 签名、支持构造器清单、当前限制、测试命令或实现现状；这些内容的权威位置分别是[API 参考](api/README.md)、[功能覆盖](features.md)、[已知限制](limitations.md)、[测试策略](testing.md)与[实现证据](architecture-evidence.md)。特性级设计见四篇特性设计说明书（表达式、所有权/FFI、描述符、接口契约）。

### 1.2 总体心智模型
**用户写一次声明，系统编译一次，之后反复执行。** 声明在 Python 域收集字段、描述符、表达式和宏；类创建时编译为不可变执行计划（节点树、字段计划、摘要），随后 `parse`/`build` 只运行计划。每次调用创建自己的 `Context`/`Stream`/`Path`；需要用户代码时经 L7 回调端口进入 Python。例：`count` 字段和 `Bytes(count)` 的 length 站点在编译期绑定，执行时先写 `count` 的槽位，再由 L6c 表达式 VM 读取它决定 `payload` 长度。

### 1.3 利益相关者与关注点

**利益相关者（S-xx）**

| ID | 利益相关者 | 关注点（CN-xx） | 主要视点 / views |
|----|------------|------------------|-------------------|
| S-01 | 应用开发者 / 集成代码 / agent | CN-01、CN-04、CN-05、CN-07、CN-08 | VP-01、VP-04、VP-06；V-01/V-04/V-06；[API 参考](api/README.md) |
| S-02 | 贡献者 / 特性实现者 | CN-03、CN-04、CN-05、CN-06、CN-07 | VP-03、VP-04、VP-05、VP-08；V-03/V-04/V-05/V-08 |
| S-03 | 维护者 / 架构评审者 | CN-01、CN-02、CN-03、CN-04、CN-05、CN-06、CN-08、CN-10 | VP-01、VP-02、VP-03、VP-05、VP-06、VP-07；V-01/V-02/V-03/V-05/V-06/V-07 |
| S-04 | 发布/构建工程 | CN-01、CN-02、CN-08、CN-09 | VP-01、VP-02；V-01/V-02；第 2、7 章 |
| S-05 | 测试/质量人员 | CN-03、CN-04、CN-05、CN-07 | VP-04、VP-05、VP-06、VP-08；V-04/V-05/V-06/V-08；[测试策略](testing.md)、[验收标准](acceptance-criteria.md) |
| S-06 | AI 编码代理 | CN-01、CN-06、CN-07、CN-10 | VP-01、VP-03、VP-06、VP-07（重点 VP-03、VP-06、VP-07）；V-01/V-03/V-06/V-07；1.5、5、9、evidence、附录 B |

**关注点覆盖与裁剪（CN-xx）**：每个适用关注点都有利益相关者与视点/视图；不适用项写明理由。

| ID | 关注点（核心问题） | 适用性 / 裁剪理由 | 主要利益相关者 | 覆盖 VP → view | 主要落点 / 证据 |
|----|--------------------|---------------------|----------------|----------------|------------------|
| CN-01 | 用途与适用性：声明二进制结构并 parse/build，边界是什么 | 适用 | S-01、S-03、S-04、S-06 | VP-01 → V-01 | 1.1–1.5、3.1；[API 参考](api/README.md) |
| CN-02 | 可行性、平台与约束：CPython/ABI/构建发布 | 适用 | S-03、S-04 | VP-02 → V-02 | 第 2 章 C-01–C-08、第 7 章、DEC-16 |
| CN-03 | 风险与影响：GC、所有权、迁移、开放决策、质量风险 | 适用 | S-02、S-03、S-05 | VP-03 → V-03、VP-06 → V-06、VP-07 → V-07 | 第 11 章、DEC、evidence、附录 B |
| CN-04 | 安全与隐私：不可信输入、内存/所有权安全、回调边界；隐私 | 安全适用；**隐私裁剪**：只处理调用内存中的值，不收集/持久化/传输个人数据；若未来加入存储/传输须重评 | S-01、S-02、S-03、S-05 | VP-04 → V-04、VP-05 → V-05、VP-06 → V-06 | 第 8、11 章；[所有权设计](design/ownership-and-ffi.md)；[接口契约设计](design/interface-contract.md)；FR-OWN、FR-IFC、DEC-06/09/10/18 |
| CN-05 | 性能与资源：吞吐、分配、引用计数、预分配、回滚成本 | 适用 | S-01、S-02、S-03、S-05 | VP-04 → V-04、VP-05 → V-05、VP-06 → V-06 | 第 10 章、QA-01、DEC-13/15；[性能](performance.md) |
| CN-06 | 可维护性与可扩展性：层边界、单一事实源、扩展清单、变化轴 | 适用 | S-02、S-03、S-06 | VP-03 → V-03、VP-05 → V-05、VP-07 → V-07、VP-08 → V-08 | 第 5、9 章；[描述符设计](design/descriptors-and-extensibility.md)、[接口契约设计](design/interface-contract.md)；QA-04/07 |
| CN-07 | 可测试性、可诊断性与验证：错误类别/path、验收、门禁、证据 | 适用 | S-01、S-02、S-05、S-06 | VP-04 → V-04、VP-06 → V-06、VP-08 → V-08 | 第 8、10、11 章；[测试策略](testing.md)、[验收标准](acceptance-criteria.md)；evidence |
| CN-08 | 兼容性与演进：API/线格式/错误契约、parity、ABI/PyO3、开放决策 | 适用 | S-01、S-03、S-04 | VP-01 → V-01、VP-02 → V-02、VP-04 → V-04、VP-06 → V-06、VP-07 → V-07 | C-02、C-07、QA-06、DEC-11/16、evidence |
| CN-09 | 构建、部署与运行：wheel/产物、导入契约、支持矩阵、无独立服务 | 适用；无独立服务运维 | S-03、S-04 | VP-02 → V-02 | 第 7 章、C-01/C-04、DEC-08/16 |
| CN-10 | 治理、决策与追溯：DEC 理由/状态、保留/开放项、对应关系可审计 | 适用 | S-03、S-06 | VP-07 → V-07 | 第 9 章、DEC 追溯表、evidence、附录 B |
| CN-11 | 合规、合同与监管：外部强制合同、认证或监管可证明性 | **不适用/裁剪**：仓库内库开发，无外部合同、监管或第三方认证要求；如需产品化/受监管/对外认证须重评 | —（当前非活跃；产品/法务如需引入） | 无专门 view；保留为关注点 | 裁剪理由；见 3.3、第 2 章约束 |
| CN-12 | 可用性、运维与容灾：服务 SLA、多节点、备份/恢复 | **不适用/裁剪**：进程内库，无独立服务、网络、数据库或持久化；故障域是调用进程。发布/版本/导入保障由 CN-02/CN-09 与 V-02/V-06 覆盖 | — | 无专门 view；由 V-02/V-06 部分覆盖 | 裁剪理由；C-04、7.1 |

> 说明：“主要利益相关者”列是当前识别的主要相关方，不是穷尽清单；pair 级闭环以 S 表的关注点声明、VP 规格与 V 登记为准（COR-06）。“—”表示当前无活跃利益相关者。

**ID 命名空间约定**：`S-xx`=利益相关者；`CN-xx`=关注点；`ST-xx`=总体策略（4.1，策略不得使用 S）；`G-xx`=目标；`N-xx`=非目标；`C-xx`=约束；`VP-xx`=视点；`V-xx`=视图；`MK-xx`=模型种类；`COR-xx`=对应关系；`DEC-xx`=架构决策；`QA-xx`/`AC-ARCH-xx`=质量需求/验收；`R-xx`=风险；`D-xx`=层依赖规则；`XC-xx`=横切规则；`SC-xx`=42010 文档自查项（附录 B）。特性级 FR/NFR/AC 在所属设计说明书内定义。不同前缀不得复用同一语义。

### 1.4 业务与质量目标
- **G-01**：用户声明一次结构；`parse`/`build` 共享同一份已编译计划，字段顺序、模式、默认值和值来源只在计划中决定一次。
- **G-02**：结构在类创建时编译为不可变执行计划；`parse`/`build` 只遍历计划，不重新收集结构元数据，也不修改计划。
- **G-03**：Python 层表达用户意图与用户回调；Rust 层负责校验、表达式求值和二进制编解码；内置热路径不把中间 AST/dict 作为跨层返回。
- **G-04**：性能可度量且可回归验证；公共入口只调用扩展一次，内置路径避免运行期描述符识别与不必要的 Python 往返。本文不承诺“零 FFI”或“仅一次 FFI”。
- **G-05**：安全以所有权和类型保证：长期持有的 Python 对象为 owned 引用；GC 不可见强引用环必须消除或有 GC 协议；用户异常语义跨 FFI 保真；用户输入不得导致 panic。
- **G-06**：可扩展且可检查：新增构造器、表达式 op、节点或错误类别有唯一接入点与检查清单；遗漏可被穷尽检查或覆盖测试暴露。
- **G-07**：可诊断：错误带稳定类别、字段/索引 path 与表达式站点；Rust 错误到 Python 异常的映射集中。

### 1.5 非目标与边界
- N-01：不追求与 Python `construct` 的内部结构一致；对齐公开行为与线格式（`construct==2.10.70` 只作测试/性能参考，不是运行时依赖）。N-02：不把用户回调搬进 Rust；`Adapter`/`__post_init__`/`hashfunc` 经明确边界调用并承担跨层成本。N-03：不支持运行时改写或热重载 schema。
- N-04：本设计基线不开放第三方描述符 ABI。N-05：表达式不是通用脚本；不支持任意 Python 表达式、函数调用、`and`/`or` 短路、浮点运算或对象算术（见[表达式设计](design/expressions.md)）。

## 2. 约束

- **C-01**：运行于 CPython 3.10–3.13；PyO3 以非 abi3 模式构建扩展；可使用 CPython 内部布局优化但必须随受支持版本测试，ABI 不跨大版本承诺。
- **C-02**：公开 Python API、线格式与错误类别契约必须保持兼容；`construct==2.10.70` 只作测试/性能参考，差异须在 API/限制文档显式声明。
- **C-03**：所有 Python 对象访问与引用计数在 GIL 约束下进行；并发执行不假设 free-threaded Python；每次调用的可变状态隔离，计划只读可共享。
- **C-04**：以 Cargo/maturin 构建 wheel 分发；无独立服务或持久化存储；无运行时 schema/行为配置开关。
- **C-05**：性能要求见[性能](performance.md)与[基准套件](../bench/README.md)；用户回调允许额外 Python 调用；内置热路径留在 Rust，不得用不安全借用换性能。
- **C-06**：描述符协议先服务仓库内构造器；本基线不开放第三方描述符 ABI。
- **C-07**：已编译计划不可变，无运行时 schema 修改/热重载；类型前向引用是否支持见 DEC-11。
- **C-08**：测试分层、环境变量与 CI 门槛以[测试策略](testing.md)/[验收标准](acceptance-criteria.md)为准；参考实现与 neoconstruct 用不同解释器运行。

## 3. 上下文与边界

### 3.1 系统上下文（C4 Context 风格）

用户/集成代码向 neoconstruct 库声明结构并调用 parse/build，库返回字节、对象或异常；库运行于 CPython（对象/GIL/GC），由构建工具链打包为 Python 包 + 原生扩展的 wheel；`construct` 只在测试/性能对照中出现，不是运行时依赖。

### 3.2 技术上下文与外部接口
- **用户/集成代码**调用库、接收结果/异常，契约是公开 Python API、线格式与错误类别；允许用户回调带来额外 Python 调用。
- **CPython 运行时**提供对象系统、GIL、GC、导入/加载（支持 3.10–3.13，不假设 free-threaded）；**构建/发布工具链**提供 Cargo/maturin、wheel 与安装矩阵；**`construct` 参考实现**只用于测试/性能对照，不是运行时依赖。

### 3.3 系统边界与责任
- 库负责声明/编译语义、不可变执行计划、表达式求值、节点编解码、错误分类与用户回调边界；用户/宿主负责输入数据、对象构造、回调实现与结果使用；不负责协议级持久化、网络交付、独立服务、运行时 schema 热重载、第三方描述符 ABI 或通用 Python 脚本执行。
- 用户输入、字节与用户对象都不可信，必须经长度、边界、类型、范围校验，不得触发 panic/UB；用户回调的异常与控制流按第 8 章分类。无外部合同/监管可证明性、无独立服务运维（CN-11/CN-12 裁剪）；边界变化须重评视点与约束。

## 4. 方案策略

### 4.1 总体策略

| 策略 | 说明 | 落地层 |
|------|------|--------|
| ST-01 编译一次、执行多次 | 类创建时把字段、描述符和表达式编译成不可变 `ExecutionPlan`；执行只读，每次调用只创建 Context/Stream/Path | L4、L5b、L5a、L6 |
| ST-02 Python 表达意图，Rust 执行 | Python 前端产生声明字段/表达式 AST；校验、降级、编解码和热路径在 Rust；内置路径不返回中间 AST/dict | L1–L4 的 Python 部分、L3 Rust 数据载体、L5、L6 |
| ST-03 单一元数据源 | 每个构造器只有一个 `ConstructorSpec`；表达式收集、编译、导出覆盖读取同一元数据 | L3、L4、L5b |
| ST-04 显式表达式作用域 | 每个表达式绑定唯一 `ExprEnv`/`ExprSite`；字段引用编译期解析为槽位；后序、WO 与不可见槽位被拒绝 | L3、L4、L5b、L6c、L6d |
| ST-05 安全的所有权 | 跨调用保存的引用用 owned `Py<T>`；借用在调用栈内；槽位 owned；临时绑定可选不逃逸 `EvalView` | L6d、L7；[所有权设计](design/ownership-and-ffi.md) |
| ST-06 生命周期可证明 | 计划不持用户类强引用；句柄→类弱引用/入口令牌；嵌套类型经 `SchemaResolver` 弱解析；否则实现 GC 协议 | L5a、L5b、L7；[所有权设计](design/ownership-and-ffi.md) |
| ST-07 单一回调边界 | 所有显式用户回调经 L7 `call_user`；控制流按子类型识别；`BaseException` 直通；普通异常带 cause 包装 | L7、L6；[所有权设计](design/ownership-and-ffi.md) |
| ST-08 穷尽而非镜像 | 节点构造时产出元数据、计划汇总 `PlanSummary`；分派/op/错误映射穷尽或同表生成，无第二份手写清单 | L3、L4、L5b、L6 |
| ST-09 值契约与归一化门 | Rust 只对精确内置对象执行协议；非精确值经 Python 归一化（声明期在构造器、运行期经 L7 归一化门）；Rust 不探测/执行隐式 Python 协议；Mismatch=DataMismatch、协议内异常=User/Control/Host | L1、L3、L5b、L6、L7；[接口契约设计](design/interface-contract.md)；DEC-18 |

### 4.2 质量属性策略与 beyond views
- **质量策略**：性能——编译期完成描述符/表达式/op 解析、运行时只读计划、内联槽位与基准门槛；安全/可靠性——所有权/GIL/错误分类/候选回滚/拒绝静默降级；可维护性——单一 `ConstructorSpec`、按族拆分、同源 opcode/metadata。
- **beyond views**：代码级类图/对象图委托 V-08 四篇特性设计；不建网络/容灾/运维拓扑（进程内库、无持久化）；不采用每次解释或可变计划更新（优先编译期校验与稳定热路径）。

## 5. 构建块视图：分层架构

### 5.1 分层体系总览（L1–L7）
系统在逻辑上分为 L1 用户 API、L2 声明/Python 扩展（L2a 字段、L2b 宏、L2c Adapter）、L3 描述符/构造器、L4 表达式前端与编译、L5 编译与入口（L5a 引擎入口与句柄（入站端口）、L5b Schema 编译）、L6 执行与运行时（L6a 原子节点、L6b 复合节点、L6c VM、L6d Stream/Context/Path）、L7 宿主互操作与错误诊断（出站端口）。依赖原则是**向下依赖**；仅有的反向运行时边是经 L7 的两扇门——显式回调端口与归一化门（见 5.4、5.5、DEC-18）。

### 5.2 各层定义、边界与接口

| 层/子层 | 核心职责 | 主要接口 / 数据 | 允许依赖（不得反向） |
|----------|----------|------------------|----------------------|
| L1 用户 API 门面 | 对用户暴露声明、`parse`、`build`；转交编译/执行入口 | 公开 Python API、字节串、对象、异常 | L2a、L3、L5a 的公开入口与公共异常；L7 的共享叶子 helper `_normalize`（仅用于 `parse` 输入归一化，不依赖 L7 其他内部） |
| L2 声明与 Python 扩展（L2a 字段/@dataclass、L2b 宏、L2c Adapter） | L2a 收集字段/模式/默认值并驱动一次编译、应用默认值；L2b 把宏展开为已有描述符/dataclass/Adapter；L2c 定义 `_decode`/`_encode` 接口与门面，不定义何时调用 | 字段声明对象/FieldSpec/类钩子；宏输出描述符或 Adapter；回调协议/公开 context | L2a→L3/L4/L5a；L2b→L3/L2c；L2c 只依赖公共异常/回调协议；不依赖 L5b/L6 |
| L3 描述符/构造器 | 每个构造器提供 `ConstructorSpec`、站点、子槽位、值策略；Python 门面负责构造器参数的声明期归一化（int/bytes/集合/callable → 规范值，失败在构造器抛出）并产出不可变 Rust pyclass 数据载体 | `ConstructorSpec`、`ExprSiteSpec`、ChildSlot、描述符数据 | 仅自身叶子协议、共享错误契约与 L7 的共享叶子 helper `_normalize`（仅用于声明期参数归一化，不依赖 L7 其他内部）；不依赖 L4/L5b/L6 |
| L4 表达式前端与编译 | AST 解析、字段引用绑定、运算符静态检查、站点程序数据 | `ExprAst`、`ExprEnv`、`ExprSite`、op 列表/栈深 | L3 元数据、L2a 字段引用/AST、L5a 编译入口 |
| L5 编译与入口（L5a 引擎入口与句柄（入站端口）、L5b Schema 编译/降级） | L5a 是入站端口：接收 Python 的公开编译/parse/build 调用、发布计划并管理句柄/类令牌/解析器；不直接读写属性/dict，不直接调用户回调（经 L7）。L5b 只接收规范值（精确内置或 opaque），校验字段/模式/站点，按 ConstructorId 调用族 builder，生成 Node/字段计划/摘要；非精确载体是内部不变量破坏 | `compile_schema`、计划句柄、`SchemaResolver`、不可变 ExecutionPlan、NodeMeta、FieldPlan | L5b/L6/L7；L5b 可依赖 L3/L4 数据契约、L6 节点构造接口、L7 错误辅助；不回调 L5a，不依赖 Python 用户类 |
| L6 执行与运行时（L6a 原子节点、L6b 复合/Struct、L6c VM、L6d Stream/Context/Path） | L6a 原子值的编解码/校验；L6b 字段顺序、对象创建、值策略、嵌套/循环/控制与候选回滚；L6c 读 owned 槽位/受限对象视图执行 op；L6d 流游标、调用期槽位/父环境与路径。L6 只对精确内置对象执行协议 API；非精确对象只经 L7 归一化门或 opaque 传递，不执行隐式 Python 协议 | Construct 风格 parse/build、实例字段、EnvFrame/Context、ExprProgram、i64/对象结果 | L6a→L6c/L6d/L7；L6b→L6a/L6c/L6d/L7；L6c→L6d/L7；L6d→L7 的值辅助；不依赖 L5 或 L3/L4 Python 模块 |
| L7 宿主互操作与错误诊断（出站端口） | 作为 L5b/L6 的宿主出站端口：两扇门（`call_user` 显式回调、`normalize` 归一化门，后者只调用同属 L7 的 Python 侧 helper `neoconstruct._normalize`）与一张错误分类表，以及内置对象辅助与异常映射；不探测/执行 Python 协议，不决定编译/执行语义 | `call_user`、`ConstructError`、`CallSite`、Python 异常 | CPython/PyO3、共享值/异常契约、L7 Python helper `_normalize`；不依赖节点/VM/编译 |

### 5.3 分层依据与取舍

- **依据是变化轴与信息隐藏**：用户接口、构造器目录、表达式语法/编译、执行语义、运行时状态与宿主互操作各自独立演化，按这些变化轴划分职责。
- **必须分开**：Python 声明/前端与 Rust 编译/执行分开（动态表达 vs 热路径与内存安全）；编译与执行分开（校验/降级一次，运行时只读计划）；原子、复合/Struct、表达式 VM 与 Stream/Context/Path 分开（可独立扩展与测试）；L5a 的入站入口/句柄职责与 L7 的宿主适配职责分开（前者随公开调用/句柄契约变化，后者随宿主原语、异常/回调协议变化）；L7 集中宿主互操作与错误分类，避免 unsafe 与回调散落。
- **保留为子层而不升为主层**：L2a/L2b/L2c 是声明的不同形态，L5a/L5b 同属编译/入口域，L6a–L6d 同属执行域；它们没有独立的部署/生命周期边界。
- **减少层级的后果**：只分“Python/PyO3/Rust”三层会隐藏 Python 内部分层与编译器/执行器差异，导致职责混杂、修改放大与错误分类遗漏。
- **增加层级的后果**：不按文件或每个构造器设层；没有独立变化轴的层只是间接层，会增加耦合与文档负担。

### 5.4 层间协作：数据形态、所有权与回调端口

**数据形态表**（层间/视图间一致性检查基准）：

| 边界 | 传递的数据 | 形态与所有权 |
|------|------------|--------------|
| 用户 → L1/L2a | 类体声明、`field(...)` 参数、对象/字节调用 | Python 对象，调用期内借用；类/描述符编译期使用 |
| L2a/L4 → L5a | 字段名/模式、描述符数组、每站点表达式程序 | PyO3 传入；编译期复制/转换为 owned 编译数据；不保留未保活借用 |
| 用户 → L3 Python 门面 → L3 载体 | 构造器参数（长度/计数/常量/映射表/callable） | 声明期归一化为规范值（精确内置或 opaque）；失败在构造器抛出 Python 异常；Rust 载体不含非精确对象 |
| L6 → L7 归一化门 → Python `_normalize` | 非精确运行期值、归一化种类、Path | 返回规范值（owned）或 Mismatch（节点 DataMismatch）；协议内异常按 DEC-06/09 分类；调用期借用不保存 |
| L5b → L6 | `ExecutionPlan`（Node 树、字段计划、摘要） | 不可变、可共享（`Arc` 目标）；不含用户类强引用 |
| L5a → L6（parse/build） | 计划引用、类令牌/解析器、输入 bytes/实例、Stream/Context/Path | 输入借用仅限调用；每调用状态 owned；结果 owned |
| L6b → L7 → Python 用户代码 | callable、参数、`CallSite`、`Path`；L2c Adapter/`__post_init__`/hashfunc 等 | 调用期借用/owned；返回 owned 或错误；不保存跨调用借用 |
| L6c ↔ L6d | `ExprProgram`、EvalContext、槽位读写 | 槽位 owned `Py<PyAny>`；可选 `EvalView` 只在本求值内借用 |

**回调端口**：L6b 的 Adapter/Struct 节点只经 L7 `call_user` 调用用户代码；L7 在 GIL 下调用 Python，按 `isinstance`/子类语义识别 `ExplicitError`/`CancelParsing`，`BaseException` 原样直通，普通异常包装为带 site/path 且保留 `__cause__` 的构造错误。这是运行时回调边，不是静态 L6→L2c 依赖。

**归一化门**：L6 遇到非精确内置的值时只允许交 L7 `normalize`，后者只调用包内 Python 归一化函数（`neoconstruct._normalize`），不实现任何 Python 协议；“类型不支持”（Mismatch）是节点自己的 DataMismatch，协议内抛出的异常按 DEC-06/09 分类。值契约与公共类型词汇见[接口契约设计](design/interface-contract.md)（DEC-18）。

**所有权、生命周期与 GC 强边（V-05 摘要；详细设计见[所有权设计](design/ownership-and-ffi.md) §7.1、§7.5）**

| 对象/数据 | 持有者 / 权威来源 | 所有权与生命周期 | GC / 释放 / 投影规则 |
|-----------|--------------------|------------------|----------------------|
| `Bound<'py,T>` 调用期借用 | 当前 Rust 栈/回调实参 | 仅在当前调用/求值内有效；不跨调用或进入计划 | 不拥有引用、不参与 GC；返回后失效 |
| `Py<T>` / `Option<Py<PyAny>>` owned 值 | Context/EnvFrame 槽位、实例字段 | clone 取强引用；替换/清空/重置/错误都释放 | 参与引用计数；槽位权威，实例 dict 是投影 |
| `CompiledSchema` 句柄 | Python 用户类（强） | 句柄 → 类弱引用/入口令牌；计划只读可共享 | 不得形成强环；无法拆的 pyclass 实现 GC 协议；weakref 测试 |
| `ExecutionPlan`/Node 树 | 句柄/`Arc`、多调用共享 | 只读；不持用户类强引用；构建后不修改 | 不能成为强根；缓存可清理 |
| 实例 dict / 可见映射 | Python 实例、回调 context | 字段值投影；不是表达式槽位；回调 context 是只读快照/投影 | 不长期借用；Select/Peek 失败回滚槽位+投影；不得 UAF/旧值错配 |
| 用户 callable / 回调参数 | L7 `call_user` 调用期 | 借用或 owned，调用后释放；不保存到返回后 | 异常分类/控制流按 DEC-06/09 |
| 非精确运行期值 / 归一化结果 | L7 归一化门调用期 | 输入借用仅限调用；结果为规范值 owned 或 Mismatch | 异常分类按 DEC-06/09；不在 Rust 执行协议（DEC-18） |

### 5.5 层间依赖规则

- **D-01、D-02、D-03（Python 前端）**：L1 可以依赖 L2a、L3、L5a 公开入口、公共异常，以及 L7 的共享叶子 helper 模块 `_normalize`（仅 `parse` 输入归一化），不依赖 L5b/L6 或 L7 其他内部；L2a→L3/L4/L5a，L2b→L3/L2c，L2c 只依赖公共异常/回调协议，L2 不依赖 L5b/L6；L3 只依赖自身叶子协议/类型、共享错误契约与 L7 的共享叶子 helper `_normalize`（仅构造器参数的声明期归一化，不依赖 L7 其他内部），L4 依赖 L3 元数据、L2a 字段引用/AST 与 L5a 编译入口。
- **D-04、D-05、D-06（编译、运行时与互操作）**：L5a→L5b/L6/L7；L5b 依赖 L3/L4 数据契约、L6 节点构造接口、L7 错误辅助，不回调 L5a、不依赖 Python 用户类/描述符实例；L6 按 a/b/c/d 的降级依赖使用 L6/L7，不依赖 L5 编译入口或 L3/L4 Python；L7（Rust 侧两扇门/分类表与 Python 侧 helper `_normalize`）只依赖 CPython/PyO3、共享值/异常契约与包内叶子模块，不依赖 L5b/L6 节点/VM/编译或 L3/L4 描述符。
- **D-07、D-08、D-09（回调、生命周期、计划）**：仅有的运行时反向边是显式回调端口（L6→L7→用户 callable）与归一化门（L6→L7 Python helper `_normalize`），不得变成 L6→L1/L2 静态依赖；计划/节点不持用户类强引用，类→句柄强、句柄→类弱/入口令牌，嵌套经 `SchemaResolver` 弱解析；计划发布后不可变，parse/build 不重新编译，类型前向引用按 DEC-11。
- **D-10、D-11（调用状态与共享叶子）**：每次调用的可变状态只属于 Context/Stream/Path；计划、编译元数据与注册表只读；Python 访问受 GIL 约束。Path、ConstructError、CallSite 是共享叶子值，L6d/L7 可读取；L7 不得因此调用节点/VM。
- **D-12、D-13（Context 与错误类别）**：编译消费者只读 owned 槽位权威值，可见映射是投影，按名读取与表达式共享可见性；Select/Peek 候选失败回滚 Context 与 Stream。错误类别 DataMismatch/Program/Control/Host/User 由 L7 单表定义并供 L6 查询，不按消息文本/局部类型猜类别。
- **D-14（值契约与归一化）**：L5b/L6 只对精确内置对象执行协议 API；非精确对象只能经 L7 归一化门（Python 归一化）或作为 opaque 传递；Rust 不探测/执行隐式 Python 协议，不存在 `PyErr`→`ConstructError` 的隐式转换；声明期参数在 L3 Python 构造器内归一化（DEC-18、[接口契约设计](design/interface-contract.md)）。

### 5.6 目标责任单元与容器映射（概念）

- **Python 包**：用户门面与字段/宏/Adapter 声明（L1、L2a、L2b、L2c）、Python 描述符门面与元数据（L3 的 Python 部分，含构造器参数的声明期归一化调用）、表达式前端与站点编译（L4）、L7 的 Python 侧 helper（`neoconstruct._normalize` 归一化函数，由 L7 归一化门调用）。
- **原生扩展**：描述符 Rust pyclass 数据载体（L3 数据载体）、编译入口/计划/类绑定/Schema 编译（L5a、L5b）、节点/VM/Stream/Context/Path（L6a–L6d）、CPython 互操作/异常诊断/回调端口/归一化门（L7；其 Python helper `_normalize` 在 Python 包内）。

**说明**：同一实现文件可能承载多个责任单元；按 COR-02，每个责任单元必须有唯一主层并在实现映射中分别列出。文件级源码路径、行号、当前归属与差距不在本规范正文；见[实现证据](architecture-evidence.md)。L3 逻辑层横跨 Python 包与原生扩展（数据载体），这是 7.1 的容器例外。

## 6. 运行时视图

### 6.1 类定义与编译（声明 → 执行计划）
1. **L1/L2a（类体声明）**：`field(...)` 返回字段声明并在 `@dataclass` 生成 `__init__` 前收集；**2. L2b（宏展开，若适用）**：`AlignedStruct`/`Timestamp` 等展开为已有描述符、dataclass 与 L2c Adapter 接口，不生成隐藏 Rust 节点；**3. L2a（字段整理）**：收集字段名/描述符/模式/默认值与字段引用，形成有序 `FieldSpec`。
4. **L3（描述符元数据）**：提供 `ConstructorSpec`、站点/子槽位/值策略（`Bytes(count)` 的 `length` 是 `ExprSite`）；Python 门面在构造器内完成声明期参数归一化（int/bytes/集合/callable → 规范值，经 L7 helper `_normalize`；失败在构造器抛出，编译器不接触用户对象，DEC-18）；**5. L4（表达式前端与编译）**：绑定 `FieldId`/槽位并降级为站点程序（op、env/site、栈深），做作用域/运算符/类型检查。
6. **L5a（编译入口）**：把 Python 输入转换为 owned 编译数据并调用 L5b，不按简单类名字符串分派；**7. L5b（Schema 编译/降级）**：校验字段/模式/站点，按 `ConstructorId` 调用族 builder，生成 Node、`NodeMeta`、`FieldPlan`、`PlanSummary` 与不可变 `ExecutionPlan`（不解析字节、不调用回调）。
8. **L5a（发布与绑定）**：包装计划句柄并绑定用户类（类→句柄强、句柄→类弱/入口令牌）；L2a 依据 `InitDefault` 配置 `@dataclass` 字段，正常生成 `__init__`；类型前向引用按 DEC-11；**9. L2a/L5a（声明协议校验）**：校验 `@dataclass`；`InitVar`、带参 `__post_init__`、不支持的 `slots=True` 被拒绝；parse 绕过 `__init__`、只调用无参 `__post_init__`。

### 6.2 parse（含 Adapter 与 `__post_init__` 回调）
1. **L1 → L5a（入口）**：`Packet.parse(data)` 在 L1 把 bytes-like 输入归一化为精确 `bytes`（经 L7 helper `_normalize.to_bytes`；不接受 bytes-like 的类型在 L1 抛出），再转交 `_parse_raw`；`data` 借用仅限本次调用；L5a 取得计划并创建 ParseStream/Context/Path（L6d）。**2. L5a → L6b（根节点）**：调用根节点 parse；**3. L6b（Struct 与字段循环）**：经 L7 创建实例并取得 dict，按 FieldPlan 处理，L6a 原子节点从 L6d 读取。**4. L6b + L6d（写入）**：RW/RO 写入 dict 并以 owned clone 写 EnvFrame 槽位；WO 只消费字节；槽位不借用 dict。
5. **L6b → L6c（表达式求值）**：`Bytes(count)` 以当前 EnvFrame 求值 `GetInt`；VM 不按名查 dict、不调用 Python；字段值为非精确内置对象时，L6 只把它交 **L6 → L7 归一化门 → L7 Python helper `_normalize`**：类型不支持（Mismatch）→ 节点 DataMismatch（`Select`/`Peek` 可重试）；协议内异常 → Host/Control/User 分类（不重试）；Rust 不对非精确对象执行协议。**6. L6b → L7 → Python 用户代码（L2c Adapter 回调）**：Adapter（Python 接口属于 L2c）经 `call_user` 调用 `_decode`；L7 分类异常（isinstance/子类、BaseException 直通、普通异常 cause）；context 为只读快照/投影（DEC-10）。**7. L5a/L6b → L7 → Python（`__post_init__`）**：经 `call_user` 调用无参钩子；`CancelParsing` 由 parse 顶层转 `None`，`ExplicitError` 上升。**8. L5a → L1（返回）**：L5a 把实例/异常交回 L1；Context/Stream/Path 在返回或错误时释放 owned 引用。

### 6.3 build（含 Adapter 回调）
1. **L1 → L5a（入口）**：`instance.build()`；L5a 取得计划并创建 BuildStream/Context/Path；**2. L5a → L6b（根节点）**：调用 `plan.root.build(...)`，只使用 Stream/Context/Path 与计划元数据；**3. L6b（值解析与槽位）**：按 FieldPlan 执行 `ValuePolicy`（Instance/Const/Default/Rebuild/Computed/Tell/Void/Control/Conditional/Index），有效值写 owned 槽位；**4. L6b → L6c（表达式）**：长度/条件/对象站点以槽位求值，对象经 `GetField`/等价对象站点读取，不在 VM 做对象算术；实例字段值为非精确内置对象时经 **L6 → L7 归一化门**（`_normalize`）：Mismatch → 节点 DataMismatch，协议内异常 → Host/Control/User。
5. **L6a/L6b（编码）**：原子节点编码值并向 L6d BuildStream 写字节/位；复合节点编排；位置只经 L6d 流 API 更新。**6. L6b → L7 → Python 用户代码（L2c Adapter 回调）**：Adapter 字段经 `call_user` 调用 `_encode`；异常处理同 parse；`__post_init__` 是 parse 完成钩子，build 不调用。**7. L6d → L5a → L1（返回）**：L6d 输出字节，L5a 返回 bytes；build 将 `CancelParsing` 按异常传播而非转 `None`。

### 6.4 嵌套、循环与状态
- **嵌套 StructRef**：StructRef 节点经 L5a 的类令牌/`SchemaResolver` 取得内层计划；内层有独立 ExprEnv/实例，不隐式读外层字段；不通过节点强持类。
- **循环（RepeatUntil）**：循环帧绑定 `IterElement`/`IterIndex` 虚拟槽位；L6c 在绑定后环境求值终止表达式；RAII 在正常/提前返回/错误时恢复或清除；不覆盖用户字段槽位。
- **包装器**：子环境可使用只读父环境；不复制整份父槽位、不写回父环境。Snapshot/Context 规则：表达式读 owned 槽位快照；回调 context 是只读投影；`Select`/`Peek` 候选失败回滚 Stream 与 Context（槽位/投影），成功候选提交。

### 6.5 并发与失败
- 计划不可变，可在 GIL 约束下共享；每次调用独立 Context/Stream/Path，不在调用间共享可变状态。
- 错误通过 `ConstructError` 返回并在入口转对应 Python 异常；正常错误路径不 panic，不留下半构造槽位或可变全局状态；`BaseException` 不包装、不吞。
- 顶层 `CancelParsing`：parse 顶层返回 `None`；build 传播。`Select`/`Peek` 只重试 DataMismatch；Program/Control/Host/User 传播；`SelectError` 默认只含 base message/path/类别（DEC-09）。

**层标签覆盖**：6.1–6.5 的层标签/条目覆盖 L1–L7、L2a/L2b/L2c、L5a/L5b、L6a–L6d（L2b 见 6.1 步骤 2；L2c 见 6.1 步骤 2 与 6.2/6.3 步骤 6）。该覆盖是 COR-01 的检查对象。

## 7. 部署与构建视图

### 7.1 容器视图（C4 Container 风格）
Python 进程内有 `neoconstruct` Python 包（L1、L2a–L2c、L3 的 Python 部分、L4、L7 的 Python helper `_normalize`）与 `neoconstruct._neoconstruct_core` Rust 扩展（L3 的 Rust pyclass 数据载体、L5–L7），另有 CPython 运行时（对象系统/GIL/模块加载）作为平台。

| 容器 | 内容/对应层 | 职责 | 技术 | 接口 |
|------|-------------|------|------|------|
| `neoconstruct` Python 包 | L1、L2a–L2c、L3 的 Python 描述符/前端部分、L4、L7 的 Python helper `_normalize` | 用户面、声明与扩展、描述符门面、表达式前端、Python 侧归一化 helper（供 L7 归一化门调用） | Python 源码；不含 L3 的 Rust pyclass 本体 | 公开 Python API；调用扩展编译/执行入口 |
| `_neoconstruct_core` 扩展 | **L3 的 Rust pyclass 数据载体** + L5–L7（L7 的 Rust 侧：两扇门/分类表） | 承载 L3 数据载体（仅数据/编译输入，无节点/执行语义）、编译、计划、执行、CPython 互操作 | Rust + PyO3 + Cargo/maturin | 内部 PyO3 函数/方法（`compile_schema`、`CompiledSchema` parse/build）以及 L3 数据载体的构造/属性访问（显式例外） |
| CPython 运行时 | 平台 | 对象、GIL、异常、模块加载 | CPython | C API/PyO3 |

系统没有独立服务、数据库、消息队列或网络监听；数据只以内存中的字节串/对象进出。**容器例外**：L3 横跨两个容器——Python 包提供描述符门面/前端，原生扩展提供不可变 Rust pyclass 数据载体；这些 pyclass 仅作描述符数据/编译输入。FFI 的编译/执行数据面入口仍是 L5a 的编译入口、`CompiledSchema` 的 parse/build 与句柄（L5a）；L3 数据载体的构造/属性读取及 Python/CPython 类型转换是显式数据面例外（COR-03）。

### 7.2 构建与发布流水线
- Cargo/maturin 锁定依赖、固定环境可复现，平台/CPython 矩阵由 CI 验证；wheel 同时包含 Python 源码与可加载扩展，不含测试中间件/基准/缓存；兼容门槛为现有公开 API、线格式、错误契约测试与参考实现 parity/system 通过（命令见[测试策略](testing.md)、[贡献指南](../CONTRIBUTING.md)）。

### 7.3 运行环境与配置
- 支持 CPython 3.10–3.13 的平台相关非 abi3 扩展（C-01）；可选依赖见[功能覆盖](features.md)。运行时无 schema/行为配置开关；测试环境变量只影响开发/测试。扩展缺失、ABI 不匹配或异常类初始化失败时，`import neoconstruct` 必须立即失败、给出可操作构建/安装提示（DEC-08）。

## 8. 横切概念

| 编号 | 概念 | 必须遵循的规则 | 详细设计 |
|------|------|----------------|----------|
| XC-01 | 错误模型 | 内部只返回 `ConstructError`（或直通宿主异常）；带 path 与 DataMismatch/Program/Control/Host/User 类别；显式用户回调经唯一 `call_user`、非精确值经归一化门；Explicit/Cancel 按子类型保真；BaseException 不包装/不吞；普通异常保留 cause；Select/Peek 只重试 DataMismatch，`SelectError` 默认只含 base message/path/类别；不得按消息子串分类 | [所有权设计](design/ownership-and-ffi.md)第 5、8 章；[API 参考](api/README.md)；DEC-06/09 |
| XC-02 | 所有权与 GC | 跨调用保存值必须 owned；借用只在调用栈内；槽位由自身保活；GC 不可见强引用环必须消除或有 GC 协议；计划不持用户类强引用 | [所有权设计](design/ownership-and-ffi.md) |
| XC-03 | 表达式作用域 | 每站点唯一；作用域编译期确定；字段引用是槽位；静态参数位上的常量整数参数不是 ExprSite（spec 声明的表达式型参数除外）；对象读取与整数运算分离；按名读取与表达式共享可见性；VM 资源上限编译期检查 | [表达式设计](design/expressions.md)；DEC-04/13 |
| XC-04 | 单一事实源与穷尽 | 构造器事实只在 ConstructorSpec；节点元数据构造时产生；语义判断穷尽枚举或由 spec 派生；禁止第二份手写镜像与语义通配 | [描述符设计](design/descriptors-and-extensibility.md) |
| XC-05 | 不变性与并发 | 计划只读；每次调用独立 Context/Stream/Path；计划多调用共享；GIL 下不并发访问 Python 对象 | 第 5–6 章；[所有权设计](design/ownership-and-ffi.md) |
| XC-06 | 诊断与可观测性 | 错误定位到字段/站点/原因；path 可读；不得以吞异常实现容错；Select 全部失败报带 path 的 `SelectError`（默认不保留候选链）；Probe 的 stdout 是已文档化契约（不列为缺陷） | [表达式设计](design/expressions.md)第 8 章；[所有权设计](design/ownership-and-ffi.md)第 5 章 |
| XC-07 | 兼容性与版本 | 公开 API/线格式/错误类别以 API 参考与验收标准为准；内部伪代码不是第三方 ABI；错误文案不逐字契约；parity 已知分歧必须登记（QA-06/AC-ARCH-08）；非 abi3/PyO3 见 DEC-16 | [API 参考](api/README.md)、[验收标准](acceptance-criteria.md) |
| XC-08 | 安全与输入信任 | 不可信字节/对象/回调输入必须经长度、边界、范围、类型校验；不得越界、UB 或 panic；只有审查过的热点允许 `unsafe` 并带 SAFETY 说明 | 3.3、[表达式设计](design/expressions.md)第 11 章 |

## 9. 架构决策（DEC）

> 每个 DEC 以紧凑 ADR 记录：决策与理由、备选与主要后果、受影响 AD 元素、相关关注点、QA/AC 与状态。完整论证由对应 concern/约束支撑；未决项（DEC-11）不是规范义务。DEC 表同时承担 42010 与 DEC→AD/CN/QA/AC 追溯。

| DEC | 决策与理由 | 备选与主要后果 | 受影响 AD 元素 / 相关 CN / QA、AC | 状态 |
|-----|------------|----------------|-----------------------------------|------|
| DEC-01 编译一次、执行多次 | 类创建时编译不可变执行计划（节点树、字段计划、摘要）；执行只读。理由：可重复/可共享、热路径稳定、错误早现 | 弃每次解释、可变计划补丁、一次性代码生成；代价是编译期复杂度和声明变更需重编译 | L4、L5a、L5b、L6；ExecutionPlan/FieldPlan/PlanSummary；V-03/V-04；CN-05/06/08；QA-01/06；AC-ARCH-01/07 | 已接受 |
| DEC-02 Python 表达意图，Rust 执行 | Python 负责声明/表达式 AST/回调；校验、降级、编解码与热路径在 Rust。理由：开发体验与性能/安全的边界 | 弃纯 Python 实现和全 Rust API；代价是跨语言协议与回调成本 | L1–L7；Python/Rust 容器、编译/执行分层；V-02/V-03/V-04；CN-01/02/05/06；QA-01/06；AC-ARCH-01/07 | 已接受 |
| DEC-03 单一 ConstructorSpec 注册表 | 每个构造器只有一份稳定 ID、参数、站点、子槽位、值策略、族/builder 元数据；编译按 ID 分派。理由：消除类名/属性猜测与双源漂移 | 弃类名字符串分派与代码生成式描述符；代价是迁移期注册表与覆盖测试 | L3、L4、L5b；ConstructorSpec/ConstructorId；V-03/MK-03；CN-06/07；QA-04/07；AC-ARCH-05 | 已接受 |
| DEC-04 显式表达式作用域与 owned 槽位 | 每个表达式绑定唯一 ExprEnv/ExprSite，字段引用编译期变为 SlotId；运行期槽位 owned，可选不逃逸 EvalView。理由：可静态检查、生命周期可证明 | 弃运行期 eval/隐式继承/借用指针；代价是槽位引用计数成本 | L3、L4、L6c、L6d；ExprEnv/ExprSite/ExprProgram/EnvFrame；V-04/V-05；CN-04/05/06；QA-02/05；AC-ARCH-02/04 | 已接受 |
| DEC-05 计划/类解耦与弱引用 | 计划不持用户类强引用；类→句柄强、句柄→类弱或入口令牌；嵌套经 SchemaResolver 弱解析；无法拆环时实现 GC 协议。理由：避免 GC 不可见强环 | 弃强缓存和不可控 GC 清理；代价是类令牌/解析器与生命周期测试 | L5a、L5b、L6b、L7；ExecutionPlan/CompiledSchema/SchemaResolver/StructRef；V-03/V-05；CN-03/04/06/08；QA-03；AC-ARCH-03 | 已接受 |
| DEC-06 统一 call_user 与异常保真 | 所有用户回调经 L7 call_user；按 Python isinstance/子类语义识别 Explicit/Cancel；BaseException 直通；普通 Exception 包装并保留 cause。理由：控制流不被降级、原因可追踪 | 弃节点局部 map_err/消息子串/精确类指针；代价是回调清单与参数化测试 | L6、L7；call_user/CallSite/异常映射；V-04/V-06；CN-04/07/08；QA-05；AC-ARCH-04 | 已接受 |
| DEC-07 元数据单源与穷尽 | NodeMeta/PlanSummary/ValuePolicy 由构造派生；op/错误映射单源；语义判断穷尽枚举。理由：漏接可检测，禁止第二份手写镜像 | 弃手写 has_expressions/ValueKind 通配/双 opcode 表；代价是迁移与覆盖测试 | L3、L4、L5b、L6；NodeMeta/PlanSummary/ValuePolicy/op 表；V-03/V-04；CN-06/07；QA-04/07；AC-ARCH-05 | 已接受 |
| DEC-08 扩展硬依赖、fail-fast 导入 | 扩展缺失、ABI 不匹配或异常类初始化失败时 import 立即失败并给出可操作提示；不保留半可用状态或第二套编译实现。理由：错误早、可诊断 | 弃宽松导入/纯 Python 降级；前向引用不由本决策承诺，见 DEC-11；代价是安装期硬依赖 | L5a、L7；导入契约、编译入口、容器依赖；V-02/V-03；CN-02/08/09；QA-08；AC-ARCH-06 | 已接受 |
| DEC-09 错误分类学与容错策略 | 唯一分类表 DataMismatch/Program/Control/Host/User；Select/Peek 只重试 DataMismatch；`SelectError` 默认只含 base message/path/类别、不保留候选链（候选诊断须显式 opt-in，不承诺）；其他类别传播。理由：不吞程序/控制流/宿主异常，错误对象轻量 | 弃“除 Explicit 外都吞”与消息判断；弃默认候选链（构造/格式化成本与对象体积）；代价是既有行为变更与参数化测试 | L6b、L7；ErrorCategory/SelectError；V-04/V-06；CN-03/04/07；QA-02/05；AC-ARCH-04/10 | 已接受 |
| DEC-10 Context 单一权威、只读投影与回滚 | owned 槽位是编译消费者唯一权威；可见映射是只读投影；Adapter context 形态一致；Select/Peek 失败回滚 Stream 与 Context；按名读取与表达式同可见性。理由：防止实例值/表达式值不一致 | 弃 dict/槽位双权威、活 dict 写穿；代价是 API 语义收敛与回滚成本 | L6b、L6d、L7；Context/EnvFrame/投影/回滚；V-04/V-05；CN-03/04/05/07；QA-02/05/06；AC-ARCH-02/04/10 | 已接受 |
| DEC-11 类型前向引用的产品决策（待决策） | 是否支持及语法待定。理由：当前无公开表达入口、lazy 生产不可达，不应作为承诺。决策前不得把延迟解析作为规范义务；若支持须先定义惰性语法、计划发布时间与单管线 AC；若不支持须删除机制/测试并修正文档 | 支持需新语法/单管线；不支持则删机制并修文档；继续保留死代码不采用 | L2a、L5a、L5b、L6b；lazy/UnresolvedReference 入口；V-07；CN-06/08/10；无已接受 AC，开放项见 evidence | 待决策 |
| DEC-12 描述符独立执行：本基线不支持 | 本基线明确不支持任何描述符对象独立 parse/build；唯一入口是 StructMixin/BitStructMixin 的 parse/build，Adapter 仅嵌入后经 L7 回调。理由：消除 Adapter 独立/嵌入双语义 | 统一所有描述符独立编译成本高，保留双语义不采用；代价是清理文档/错误信息 | L1、L2c；描述符执行 API/文档契约；V-08；CN-01/06/08；QA-06/接口评审 | 已接受 |
| DEC-13 常量整数参数不是 ExprSite | 长度/计数等静态参数位（如 `Bytes(length)`、`Array(count)`）上的编译期整型常量是静态参数，不生成 ExprProgram、不置 uses_expr/expr_derived、不改变字段默认值/必填性；只有字段引用/表达式 AST，或构造器 spec 明确声明的表达式型参数（如 `Default.value`、`Rebuild`/`Computed`/`Check.func`、`IfThenElse`/`StopIf.cond`、`Checksum.start/end`）上的常量，才构成站点（FR-EXPR-13）。理由：避免常量把字段变成可选并触发整 Struct 表达式路径 | 弃“所有整数参数都编译为 Const 程序”；代价是常量/字段引用默认值矩阵测试 | L3、L4、L5b、L6；ExprSite/ValuePolicy/InitDefault/常量路径；V-03/V-04；CN-05/06/08；QA-04/07；AC-ARCH-05 | 已接受 |
| DEC-14 声明协议校验 | 编译期或首次使用前校验 @dataclass；InitVar、带参 __post_init__、不支持的 slots=True 以带原因错误拒绝；parse 绕过 __init__，只调用无参 __post_init__。理由：声明错误早可诊断 | 弃静默可用/仅运行期 TypeError；成本是负例测试与错误信息；不支持完整 InitVar 语义 | L2a、L3；字段声明/@dataclass 集成/编译校验；V-03/V-08；CN-06/07/08；QA-05/06 | 已接受 |
| DEC-15 sizeof 与静态大小计算的 GIL 边界 | sizeof/大小计算接受 py/Context，或由 L5a/L5b 在计划构建期解析嵌套类型得 plan 级 static_size；无法确定时显式未知、不预分配；公共 sizeof API 另行决策。理由：嵌套 StructRef 大小自洽 | 弃无 GIL 签名/虚假预分配；代价是接口与基准工作 | L5a、L5b、L6；sizeof/static_size/预分配；V-04/V-06；CN-05；QA-01；AC-ARCH-07 | 已接受 |
| DEC-16 CPython ABI 与 PyO3 策略 | 保持非 abi3，支持 CPython 3.10–3.13，每版本/平台独立 wheel，锁定验证过的 PyO3 0.22 系列；升级或转 abi3 须独立 DEC 与矩阵。理由：明示 wheel 矩阵、升级成本与 unsafe 热点 | 转 abi3 可缩小矩阵但需证明性能；追新 CPython 须单独评估；不把升级当顺手修改 | L5a、L6d、L7；CPython/ABI、wheel 容器、PyO3 依赖；V-02/V-07；CN-02/08/09；QA-01/08；AC-ARCH-06/07 | 已接受 |
| DEC-17 可执行质量门禁 | QA 对应可执行自动门禁或明确人工审查：GC weakref、回调异常参数化（子类/BaseException/cause）、固定环境性能预算、parity 分歧登记；失败阻断；未建门禁列差距。理由：质量属性可执行、可阻断回退 | 弃只引用指标文档/一次性检查；代价是 CI/基准基础设施与豁免负责人；只做 nightly 不够阻断 | 全部层（治理）；QA/AC/门禁/证据治理、parity 登记；V-06/V-07、COR-04/07；CN-03/05/07/08/10；QA-01/02/03/05/06/07/08；AC-ARCH-01/03/04/07/08 | 已接受 |
| DEC-18 值契约与归一化门 | Rust 只对精确内置对象执行协议；非精确值由 Python 归一化（声明期在构造器、运行期经 L7 归一化门）；L7 只保留 `call_user` 与 `normalize` 两扇门与一张分类表；Mismatch=DataMismatch，协议内异常=User/Control/Host。理由：协议适配进 Rust 使入口清单开放，“是否执行用户代码”不能在 Rust 判定 | 弃“Rust 逐点适配协议并判断是否用户代码”与“只接受精确内置”；代价是归一化模块、构造器归一化改造与公开构造器形态变化（parity 登记） | L1、L3、L5b、L6、L7；`_normalize`/归一化门/`CallSite`；V-03/V-04/V-05；CN-04/05/08；QA-02/05/06；AC-ARCH-11、AC-IFC-01–07 | 已接受 |

## 10. 质量需求与验收场景

### 10.1 质量需求

每项 QA 的验证必须对应可执行的自动门禁（CI 或固定 nightly job）或明确人工审查；仅“参见测试/性能文档”不构成验证。门禁须固定环境/依赖、给出阈值或失败基线、记录豁免与负责人；未建立的门禁是差距，现状见[实现证据](architecture-evidence.md)。

| 编号 | 质量属性 | 场景与可度量响应 | 验证方法 |
|------|----------|------------------|----------|
| QA-01 | 性能 | 对代表性结构（大数组、嵌套、表达式、循环），在固定环境/基准下 parse/build 吞吐达到[性能](performance.md)门槛；敏感变更报告对照，不得未说明回退 | 固定环境/依赖的自动 CI 或 nightly 基准 job + 回归预算/豁免/负责人；[基准套件](../bench/README.md)、[性能](performance.md) |
| QA-02 | 安全/内存 | 任意输入字节（截断、超大计数、恶意对象/回调）返回构造错误或完成，不崩溃/越界/UB；GIL 约束下并发/重入不破坏每次调用 Context 隔离 | Rust/错误路径/压力/fuzz + 并发/重入用例；[验收标准](acceptance-criteria.md) |
| QA-03 | GC/资源 | 动态创建并丢弃用户类/句柄后，重复 gc.collect() 回收类（weakref 失效），重复定义/丢弃不线性泄漏（普通类、AlignedStruct、含 Adapter、嵌套 StructRef） | CI 门禁中的 weakref + 多次 gc.collect() 生命周期回归，失败即阻断 |
| QA-04 | 可扩展性 | 新增带表达式构造器只改 ConstructorSpec、族 builder、Node、Python 门面和测试；不改全局 has_expressions/ValueKind/_EXPR_SLOT_NAMES 镜像 | 注册表双向覆盖/扩展检查清单（CI 覆盖测试）；评审 |
| QA-05 | 可诊断性 | 失败带可区分错误类别、字段/索引 path；Explicit/Cancel 子类、BaseException、普通异常及 __cause__ 按 DEC-06/09；表达式错误定位站点；`SelectError` 带字段 path（默认无候选链） | CI 门禁中的参数化回调异常/分类/SelectError 契约测试；错误路径测试 |
| QA-06 | 兼容性 | 公开 API、线格式、错误类别契约有效；parity/system 通过；已知差异与限制保留或显式更新；已知 parity 语义分歧在唯一登记表记录并关联 DEC/测试 | [API 参考](api/README.md)、[验收标准](acceptance-criteria.md)；兼容性差异登记检查 |
| QA-07 | 可维护性 | 语义决定不依赖通配分支或消息子串；每个构造器/节点/op/错误在注册表或映射中恰有一条登记；覆盖测试对缺登记失败 | CI 覆盖测试 + 编译期穷尽检查 + 评审 |
| QA-08 | 构建/部署 | 受支持 CPython 版本的 wheel 可构建并可加载；扩展缺失、ABI 不匹配或异常类初始化失败时导入立即给出可操作错误 | CI 构建矩阵 + 导入失败测试；支持矩阵见 DEC-16 |

### 10.2 验收场景

| 编号 | Given / When / Then | 关联 |
|------|----------------------|------|
| AC-ARCH-01 | Given 代表性构造器声明，When build 后 parse，Then 值/字节/错误语义符合 API 契约且参考实现 parity 通过 | QA-01、QA-06 |
| AC-ARCH-02 | Given 含长度/条件表达式、超过 16 字段的结构与引用 Index/Element 的 RepeatUntil，When parse/build 且索引 >256，Then 结果正确、无生命周期错误 | QA-02、QA-04 |
| AC-ARCH-03 | Given 动态定义并持实例的类（含 AlignedStruct、Adapter、嵌套 StructRef），When 删除外部引用并反复 gc.collect()，Then 类弱引用失效、无 GC 不可见强环；该场景必须作为 CI 门禁 | QA-03 |
| AC-ARCH-04 | Given 回调在 Adapter/post-init/hashfunc/factory/Enum/Hex/属性读取等路径抛出 Explicit/Cancel 子类、KeyboardInterrupt、SystemExit、普通 ValueError，When parse/build 及 Select/Peek 候选，Then 子类控制流保真、BaseException 原样传播、普通异常带 path/site 和 cause、`SelectError` 只含 base message/path/类别且无 `candidates` 属性；必须作为 CI 门禁 | QA-05 |
| AC-ARCH-05 | Given 仅按扩展清单新增一个测试构造器，When 编译并运行覆盖测试，Then 无需改全局镜像；删除任一注册/元数据条目使覆盖测试失败 | QA-04、QA-07 |
| AC-ARCH-06 | Given 在受支持 CPython 上安装 wheel，When 导入并执行代表性 parse/build，Then 成功；扩展缺失/ABI 不匹配/异常初始化失败时导入立即失败并给出可操作消息 | QA-08 |
| AC-ARCH-07 | Given 一次性能敏感重构，When 运行固定环境/依赖的自动 CI 或 nightly 基准 job，Then 可复现且无未说明回归；owned 引用计数成本按设计记录（低于预算或带负责人豁免） | QA-01、QA-06 |
| AC-ARCH-08 | Given 任一已知 parity 语义分歧（如 context 快照、错误/取消策略），When 运行兼容登记/评审，Then 唯一登记表有条目、关联 DEC/理由/测试并与 API 文档一致；未登记差异不得作为兼容发布 | QA-06 |
| AC-ARCH-09 | Given GIL 约束下并发调用同一只读计划及回调重入 parse/build，When 运行并发/重入测试，Then Context/Stream/Path 隔离、计划不被修改、无共享可变状态破坏；纳入自动门禁 | QA-02 |
| AC-ARCH-10 | Given 一个含表达式与一个仅原子字段的 Struct，When 经 Adapter 读 context 或在 Select 候选失败后检查实例/表达式值，Then context 形态一致、失败候选流与 Context 全部回滚、实例字段与槽位一致、父环境按名读取与表达式可见性一致 | QA-02、QA-05 |
| AC-ARCH-11 | Given 非精确类型的字段值/构造器参数（`int` 子类、`IntEnum`、`__index__`/`__buffer__` 对象、生成器）及其协议方法抛出 `KeyboardInterrupt`/`ExplicitError`/`ValueError`，When 构造、parse/build 及 Select/Peek 候选，Then Rust 不执行协议：类型不支持为 DataMismatch（可重试）、协议内异常为 Host/Control/User（不重试、带 cause），声明期错误在构造器抛出；静态门禁（禁用协议 API/协议字符串/隐式 `From<PyErr>` 只允许在 L7 固定文件）通过 | QA-02、QA-05、QA-06 |

## 11. 风险与技术债

| 编号 | 风险或技术债 | 影响 | 缓解或处置 | 触发条件 |
|------|--------------|------|------------|----------|
| R-01 | owned 槽位写入的引用计数成本影响循环热路径 | 吞吐下降 | 接受为正确性代价；仅在基准证明必要时引入不逃逸 EvalView；不回退借用指针 | 性能门禁与评审 |
| R-02 | GC 协议与共享计划交互复杂；清理可能影响其他持有者 | 内存安全/泄漏 | 优先计划/类解耦与弱引用；必须 GC 时明确共享边界并测试多持有者 | 无法拆环时 |
| R-03 | Python/Rust 的 ID、站点、子槽位或 op 表漂移 | 静默错误/运行期失败 | 单源声明 + 双向覆盖/初始化校验；新增项检查清单 | 构造器/op 变更 |
| R-05 | FFI/unsafe 热点、用户数据 panic 或重入 | 崩溃/UB | 审查 unsafe 与 SAFETY；输入返回 Result；禁止对易变数据 expect；fuzz/压力测试；重入独立 Context | 安全评审与测试 |
| R-07 | 用户回调点遗漏统一边界 | 控制流被降级 | 回调清单 + 覆盖测试；静态审查所有 Rust→Python 调用 | 新增回调点 |
| R-08 | 类型前向引用是开放决策；lazy 机制/测试与生产入口不匹配 | 误导/维护负担 | 按 DEC-11 先决策；不支持则删除并修文档，支持则先定义语法与单管线 AC | DEC-11 决策 |
| R-09 | 错误语义收敛（isinstance 子类、BaseException、cause、Select 策略）改变既有行为 | 控制流被降级/兼容回归 | DEC-06/09 + 参数化测试 + API 变更评审 | 迁移/发布 |
| R-10 | Context 双权威/Adapter 三形态/候选不回滚导致实例值与表达式值不一致（目标设计落地后已消解；当前仅作为回归风险保留） | 数据不一致/用户可观察差异 | DEC-10 的槽位权威、单一映射、候选回滚（已实现，见实现证据 AR-08/09/10）；回归测试与 parity 登记 | Context/Select 变更 |
| R-11 | 静态参数位（长度/计数）的常量整数被当表达式导致字段 Required→Optional、整 Struct 走表达式路径 | 默认值/性能/实例化行为变化 | DEC-13；常量 vs 字段引用默认值矩阵测试 | 编译/默认值迁移 |
| R-12 | 声明协议未校验导致静默或运行期失败 | 声明错误晚/不可诊断 | DEC-14 的编译/首次使用校验与负例测试 | 声明/装饰器变更 |
| R-13 | sizeof 无 GIL、嵌套 StructRef 恒 Unknown、无公共 API（DEC-15 已落地 sizeof(py,ctx)，仅作回归风险；公共 API 仍不开放） | 性能宣称/能力缺失 | DEC-15 的 sizeof(py,ctx)/plan 级 static_size 设计；基准评估 | 性能/大小计算变更 |
| R-14 | 性能/GC/异常穿透自动门禁仍缺；并发/重入已有 GIL 约束测试，独立 CI job 仍缺 | 回退/控制流缺陷无法阻断 | DEC-17 + QA/AC 门禁建设；现状见 evidence | 每个发布周期 |
| R-16 | 非 abi3/PyO3 升级、CPython 3.14/free-threading 是必然变化轴 | 构建矩阵/性能/兼容 | DEC-16：升级/转 abi3 必须独立 DEC 与完整矩阵 | 依赖/平台升级 |
| R-18 | CPython 互操作边界不完整（L7 仅部分隔离） | 审计点分散/错误分类遗漏 | DEC-06/17 与 L7 实体化；现状清单/allowlist 见 evidence | 每个新节点/回调点 |

> 风险编号沿用历史分配；R-04/06/15/17 等空洞不代表遗漏，也不复用旧编号。

## 12. 术语

| 术语 | 定义 |
|------|------|
| 视点 / 视图 | 视点是一套约定（关注点、元素、关系、约束）；视图是按视点产生的实际描述（本文的章节/图/表）。 |
| 描述符 / 构造器 | 声明二进制结构或值变换的 Python 对象；`Descriptor` 是门面，`ConstructorSpec` 是其编译期元数据。 |
| `ConstructorSpec` / `ConstructorId` | 每个构造器的单一机读声明（族、参数、站点、子槽位、值策略、builder/门面信息）及稳定语义标识（不是 Python 类名）。 |
| `ExprSite` / `ExprEnv` / `ExprProgram` | 表达式消费点及其唯一站点 ID/期望类型；编译期作用域（槽位与可选只读父环境）；编译后的 op 序列、env/site、最大栈深等元数据。 |
| `ExecutionPlan` / `CompiledSchema` | 不可变执行计划（节点树、字段计划、摘要；不持用户类强引用）；绑定用户类的 Python 句柄（计划 + 类弱引用/入口令牌）。 |
| `call_user` / `CallSite` | Rust→Python 用户回调的唯一调用/错误分类入口及调用点类别标签；按 isinstance/子类语义识别 Explicit/Cancel，BaseException 直通，普通 Exception 包装并保留 `__cause__`。 |
| 错误分类学 / `ErrorCategory` | L7 唯一分类：**DataMismatch**（候选可重试的不匹配，含输入类型不支持 Mismatch）、**Program**（不可重试的程序/编译/表达式不变量）、**Control**（Explicit/Cancel 及子类）、**Host**（非 Exception 的 BaseException）、**User**（回调或归一化器内的普通异常，包装后不重试）。Select/Peek 只重试 DataMismatch（DEC-09）。 |
| 规范值 / 归一化门 / Mismatch | **规范值**：精确内置对象或 opaque 对象，L5b/L6 只接收此形态；**归一化门**：L7 `normalize`，L6 对非精确对象唯一允许的操作，内部只调用包内 Python 归一化函数；**Mismatch**：类型不支持/协议不存在的判定结果，是节点的 DataMismatch 错误而非异常（DEC-18；[接口契约设计](design/interface-contract.md)）。 |
| Context 权威 / 投影 / 回滚 | 对编译消费者，owned 槽位是唯一权威；实例/回调映射是投影；Adapter context 为形态一致的只读快照/投影；Select/Peek 候选失败回滚 Stream 与 Context（DEC-10）。 |
| owned / borrowed | owned 持有强引用（`Py<T>`，clone 增计数、drop 释放）；borrowed 仅在当前调用/GIL 作用域内借用（`Bound<'py,T>`）。 |
| 前向引用（表达式/类型） | 同层后序字段引用编译期必须拒绝；类型前向引用（引用尚未定义的嵌套类型）当前无公开表达语法，是否支持由 DEC-11 决定，决策前不作为义务。 |

## 附录 B（非规范）：42010 架构描述符合性自查（非第三方认证）

> **目的与边界**：本附录是设计基线文档对 ISO/IEC/IEEE 42010:2022 概念/结构要素的文档自查，不是第三方认证、正式合规审计或“通过 42010”的声明；不复制标准全文，也不声称覆盖标准每一项规范性要求。42010 不规定固定模板、章节或媒体。原实现现状/审计附录已迁至 [architecture-evidence.md](architecture-evidence.md)（非规范），本文不承载 as-built 证据。
>
> **状态词**：**满足** = 所列位置有相应描述/规则且静态核对成立；**部分符合** = 只有部分成立或仍有静态不一致；**不满足** = 已知静态矛盾/缺失；**裁剪** = 已考虑但不适用，理由在所列位置；**未验证** = 需独立执行/第三方确认或自动门禁证据，本次未取得。复合状态按分号分开；不得把部分符合/不满足记为满足；“满足”不等于认证或实现已验证。

### B.1 42010 概念/结构要素自查表

| ID | 42010 概念/结构要素（本文理解） | 本文位置 / 证据 | 状态 | 说明 / 未验证项 |
|----|----------------------------------|------------------|------|------------------|
| SC-01 | AD 识别：标题、编号、版本、状态、所有者、读者、关联文档、修订 | 文档控制、修订记录；[docs/README](README.md) | 满足 | 版本 2.9；修订为摘要，无过程流水账 |
| SC-02 | AD 目的、范围、概览与阅读方式 | 1.1–1.5、4.1、5.1、第 6 章 | 满足 | 覆盖逻辑结构、运行时、构建/部署与横切；不重复 API/测试文档 |
| SC-03 | 识别利益相关者 | 1.3：S-01–S-06 | 满足 | 含应用/贡献者/维护者/发布/测试/AI 代理；无外部合同方，见 CN-11 裁剪 |
| SC-04 | 识别关注点并与利益相关者关联；常见 fundamental concerns 的适用性 | 1.3：CN-01–CN-12 覆盖表；用途、可行性、风险/影响、安全/隐私、性能、可维护性、可测试性、兼容、构建/部署、治理；隐私/合规/可用性的裁剪理由 | 满足（适用项；静态 pair 闭环已核查）；裁剪 | 每个适用项有利益相关者与 VP/view；S×CN→VP pair 闭环已静态核查（COR-06）；CN-11/12 不适用理由在 1.3；主要利益相关者列非穷尽 |
| SC-05 | 视点的目的、适用性、选择理由与边界 | VP-01–VP-08 规格的 rationale / 已知限制 | 满足 | 视点集合按进程内库裁剪；不声称覆盖所有可能视点 |
| SC-06 | 视点规格字段：名称/目的/框定关注点/利益相关者/model kinds/表示法/构造与分析方法/对应 view/已知限制 | VP-01–VP-08 规格表 | 满足 | 每个 VP 均有全部字段；V 登记与 VP 规格互链 |
| SC-07 | 模型种类定义及与视图的映射 | MK-01–MK-09 表；VP/V 的 MK 列；COR-09 | 满足 | 覆盖上下文/容器/分层/运行时/数据所有权/质量/决策/详细设计/术语；非形式化元模型 |
| SC-08 | 视图及视图组件；视图遵循视点/使用 model kinds | V-01–V-08 登记表（章节/主要组件/状态）；实际内容在 3、5–7、8、10、11、12 章与四篇特性设计 | 满足（设计基线；VP↔V 集合静态已核查）；实现未验证 | V-01–V-08 是现有内容登记；V-07 目标组件仅第 4、9 章与 DEC 追溯表；V-08 在特性设计文首登记；实现/as-built 见 SC-15 与 evidence |
| SC-09 | 对应关系与一致性规则、检查方法/证据、维护触发 | COR-01–COR-11 表；5.5 D 规则；1.3 覆盖表；COR-10 维护规则 | 满足（静态结构闭环已核查）；未验证（自动门禁/持续执行） | v2.4 修复 S/ST 命名、S↔VP↔V、L2b/L2c 层标签、L3 载体/容器/COR-02/03 等静态矛盾；v2.5 修复精简搬迁残留（G/C 逐条 ID、5.3、旧章节引用、旧层标签）；静态 ID/集合/引用检查通过（B.4）；逐条运行全部 COR 检查的自动门禁未建；COR-04/07 仍依赖 evidence 与未建门禁 |
| SC-10 | 架构决策与理由；决策到关注点/AD 元素的追溯 | 第 9 章 DEC-01–DEC-18（决策/理由/备选/后果/状态、AD 元素/CN/QA/AC） | 满足 | 理由在 DEC 行内；开放 DEC-11 不当作义务；无日期/过程日志 |
| SC-11 | 范围、环境与约束 | 1.5 非目标；第 2 章 C-01–C-08；第 3 章上下文；第 7 章运行/构建环境；C-01 CPython/非 abi3 | 满足 | 无单独“假设”清单（本行不声称覆盖假设）；无服务/网络/持久化，裁剪物理部署/容灾/运维；约束是设计输入 |
| SC-12 | 术语、定义与跨视图一致性 | 第 12 章术语、MK-09、COR-11 | 满足 | 中英术语/代码标识符混合；非形式化本体；术语变化触发 COR-11 |
| SC-13 | 架构描述语言/媒体/正式交换模型 | 本文采用 Markdown 表格/ASCII 图；依据表说明 | 裁剪 | 42010 不要求固定模板/媒体；未采用正式 ADL、工具链或交换模型；不构成对特定工具的合规声明 |
| SC-14 | 第三方认证 / 正式合规审计 | 无（本自查不是） | 未验证 / 不主张 | 仅设计基线文档自查；未委托第三方；不声称通过 42010；不复制标准全文 |
| SC-15 | 实现/as-built 与设计基线的一致性及验收证据 | [实现证据](architecture-evidence.md)（非规范）；[测试策略](testing.md)、[验收标准](acceptance-criteria.md)；验证门禁见第 10 章 | 未验证 | 设计目标是规范正文；实现/迁移/GC/性能/门禁仍有失败基线或未建立项；本文不把目标写成已实现 |
| SC-16 | 对应关系/结构的维护与再核查规则 | COR-10 维护触发、COR-11 术语、1.3 覆盖、B.3；文档校验约定 | 满足（文档规则；静态核对步骤已执行）；未验证（持续自动执行） | 结构/视点/证据变更时按 B.3 再核查；自动检查仍有限 |

### B.2 自查结论与边界
- **文档结构自查（v2.9）**：v2.9 仅修订 DEC-09 及相关 XC/QA/AC 的 `SelectError` 候选链表述，结构要素不变；v2.8 新增 DEC-18/D-14/ST-09/AC-ARCH-11 与第四篇特性设计登记，结构要素不变；S/ST 命名、S↔VP↔V 闭环、COR-01 的 L2b/L2c 覆盖、COR-02/03 的容器/L3 归属、V-07 组件边界已修复并通过静态闭环；v2.5 修复精简搬迁残留（C/G 逐条 ID、5.3 分层理由、旧章节引用、旧层标签、R 编号说明）通过 B.4 静态核对；v2.6 明确 L5a 入站端口与 L7 出站宿主端口的职责，v2.7 以层定义与分层理由表达，不改变结构要素。SC-01–SC-08、SC-10、SC-11、SC-12 的结构项成立或有裁剪。SC-09 的静态闭环已核查（B.4），但逐条自动执行未建，仍含未验证部分；SC-13 裁剪，SC-14/SC-15 未验证。结论是“目标架构文档结构已过静态自查”，**不是**认证、不是规则持续执行、不是实现已验证。
- **实现与证据/标准角色**：正文是目标设计；当前实现差距、失败基线、测量、开放项证据在 [architecture-evidence.md](architecture-evidence.md)（非规范），只能评估实现，不能反向定义目标；SC-15 保持未验证。本自查以 42010 为概念依据；29148/29119-3 是正式标准，arc42/C4/SEI/ADR 是实践模板/模型/方法/实践，IEEE 1016-2009 是历史参考；正式合规需独立评估。不复制标准全文，不声称覆盖所有条款/利益相关者/视点，不把未验证项写成满足。

### B.3 如何核查与维护
1. **视点/模型/视图/关注点**：新增或修改 S/CN/VP/V/MK 时同步 1.3、VP 规格、MK 表与 V 登记，再检查 COR-09（VP↔V 的 S/CN/MK 一致）与 COR-06（S×CN→VP pair、适用 CN 有 view）；不适用项保留裁剪理由；策略使用 ST-xx，S 只用于利益相关者。
2. **DEC/QA/AC/证据**：新增/修改 DEC 时更新第 9 章表及 COR-04/08 追溯；QA/AC 变更检查 QA→AC 和验证方式；层/容器/接口/流程变化按 COR-10 同步。目标变更先经 DEC/评审并更新目标文档，再刷新 evidence；未建门禁只能记入 evidence，不把 as-built 违规写回正文。
3. **再核查/工具边界**：每轮评审重跑 B.4、更新附录 B 状态与 evidence 的未验证项，保留“未验证/裁剪/部分符合/不满足”的诚实状态。当前无第三方认证/合规工具；本地链接/锚点/表列/围栏与 ID 检查只证明文档内部一致性，不能证明实现符合设计或满足标准全部条款。

### B.4 v2.9 静态再核查记录（非第三方审计）
- **静态核对**：S-01–S-06 仅利益相关者，ST-01–ST-09 仅策略；S×CN→VP pair 全部有 VP 同时列出 S 与 CN；V 各恰遵循一个 VP，V 的 S/CN/MK 集合与 VP 规格相等；每个 VP 恰有一个 view，MK-01–MK-09 均被声明/使用。6.1–6.5 层标签覆盖 L1–L7 与 L2a/L2b/L2c、L5a/L5b、L6a–L6d（L2b 见 6.1 步骤 2，L2c 见 6.2/6.3 步骤 6）；7.1 与 L3 Python/Rust 数据载体划分一致，COR-01/02/03 成立。C-01–C-08、G-01–G-07、N-01–N-05、D-01–D-14、DEC-01–DEC-18、AC-ARCH-01–AC-ARCH-11 逐条有定义与闭环（D-14/DEC-18/AC-ARCH-11 为 v2.8 新增；D-01/D-03 已登记 L1/L3 对 L7 共享叶子 helper `_normalize` 的唯一例外，与 6.1/6.2/6.3 流程及 D-14 一致）；接口契约设计在文首登记为 V-08 组件，其 §7.1/§7.5/§8 为 V-05 共享组件；5.3–5.6 章节连续，正文无旧审视层标签或旧章节引用；COR/SC/CN/DEC 引用可解析，V-07 组件不含证据/自查，表列/围栏/本地链接/锚点检查通过。
- **仍未验证**：自动门禁/持续执行、第三方正式审计、实现/as-built 与设计一致性；见 evidence。上述静态核查不等于这些验证。
