# neoconstruct 文档地图

本页只做**导航与分工**，不复述内容。目标：每类读者按路径找到唯一的权威说明；同一事实只在一处维护，其他文档链接过去而不是再抄一份。

**文档依赖方向**：[架构说明书](architecture.md)是**规范目标架构**，委托四篇特性设计作为目标设计；[架构与设计实现证据](architecture-evidence.md)是**非规范现状/证据**，只用于评估实现与目标的差距，**不能从证据反推规范**；[API 参考](api/README.md)、[功能覆盖](features.md)、[已知限制](limitations.md)记录**当前行为/限制**；[测试策略](testing.md)、[验收标准](acceptance-criteria.md)是验证与发布门禁的事实源。实现与测试遵循目标文档，而不是架构反向依赖或翻译实现；目标变更先经 DEC/评审，再更新证据。

## 按读者

### 使用者（第一次使用 / 集成 / 迁移）

1. [README](../README.md)：定位、安装、最小示例、性能摘要。
2. [API 参考](api/README.md)：公共接口契约（声明方式、参数形态、返回值、异常与边界）。具体页面从该索引进入。
3. 按需查：[功能覆盖](features.md)（支持什么）、[已知限制](limitations.md)（明确不保证什么）、[性能](performance.md)（实测数据与口径）。
4. 需要配方、常见错误与完整示例时看[使用技能](../skills/neoconstruct-usage/SKILL.md)；它面向使用者与 agent，按任务渐进式查阅 `references/`。

### 贡献者（改代码 / 加构造器 / 修 bug）

1. [CONTRIBUTING](../CONTRIBUTING.md)：环境、构建、提交规范与 PR 流程。
   源码目录的层→文件地图：[`src/README.md`](../src/README.md)（Rust 内核）、[`python/neoconstruct/README.md`](../python/neoconstruct/README.md)（Python 包）；每个源文件首行注释标有 `层/职责`。
2. [架构说明书](architecture.md)：目标、约束、利益相关者与关注点、42010 视点规格/模型种类/视图登记/对应关系、分层/运行时/部署视图、架构决策（DEC）与质量场景。**第 1–12 章是规范正文**；附录 B 是 42010 文档符合性自查（非规范、非第三方认证）。当前实现现状、测量、差距与审计证据不在架构说明书内，见[实现证据](architecture-evidence.md)（非规范）。
3. [表达式设计](design/expressions.md)、[所有权、GC 与 FFI 边界设计](design/ownership-and-ffi.md)、[描述符与可扩展性设计](design/descriptors-and-extensibility.md)、[公共输入类型与接口契约设计](design/interface-contract.md)：**目标设计**说明书，含 FR/NFR/AC、IEEE 1016 历史参考设计视点、数据结构/接口/错误与追溯。先读正文；正文已引用[实现证据](architecture-evidence.md)（非规范，原附录 A 迁出）。
4. [测试策略](testing.md)：测试分层、本地运行与 CI 门槛；发布/合入的完成条件见[验收标准](acceptance-criteria.md)。
5. 修改行为前对照 [API 参考](api/README.md) 与[功能覆盖](features.md)；修改用户可见能力时同步对应文档与[技能](../skills/README.md)。新增或重写架构/特性设计文档时，从 `docs/templates/` 下[架构说明书模板](templates/architecture-description.md)或[特性设计说明书模板](templates/feature-design-spec.md)开始。

### 维护者 / 架构评审

- 先读[架构说明书](architecture.md)的**规范正文**：利益相关者/关注点覆盖、VP 视点规格、MK model kinds、V 视图登记、COR 对应关系、分层/运行时/部署视图、横切概念、DEC 与追溯、质量场景。当前实现差距、迁移、测量、独立审视确认项与 as-built 证据在[架构与设计实现证据](architecture-evidence.md)（非规范）；开放决策（如 DEC-11 类型前向引用）在该证据文档跟踪，不得当作已承诺能力。架构说明书附录 B 是 42010 文档自查（非第三方认证、不复制标准全文）；其中“未验证/裁剪/设计基线”不等于已通过或实现已验证。
- 四篇特性设计说明书按“依据/参考标准 → 需求 → 验收 → 总体设计 → 详细设计（含设计视点映射）→ 错误/性能/安全 → 测试追溯 → 风险 → 参考”组织；正文是目标设计，附录 A 只保留实现证据的迁移指针。
- [测试策略](testing.md) + [验收标准](acceptance-criteria.md) + [API 参考](api/README.md) 是“当前承诺/可执行验收”的事实源；[性能](performance.md) 与[基准套件](../bench/README.md) 是性能口径。功能清单与限制分别只在[功能覆盖](features.md)、[已知限制](limitations.md) 维护。

### AI / agent

