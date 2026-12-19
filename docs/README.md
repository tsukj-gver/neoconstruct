# neoconstruct 文档地图

本页只做**导航与分工**，不复述内容。目标：每类读者能按路径找到唯一的权威说明；同一事实只在一处维护，其他文档链接过去而不是再抄一份。

## 按读者

### 使用者（第一次使用 / 集成 / 迁移）

1. [README](../README.md)：定位、安装、最小示例、性能摘要。
2. [API 参考](api/README.md)：公共接口契约（声明方式、参数形态、返回值、异常与边界）。具体页面从该索引进入。
3. 按需查：[功能覆盖](features.md)（支持什么）、[已知限制](limitations.md)（明确不保证什么）、[性能](performance.md)（实测数据与口径）。
4. 需要配方、常见错误与完整示例时看[使用技能](../skills/neoconstruct-usage/SKILL.md)；它面向使用者与 agent，按任务渐进式查阅 `references/`。

### 贡献者（改代码 / 加构造器 / 修 bug）

1. [CONTRIBUTING](../CONTRIBUTING.md)：环境、构建、提交规范与 PR 流程。
2. [架构总览](architecture.md)：目标分层、责任边界、不变量与迁移优先级。
3. [表达式设计](design/expressions.md)、[所有权、GC 与 FFI 边界](design/ownership-and-ffi.md)、[描述符与可扩展性设计](design/descriptors-and-extensibility.md)：按改动领域选读。
4. [测试策略](testing.md)：测试分层、本地运行与 CI 门槛；发布/合入的完成条件见[验收标准](acceptance-criteria.md)。
5. 修改行为前对照 [API 参考](api/README.md) 与[功能覆盖](features.md)；修改用户可见能力时同步对应文档与[技能](../skills/README.md)。

### 维护者 / 架构评审

- 先读[架构总览](architecture.md)的目标、关键不变量和「当前实现与目标的差距」，再读三篇设计文档的“迁移步骤/当前差距”。这些页面记录**为什么这样设计、准备怎样演进**。
- [测试策略](testing.md) + [验收标准](acceptance-criteria.md) + [API 参考](api/README.md) 是“当前承诺/可执行验收”的事实源；[性能](performance.md) 与[基准套件](../bench/README.md) 是性能口径。
- 功能清单与限制分别只在[功能覆盖](features.md)、[已知限制](limitations.md) 维护；发现过时内容时改对应事实源并更新链接，而非在别处再写一份。

### AI / agent

1. 使用 neoconstruct 时加载[neoconstruct-usage 技能](../skills/neoconstruct-usage/SKILL.md)（入口含任务路由；详细参考在其 `references/`）。
2. 修改仓库或做设计评审时，读[架构总览](architecture.md)与对应设计文档；把「当前实现与目标的差距」和测试/验收文档当作改变行为的约束。
3. 从[技能总览](../skills/README.md)了解仓库内技能的维护边界；本文件是文档路由入口。

## 文档索引与唯一事实源

| 文档 | 角色（回答什么） | 唯一事实源范围 / 备注 |
|------|------------------|------------------------|
| [README](../README.md) | 项目门面：是什么、给谁用、怎么开始 | 定位、安装、快速上手、性能摘要；不是完整规范 |
| [API 参考](api/README.md) | 公共 API 的规范与页面索引 | 公开签名、参数形态、返回值、异常与支持边界；`__all__` 以它为准 |
| [功能覆盖](features.md) | 支持能力的清单与实现说明 | 功能范围；不重复 API 签名或基准数字 |
| [已知限制](limitations.md) | 明确不支持的边界 | 当前限制；与 API 页冲突时以代码/测试的实测为准并修正文档 |
| [性能](performance.md) | 基准快照与测量口径 | 性能数字；复现见[基准套件](../bench/README.md) |
| [架构总览](architecture.md) | 目标架构、责任边界、不变量、迁移路线、gap | **目标架构**与设计理由；现状差距集中记录在此 |
| [表达式设计](design/expressions.md) | 表达式 AST → 程序、作用域、槽位与值视图、校验 | 表达式子系统的目标设计与迁移状态 |
| [所有权、GC 与 FFI 边界](design/ownership-and-ffi.md) | Python 对象所有权、引用计数、GC、类生命周期、用户回调错误分类 | 所有权/GC/FFI 安全不变量的设计事实源 |
| [描述符与可扩展性设计](design/descriptors-and-extensibility.md) | 描述符协议、注册表、编译器拆分、新增项清单 | 构造器/op/节点/错误的扩展协议与漂移防护 |
| [测试策略](testing.md) | 测试分层、运行方法、CI 门槛、测试缺口 | 测试与验证方法的唯一说明 |
| [验收标准](acceptance-criteria.md) | 发布/合并前必须满足的条件 | “什么算完成”的验收事实源 |
| [CONTRIBUTING](../CONTRIBUTING.md) | 开发环境、命令、提交规范、PR 规则 | 协作流程与提交约定 |
| [技能总览](../skills/README.md) | 仓库内公共技能的目录约定与维护规则 | 技能目录的说明；具体技能见 [neoconstruct-usage](../skills/neoconstruct-usage/SKILL.md) |
| [基准套件](../bench/README.md) | 性能基准如何组织与运行 | 性能复现方法；结果文件不入库 |

说明：`docs/api/` 下按主题拆分的 API 页面由该目录的索引统一组织；本页只链接其入口，不复制具体签名。设计文档中的接口/伪代码是**目标形状**，不是稳定 ABI；公开行为以 API 参考与测试/验收文档为准。

## 维护约定（避免文档重复与漂移）

- **先改事实源，再改链接**：功能范围改[功能覆盖](features.md)，限制改[已知限制](limitations.md)，API 契约改[API 参考](api/README.md)，测试方法/门槛改[测试策略](testing.md)/[验收标准](acceptance-criteria.md)，性能数字改[性能](performance.md)，架构决定改本目录下的架构/设计文档。其他页面只保留定位与链接。
- **目标与现状分开写**：架构/设计文档以“目标 + 为什么 + 如何演进”为主；现状差距放在各自的「当前实现与目标的差距」/「迁移状态」小节，不把临时实现细节写成设计原则。不要写内部任务号、过程日志或临时路径。
- **代码引用要可核对**：用仓库相对路径（如 `src/...`、`python/...`）和符号名；行号可选且应随代码更新。未验证的事情标注“未验证/待定”，不伪装成事实。
- **链接检查**：只用仓库内相对链接；移动/重命名时同步更新入口与回链。合并前确认本地 Markdown 链接目标存在（包括本页和架构/设计文档中的链接）。
- **AI 技能**：面向任务的用法与陷阱放 `skills/neoconstruct-usage/`；它是使用知识，不是架构规范。API 或行为变更后同步[技能](../skills/README.md)与相关参考，避免同一事实在技能和 API 页出现矛盾。
- **不要在这里加内容页**：本文件只做地图；需要新文档时在对应目录建页，并在上表登记其角色与事实源范围。