1. 使用 neoconstruct 时加载[neoconstruct-usage 技能](../skills/neoconstruct-usage/SKILL.md)（入口含任务路由；详细参考在其 `references/`）。
2. 修改仓库或做设计评审时，读[架构说明书](architecture.md)与对应特性设计说明书的规范正文；现状证据与开放项见[架构与设计实现证据](architecture-evidence.md)（非规范），附录 B（42010 文档自查）只作核查线索，不得当成规范要求或认证结论。修改文档时使用 `docs/templates/` 的对应模板并保留标准/裁剪说明、证据与验收口径；架构/设计目标与实现证据分册维护，不能反推。
3. 从[技能总览](../skills/README.md)了解仓库内技能的维护边界；本文件是文档路由入口。

## 文档索引与唯一事实源

| 文档 | 角色（回答什么） | 唯一事实源范围 / 备注 |
|------|------------------|------------------------|
| [README](../README.md) | 项目门面：是什么、给谁用、怎么开始 | 定位、安装、快速上手、性能摘要；不是完整规范 |
| [API 参考](api/README.md) | 公共 API 的规范与页面索引 | 公开签名、参数形态、返回值、异常与支持边界；`__all__` 以它为准 |
| [功能覆盖](features.md) | 支持能力的清单与实现说明 | 功能范围；不重复 API 签名或基准数字 |
| [输入类型接受范围](api/input-types.md) | 公开入口：按构造器族的封闭接受矩阵（exact/conv/opaque/Mismatch；运行期值与声明期参数）、表外拒绝、`None` 语义 | 与 API 参考同目录；具体构造器签名/特例仍由 API 页负责，规范定义见接口契约设计 |
| [已知限制](limitations.md) | 明确不支持的边界 | 当前限制；与 API 页冲突时以代码/测试的实测为准并修正文档 |
| [性能](performance.md) | 基准快照与测量口径 | 性能数字；复现见[基准套件](../bench/README.md) |
| [架构说明书](architecture.md) | **规范目标架构**（arc42 骨架；42010 视点规格/模型种类/视图/对应关系；C4/SEI 风格；ADR 式 DEC）；正文 1–12 章，附录 B 非规范 | 分层/职责边界、S/CN 关注点覆盖、VP 视点规格、MK model kinds、V 视图登记、COR 对应关系、运行时/部署、横切概念、DEC 及其 concerns/AD 元素追溯、QA/AC、风险与术语；42010 文档自查在附录 B（非第三方认证）；**不含实现/as-built 证据** |
| [架构与设计实现证据](architecture-evidence.md) | **非规范现状/证据**：as-built 符合性、差距、迁移、测量、审视确认项与失败基线 | 原 architecture 附录 A（A.1–A.6）及原特性设计附录 A 的全部证据/测量；不是架构说明书，不得从证据反推规范；开放决策/未验证项在此跟踪 |
| [表达式设计](design/expressions.md) | **目标设计**说明书：表达式 AST → 站点程序 → VM；作用域、owned 槽位/`EvalView`、错误与验证 | FR/NFR/AC、IEEE 1016 历史参考视点、详细设计、测试追溯；附录 A 仅为实现证据迁移指针 |
| [所有权、GC 与 FFI 边界设计](design/ownership-and-ffi.md) | **目标设计**说明书：Python 对象所有权、引用计数、GC、类/计划生命周期、FFI 入口、`call_user` 与错误分类 | 所有权/GC/FFI 安全不变量与接口；附录 A 仅为实现证据迁移指针 |
| [描述符与可扩展性设计](design/descriptors-and-extensibility.md) | **目标设计**说明书：`ConstructorSpec` 协议/注册表、单一元数据源、编译器/描述符模块拆分、扩展检查清单 | FR/NFR/AC、漂移防护、IEEE 1016 历史参考视点；附录 A 仅为实现证据迁移指针 |
| [公共输入类型与接口契约设计](design/interface-contract.md) | **目标设计**说明书：公共输入类型词汇（ExactInt/Int/Float/BytesLike/Sequence/Mapping/Callable/Expression/Opaque/Mismatch）、声明期/运行期归一化归属、L5/L6/L7 值契约（Rust 只接收规范值、不执行隐式协议、L7 两扇门一表）、输入错误分类 | FR/NFR/AC、IEEE 1016 历史参考视点、兼容性影响；具体构造器参数形态仍由 API 参考负责 |
| [架构说明书模板](templates/architecture-description.md) | 新增/重写**目标架构说明书**的结构模板 | arc42 + 42010 概念/结构 + C4/SEI 提示；含标准角色、S/CN 覆盖、完整 VP 规格、MK/V 登记、COR 表、DEC（含待决策与 concerns/AD 元素追溯）、QA 门禁、附录 B 自查占位；不含 as-built/审计证据 |
| [特性设计说明书模板](templates/feature-design-spec.md) | 新增/重写**目标特性设计**的结构模板 | 文档控制、背景/目标、FR/NFR/AC、总体/详细设计、IEEE 1016 历史参考视点、追溯/可执行验证、风险；实现证据另见架构证据模板 |
| [架构证据模板](templates/architecture-evidence.md) | 新增/重写**实现证据**文档的结构模板 | 非规范 as-built 证据、差距、迁移、测量、审视确认项；不是架构说明书；证据不得反推规范 |
| [测试策略](testing.md) | 测试分层、运行方法、CI 门槛、测试缺口 | 测试与验证方法的唯一说明（ISO/IEC/IEEE 29119-3 文档集入口） |
| [验收标准](acceptance-criteria.md) | 发布/合并前必须满足的条件 | “什么算完成”的验收事实源；与需求 ID 对应 |
| [CONTRIBUTING](../CONTRIBUTING.md) | 开发环境、命令、提交规范、PR 规则 | 协作流程与提交约定 |
| [技能总览](../skills/README.md) | 仓库内公共技能的目录约定与维护规则 | 技能目录的说明；具体技能见 [neoconstruct-usage](../skills/neoconstruct-usage/SKILL.md) |
| [基准套件](../bench/README.md) | 性能基准如何组织与运行 | 性能复现方法；结果文件不入库 |

说明：`docs/api/` 下按主题拆分的 API 页面由该目录的索引统一组织；本页只链接其入口，不复制具体签名。架构/特性设计正文中的接口/伪代码是**目标设计形状**，不是稳定 ABI；公开行为以 API 参考与测试/验收文档为准。实现/测试/证据遵循目标架构与设计；现状证据在[架构与设计实现证据](architecture-evidence.md)，不能反推目标。架构说明书文首给出参考标准/模型链接与裁剪说明（ISO/IEC/IEEE 42010、arc42、C4、SEI Views and Beyond、IEEE 1016、ISO/IEC/IEEE 29148、ISO/IEC/IEEE 29119-3），四篇特性设计说明书各自列出适用标准/裁剪与视点映射。**标准角色**：42010/29148/29119-3 是正式标准；arc42 是实践模板、C4 是实践模型、SEI Views and Beyond 是实践方法、ADR 是实践做法（均非合规标准）；IEEE 1016-2009 是 inactive/reserved 的历史参考标准，仅作设计视点参考，不是当前架构合规依据。

## 维护约定（避免文档重复与漂移）

- **先改事实源，再改链接**：功能范围改[功能覆盖](features.md)，限制改[已知限制](limitations.md)，API 契约改[API 参考](api/README.md)，测试方法/门槛改[测试策略](testing.md)/[验收标准](acceptance-criteria.md)，性能数字改[性能](performance.md)，架构决定/视图改本目录下的架构/特性设计文档。其他页面只保留定位与链接。
- **目标文档与实现证据分开写**：架构/特性设计文档的正文是“目标 + 规范要求 + 设计理由”，用“系统必须/应当”的可验证陈述与编号；当前实现差距、迁移、测量、失败证据、as-built 依赖与审视确认项只在[架构与设计实现证据](architecture-evidence.md)（非规范）。**实现/测试遵循目标架构与设计，而不是架构反向依赖/翻译实现；不得从证据反推规范。** 不要写内部任务号、过程日志或临时路径；开放产品决策标“待决策”，不得写成已承诺能力/目标义务。
- **按模板与标准写**：新增/重写架构文档用[架构说明书模板](templates/architecture-description.md)，特性设计用[特性设计说明书模板](templates/feature-design-spec.md)；文首列出依据/参考标准与裁剪说明、视点/视图或设计视点映射；不要为凑章节重复架构手册或测试用例。
- **42010 登记完整性**：架构描述必须同时维护 S/CN 覆盖（含常见关注点裁剪理由）、完整 VP 视点规格、MK model kinds、V 视图登记、COR 对应关系（含检查证据/维护触发）、DEC→AD 元素/关注点/QA/AC 追溯与附录 B 自查；新增/删除视点/视图/MK 或结构元素时按模板与 COR 更新。42010 自查只是设计基线文档自查，不是第三方认证；不得把“未验证/裁剪/部分符合/不满足”写成“满足”或复制标准全文。
- **ID 与闭环**：`S-xx` 只表示利益相关者；`ST-xx` 表示总体策略（不得复用 S）；其余前缀按架构说明书“ID 命名空间约定”与模板执行。S×CN→VP 的 pair 级闭环、VP↔V 的 S/CN/MK 集合相等、COR 引用必须在每次评审静态核对；未建自动门禁时按附录 B 标为“静态已核查/未验证”，不得写成持续验证或第三方认证。V-08 的共享组件索引在四篇特性设计文首“架构视图对应”中登记。
- **代码引用要可核对**：实现证据/API/测试文档可引用仓库相对路径（如 `src/...`、`python/...`）和符号名；架构与目标设计正文只保留概念性符号/接口名，不把源码路径、行号、统计与当前实现细节写成目标依赖。未验证的事情标注“未验证/待定”，不伪装成事实。
- **链接检查**：只用仓库内相对链接；外部标准/模型链接给出官方页面或书目链接。移动/重命名时同步更新入口与回链；合并前确认本地 Markdown 链接目标存在（包括本页和架构/设计文档中的链接）。
- **AI 技能**：面向任务的用法与陷阱放 `skills/neoconstruct-usage/`；它是使用知识，不是架构规范。API 或行为变更后同步[技能](../skills/README.md)与相关参考，避免同一事实在技能和 API 页出现矛盾。
- **不要在这里加内容页**：本文件只做地图；需要新文档时在对应目录建页，并在上表登记其角色与事实源范围。
