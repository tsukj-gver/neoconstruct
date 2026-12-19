# neoconstruct 架构说明书

| 项 | 内容 |
|----|------|
| 文档编号 | ARCH-NEO-001 |
| 文档状态 | 设计基线（规范性正文；实现状态见附录 A） |
| 版本 | 2.1 |
| 负责人 | 架构维护者（协作规则见[贡献指南](../CONTRIBUTING.md)） |
| 读者 | 维护者、贡献者、架构评审者、AI 编码代理 |
| 关联文档 | [表达式子系统特性设计](design/expressions.md)、[所有权、GC 与 FFI 边界特性设计](design/ownership-and-ffi.md)、[描述符与可扩展性特性设计](design/descriptors-and-extensibility.md)、[API 参考](api/README.md)、[测试策略](testing.md)、[验收标准](acceptance-criteria.md) |
| 规范用语 | 必须 / 必须不 / 应当 / 不应当 / 可以；附录 A 非规范 |

### 修订记录

| 版本 | 说明 |
|------|------|
| 2.1 | 回灌双模型独立架构审视与交叉复核：新增分层视图、DEC-09–17、错误/Context 语义、质量门禁、A.4–A.6 证据与开放决策；修正类型前向引用前提 |
| 2.0 | 按架构说明书模板重写；增加分层与视点视图、利益相关者与决策记录；规范正文与附录 A（现状、迁移、测量）分离 |
| 1.0 | 初版（目标架构与迁移记录） |

## 依据、参考标准与裁剪说明

**架构与架构描述的区别**：架构是被描述系统的根本组织——构建块、它们之间的关系、约束这些关系的原则。本文档是**架构描述**：按利益相关者关注点组织的一组视点/视图、对应关系与架构决策及其理由；它不等于系统本身，也不替代代码与测试。

| 依据 | 类型 | 本文的采纳与裁剪 |
|------|------|------------------|
| [ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html) | 正式国际标准 | 采纳：识别利益相关者/关注点；以 viewpoint→view 组织描述；记录视图间 correspondences 与一致性规则；以 ADR 式 DEC 记录决策与理由。裁剪：不采用 42010 的正式交换模型/工具链；小型单一产品不建立独立的架构描述元模型。 |
| [arc42](https://arc42.org/) | 广泛采用的实践模板 | 采用其 12 节实用骨架（第 1–12 章）。裁剪：不强制所有可选的 arc42 小节；视图与理由集中在第 4、5、6、9 章；第 1 章增加总体心智模型与利益相关者。 |
| [C4 model](https://c4model.com/) | 广泛采用的实践模型 | 采用 Context → Container → Component → Code 的层级思想：系统上下文见 3.1，容器视图见 7.1，分层/组件视图见 5.1–5.3，动态视图见 6.1–6.3；代码层交由三篇特性设计说明书。**这是 C4 风格的分层视图，不是严格 C4 图**：不要求四种图齐全，也不使用专用 C4 工具。 |
| [SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf) | 广泛采用的实践方法 | 采用模块视图（第 5 章）、组件-连接件视图（5.4、第 6 章）、分配视图（5.7、第 7 章）。每个视图说明用途、读者、元素、关系与约束；“beyond views”的理由与决策见第 4.3 节与第 9 章。 |
| [IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/) | 正式标准 | 采纳其设计视点（context、composition、logical、dependency、information、interface、structure、interaction、state dynamics、algorithm、resource）；在三篇特性设计说明书中以“设计视点映射”表组织详细设计，并说明不适用项；本架构文档侧重 context/composition/dependency 等架构相关视点。 |
| [ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html) | 正式标准 | 采纳需求工程规则：FR/NFR 使用唯一编号、单一/无歧义/可验证的“系统必须/应当”陈述、理由/来源、验证方式；验收标准 AC 与需求、设计、测试建立追溯；架构级质量需求与验收场景见第 10 章。 |
| [ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/) | 正式标准 | 采纳测试文档集的划分思想（策略/计划/设计/用例/结果）。测试文档的唯一事实源是[测试策略](testing.md)与[验收标准](acceptance-criteria.md)；本架构与特性设计只引用其验证方式与需求 ID，不复制测试计划或测试用例。 |
| ADR（Architecture Decision Record）实践 | 广泛采用的实践方法 | 第 9 章的 DEC 使用“背景 / 决策 / 备选 / 后果 / 状态”格式；不单独新建 ADR 文件，DEC 列表就是决策记录。 |

**裁剪与理由**

- 本系统是嵌入 CPython 的库（无独立服务、网络、数据库、持久化、容量规划）；因此不建立物理部署的冗余/容灾/网络拓扑视图，也不建立运维 SLA 视图。部署与构建视图（第 7 章）覆盖实际存在的容器、wheel 构建与安装。
- C4 层级在本项目中的落点：Context=3.1，Container=7.1，Component=5.1–5.3，Dynamic=6.1–6.3，Code=三篇特性设计说明书。C4 风格用于保证“先整体、后局部”，不把 C4 图类型当作交付物清单。
- SEI 的三种视图在本项目中分别对应：模块视图=第 5 章；组件-连接件视图=5.4 与第 6 章；分配视图=5.7 与第 7 章。“beyond views”是第 4.3 节与第 9 章的理由与决策，而不是额外画图。
- 本系统只有仓库内团队/用户两类主要利益相关者，没有外部合同/监管强制视图；保留关注点与视点索引以便未来扩展。
- 第 1–12 章与前置的视点/裁剪说明是规范性描述；当前实现、差距、迁移步骤、测量、独立审视确认项与 as-built 证据只在**附录 A（非规范）**（A.4 测量、A.5 审视确认、A.6 as-built 依赖与证据）。

### 视点与视图索引（42010）

| 视点 ID | 视点（viewpoint） | 回答的关注点 | 对应视图/章节 | 主要读者 |
|---------|-------------------|--------------|----------------|----------|
| VP-01 | 上下文视点 | 系统边界、外部参与者、外部接口、运行平台 | 系统上下文图与接口表：3.1–3.3 | 所有读者 |
| VP-02 | 容器/部署视点 | 运行容器、制品、部署拓扑、构建流水线、配置 | 容器视图与构建视图：7.1–7.3 | 维护者、发布工程 |
| VP-03 | 模块/分层视点（SEI Module） | 层与组件职责、不负责边界、允许/禁止依赖、变化轴 | 分层视图 L1–L7：5.1–5.3、依赖规则 5.5、模块布局 5.6、源码映射 5.7 | 贡献者、评审者 |
| VP-04 | 组件-连接件/动态视点（SEI C&C、C4 Dynamic 风格） | 运行时交互、层间数据、调用顺序、回调端口 | 数据形态与回调端口：5.4；端到端流程：6.1–6.3；运行时状态：6.4–6.5 | 实现者、测试者、评审者 |
| VP-05 | 信息/数据视点（IEEE 1016 information） | 关键数据形态、所有权、生命周期与持久状态 | 数据形态表 5.4、层接口 5.2、术语 12；特性设计详细设计 | 实现者、测试者 |
| VP-06 | 质量与安全视点 | 质量场景、验收、横切规则、风险与技术债 | 横切概念 8、质量需求与验收场景 10、风险 11 | 评审者、测试与质量人员 |
| VP-07 | 决策与理由视点（beyond views） | 为什么这样分层、选型、后果与延期项 | 方案策略 4、架构决策 9；迁移见附录 A | 评审者、未来维护者 |
| VP-08 | 代码/详细设计视点（IEEE 1016） | 数据结构、接口签名、算法、边界条件、错误诊断 | [表达式设计](design/expressions.md)、[所有权设计](design/ownership-and-ffi.md)、[描述符设计](design/descriptors-and-extensibility.md) | 实现者、测试者 |

### SEI 视图摘要（Views and Beyond）

| 视图 | 用途 | 读者 | 元素 | 关系 | 约束 |
|------|------|------|------|------|------|
| 模块视图（Module） | 说明实现单元的分层/职责/依赖，指导扩展、评审与测试 | 贡献者、评审者 | 层 L1–L7（及子层）、源码模块映射、`ConstructorSpec`/`ExprSite` 等契约 | 允许依赖（5.5 D-01–D-11）；层 ↔ 源码映射（5.7）；层职责/接口（5.2）、变化轴（5.3） | 不得有静态依赖环；不得有 GC 不可见强引用环；不得跨层使用未声明的私有接口 |
| 组件-连接件视图（C&C） | 说明运行时调用顺序、层间数据、控制流、回调端口与错误处理 | 实现者、测试者、评审者 | 入口、节点树、表达式 VM、Context/Stream/Path、L7 回调端口、CPython API | 6.1–6.3 调用/返回；5.4 数据形态与 `call_user` 回调端口；第 8 章错误传播 | GIL 约束；唯一 `call_user`；每次调用独立 Context；计划只读；不得有静态 L6→L2c 依赖 |
| 分配视图（Allocation） | 说明源码 → 层 → 容器/制品的分配，以及构建、部署与发布约束 | 维护者、发布工程、评审者 | 源码模块、Python 包、`_neoconstruct_core` 扩展、平台 wheel | 5.7 源码映射；7.1 容器/层对应；7.2 构建与发布流水线 | C-01 平台约束；wheel 含 Python+扩展；无独立服务/持久化；导入契约 fail-fast |

**beyond views 的理由**：本描述不另画代码级类图/对象图，因为代码级高频变化应留在实现附近并保持单一事实源——其详细设计视点在[表达式设计](design/expressions.md)、[所有权设计](design/ownership-and-ffi.md)、[描述符设计](design/descriptors-and-extensibility.md)中按 IEEE 1016 视点组织；本描述不画网络/容灾拓扑，因为本系统是进程内库（见“裁剪与理由”与 4.3）。视图之间的一致性由本节对应规则与 5.5 的层依赖规则维护。

### 视图间对应关系与一致性规则

- **模块视图 ↔ 运行时视图**：6.1–6.3 的每一步都标注经过的层 ID；每个 L1–L7 及子层应至少在一个流程中出现。静态依赖规则（5.5）规定向下调用；唯一的反向运行时边是 5.4 的回调端口（L6→L7→Python 用户回调），它是依赖倒置而非静态模块依赖。
- **模块视图 ↔ 源码/部署视图**：5.7 把当前每个主要源码模块归到目标层；7.1 把 Python 容器对应到 L1–L4、原生扩展容器对应到 L5–L7。移动/新增模块必须同步 5.7 与 7.1 的容器归属。
- **数据形态 ↔ 流程/接口**：5.4 的数据形态表列出每条层间边界传递的数据形态；6.x 的步骤只能使用表中定义的形态，接口（5.2）不得传递未说明的内部对象。
- **需求 ↔ 设计 ↔ 验证**：每个 QA-xx 至少对应一个 AC-ARCH-xx（第 10 章）；每个 DEC 必须在后果中说明其对层、质量属性或验收场景的影响；特性级 FR/NFR → AC → 测试的追溯矩阵在各特性设计说明书第 12 章，不在此复制。
- **对应关系的维护规则**：新增/删除层或子层必须同时更新 5.2–5.3 的职责/变化轴、5.5 依赖规则、5.6 模块布局、5.7 源码映射、第 6 章的流程标注、以及第 10 章的验收场景；只改变视角措辞而不改变系统结构的不需要新增层。

## 1. 引言与目标

### 1.1 目的与范围
neoconstruct 是一个 Python 库：用户用 `@dataclass` 风格声明二进制结构，`parse` 把字节解析为对象，`build` 把对象编码为字节。本架构说明书定义该系统的逻辑结构、运行时行为、构建与部署方式、横切规则和架构决策。

本文档不重复公开 API 的签名、支持构造器的完整清单、已知限制或测试命令；这些内容分别以[API 参考](api/README.md)、[功能覆盖](features.md)、[已知限制](limitations.md)和[测试策略](testing.md)为唯一事实源。特性级设计见三篇特性设计说明书。

### 1.2 总体心智模型（先读这一节）

第一次接触 neoconstruct，只需记住三句话：**用户写一次声明，系统编译一次，之后反复执行。**

- **声明**：用户用 `@dataclass` 和 `field(...)` 描述二进制布局。每个字段的值是一个**描述符**（如 `Int8ub`、`Bytes(4)`），长度/条件等参数可以是同结构中前序字段的引用或整数表达式。声明属于 Python 域（L1–L4）。
- **编译**：类创建时，Python 端收集字段、构造器元数据和表达式，交给 Rust 编译成一份不可变的**执行计划**（`ExecutionPlan` 是目标名；当前由 `CompiledSchema` 持有的 `Node` 树隐式承担，见 A.2 G-ARCH-07）：一棵节点树（`Node`）、每字段的模式/值来源计划，以及是否使用表达式、静态大小等摘要。编译相当于把“Python 声明”翻译成“Rust 可执行的程序 + 数据布局”。
- **执行**：`parse(bytes)` / `build(obj)` 只运行这份计划。每次调用创建一次性的 `Context`、`Stream`、`Path`，让字节/对象穿过节点树：节点读写流、表达式从本次 `Context` 的槽位取值、对象在边界层与 CPython 互操作；需要用户代码时通过回调端口进入 Python。结束或失败时本次调用的状态全部释放。

```text
[声明]  Python 类体 + field + 描述符 + 表达式 AST        （L1–L4，用户写）
   │  类创建时一次
   ▼
[编译]  校验 → 表达式/构造器降级 → Node 树 + FieldPlan + 摘要 → ExecutionPlan（L5）
   │  计划不可变、可共享
   ▼
[执行]  L5a 入口 → L6 节点树/表达式 VM/运行时基础 → bytes 或对象
                 └─ 需要用户代码 → L7 回调端口 → Python（L2c Adapter 等）
```

**一个贯穿全文的例子**：

```python
@dataclass
class Packet(StructMixin):
    count: int = field(Int8ub)              # 字段声明；count 是可被引用的字段
    payload: bytes = field(Bytes(count))    # Bytes 的 length 参数引用 count
```

`count` 在 L2a 中成为字段声明，`Bytes(count)` 在 L3 中成为带“length 表达式站点”的描述符；L4 把 `count` 编译为从槽位 0 读取整数的表达式程序；L5 把它放进 `Bytes` 节点的计划；执行时 L6b 先解析 `count` 并把值写入 owned 槽位，再由 L6c 求出字节数，L6d 从流中读取相应字节。读完第 5–6 章后，读者应能不看源码复述这条链路。

### 1.3 利益相关者与关注点

| 利益相关者 | 主要关注点 | 对应视点/章节 |
|------------|------------|----------------|
| 应用开发者 / 集成代码 / agent | 如何声明与调用、性能、兼容性、错误能否定位 | VP-01、VP-06；1、3、10 章；[API 参考](api/README.md) |
| 贡献者 / 特性实现者 | 新构造器/op/节点改哪里、层间边界、接口与不变量、如何验证 | VP-03、VP-04、VP-08；第 5–6、8 章；三篇特性设计 |
| 维护者 / 架构评审者 | 为什么这样分层、依赖方向、安全与 GC、决策理由、风险 | VP-03、VP-05、VP-07；第 4–5、8–11 章 |
| 发布/构建工程 | 构建产物、支持矩阵、依赖、导入契约 | VP-02；第 2、7 章 |
| 测试/质量人员 | 可验证质量需求、验收场景、追溯与测试文档 | VP-06；第 10 章；[测试策略](testing.md)、[验收标准](acceptance-criteria.md) |
| AI 编码代理 | 规范边界、当前差距、改动范围、链接与追溯 | 全部；优先 1.5、5、9、附录 A |

### 1.4 业务与质量目标

| 编号 | 目标 |
|------|------|
| G-01 | 用户只需声明一次结构；`parse` 与 `build` 共享同一份编译产物，字段顺序、模式、默认值和值来源只在该产物中决定一次。 |
| G-02 | 结构定义在类创建时编译为不可变执行计划；`parse`/`build` 只遍历计划，不修改计划，也不从 Python 重新收集结构元数据。 |
| G-03 | Python 层表达用户意图与用户回调；Rust 层负责校验、表达式求值和二进制编解码。内置构造器的热路径不得把中间 dict/AST 作为跨层结果返回。 |
| G-04 | 性能可度量且可回归验证：公共 `parse`/`build` 入口只调用扩展一次，内置路径避免运行期描述符识别和不必要的 Python 层往返。本文不承诺“零 FFI”或“仅一次 FFI”；用户回调与 CPython API 调用另计。 |
| G-05 | 安全以所有权和类型表达：Rust 长期持有的 Python 对象必须是 owned 引用；GC 不可见强引用环必须被消除或有 GC 协议；用户异常的语义跨 FFI 不丢失；用户输入不得导致 panic。 |
| G-06 | 可扩展且可检查：新增构造器、表达式操作、节点或错误类别有唯一接入点与检查清单；遗漏由编译期穷尽检查或一致性测试暴露。 |
| G-07 | 可诊断：错误带稳定类别、字段/索引路径与表达式站点；Rust 错误到 Python 异常的转换是集中映射。 |

### 1.5 非目标与边界
- N-01：不追求与 Python `construct` 的内部结构一致；对齐的是公开行为与线格式。`construct==2.10.70` 只作为测试与性能的参考实现，不是运行时依赖。
- N-02：不把用户 Python 回调搬进 Rust；`Adapter`、`__post_init__`、自定义 `hashfunc` 等经明确边界调用，并承担额外跨层调用的代价。
- N-03：不支持运行时改写或热重载 schema；结构变化等价于重新编译（定义新类或重新触发编译）。
- N-04：本设计基线不开放第三方自定义描述符 ABI；协议先服务仓库内构造器。
- N-05：表达式不是通用脚本；不支持任意 Python 表达式、函数调用、`and`/`or` 短路、浮点运算或一般对象算术（见[表达式设计](design/expressions.md)）。

### 1.6 读者与阅读方式
- 第一次接触：读 1.2 心智模型 → 5.1 分层总览 → 5.2 各层定义 → 6.1–6.3 三条流程 → 第 12 章术语。
- 贡献者：读第 2–5 章，再按改动领域读特性设计；变更前对照[验收标准](acceptance-criteria.md)。
- 维护者/评审者：第 4、5、9–11 章给出策略、分层、决策、质量场景与风险；附录 A 是理解现状与迁移的入口。
- AI 编码代理：规范性正文约束可以怎样改；附录 A 说明当前实现与目标的差距以及迁移顺序；不得把附录 A 的实现现状当成正文规范。

## 2. 约束

| 编号 | 约束 | 类型 | 对设计的影响 | 验证/来源 |
|------|------|------|--------------|-----------|
| C-01 | 运行于 CPython 3.10–3.13；通过 PyO3 以非 abi3 模式构建 `neoconstruct._neoconstruct_core` 扩展 | 技术 | 可使用 CPython 内部布局优化，但必须随受支持版本测试；ABI 兼容性不是跨大版本承诺 | 构建与测试配置 |
| C-02 | 公开 Python API、线格式与错误类别契约必须保持兼容；参考实现为 `construct==2.10.70` | 兼容性 | 内部重构不得改变用户可见语义；差异只能通过 API/限制文档显式声明 | [API 参考](api/README.md)、[验收标准](acceptance-criteria.md) |
| C-03 | 所有 Python 对象访问与引用计数操作在 GIL 约束下进行；并发执行不假设 free-threaded Python | 技术 | 每次调用的可变状态必须隔离；计划可共享但只读 | 第 8 章；[所有权设计](design/ownership-and-ffi.md) |
| C-04 | 以仓库根目录的 Cargo/maturin 配置构建；以 Python wheel 分发；没有独立服务或持久化存储 | 构建/部署 | 部署视图仅包含解释器内扩展与 Python 包 | 第 7 章 |
| C-05 | 性能要求见[性能](performance.md)、[基准套件](../bench/README.md)；用户回调允许额外的 Python 调用 | 性能 | 内置热路径必须留在 Rust；不能用不安全的借用换取性能 | 第 10 章；性能文档 |
| C-06 | 描述符协议先服务仓库内构造器；第三方描述符 ABI 不在本基线 | 范围 | 公共 Python 扩展面限于 `Adapter` 等既有接口 | 第 4 章、[描述符设计](design/descriptors-and-extensibility.md) |
| C-07 | 已编译计划不可变；没有运行时 schema 修改/热重载 | 技术 | 任何编译/解析都必须在计划发布前完成；类型前向引用是否支持及其语法见 DEC-11（开放决策） | 第 5–6 章；DEC-11 |
| C-08 | 测试分层、环境变量与 CI 门槛以测试/验收文档为准；参考实现与 neoconstruct 用不同解释器运行 | 组织 | 性能与兼容性验证以子进程/联合 harness 方式执行，不将测试中间格式带入运行时 | [测试策略](testing.md)、[验收标准](acceptance-criteria.md) |

## 3. 上下文与边界

### 3.1 系统上下文（C4 Context 风格）

```text
   ┌───────────────────────────┐
   │ 应用开发者 / 集成代码 / agent │
   └─────────────┬─────────────┘
                 │ 声明结构；调用 parse(bytes) / build(obj)
                 ▼
   ┌──────────────────────────────────────────────────────┐
   │ neoconstruct（软件系统）                              │
   │ 用户用 @dataclass + field 声明结构，得到对象或字节       │
   └─────────────┬───────────────────────────────┬────────┘
                 │ 运行于                         │ 构建/测试时
                 ▼                               ▼
   ┌───────────────────────────┐     ┌─────────────────────────────┐
   │ CPython 运行时（平台系统）   │     │ 构建与测试工具链              │
   │ 对象/GIL/模块加载；C API      │     │ Cargo/maturin/pytest；          │
   └───────────────────────────┘     │ construct 2.10.70（仅对照）     │
                                      └─────────────────────────────┘

   图例：这是 C4 风格的上下文视图，不是严格 C4 图；容器/组件内部见 7.1 与 5.1–5.2。
```

### 3.2 技术上下文与外部接口
- **运行时**：CPython 解释器加载 Python 包 `neoconstruct` 与指向其内部模块的二进制扩展 `_neoconstruct_core`；不启动进程、不访问网络、不持久化。
- **输入/输出**：`parse` 接收字节串，`build` 产生字节串；对象是用户声明的 dataclass/标量/容器。所有流在内存中处理。
- **构建**：Rust crate（Cargo）+ maturin 生成平台 wheel；Python 源码与扩展一起安装。
- **验证**：pytest 单元/集成/错误/parity/system 套件与 Rust 测试；基准套件对照 `construct==2.10.70`。

| 接口 | 对端 | 方向 | 内容/契约 | 约束 |
|------|------|------|-----------|------|
| IF-01 | 用户 Python 代码 | 双向 | `StructMixin`/`BitStructMixin`、`field`/`rfield`/`wfield`、公开构造器、`parse`/`build`、公共异常 | 以[API 参考](api/README.md)为准；本文不重复签名 |
| IF-02 | CPython / PyO3 | 双向 | 对象创建、属性/dict、引用计数、异常、类型/单例 | 仅在 GIL 下；用户错误在边界转为 Python 异常 |
| IF-03 | 构建工具链 | 入 | Cargo、maturin、Python 包元数据 | 产物必须是受支持 CPython 的可加载 wheel（C-01） |
| IF-04 | 测试/基准工具 | 入 | pytest、Rust 测试、parity harness、基准套件 | 测试用中间格式（如 JSON）不得进入运行时数据路径 |
| IF-05 | `construct==2.10.70` | 测试基准对照 | 参考实现的行为与性能基线 | 仅开发/测试用途，不是运行时依赖 |

### 3.3 系统边界与责任
- 系统负责：结构编译、表达式求值、字节/位流读写、对象实例化与字段填充、结构化错误与异常映射、受控的用户回调调用。
- 系统不负责：用户 dataclass 的普通业务方法语义（除编译期确定的 `__post_init__` 调用点外）、任意 Python 逻辑、外部 I/O、网络/持久化、运行时 schema 管理。
- 外部输入（字节串与用户对象）可能不满足结构约束。所有长度、计数、对齐、校验和与类型转换必须经过校验并返回结构化错误；不可信输入不得造成越界、panic 或未定义行为。
- 用户代码通过 `Adapter`、`__post_init__`、`hashfunc`、factory 等回调进入执行；这些调用是信任边界上的用户代码，其异常语义必须被保留（第 8 章）。

## 4. 方案策略

### 4.1 总体策略

| 策略 | 说明 | 落地层 |
|------|------|--------|
| S-01 编译一次、执行多次 | 类创建时把字段、描述符和表达式编译成不可变 `ExecutionPlan`；执行期只读计划，每次调用只创建 Context/Stream/Path | L4、L5b、L5a、L6 |
| S-02 Python 表达意图，Rust 执行 | Python 前端产生声明式字段和表达式 AST；校验、降级、编解码和热路径在 Rust 内完成；内置路径不返回中间 AST/dict | L1–L4、L5、L6 |
| S-03 单一元数据源 | 每个构造器只有一个 `ConstructorSpec`（身份、参数、表达式站点、子槽位、值策略）；表达式收集、编译、导出覆盖均读取同一元数据 | L3、L4、L5b |
| S-04 显式表达式作用域 | 每个表达式绑定唯一的 `ExprEnv` 与 `ExprSite`；字段引用在编译期解析为稳定槽位；前向同层引用、WO 引用和不可见槽位在编译期拒绝 | L3、L4、L5b、L6c、L6d |
| S-05 安全的所有权 | 跨调用保存的 Python 引用一律 owned `Py<T>`；借用 `Bound` 只在调用栈内；Context 的表达式槽位是 owned 强引用；临时绑定可使用不逃逸的 `EvalView` | L6d、L7；[所有权设计](design/ownership-and-ffi.md) |
| S-06 生命周期可证明 | 执行计划不持有用户类强引用；类持有句柄、句柄弱引用类（或由入口传类）；嵌套类型经 `SchemaResolver` 弱解析；否则 pyclass 必须实现 GC 协议 | L5a、L5b、L7；[所有权设计](design/ownership-and-ffi.md) |
| S-07 单一回调边界 | 所有可能执行用户代码的 Rust→Python 调用经 L7 的 `call_user`；`ExplicitError`/`CancelParsing` 按子类型（isinstance）语义保真，其他 `Exception` 带上下文/cause 包装，`BaseException`（KeyboardInterrupt/SystemExit 等）一律不包装、不吞 | L7、L6；[所有权设计](design/ownership-and-ffi.md) |
| S-08 穷尽而非镜像 | 节点在构造时产出元数据，计划汇总为 `PlanSummary`；分派/op/错误映射穷尽枚举或由同一张表生成；不维护手写的第二份清单 | L3、L4、L5b、L6 |

### 4.2 质量属性策略

| 质量属性 | 策略 | 验证 |
|----------|------|------|
| 性能 | 不可变计划；编译期消解字段/表达式站点；owned 槽位内联 16 + 溢出；不做运行期描述符识别；用户回调按次计量 | [性能](performance.md)与[基准套件](../bench/README.md)，关键改动提供对照结果 |
| 安全与内存 | owned/borrowed 类型纪律；禁止长期裸指针；checked 算术；用户数据不触发 panic；错误路径不执行用户代码 | Rust 测试、fuzz/压力测试、审查与[验收标准](acceptance-criteria.md) |
| GC 健康 | 计划与用户类解耦、弱引用/入口类令牌；必要时 pyclass 实现 `__traverse__`/`__clear__` | `weakref` + `gc.collect()` 生命周期测试 |
| 可扩展性 | 单一 `ConstructorSpec` 注册表；按族拆分的编译器与描述符模块；新增项清单与覆盖测试 | 注册表双向覆盖、穷尽检查、扩展检查清单 |
| 可维护性 | 每个事实只声明一次；其余模块读取或生成；禁止用异常消息子串、简单类名或通配 `match` 作语义决定 | 编译期检查、一致性测试、评审 |
| 可诊断性 | 错误含 structured path、表达式站点与来源；统一 `ConstructError → PyErr` 映射；保留原因链 | 错误路径测试与 API/验收契约 |
| 兼容性 | 公开 API、线格式与错误类别保持兼容；内部重构不改变语义 | parity/system/API/验收测试 |

### 4.3 关键取舍
- **选择静态表达式 IR 与受控 VM，不选择运行期 Python 求值**：可预测、可验证、可优化；代价是新增 op 必须同时更新编译期规则与求值语义。
- **选择 owned 槽位作为基线，不选择长期借用指针加守卫**：以引用计数成本换取可证明的生命周期安全；`EvalView` 只作为可选的性能优化，不能成为正确性前提。
- **选择用弱引用/调用入口的类令牌消除 GC 环，不选择给所有 pyclass 上 GC 协议**：拆环比让共享不可变计划参与 `__clear__` 更可推理；只有在无法拆环时才实现 GC 协议。
- **选择单一 `ConstructorSpec` 与稳定 ID 分派，不选择继续按 Python 简单类名分派**：重命名或移动类不应改变编译器行为；代价是一次性盘点与按族迁移。
- **选择集中式 `call_user` 与异常分类边界，不选择各节点局部 `map_err`**：保证控制流异常语义一致；代价是每个调用点需要声明 `CallSite`。
- **选择“beyond views”只写理由与决策而不是再画一层图**：代码级细节变化频繁，应交给特性设计说明书；架构文档维护视图间对应规则即可。

## 5. 构建块视图：分层架构

> 本视点（VP-03/VP-04）回答：系统由哪些层组成、每层做什么/不做什么、为什么需要这一层、层与层怎样依赖与配合。它是 C4 Component 风格的分层视图，而不是按组件包名罗列。

### 5.1 分层体系总览（L1–L7）

```text
                             用户 Python 代码 / 集成 / agent
                                         │
   ╔═════════════════════════════════════╪══════════════════════════════════════╗
   ║ Python 域（L1–L4）                  │                                  ║
   ║  L1 用户 API 门面 ◄── 声明/调用 ─────┘                                  ║
   ║      │ field()/构造器门面、字段声明、编译入口                            ║
   ║      ▼                                                                ║
   ║  L2 声明与 Python 扩展层                                               ║
   ║    L2a 字段声明/@dataclass 集成  L2b 宏展开  L2c 用户 Adapter 扩展点    ║
   ║      │ 构造描述符/表达式 AST          │ 用户回调（经 L7 端口）            ║
   ║      ├──────────────► L3 描述符/构造器库（ConstructorSpec / ExprSite）  ║
   ║      └──────────────► L4 表达式前端与编译（AST → 站点程序数据）         ║
   ╚═════════════════════════════════════╪══════════════════════════════════════╝
                                         │ PyO3/FFI：SchemaSpec、表达式程序数据、bytes/对象
   ╔═════════════════════════════════════╪══════════════════════════════════════╗
   ║ Rust 域（L5–L7）                    ▼                                  ║
   ║  L5 编译与桥接层                                                       ║
   ║    L5a PyO3/FFI 桥接与入口/生命周期 ◄──► L5b Schema 编译/降级          ║
   ║                         │ ExecutionPlan（Node 树、FieldPlan、PlanSummary）║
   ║                         ▼                                               ║
   ║  L6 执行与运行时层                                                     ║
   ║    L6a 原子节点   L6b 复合/Struct 节点   L6c 表达式 VM   L6d 运行时基础  ║
   ║      │ CPython 值访问/用户代码/异常 →                                     ║
   ║      ▼                                                                 ║
   ║  L7 CPython 互操作与错误诊断（call_user 回调端口 / PyErr 分类 / 异常映射）║
   ╚═════════════════════════════════════╪══════════════════════════════════════╝
                                         │ 运行时回调（依赖倒置，非静态依赖）
                                         ▼
                     Python 用户回调（L2c Adapter 的 _decode/_encode、__post_init__ 等）
```

**七大层速查**

| 层 ID | 层名称 | 语言/运行域 | 核心职责（一句话） | 主要变化轴 |
|-------|--------|-------------|----------------------|------------|
| L1 | 用户 API 门面 | Python | 暴露稳定公开 API 并把用户操作转交给字段声明/编译入口 | 公开命名、别名、兼容性 |
| L2 | 声明与 Python 扩展层（L2a/L2b/L2c） | Python | 字段声明与 `@dataclass` 集成、宏展开、用户 Adapter 扩展点 | 字段/dataclass 体验、宏、Adapter 接口 |
| L3 | 描述符/构造器库 | Python（原子数据载体可为 Rust pyclass） | 构造器参数、`ConstructorSpec`、`ExprSite`、子槽位、值策略元数据 | 构造器目录与参数、站点元数据 |
| L4 | 表达式前端与编译 | Python | 表达式 AST、站点收集、静态检查与降级为站点程序数据 | 表达式语法/运算符、站点映射 |
| L5 | 编译与桥接层（L5a/L5b） | Rust | Python↔Rust 桥接/入口/生命周期；Schema 校验与编译成执行计划 | FFI/生命周期；编译规则与 builder |
| L6 | 执行与运行时层（L6a–L6d） | Rust | 不可变计划的执行：原子/复合节点、表达式 VM、流/Context/Path | 编解码语义、控制流、VM、运行时基础 |
| L7 | CPython 互操作与错误诊断 | Rust | CPython 安全辅助、`call_user` 回调端口、`PyErr` 分类与异常映射 | CPython/PyO3 版本、错误/回调策略 |

### 5.2 各层定义、边界与接口

> 每层按“核心职责 / 明确不负责 / 允许依赖 / 禁止依赖 / 对外接口与数据 / 主要模块 / 变化轴”给出；“主要模块（当前）”与 5.7 的源码映射相互对应。

#### L1 用户 API 门面（Python）
- **核心职责**：暴露稳定的公开名字与调用面（`StructMixin`/`BitStructMixin` 的 `parse`/`build`、`field`/`rfield`/`wfield`、构造器门面、公共异常 re-export、`__all__`）；把用户操作转交给字段声明/编译入口（L2a、L5a）。
- **明确不负责 / 边界**：不实现描述符的参数语义或编译器降级（L3/L4/L5b）；不实现字段收集或 dataclass 集成（L2a）；不实现 parse/build 的节点行为、Context/Stream；不定义错误诊断算法（只使用/重导出公共异常契约）。
- **允许依赖**：L2a（字段声明）、L3（构造器门面）、L5a（编译/执行入口）；公共异常契约。
- **禁止依赖**：L5b 编译器内部、L6 节点/VM/Context/Stream 实现、L7 内部；不得绕过 L2a 直接构造 Rust 节点。
- **对外接口与数据**：用户调用（Python 函数/类）、dataclass 类对象、字节串/用户对象；返回对象/bytes；抛出公共异常；`Adapter` 实例由 L2c 定义但由 L7 回调。
- **主要模块（目标/当前）**：`__init__.py`、`StructMixin`/`BitStructMixin` 公开方法（当前在 `_mixin.py`）；公共异常类契约（`_errors.py`，与 L7 共享只读）。
- **变化轴**：公开 API 名称/别名/导出、兼容性；不应随某个构造器或节点的实现改变。

#### L2 声明与 Python 扩展层（Python）
- **核心职责**：把 Python 类体语法变成有序字段声明并驱动一次编译；提供纯语法层的宏展开；定义用户 Adapter 的 Python 回调接口。
- **明确不负责 / 边界**：不定义构造器的参数语义、表达式站点（L3/L4）；不实现编解码（L6）；不直接在 Rust 中调用回调（L7）。
- **允许依赖**：L2a → L3/L4/L5a；L2b → L3/L2c；L2c 只依赖公共异常/回调上下文协议。允许使用 `_errors.py` 等共享契约叶子。
- **禁止依赖**：L5b 编译器内部，L6 节点/VM/Context，其他 Python 层的私有函数；禁止在 L2 内重新实现表达式求值或流读写。
- **对外接口与数据**：`field()`/`rfield()`/`wfield()` 返回的字段声明对象（`_FieldDescriptor`）、类创建钩子、编译入口调用、`CompiledSchema` 句柄属性；宏返回 dataclass/Adapter；Adapter 的 `_decode/_encode` 方法。
- **主要模块（目标/当前）**：`_mixin.py` 的字段声明与 dataclass 集成、`_macros.py`、`_adapters.py`；目标拆分为 `constructors/` 之外的声明/扩展模块。
- **变化轴**：字段/类声明体验、`@dataclass` 集成规则、宏与 Adapter 的 Python 接口；不改变构造器目录或 Rust 节点。
- **子层**：
  - **L2a 字段声明与 `@dataclass` 集成**（Python）：`field`/`rfield`/`wfield`、字段句柄、类体内的有序收集、`__init_subclass__`/`__set_name__` 生命周期、`__slots__`/继承等防御检查、向 `@dataclass` 注入字段配置。不负责字段在流上的读写或表达式求值。允许依赖 L3/L4/L5a 的公开协议；禁止依赖 Rust 节点。数据：字段声明对象、字段名/模式/默认值、编译产物句柄。变化轴：声明语法与 dataclass 集成。当前落点：`_mixin.py` 的 `field`/`rfield`/`wfield`、`_FieldDescriptor`、`StructMixin.__init_subclass__`、`_compile_schema_for_class`、`_apply_dataclass_field_config`。
  - **L2b 宏与便捷展开**（Python）：`AlignedStruct`、`Timestamp` 等宏；只展开为已有描述符/Adapter，不生成隐藏 Rust 节点，不改变线格式。允许依赖 L3/L2c；禁止调用 L6 运行时。数据：用户参数 → 描述符/dataclass/`Adapter` 子类。变化轴：便捷 API 与展开方式。当前落点：`_macros.py`。
  - **L2c 用户适配器扩展点**（Python）：`Adapter`/`SymmetricAdapter`/`Validator` 的用户子类接口、`_decode`/`_encode` 的 Python 约定、`AdapterDescriptor` 门面；定义“如何被回调”，不定义“何时/如何跨 FFI 调用”（L7）。允许依赖公共异常与公开上下文协议；禁止访问 Rust Context/节点内部。数据：用户对象 ↔ 解码/编码值；异常按 Python 语义抛出。变化轴：用户扩展 API；不得为单个回调在 L2 内实现 FFI 调用。当前落点：`_adapters.py`。

#### L3 描述符/构造器库（Python；原子数据载体可为 Rust pyclass）
- **核心职责**：为每个构造器提供用户可见门面与参数校验；声明 `ConstructorSpec`（稳定 ID、参数、`ExprSite`、子槽位、`ValuePolicy`、族与 builder 引用）；维护构造器目录与导出分组。原子格式的不可变数据载体可以是 Rust pyclass，但**语义身份与元数据来源仍是 `ConstructorSpec`**。普通整数常量参数与表达式参数必须区分：整数常量不是 `ExprSite`（DEC-13）；同一内部辅助类型只能有一处定义（如 `EnumInteger*`，见 DEC-07）。
- **明确不负责 / 边界**：不编译表达式（L4）；不收集字段（L2a）；不把描述符降级为 Node（L5b）；不执行 parse/build（L6）；不在运行期被编译器按类名/属性猜测。
- **允许依赖**：自身的纯数据协议类型（`ConstructorSpec`、`ExprSiteSpec`、`ChildSlotSpec`、`ValuePolicy`）与共享错误/类型叶子；不得导入 L4 或 Rust 运行时实现。
- **禁止依赖**：L4 编译器实现、L5b/L6 内部、Rust 用户类；不得为了校验调用用户代码。
- **对外接口与数据**：构造器工厂/描述符实例（作为 `field(subcon)` 参数）；`ConstructorSpec`/`ExprSite`/子槽位/值策略元数据（供 L4/L5b 读取）；公开导出名清单（供导出覆盖测试）。用户参数是 Python 值/字段引用对象；描述符在编译结束后不进入热路径。
- **主要模块（目标/当前）**：目标 `constructors/` 按族模块 + 叶子协议；当前 `_descriptors.py`、`_conditional.py`、`_adapters.py` 中的描述符类、`_mixin.py` 的 `TellDescriptor`/`ComputedDescriptor`、`_hashalgo.py`，以及 `src/descriptors/mod.rs` 的 4 个 Rust pyclass 数据载体。
- **变化轴**：构造器目录、参数语义、站点/子槽位/值策略元数据；新增构造器主要改这里 + L5b builder + L6 节点。

#### L4 表达式前端与编译（Python）
- **核心职责**：用 Python 运算符重载构建表达式 AST（`Const`、字段引用、一元/二元运算）；按 L3 的 `ExprSite` 收集每个消费点的表达式；把 AST 降级为**站点程序数据**（op 列表、`ExprEnv`/`ExprSite` 描述、`max_stack` 等）；在 Python 侧完成源码级静态检查（未知字段、同层后序引用、WO 引用、不可见作用域、不支持的运算符/常量类型、站点缺失/多出）。
- **明确不负责 / 边界**：不执行 VM（L6c）；不管理 owned 槽位/Context 生命周期（L6d）；不把表达式变成 Python 运行期 `eval`；不做用户回调（L2c/L7）；不按字段名运行期查找值。
- **允许依赖**：L3 的站点/元数据协议；L2a 的字段引用对象与表达式 AST 类型；共享错误契约；L5a 的编译入口（提交序列化数据）。
- **禁止依赖**：L5b/L6 内部（节点、Context、VM、Path）；Rust 内部类型；运行时 Python 对象作为编译结果；不得绕过 L3 元数据自行猜测表达式参数。
- **对外接口与数据**：`ExprAst`（编译期）；每个站点的 op 程序 + env/site 元数据（通过 FFI 传给 L5a）；编译期错误（带字段/站点）。运行时 VM 只消费 L5b 生成的 `ExprProgram`，不再看到 Python AST。
- **主要模块（目标/当前）**：目标独立表达式前端/编译模块；当前 `_mixin.py` 的 `_ExprMixin`/`_ExprRef`/`_FieldDescriptor` 运算符、`_compile_expr_tree`、`_emit_expr_ops`、`_collect_exprs_*`、`_merge_expr_param`、`_check_forward_reference`、`_check_wo_reference`、`_OP_TO_EXPROP`、`_EXPR_SLOT_NAMES`。
- **变化轴**：表达式语法/运算符集合、站点映射、编译期诊断；新增 op 的**语义**在 L6c 与 op 表定义，L4 只负责前端识别与降级。

#### L5 编译与桥接层（Rust）
- **核心职责**：两个子层共同完成“从 Python 意图到不可变计划”——L5a 处理 Python/FFI 与入口/生命周期，L5b 处理 Schema 校验与降级。
- **明确不负责 / 边界**：不解析/构建字节（L6）；不执行表达式 VM；不实现构造器参数语义（L3）或 Python 表达式语法（L4）；不直接调用用户 Python 代码（除经 L7 端口/CPython 安全检查外），不持有用户类强引用环。
- **允许依赖**：L5a → L5b、L6、L7；L5b → L3/L4 传来的元数据与程序数据、L6 节点类型、L7 错误辅助。L5b 不回调 L5a 入口。L5a/L5b 不得依赖 L6 节点私有实现（通过公开的 plan/node 接口）。
- **禁止依赖**：L5b 依赖 Python 用户类或描述符实例（只消费传过来的数据）；L5a/L5b 修改已发布计划；L6 依赖 L5 编译入口（反向依赖禁止）。
- **对外接口与数据**：L5a：`compile_schema(py, cls, field_names, descriptors, modes, expr_programs, bitwise)` 等 FFI 函数、`CompiledSchema._parse_raw/_build_raw/_init_defaults`、`CompiledSchema` 句柄、类令牌与 `SchemaResolver`；L5b：`compile(SchemaSpec) -> ExecutionPlan`、`FieldPlan`、`PlanSummary`、`NodeMeta`。数据：Python 对象/描述符/op 数据 → Rust owned 编译数据 → 不可变计划；执行入口接收 bytes/实例并返回实例/bytes。
- **主要模块（目标/当前）**：目标 `src/compile/`（入口/校验/按族 builder）与 `src/schema.rs`/`src/lib.rs` 的入口；当前 `src/compile.rs`（包含入口与全部 builder，规模测量见附录 A.4）、`src/schema.rs`、`src/lib.rs`。
- **变化轴**：L5a：Python↔Rust 边界、pyclass/句柄生命周期、导入契约；L5b：Schema 校验、注册表分派、构造器 builder、元数据汇总。
- **子层**：
  - **L5a PyO3/FFI 桥接与入口/生命周期**（Rust，绑定 CPython/PyO3）：导出 pyfunction/pymethod；Python→Rust 参数转换与校验；创建/保存 `CompiledSchema` 句柄；按类句柄/解析器取得计划；parse/build 入口创建流/Context/Path 并调用 L6；顶层 `CancelParsing` 策略；返回 Rust 结果/错误（错误转 Python 由 L7 完成）。不负责节点语义、schema 校验、构造器降级。允许依赖 L5b、L6、L7；禁止被 L6 或 L7 反向调用；禁止解析结构后直接写字节。
  - **L5b Schema 编译/降级**（Rust）：读取 `SchemaSpec`、描述符元数据、表达式站点程序；校验字段/模式/站点完整性；按 `ConstructorId` 注册表分派到族 builder；构建 Node 树、`NodeMeta`、`FieldPlan`、`InitDefault`、`PlanSummary`；产出不可变 `ExecutionPlan`。不解析字节、不调用户回调、不持有用户类强引用。允许依赖 L3/L4 的数据契约（跨 FFI 到达的元数据）、L6 节点构造器与类型、L7 错误辅助；禁止调用 L5a 入口或修改既有计划。变化轴：校验规则、builder/族结构、元数据汇总。当前：`src/compile.rs` 内全部逻辑；`src/nodes/mod.rs` 定义节点类型（归 L6）。

#### L6 执行与运行时层（Rust）
- **核心职责**：执行不可变计划：`parse`/`build`/`sizeof` 的节点树遍历，表达式 VM 求值，流游标、Context/作用域和 Path 的运行时基础。
- **明确不负责 / 边界**：不编译/校验 schema（L5b）；不定义 Python 可见句柄/入口（L5a）；不定义描述符或 Python 表达式语法（L3/L4）；不实现 CPython 异常类别映射或用户回调调用机制（L7）；不修改计划、不持有用户类强引用。
- **允许依赖**：L6b → L6a（复合节点使用原子节点）；L6a/L6b → L6c（表达式消费）与 L6d（流/上下文/路径）；L6 → L7（CPython 值辅助、`call_user`、错误转换）；共享值类型叶子（`ConstructError`/`Path`/`CallSite`）。禁止依赖 L5 编译入口、L3/L4 Python 模块、`ConstructorSpec`/注册表；禁止从 L6 回调 L5b。
- **对外接口与数据**：`Node` 的 `Construct` 风格接口（`parse`/`build`/`sizeof`，参数是 Stream/Context/Path）；`FieldPlan`/`NodeMeta` 所描述的节点树；表达式 `eval_*` 接口；流/Context API。数据是 owned Python 值、流字节/位、路径，以及错误。
- **主要模块（目标/当前）**：`src/nodes/*`（原子/复合）、`src/expr.rs`、`src/context.rs`、`src/stream.rs`、`src/path.rs`。
- **变化轴**：节点语义（原子/复合分别）、表达式 op 语义、流/上下文机制；构造器参数/编译分派的变化不应改 L6，运行时基础变化不应改节点语义。
- **子层**：
  - **L6a 原子节点**（Rust）：不持子节点/字段列表、只对当前字段的流做参数化字节/位编解码的节点（如整数/浮点 FormatField、Bytes/GreedyBytes、BitsInteger、BytesInteger、VarInt、ZigZag 及同构原子编解码）；可消费表达式参数（经 L6c）并使用 L6d 流 API，返回 owned 值。不负责字段循环、实例创建、子节点编排、条件/循环控制。允许依赖 L6c/L6d/L7；禁止依赖 L6b 或 L5 编译入口。变化轴：单个原子格式的编解码语义。当前落点：`src/nodes/format_field.rs`、`bytes.rs`、`greedy_bytes.rs`、`bits_integer.rs`、`bytes_integer.rs`、`varint.rs`、`zigzag.rs` 等；具体归类以节点元数据为准。
  - **L6b 复合/Struct 节点**（Rust）：持有字段列表/子节点，编排解析/构建顺序、实例创建与字段写入、StructRef 解析、数组/条件/流/包装器/控制节点、字段值来源策略（ValuePolicy）执行与有效值回写；使用 L6a 原子节点与 L6c/L6d；可经 L7 回调端口调用 Adapter `_decode/_encode` 和 `__post_init__`。`Select`/`Peek` 候选失败必须回滚 Stream 与该候选造成的 Context 副作用（槽位/映射投影），并且只对候选数据不匹配类错误继续尝试（DEC-09、DEC-10）。不负责原子编解码细节、表达式 VM 算法、CPython 异常映射的实现内部。允许依赖 L6a/L6c/L6d/L7；禁止依赖 L5/L3/L4。变化轴：复合语义/结构控制、字段值策略与实例生命周期。
  - **L6c 表达式 VM**（Rust）：执行 `ExprProgram`；按稳定槽位读取 owned 值/受约束对象值；i64 栈运算与 checked 语义；类型/缺槽/溢出等错误。不解析 Python AST、不按名查找、不读取描述符、不调用用户代码。允许依赖 L6d 的槽位接口、共享错误/L7 辅助；禁止依赖 L6a/L6b。变化轴：op 语义与求值算法。
  - **L6d 运行时基础（Stream/Context/Path）**（Rust）：`ParseStream`/`BuildStream`（字节/位游标、seek/对齐/字节序辅助）；`Context`/`EnvFrame`（每次操作的 owned 槽位、父环境链、循环虚拟槽位、清理/重置）；`Path`（字段/索引路径）；是 L6a/L6b/L6c 的共享低层。对编译后的消费者，owned 槽位是权威值；可见实例映射只是投影，不成为第二事实源；用户回调映射/写语义与候选回滚由 DEC-10 定义（当前形态见附录 A.5）。不持有 schema/描述符、不编译、不决定错误语义（只提供 path/值）。允许依赖 CPython 值操作（经 PyO3/L7 辅助）与纯 Rust；禁止依赖 L6a/L6b 节点或 L5 编译。
- **回调端口说明**：L6b 的 Adapter/Struct 节点只调用 L7 的 `call_user`，不 import L2c；L7 接收 Python callable 与参数并调用 Python，后者可能正好是 L2c 的 `_decode`/`_encode` 或用户 `__post_init__`。这是运行时回调边，不是静态模块依赖（5.4、5.5）。

#### L7 CPython 互操作与错误诊断（Rust）
- **核心职责**：集中封装 CPython/PyO3 互操作中最容易出安全问题的部分（类/实例创建、属性/dict 读写、数值/类型转换、异常类缓存）；实现 `ConstructError` 与 Python 异常类的映射；提供 `call_user` 回调端口：由 L6 把用户 Python callable 与参数交来，L7 在 GIL 下调用，按 Python `isinstance`/子类型语义识别 `ExplicitError`/`CancelParsing` 及其用户子类，`BaseException`（如 KeyboardInterrupt/SystemExit）原样传播，其他 `Exception` 包装为带 `CallSite`/path 的构造错误并保留原始异常原因；同时维护错误分类学（DataMismatch/Program/Control/Host/User，DEC-09）的分类表。
- **明确不负责 / 边界**：不实现节点、VM、流/Context 算法、Schema 校验或描述符语义；不决定 parse/build 顶层的 `CancelParsing` 返回策略（L5a 决定）；不 import L5b/L6 的节点/VM/编译逻辑。它是 L5a/L6 的**被调用服务层**（静态依赖 L5/L6→L7），只通过传入的 Python callable 动态回到用户 Python 代码（依赖倒置）。
- **允许依赖**：CPython/PyO3 API；共享错误/路径/`CallSite` 类型；Python 侧公共异常类（`_errors.py` 的类对象，仅作为身份/构造引用，不 import 其实现逻辑）。禁止依赖 L5b/L6 的节点/VM/编译器内部或 L3/L4 的描述符/注册表。
- **对外接口与数据**：`call_user(py, site, path, f: FnOnce() -> PyResult<T>) -> Result<T, ConstructError>`；`classify_user_pyerr(e, py)`；`ConstructError -> PyErr` 的映射；`create_class`/dict/attr 等 CPython 辅助；异常类缓存初始化。数据：Python callable 与借用的参数 → Python 返回值（owned/借用按调用约定）或异常 → 构造错误/控制流类别。
- **主要模块（目标/当前）**：`src/error.rs`（错误类别与映射、`classify_user_pyerr`）、`src/instance.rs`（类/实例/字典辅助）、`src/lib.rs` 的异常类初始化、`_errors.py`（公共异常类的单一来源）；当前分散在各节点中的 `map_err`/回调调用点映射到本层，差距见附录 A。
- **变化轴**：CPython/PyO3 版本与 API、异常类别/映射、回调诊断格式；不应随单个构造器/节点语义变化。

### 5.3 为什么这样分层（以及为什么不是更少或更多层）

**分层原则**：层的边界应同时是**变化轴**、**安全/所有权边界**或**可独立推理的复杂度边界**；每层只做一件事，并通过明确的数据契约与邻居协作。

| 分层决定 | 隔离的变化/复杂度/安全边界 | 若层更少（合并）的后果 | 为何不再更细 |
|----------|----------------------------|------------------------|--------------|
| 用户 API（L1）与声明/扩展（L2）分开 | API 命名/兼容性 vs 字段/dataclass/宏/Adapter 体验；L1 可保持稳定而 L2 可演进 | 公开 API 变化与声明语法/dataclass 细节耦合；破坏兼容性或测试边界混杂 | L2 内再拆 L2a/L2b/L2c 已到可独立变化的粒度；L1 自身无独立子层 |
| L2 与 L3 分开 | Python 声明体验 vs 构造器目录/参数/元数据 | 新增构造器必须改字段声明/类创建逻辑；`@dataclass` 集成与构造器目录互相牵制 | 宏/Adapter 无构造器目录变化轴，保留为 L2 子层；不再拆成独立顶层 |
| L3 与 L4 分开 | 描述符/构造器数据 vs 表达式语言与编译；L3 是两边共享的单一元数据源 | 表达式的 `_expr_params` 猜测与构造器属性互相依赖，重命名/新增参数变成多点同步 | L3 内部按族分模块是文件组织，不必再升层；L4 的站点机制依赖 L3 元数据，共属 Python 域 |
| 表达式前端/编译放在 Python（L4），VM 放在 Rust（L6c） | Python 语法/运算符重载与站点收集 vs 高频求值、i64 checked 语义和槽位所有权 | 全放 Python：需要运行期求值/名字查找，慢且错误晚；全放 Rust：无法自然支持字段运算符重载与 Python 构造器元数据 | L4 不再细分“AST 构建/站点收集/校验”为顶层，因为它们共享一个变化轴与编译期上下文；L6c 不拆成栈/op 子层，统一由 op 表约束 |
| 编译（L5b）与执行（L6）分开 | 冷路径校验/降级/计划构建 vs 热路径编解码；计划不可变后被反复执行 | 每次 parse/build 重新解释描述符/校验，性能差且计划无法共享；编译错误推迟到运行时 | L5 内再拆 L5a/L5b（FFI 桥接 vs Schema 编译）有独立变化轴；L6 内按原子/复合/VM/基础拆子层；不再把每个节点或每个 op 做成一层（无独立变化/边界） |
| FFI 桥接（L5a）不承载编译/节点语义 | Python ABI、参数搬运、类/句柄生命周期 vs Schema/节点规则；让边界可审查、可替换 | 边界层膨胀为“上帝层”，Python/PyO3 版本变化波及编译语义，错误处理散落 | L5a 内不再按每个 pyfunction 拆层；入口与句柄生命周期共享变化轴 |
| L6 内原子（L6a）与复合/Struct（L6b）分开 | 无子节点/字段编排的原子字节编解码 vs 字段循环、实例、子节点编排、条件/循环/值策略 | 原子编码器要依赖 Struct/字段状态，无法独立测试/复用；一个巨型节点模块要同时理解“值”和“结构” | 共享 `Construct` 接口与 Stream/Context；再往下把每类编解码拆层会造成大量无独立变化的间接层 |
| L6c 表达式 VM 与 L6d Stream/Context/Path 基础分开 | 表达式算法 vs 共享游标/槽位/路径状态；基础层被所有节点（不仅是表达式）使用 | VM 直接操作流/游标或 Context 依赖表达式 AST，边界混乱、生命周期风险扩散 | L6d 内 Stream/Context/Path 各有清晰类型但共享“每调用状态”变化轴，不必拆成三个顶层；Path 是值类型叶子 |
| L7 独立为 CPython 互操作/错误诊断层 | CPython unsafe/引用计数/异常映射/用户回调边界集中；L6 不直接面对 PyErr；用户语义跨 FFI 一致 | 每个节点直接 `map_err`/操作 CPython 对象：异常降级、UB 风险、审查点分散；GC/引用计数责任不清 | L7 内不再按每种回调拆层：`call_user` 是统一端口，`CallSite` 只是数据；异常类定义留在 Python 的公共契约叶子上 |
| 回调端口（L6→L7→Python 用户代码） | 让运行时依赖抽象的“可调用对象 + 参数”，不依赖用户 Adapter/类；避免 L6→L2c 的静态环 | 运行时直接 import/依赖用户 Python 实现：编译期依赖环、测试无法隔离、错误分类各处不同 | 回调只是端口调用，不是一层；Adapter 语义仍归 L2c，调用机制归 L7 |

**为什么不是更少层**：三层（Python 外层 / PyO3 / Rust 内核）无法表达 Python 内部的 API、声明、描述符、表达式、宏/Adapter 的独立变化轴，也无法说明 Rust 编译、节点、VM、运行时基础、CPython 互操作之间的所有权/安全边界；所有细节会被压进一个大层，于是任何新增构造器/op 都触及同一批模糊责任。**为什么不是更多层**：为每个构造器、每个节点类型、每个错误类或每个 pyfunction 单独设层，没有独立的变化理由，只增加调用间接与文档/测试负担；需要更细粒度时用 L2/L5/L6 的子层或模块/文件划分，不升为新层。

### 5.4 层间协作：数据形态与回调端口

**数据形态表**（层间/视图间一致性检查的基准）：

| 边界 | 传递的数据 | 形态与所有权 |
|------|------------|--------------|
| 用户 → L1/L2a | 类体声明、`field(...)` 参数、对象/字节调用 | Python 对象，调用期内借用；类/描述符在编译期使用 |
| L2a → L3 | 构造器参数（字段引用、表达式对象、常量、子描述符） | Python 对象；描述符构造后作为编译输入，不进入热路径 |
| L2a/L4 → L5a | 字段名/模式、描述符数组、每站点表达式程序（op+env/site 数据） | 通过 PyO3 传入；Rust 在编译期复制/转换为 owned 编译数据；不得保留未保活的 Python 借用 |
| L3 → L4 | `ExprSiteSpec`、`ChildSlotSpec`、站点期望类型等元数据 | 纯数据（声明式）；L4 只读，不改构造器 |
| L5a → L5b | `SchemaSpec`（校验后的字段/描述符/程序/约束） | Rust owned/借用编译上下文；生命周期限于编译调用 |
| L5b → L6 | Node 树、`NodeMeta`、`FieldPlan`、`PlanSummary` → `ExecutionPlan` | Rust 不可变、可共享（`Arc` 目标）；不含用户类强引用 |
| L5a → L6（parse/build） | 计划引用、类令牌/解析器、输入 bytes/实例、Stream/Context/Path | 输入借用仅限调用；每调用状态 owned；结果 owned |
| L6 → L7（回调） | Python callable（Adapter 方法、`__post_init__`、hashfunc 等）、参数元组、`CallSite`、`Path` | callable/参数在调用期借用或 owned；L7 调用后返回 owned 值/构造错误；不保存跨调用借用 |
| L7 → Python 用户回调 | 由调用方给出的 Python 对象与参数 | 仅在 GIL 下调用；异常按 isinstance/子类语义分类，BaseException 原样直通，普通异常保留原因链；回调返回后借用失效 |
| L6c ↔ L6d | `ExprProgram` + `EvalFrame`/`EvalView` + 槽位读写 | 槽位 owned `Py<PyAny>`；`EvalView` 借用、仅本次求值有效（若实现） |
| L6 → L5a → 用户 | 用户对象/bytes 或 `ConstructError` | 返回值 owned 并移交 Python；错误在 L7 映射为 `PyErr` 后经 L5a 抛出 |

**回调端口与依赖倒置**：

```text
L6b 复合节点（Adapter/Struct/__post_init__ 调用点）
   │ call_user(py, site=AdapterDecode, path, callable, args)
   ▼
L7 CPython 互操作与错误诊断
   │ 在 GIL 下调用 Python callable（可能位于 L2c 的 Adapter / 用户类）
   ▼
Python 用户代码：_decode / _encode / __post_init__ / hashfunc / factory / property 等
   │ 返回值 或 PyErr
   ▼
L7：按 isinstance/子类语义识别控制流；BaseException 直通；普通 Exception → 带 site/path/cause 的构造错误或数据不匹配类别
   │
   └──── 返回 L6；不保存调用期的借用 ────┘
```

- **回调端口是依赖倒置**：L6 依赖 L7 的抽象调用服务；L7 只依赖传入的 Python callable 与公共异常契约，不依赖 L2c/用户的实现类。因此运行期可以从 L6 调回 L2c 而无需 L6 静态 import L2c。
- **只有 L7 可以调用用户 Python 代码**；只有 `call_user` 可以把用户 `PyErr` 转为 `ConstructError`。`CallSite` 标明回调类别（Adapter decode/encode、post-init、hashfunc、factory、EnumInteger、Hex/HexDump、用户属性读取、Probe print 等）。错误分类学与 `Select`/`Peek` 容错策略见 DEC-09：只重试候选数据不匹配错误，程序错误/控制流错误/`BaseException` 不重试、不吞；`SelectError` 携带候选错误链。
- **用户回调不得改变计划**；回调对可见实例 dict 的写法不是表达式槽位的写 API（槽位快照语义见[表达式设计](design/expressions.md)与[所有权设计](design/ownership-and-ffi.md)）。`Context` 的权威值、投影、回调映射形态与失败回滚由 DEC-10 统一；直接 dict 写入不是受支持的写路径。回调重入 `parse`/`build` 使用新的独立 Context，不共享外层可变状态。
- **三条端到端流程**（类定义/编译、parse、build；含 Adapter 与 `__post_init__`）的逐步说明与层 ID 标注见第 6 章 6.1–6.3。

### 5.5 层间依赖规则

- D-01：L1 可以依赖 L2a、L3、L5a 的公开入口和公共异常契约；不得依赖 L5b/L6/L7 内部，不得绕过 L2a 直接构造 Rust 节点。
- D-02：L2a 可以依赖 L3、L4、L5a；L2b 可以依赖 L3/L2c；L2c 只依赖公共异常/回调协议。L2 禁止依赖 L5b/L6 及 L5/L6 的私有实现。
- D-03：L3 只依赖自身叶子协议/类型与共享错误契约；不得依赖 L4、L5b、L6 的代码。L4 可以依赖 L3 的元数据协议、L2a 的字段引用/AST 类型与 L5a 的编译入口；不得依赖 L5b/L6 内部。
- D-04：L5a 可以依赖 L5b、L6、L7；L5b 可以依赖 L3/L4 的数据契约（经桥接到达）、L6 节点构造接口、L7 错误辅助；L5b 不得回调 L5a，也不得依赖 Python 用户类/描述符实例。
- D-05：L6b 可以依赖 L6a/L6c/L6d/L7；L6a 可以依赖 L6c/L6d/L7；L6c 可以依赖 L6d 与 L7；L6d 可以依赖 L7 的 CPython 值辅助；任何 L6 都不得依赖 L5 编译入口、L3/L4 Python 模块或 L1/L2 实现。
- D-06：L7 只依赖 CPython/PyO3、共享值类型（`ConstructError`/`Path`/`CallSite`）与公共异常类契约；不得依赖 L5b/L6 的节点/VM/编译逻辑或 L3/L4 的描述符。L6→L7 是允许的服务调用；L7 不反向调用 L5/L6。
- D-07：回调端口是唯一的运行时反向边（L6→L7→用户 Python callable），不得变成 L6→L1/L2 的静态依赖；用户回调点必须经 L7 的 `call_user`。
- D-08：执行计划/节点不得持有用户类强引用（D-09 同时约束构建期）；类 → 句柄强、句柄 → 类弱或入口类令牌；嵌套类型通过 `SchemaResolver` 弱解析，不使用会强持有 schema 的 `OnceLock` 类缓存。
- D-09：已发布计划不可变；parse/build 不得修改已发布计划或重新编译。类型前向引用是否支持是开放产品决策（DEC-11）：决定支持前不得把“延迟解析/统一 lazy 管线”作为规范性义务或验收前提；若支持，须先定义用户可表达的惰性语法与单管线 AC。
- D-10：每次调用的可变状态只属于 Context/Stream/Path；计划、编译期元数据和注册表只读；所有 Python 对象访问受 GIL 约束。
- D-11：路径/错误的值类型（`Path`、`ConstructError`、`CallSite`）是共享叶子数据，L6d 与 L7 都可读取其定义；共享叶子不构成行为依赖环，L7 不得因此调用节点/VM。
- D-12：`Context` 的编译消费者只读 owned 槽位权威值；可见映射是投影，不是第二权威；按名读取（`Switch` 的 FieldRef、`Probe.into`、`Checksum` 的 bytesfunc 等）必须与表达式使用同一可见性规则（父环境可见或编译期报错，不得静默 missing）；`Select`/`Peek` 候选失败必须回滚本候选造成的 Context 与 Stream 副作用（DEC-10）。
- D-13：错误类别（DataMismatch/Program/Control/Host/User）由 L7 的单一分类表定义并供 L6 容错节点查询；L6 节点不得自行按消息文本或异常类型猜类别；容错策略见 DEC-09。

### 5.6 目标模块布局（参考）

```text
src/
  descriptors/            描述符数据载体/协议类型（叶子）
  compile/                入口、校验、字段循环、PlanSummary；按族拆分的 builder
  nodes/                  Node、Construct 实现、节点元数据（原子/复合、Struct/StructRef）
  expr.rs                 表达式 IR、VM 与校验辅助
  context.rs              Context / EnvFrame / 作用域 / owned 槽位
  stream.rs, path.rs      流与路径（纯 Rust）
  error.rs, instance.rs   ConstructError/异常映射；CPython 类/实例/字典辅助
  schema.rs               ExecutionPlan 句柄/入口辅助/SchemaResolver
  lib.rs                  模块注册、异常类缓存初始化
python/neoconstruct/
  _mixin.py               StructMixin/BitStructMixin、field/rfield/wfield、表达式 AST（目标拆出）
  constructors/           按族拆分的描述符定义与 ConstructorSpec（目标）
  _adapters.py            用户 Adapter 运行时与 AdapterDescriptor 兼容导出
  _conditional.py         _descriptors.py 兼容重导出层（迁移期）
  _errors.py, _macros.py  公共异常、宏、HashAlgo
  __init__.py             注册表/清单驱动的公开导出
```

当前代码与目标层的一一对应见 5.7；具体文件拆分是目标边界，当前落点与差距见附录 A。

### 5.7 当前源码 → 目标层映射

| 目标层/子层 | 当前主要源码 | 说明 |
|-------------|--------------|------|
| L1 | `python/neoconstruct/__init__.py`、`_mixin.py` 的 `StructMixin`/`BitStructMixin` 公开方法、`_errors.py` | `_errors.py` 是 L1/L7 共享的公共异常契约叶子 |
| L2a | `_mixin.py`：`field`/`rfield`/`wfield`、`_FieldDescriptor`、`StructMixin.__init_subclass__`、`_compile_schema_for_class`、`_apply_dataclass_field_config` | 当前与 L1/L3/L4 代码混在 `_mixin.py` 中 |
| L2b | `_macros.py`（`AlignedStruct`、`Timestamp`） | 纯 Python 展开 |
| L2c | `_adapters.py`（`Adapter`、`SymmetricAdapter`、`Validator`、`AdapterDescriptor`） | 用户回调协议；调用机制应迁入 L7 |
| L3 | `_descriptors.py`、`_conditional.py`、`_mixin.py` 的 `TellDescriptor`/`ComputedDescriptor`、`_hashalgo.py`、`src/descriptors/mod.rs`（4 个 Rust pyclass 数据载体） | 目标拆到 `constructors/`；`src/descriptors` 仅作数据载体/协议 |
| L4 | `_mixin.py`：`_ExprMixin`、`_ExprRef`、`_compile_expr_tree`、`_emit_expr_ops`、`_collect_exprs_*`、`_merge_expr_param`、`_check_forward_reference`、`_check_wo_reference`、`_OP_TO_EXPROP`、`_EXPR_SLOT_NAMES` | 目标独立表达式前端/编译模块 |
| L5a | `src/lib.rs` 的模块注册、`src/schema.rs` 的 `CompiledSchema`/`_parse_raw`/`_build_raw`/`_init_defaults`、`src/compile.rs` 的 `compile_schema` 入口 | 目标入口/生命周期与编译逻辑分开 |
| L5b | `src/compile.rs`（入口与全部 builder 同处一个大型文件；规模测量见附录 A.4）、`src/nodes/mod.rs` 的 Node 类型定义（归 L6） | 目标 `src/compile/` 按族拆分；Node 类型/元数据归 L6 |
| L6a | `src/nodes/` 中不持子节点/字段列表的原子编解码节点（如 `format_field.rs`、`bytes.rs`、`greedy_bytes.rs`、`bits_integer.rs`、`bytes_integer.rs`、`varint.rs`、`zigzag.rs` 等） | 具体归类以节点元数据为准 |
| L6b | `src/nodes/` 中持子节点/字段列表或控制流的节点（如 `struct_node.rs`、`struct_ref.rs`、`sequence.rs`、`union.rs`、`focused_seq.rs`、`array.rs`、`repeat_until.rs`、`prefixed*.rs`、`if_then_else.rs`、`switch.rs`、`select.rs` 等） | 复合语义与值策略 |
| L6c | `src/expr.rs` | 表达式 VM；目标补 `GetField` 等 |
| L6d | `src/context.rs`、`src/stream.rs`、`src/path.rs` | 每调用状态、流、路径 |
| L7 | `src/error.rs`、`src/instance.rs`、`src/lib.rs` 的异常类初始化、`_errors.py` 的异常类定义；当前各节点中的 `map_err`/回调调用点也映射到本层（差距见附录 A） | 目标集中 CPython 互操作/错误/回调端口 |

`_mixin.py` 当前同时承载 L1/L2a/L3/L4 的代码；本表按职责把同一文件中的模块归到对应层，不代表目标仍将这些代码放在同一文件。差距与迁移见附录 A。

## 6. 运行时视图

> 本视图（VP-04，C&C/动态视图）按层 ID 标注三条端到端流程，并说明每步的职责与层间数据。数据形态的完整定义见 5.4；层接口见 5.2。

### 6.1 类定义与编译（声明 → 执行计划）

1. **L1/L2a（类体声明）**：Python 执行 `class Packet(StructMixin)` 的类体：`field(Int8ub)` 返回字段声明对象，`field(Bytes(count))` 记录 `count` 这个字段引用对象。`StructMixin.__init_subclass__` 在 `@dataclass` 生成 `__init__` 之前运行，按类体顺序收集字段声明（不依赖尚不存在的 `__dataclass_fields__`）。
2. **L2a（字段整理）**：收集字段名、描述符、模式（rw/ro/wo）、默认值与类级防御检查；检查 `count` 是同一类的字段声明，形成有序 `FieldSpec`。此时不读取字段值，也不创建对象。
3. **L3（描述符元数据）**：每个描述符提供 `ConstructorSpec` 与站点/子槽位/值策略元数据。对 `Bytes(count)`：`Bytes` 的 spec 声明 `length` 是一个 `ExprSite`（期望整数类型）；`count` 是站点参数的字段引用。`Int8ub` 的 spec 声明它是无表达式的原子构造器。用户参数不合法（类型/个数等）在构造或编译时报告。
4. **L4（表达式前端与编译）**：`Bytes(count)` 的 `count` AST 被解析为字段引用（绑定到 `FieldId`/槽位 0）并降级为站点程序（如 `GetInt(0)`），附带 `ExprEnv`/`ExprSite` 描述与栈深；L4 校验它引用同层前序字段（合法）、非 WO、作用域可见、运算符受支持。表达式结果只作为**数据**（op 列表 + 站点/环境元数据）交给 L5a。
5. **L5a（编译入口）**：Rust 导出函数 `compile_schema(...)` 经 PyO3 接收类对象/字段名/描述符数组/模式/表达式程序数据/bitwise 标志；在编译调用内把这些 Python 输入转换为 owned 的 Rust 数据，调用 L5b。编译入口不根据简单类名字符串分派。
6. **L5b（Schema 编译/降级）**：校验长度/模式/站点完整性/前向与 WO 约束；按 `ConstructorId` 查注册表到族 builder；为每个字段构造 Node（`Bytes` 节点持长度 `ExprProgram`，`FormatField` 节点持格式）；builder 产出 `NodeMeta`；字段模式与值策略生成 `FieldPlan`/`InitDefault`；汇总 `PlanSummary`（`uses_expr`、环境摘要、静态大小等）并生成不可变 `ExecutionPlan`。此步不解析输入字节，不调用用户回调。
7. **L5a（发布与绑定）**：把计划包装为 `CompiledSchema` 句柄，绑定到用户类（类 → 句柄强；句柄 → 类弱或由入口提供类令牌）；L2a 根据计划导出的 `InitDefault` 给 `@dataclass` 注入字段配置（`kw_only`/默认值等），随后 `@dataclass` 正常生成 `__init__`。类型前向引用是否支持是开放产品决策（DEC-11）：在决定支持前，系统不把 lazy/延迟解析作为规范性义务；公开语法也不提供该入口（证据见附录 A.5），且不发布半成品计划。
8. **L2a/L5a（声明协议校验）**：类必须被 `@dataclass` 正确装饰；`InitVar`、带参数的 `__post_init__`、不支持的 `slots=True` 等声明必须得到指向原因的编译期或首次使用错误（DEC-14）；parse 绕过 `__init__` 的行为必须在契约中明确，不得静默产生没有 `__init__` 的“可用”类（当前差距见 A.5）。

**数据形态**：`Python 声明/描述符/表达式` →（L5a 转换）`SchemaSpec/表达式程序数据` →（L5b）`ExecutionPlan`（Node 树 + FieldPlan + PlanSummary） →（L5a）`CompiledSchema` 句柄。编译后，运行期不再需要 Python 描述符。

### 6.2 parse（含 Adapter 与 `__post_init__` 回调）

1. **L1 → L5a（入口）**：用户调用 `Packet.parse(data)`。L1 门面转交 L5a 的 FFI 入口 `_parse_raw(data)`；`data` 作为 `Bound` 借用仅在本次调用有效。L5a 通过句柄/`SchemaResolver` 取得不可变计划，创建 `ParseStream`（L6d）、本次 `Context`（L6d）与 `Path`（L6d）。
2. **L5a → L6b（执行根节点）**：L5a 调用计划的根节点 `parse`（通常是 Struct 节点）；L6b 不查询 Python 描述符/注册表。
3. **L6b（Struct 与字段循环）**：Struct 节点经 L7 的 CPython 辅助创建空实例并取得实例 `__dict__`；按 `FieldPlan` 顺序处理每个字段。`FormatField` 等原子节点（L6a）从 L6d 的 ParseStream 读字节并返回 owned 值；复合节点递归使用子节点。
4. **L6b + L6d（写入与值传递）**：对 RW/RO 字段，把值写入实例 dict，并以 owned clone 写入当前 `EnvFrame` 的字段槽位（如 `count` 的槽位 0）；WO 字段只消费字节、不写入实例/槽位。槽位不借用 dict，重写或释放 dict 中的值不会使其悬空。
5. **L6b → L6c（表达式求值）**：处理 `payload` 字段（`Bytes(count)`）时，Bytes 节点调用表达式 VM，以当前 `EnvFrame` 求值 `GetInt(0)` 得到 `count`；`GetInt` 读取槽位持有的 owned 对象，转换失败/缺槽按 L6c 的错误语义返回。VM 不按字段名查 dict，也不调用 Python。
6. **L6b → L7 → Python（Adapter 回调）**：若字段是用户 `Adapter`，对应复合节点调用 `call_user(py, site=AdapterDecode, path, callable=adapter._decode, args=...)`；L7 在 GIL 下调用 Python 方法并接收返回值/异常。异常由 L7 按 `isinstance`/子类语义分类：`ExplicitError`/`CancelParsing` 及其子类保持控制流语义，`BaseException`（KeyboardInterrupt/SystemExit 等）不包装、不吞，其他 `Exception` 包装为带 site/path 的构造错误并保留原因链；返回值转换为 owned 值返回 L6b。Adapter 收到的 `context` 映射及其可见性/写语义必须遵循 DEC-10，不得因是否有表达式而在 None/映射之间变化（当前三形态是差距）。
7. **L5a/L6b → L7 → Python（`__post_init__`）**：字段写入完成后，若类定义了 `__post_init__`，Struct 节点经 `call_user(py, site=PostInit, path, instance.__post_init__, ())` 调用；异常分类与上一步一致。用户 `__post_init__` 中的 `CancelParsing` 最终由 L5a 的 parse 顶层策略转为 `None`，`ExplicitError` 向上抛出；普通异常被包装并可定位到字段/原因链。
8. **返回**：Struct 节点返回实例；L5a 把结果（或 Python 异常）交回 L1。Context/Stream/Path 在返回或错误退出时释放本次调用持有的 owned 引用；下一次调用重新创建这些状态。

**数据形态**：`bytes（调用期借用）` → `ParseStream` → 节点返回值（owned） → `EnvFrame` 槽位（owned）/实例 dict（owned 字段值） → 表达式读取槽位 → 用户回调参数（调用期借用）→ 回调返回值（owned）→ 实例（owned）→ Python 调用者。

**候选回滚**：`Select`/`Peek` 的每个候选失败时，除恢复 Stream 位置外，还必须回滚该候选造成的 Context 副作用（本层槽位与可见映射投影），使失败候选不留下字段/表达式值；只有 DataMismatch 类错误继续尝试下一候选，Program/Control/Host/User 类错误按 DEC-09 传播，最终 `SelectError` 携带每个候选的错误链（DEC-10）。

### 6.3 build（含 Adapter 回调）

1. **L1 → L5a（入口）**：用户调用 `instance.build()`；L5a 取得计划，创建 `BuildStream`、`Context`、`Path`。
2. **L5a → L6b（执行根节点）**：`plan.root.build(py, obj, stream, ctx, path)`；节点只使用 Stream/Context/Path 与计划元数据。
3. **L6b（字段值解析与槽位写入）**：按字段顺序执行 `ValuePolicy`：`Instance` 从实例属性取值（缺失/None 报缺值错误）；`Const` 在实例为 None 时补常量；`Default`/`Rebuild`/`Computed` 通过 L6c 求值表达式；`Tell` 取当前流位置；`Void`/控制/条件节点按各自策略透传；`Index` 取循环状态。有效值写入 owned 槽位，使后继表达式消费者看到节点实际使用的值（包括补值/计算后的值）。
4. **L6b → L6c（表达式）**：`Bytes(count)` 的 `build` 以当前槽位的 `count` 求长度；`Switch`/条件节点以槽位的键/条件选择分支；对象期望类型的站点通过受约束的 `GetField`（或声明式对象访问）取得对象值，不在 VM 中做对象算术。
5. **L6a/L6b（编码）**：原子节点（L6a）把值编码为字节/位并写入 BuildStream（L6d）；复合节点按结构/条件/循环编排子节点。位置更新只经 L6d 的流 API。
6. **L6b → L7 → Python（Adapter 回调）**：Adapter 字段调用 `call_user(py, site=AdapterEncode, path, adapter._encode, args=...)`；返回值/异常的处理同 parse；控制流异常保真。`__post_init__` 是 parse 完成钩子，**build 不调用**（若未来改变需作为 API 变更评审）。
7. **返回**：L6d 的 BuildStream 输出字节；L5a 返回 `bytes`。错误经 L7 转为 Python 异常/顶层策略后返回；build 不将 `CancelParsing` 转为 `None`（见第 8 章）。

**数据形态**：`instance（借用）` → 字段有效值（owned）→ `EnvFrame` 槽位（owned）→ 表达式读取 → 原子/复合节点 → `BuildStream`（owned 缓冲）→ `bytes`（返回给 Python）。

### 6.4 嵌套、循环与状态

- **嵌套 StructRef**：L6b 的 StructRef 节点通过 L5a 提供的类令牌/`SchemaResolver` 取得内层计划；内层结构有独立的 `ExprEnv` 与实例，不隐式读取外层字段（除显式父环境）。内层计划/类不通过节点强持有，避免 GC 环。
- **循环（RepeatUntil）**：进入时 L6b 建立循环帧；每轮解析元素后，在循环帧的虚拟槽位（`IterElement`/`IterIndex`）绑定当前元素/下标；L6c 在绑定后的可见环境上求值终止表达式。绑定使用 RAII：正常结束、提前返回或错误时恢复/清除临时绑定；循环结束后虚拟槽位失效，不覆盖用户字段槽位。索引大于 CPython 小整数缓存（>256）与非缓存对象必须安全（由 owned 绑定或受生命周期约束的 `EvalView` 保证）。
- **包装器**（`Sequence`/`Union`/`FocusedSeq` 等）：子环境可使用显式父环境，只读父帧；不复制整份父槽位、不写回父环境。
- **Snapshot 语义**：表达式只读受支持写入的 owned 快照；用户回调直接改可见实例 dict 不更新槽位，也不影响槽位安全（见[所有权设计](design/ownership-and-ffi.md)）。
- **Context 权威与可见性**：owned 槽位是编译消费者的权威值；实例/可见映射是投影，不是第二事实源。用户回调收到的映射必须形态一致（不得因表达式路径变成 None 或不同对象），其写语义与是否通过正式写 API 由 DEC-10 定义；回调直接改映射不是受支持的槽位写路径。`Switch` 的 FieldRef、`Probe.into`、`Checksum` 的 bytesfunc 等按名读取必须与表达式共享同一可见性规则（父环境可读或在编译期报错，不得静默 missing）。
- **候选失败回滚**：见 6.2；`Select`/`Peek` 的候选失败必须同时回滚 Stream 与 Context（槽位/投影），成功候选提交；不得出现实例字段与表达式使用的槽位值不一致的“parse 成功”。
- **嵌套调用/重入**：用户回调可重入 `parse`/`build`；重入使用新的 Context/Stream/Path，不共享外层可变状态；计划可只读共享。

### 6.5 并发与失败
- 计划创建后不可变，可在 GIL 约束下被多个调用共享；每次调用创建独立的 Context/Stream/Path，不在调用间共享可变状态。
- 任何失败都通过 `ConstructError` 返回并在入口转为对应 Python 异常；不得在正常错误路径 panic，不得留下半构造的槽位或可变全局状态。
- 顶层 `CancelParsing` 返回策略：parse 顶层返回 `None`；build 不转换、按异常传播。`Select`/`Peek` 只重试候选 DataMismatch 错误；Program（编译/未解析/表达式不变量等）、Control（`ExplicitError`、`CancelParsing` 及其子类）与 Host（`BaseException`）一律不重试、不吞；`SelectError` 必须携带候选错误链（DEC-09）。
- 错误路径示例：字段解析失败 → L6 向错误 push 字段名/索引 → L5a 经 L7 映射为对应 Python 异常；path 保持用户可读，表达式错误另带站点（见[表达式设计](design/expressions.md)）。

**读后自检（第一次接触的读者）**：合上文档前，应能回答——
1. L1–L7 各是什么、各不做什么？子层 L2a/L2b/L2c、L5a/L5b、L6a–L6d 分别隔离什么变化？
2. 哪些依赖方向是允许的？为什么 L6 可以运行到用户 Python 代码（Adapter/`__post_init__`），却没有对 L2c 的静态依赖？
3. 对示例 `Packet.parse(data)`，从 L1 到 L7 的每一步经过哪些层、传什么数据、谁拥有这些数据、错误在哪里分类？
4. 为什么表达式前端/编译在 Python（L4）、VM 在 Rust（L6c）？为什么编译（L5b）与执行（L6）分开？为什么 L6a 与 L6b 分开？

若这些问题不能回答，优先重读 1.2、5.1–5.5、6.1–6.3。

## 7. 部署与构建视图

### 7.1 容器视图（C4 Container 风格）与部署拓扑

```text
Python 进程（CPython 3.10–3.13）
 ├─ 容器：neoconstruct（Python 包）                   ── 层 L1–L4
 │    用户 API、字段声明/@dataclass、构造器库、表达式前端与编译
 ├─ 容器：neoconstruct._neoconstruct_core（Rust 原生扩展） ── 层 L5–L7
 │    编译/桥接、执行节点/VM/运行时基础、CPython 互操作与错误诊断
 └─ CPython 运行时：对象系统、GIL、模块加载（平台系统）
```

| 容器 | 内容/对应层 | 职责 | 技术 | 接口 |
|------|-------------|------|------|------|
| `neoconstruct` Python 包 | L1–L4 | 用户面、声明与扩展、构造器/表达式前端 | 纯 Python（`python/neoconstruct/`） | 公开 Python API；调用扩展的编译/执行入口 |
| `_neoconstruct_core` 扩展 | L5–L7 | 编译、计划、执行、CPython 互操作 | Rust + PyO3 + Cargo/maturin | 内部 PyO3 函数/方法（`compile_schema`、`CompiledSchema._parse_raw/_build_raw` 等） |
| CPython 运行时 | 平台 | 对象、GIL、异常、模块加载 | CPython | C API/PyO3 |

系统没有独立服务、数据库、消息队列或网络监听；数据只以内存中的字节串/对象形式进出。上图的容器视图是 C4 风格裁剪，不是严格 C4 图。

### 7.2 构建与发布流水线

```text
Cargo.toml + src/（Rust 内核） ─┐
pyproject.toml + python/ ───────┼─► maturin build/develop ─► 平台 wheel ─► pip install
测试/静态检查（pytest、cargo）─┘
```

- 构建必须锁定依赖并可在 CI 复现；受支持的 CPython 版本与平台矩阵由 CI 验证。
- 发布产物必须同时包含 Python 源码与可加载扩展；不得把测试中间文件、基准结果或开发缓存打入 wheel。
- 兼容性门槛：现有公开 API/线格式/错误契约的测试通过；参考实现 parity 与系统测试通过；详细命令与环境变量见[测试策略](testing.md)、[贡献指南](../CONTRIBUTING.md)。

### 7.3 运行环境与配置
- 支持 CPython 3.10–3.13；扩展为平台相关非 abi3 构建（C-01）。`Timestamp` 的可选依赖见[README](../README.md)与[功能覆盖](features.md)。
- 运行时没有 schema/行为配置开关；行为由用户声明和构造器决定。测试环境变量（`PC_PYTHON`、`CRS_PYTHON`、`PYO3_PYTHON`）只影响开发/测试，不是运行时配置。
- 导入契约：扩展缺失、ABI 不匹配或异常类初始化失败时，`import neoconstruct` 必须立即失败并给出可操作的安装/构建提示；不得以“部分可用”的包继续运行（DEC-08）。纯 Python 开发模式如存在，必须是独立、显式的入口/构建配置，而非主包的静默降级。

## 8. 横切概念

| 编号 | 概念 | 必须遵循的规则 | 详细设计 |
|------|------|----------------|----------|
| XC-01 | 错误模型 | 内部只返回 `ConstructError`（或直通的宿主异常）；错误带字段/索引 path 与类别（DataMismatch/Program/Control/Host/User）；用户回调经唯一 `call_user`；`ExplicitError`/`CancelParsing` 按子类型（isinstance）语义保留；`BaseException` 不包装、不吞；普通异常保留原因；`Select`/`Peek` 只重试 DataMismatch 且 `SelectError` 带候选链；不得用消息子串分类 | [所有权设计](design/ownership-and-ffi.md)第 5、8 章；[API 参考](api/README.md)；DEC-06/09 |
| XC-02 | 所有权与 GC | 跨调用保存值必须 owned；借用只在调用栈内；表达式槽位由槽位自身保活；GC 不可见强引用环必须消除或有 GC 协议；计划不持有用户类强引用 | [所有权设计](design/ownership-and-ffi.md) |
| XC-03 | 表达式作用域 | 每个站点唯一；作用域编译期确定；字段引用是槽位而非运行期名称；普通整数常量不是 `ExprSite`；对象读取与整数运算分离（`GetInt`/`GetField`）；按名读取与表达式共享可见性；VM 资源上限在编译期检查 | [表达式设计](design/expressions.md)；DEC-04/13 |
| XC-04 | 单一事实源与穷尽 | 构造器事实只在 `ConstructorSpec`；节点元数据在构造时产生；语义判断穷尽枚举或由 spec 生成；禁止第二份手写镜像与语义性通配分支 | [描述符设计](design/descriptors-and-extensibility.md) |
| XC-05 | 不变性与并发 | 已发布计划只读；每次调用独立 Context/Stream/Path；计划在多调用间共享；GIL 下不并发访问 Python 对象 | 第 5–6 章；[所有权设计](design/ownership-and-ffi.md) |
| XC-06 | 诊断与可观测性 | 错误定位到字段/站点/原因；`path` 保持用户可读；不得以吞异常实现“容错”；`Select` 失败必须带候选错误链；`Probe` 的 stdout 打印是已文档化契约（不改变执行语义，不列为缺陷） | [表达式设计](design/expressions.md)第 8 章；[所有权设计](design/ownership-and-ffi.md)第 5 章 |
| XC-07 | 兼容性与版本 | 公开 API、线格式、错误类别以 API 参考与验收标准为准；内部 `ConstructorSpec`/伪代码不是稳定第三方 ABI；错误文案不作逐字契约；已知 parity 语义分歧必须登记并有决策/测试（QA-06/AC-ARCH-08）；非 abi3/PyO3 轴见 DEC-16 | [API 参考](api/README.md)、[验收标准](acceptance-criteria.md) |
| XC-08 | 安全与输入信任 | 不可信字节/对象输入必须经长度、边界、范围、类型校验；不得触发越界、未定义行为或 panic；只有审查过的热点允许 `unsafe` 并带 SAFETY 说明 | 第 3.3 节；[表达式设计](design/expressions.md)第 11 章 |
| XC-09 | 配置与环境 | 运行时无行为开关；构建/测试环境变量不进入运行时路径；导入扩展是硬依赖 | 第 7.3 节；第 9 章 DEC-08 |
| XC-10 | 测试与验收 | 变更同时满足相应 AC；测试策略/计划/设计/用例/结果以[测试策略](testing.md)与[验收标准](acceptance-criteria.md)为准（ISO/IEC/IEEE 29119-3 文档集的唯一事实源）；新增元数据/构造器/op 必须有覆盖测试 | [测试策略](testing.md)、[验收标准](acceptance-criteria.md) |
| XC-11 | Context 权威、可见性与失败回滚 | 编译消费者以 owned 槽位为权威；可见映射是投影；Adapter context 只有一种定义形态；回调写槽位须走正式写 API；`Select`/`Peek` 候选失败回滚 Stream 与 Context；外层字段对按名消费者与表达式同样可见（或编译期报错） | [所有权设计](design/ownership-and-ffi.md)第 3、5 章；[表达式设计](design/expressions.md)第 7 章；DEC-10 |

## 9. 架构决策（DEC）

> 采用 ADR 式记录：背景、决策、备选、后果、状态。备选不必穷尽所有想象，只列实际考虑过的合理路线；状态可为“已接受（设计基线）”“待决策（开放）”或“已废弃/被取代”。待决策项在附录 A.5 跟踪，不构成规范性义务。

### DEC-01 编译一次、执行多次的不可变执行计划
- **背景**：二进制结构在类创建后不变；若每次 parse/build 都读 Python 描述符、重新计算字段索引或表达式，既慢又难以保证一致。
- **决策**：类创建时编译出不可变的 `ExecutionPlan`（节点树、字段计划、摘要）；执行只读计划，每次调用只创建 Context/Stream/Path。计划字段在发布后不可修改。
- **备选**：A. 每次 parse/build 从 Python 描述符实时解释；B. 编译为可变计划并在执行中补丁式更新；C. 一次性代码生成。A 慢且错误晚；B 破坏可重复执行/共享；C 对动态描述符/不确定类型引用的代价高，暂不作为基线。
- **后果**：热路径无需描述符识别或字段重新收集；编译错误可以早发现。代价是编译阶段承担校验/降级工作；若 DEC-11 决定支持类型前向引用，解析必须在计划发布前完成，且不得修改已发布计划；不支持则删除相关机制。
- **状态**：已接受（设计基线）。

### DEC-02 Python 表达意图、Rust 执行二进制语义
- **背景**：Python 提供声明式用户体验和天然的用户扩展点；高性能编解码需要 Rust 的类型化执行与内存控制。
- **决策**：Python 前端只负责声明、AST 构造、门面/导出与用户回调；校验、降级、编解码、表达式求值在 Rust 执行。内置路径不返回中间 dict/AST，不以 Python 解释循环。
- **备选**：A. 纯 Python 实现（慢、性能目标不可达）；B. 全 Rust 用户 API（失去 Python 声明体验/与用户代码无缝集成）；C. 在 Python 与 Rust 之间传中间字典/AST（每字段跨层，破坏性能与单一计划）。选择 Python 前端 + Rust 执行内核。
- **后果**：热路径性能与可审查性更好；代价是跨语言协议（描述符/元数据/错误）必须明确版本与单源；用户 Python 回调仍需跨层调用，且不能承诺零 FFI。
- **状态**：已接受（设计基线）。

### DEC-03 以单一 `ConstructorSpec` 注册表驱动编译分派
- **背景**：按 Python 简单类名字符串分派、由通用 `getattr` 递归猜测表达式参数和子槽位，会让重命名、参数新增与实现漂移成为静默错误。
- **决策**：每个构造器只声明一条 `ConstructorSpec`：稳定 `ConstructorId`、参数、表达式站点（唯一 `SiteId`）、子槽位、值策略、族与 builder；编译器按 ID 查注册表，表达式收集器与编译器读同一元数据。
- **备选**：A. 继续按简单类名字符串分派；B. 全数据驱动的代码生成描述符；C. Python 声明 spec + Rust 注册表 builder（选定）。A 漂移；B 对复杂参数/回调不经济且长期维护成本高；C 保留手写 builder 的灵活性并集中元数据。
- **后果**：重命名/移动 Python 类不影响编译；新增构造器按固定清单接入；代价是必须建立注册表、双向覆盖测试与按族迁移，且改动命名/导出需要同步元数据。
- **状态**：已接受（设计基线）；详见[描述符设计](design/descriptors-and-extensibility.md)。

### DEC-04 表达式采用显式作用域与 owned 槽位
- **背景**：字段引用要跨包装器、循环、嵌套结构工作；按字段名/索引的隐式作用域和不保活的借用指针会产生难以预测的解析错误与生命周期缺陷。
- **决策**：每个表达式绑定唯一 `ExprEnv` 与 `ExprSite`，字段引用在编译期解析为 `SlotId`；运行时槽位是 owned `Py<PyAny>`（内联 16 + 溢出），读取不依赖 dict/局部变量；临时循环绑定可以使用不逃逸的只读 `EvalView`，但正确性不得依赖它。
- **备选**：A. 表达式直接生成 Python 求值代码；B. 借用指针槽位 + 局部 guard；C. 所有临时值一律 owned 写入（选定，基线）；D. 所有临时值使用 overlay（可选未来优化）。A 不可控/慢；B 生命周期难证明；C 正确性可证明但有引用计数成本；D 只在基准证明必要时采用，且不得逃逸。
- **后果**：表达式生命周期可证明、错误可在编译期报告；代价是 owned 写入有引用计数成本，且 `EvalView` 的借用约束严格。`GetField` 只服务声明为对象期望类型的站点，不把 VM 变成通用对象语言。
- **状态**：已接受（设计基线）；详见[表达式设计](design/expressions.md)。

### DEC-05 以计划/类解耦消除 GC 不可见强引用环
- **背景**：CPython GC 不遍历未实现 GC 协议的 PyO3 pyclass；类持有句柄、句柄/节点又强引用类或兄弟 schema 时，会形成 GC 看不见的环。
- **决策**：执行计划不持有用户类强引用；类持有句柄，句柄以弱引用/类型键指回类或由调用入口传入类令牌；嵌套引用经 `SchemaResolver` 弱解析并缓存；无法拆环的 pyclass 才实现 `__traverse__`/`__clear__`，且不得随意清空共享不可变计划。
- **备选**：A. 所有 pyclass 上 GC 协议（共享不可变计划难清理、性能/复杂度高）；B. 每次 parse/build 重新编译临时 schema（慢、结果不稳定）；C. 拆环 + 弱引用/入口类令牌（选定）；D. 仅靠“引用计数不会成环”的假设（错误，类/句柄显式回指）。选定 C，A 仅在无法拆环时作为兜底。
- **后果**：类与句柄可被回收，缓存不会成为新的强根；代价是接口上需要类令牌/解析器，且不能使用持有 schema 的 `OnceLock` 强缓存。嵌套类型解析通过 `SchemaResolver`；类型前向引用是否支持由 DEC-11 决定。
- **状态**：已接受（设计基线）；详见[所有权设计](design/ownership-and-ffi.md)。

### DEC-06 所有用户回调经统一 `call_user` 边界并保真异常语义
- **背景**：Rust 执行中的 `Adapter`、`__post_init__`、`hashfunc` 等会调用用户 Python 代码；若各节点直接把 `PyErr` 包成普通错误或按精确类对象指针分类，`ExplicitError`/`CancelParsing` 的用户子类会被降级/吞掉，`KeyboardInterrupt`/`SystemExit` 等 `BaseException` 也可能被错误包装，原始原因链丢失。
- **决策**：所有可能执行用户代码的 Rust→Python 调用经 L7 的 `call_user(py, site, path, f)`；按 Python `isinstance`/子类型语义（`PyType_IsSubtype`）识别 `ExplicitError`/`CancelParsing` 及其用户子类并保真；`BaseException`（KeyboardInterrupt、SystemExit 等非 `Exception` 派生）原样传播、不包装、不参与重试；其他 `Exception` 包装为带 `CallSite`/site/path 的构造错误并把原始异常保留为 `__cause__`（含 traceback）。`CancelParsing` 的顶层策略集中在入口（parse 返回 `None`，build 传播）。
- **备选**：A. 每个节点局部 `map_err`（需要各点自行判断类别，容易遗漏）；B. 错误消息子串判断（脆弱，文案变化即坏）；C. 精确异常类对象指针相等（用户子类丢失、BaseException 误吞）；D. 统一 `call_user` + isinstance/子类型语义 + BaseException 直通 + cause 保留（选定）。
- **后果**：控制流异常语义与 Python `except` 一致，Ctrl-C 等不会被吞；错误可追到原始异常。代价是所有回调点必须声明 `CallSite`，并建立覆盖子类/BaseException/普通异常/原因的测试清单；已公开的旧“仅精确类/吞 CancelParsing”行为变更需按 API 变更流程评审。
- **状态**：已接受（设计基线）；详见[所有权设计](design/ownership-and-ffi.md)。

### DEC-07 元数据派生与穷尽约束取代手写镜像
- **背景**：`has_expressions`、值来源分类、op 名称与节点分派若各自维护多份清单，新变体漏改会变成运行期静默错误。
- **决策**：节点 builder 在构造时产出 `NodeMeta`，Struct 计划汇总 `PlanSummary`；值来源由 `ValuePolicy` 声明；op 定义与语义使用单一表（生成或初始化校验）；语义性分派必须穷举枚举，禁止通配分支或第二份手写镜像。
- **备选**：A. 继续扩展手写镜像清单；B. 运行时反射/按属性探测元数据；C. 构造期元数据 + 单一 op 表 + 穷尽检查（选定）。A 漂移；B 慢且不可验证；C 需要一次元数据设施投入，但换来漏接可检测。
- **后果**：新增节点/op 若未登记会由编译或覆盖测试失败；代价是元数据模型与代码生成/校验设施增加一次性复杂度。
- **状态**：已接受（设计基线）；详见[表达式设计](design/expressions.md)与[描述符设计](design/descriptors-and-extensibility.md)。

### DEC-08 扩展为硬依赖：fail-fast 导入与单一编译入口
- **背景**：把扩展缺失/异常类初始化失败降级为“先导入、之后某处再失败”，既不能真正提供纯 Python 路径，也会把失败推迟到深栈并变成误导性的错误类型；首次编译与 lazy-stub 重编译若各自成为实现，会造成语义漂移。
- **决策**：`_neoconstruct_core` 是 `import neoconstruct` 的必需依赖；缺失、ABI 不匹配或异常类初始化失败时导入立即失败并给出构建/安装提示（明确的导入错误），不保留半可用状态或“先导入再说”的降级。一次编译只产生一个已发布计划，不保留第二套字段/表达式编译实现。类型前向引用是否支持、采用何种用户语法，由 DEC-11 决策：在决定支持前，不把 lazy/延迟解析作为规范性义务；若支持，须先定义显式语法与单管线 AC。
- **备选**：A. 保持宽松导入，运行时再报错（半可用/错误晚）；B. 纯 Python 降级实现（与 Rust 语义分叉，维护两套）；C. 硬依赖 fail-fast + 单一编译入口（选定）；纯 Python 开发模式如需存在，须独立且显式。
- **后果**：错误更早、更可诊断；依赖方需在安装阶段确保扩展存在，不再依赖“纯 Python 可导入”的便利。当前 lazy 相关代码/测试与生产入口不匹配，按 DEC-11 决定删除或重新设计（见附录 A.5），不得作为已承诺能力。
- **状态**：已接受（设计基线）；详见[所有权设计](design/ownership-and-ffi.md)。

### DEC-09 错误分类学与 `Select`/`Peek` 容错策略
- **背景**：构造错误若只按扁平变体或“除 Explicit 外都可重试”处理，程序错误（表达式/编译不变量）、控制流（`CancelParsing` 等）与宿主 `BaseException` 可能被当作候选不匹配吞掉；调用者也无法知道各候选为何失败。
- **决策**：L7 维护唯一的**错误分类表**，将错误分为：**DataMismatch**（候选输入不匹配，可重试的数据校验失败）；**Program**（编译/未解析引用/表达式不变量违反/内部错误等不可重试的程序错误）；**Control**（`ExplicitError`、`CancelParsing` 及其用户子类）；**Host**（`KeyboardInterrupt`、`SystemExit` 等非 `Exception` 派生的 `BaseException`）；**User**（回调中抛出的普通异常，包装后不参与候选重试）。`Select`/`Peek` **只**对 DataMismatch 回退/返回空；其余类别一律传播。`SelectError` 必须携带按序号排列的候选错误链（候选索引、类别、path、消息、原始 cause）；`Peek` 只在 DataMismatch 时返回 `None`。分类由 L7 唯一映射产生，节点不得按消息文本或局部异常类型猜类别。
- **备选**：A. 保持“除 Explicit 外都吞”的 catch-all（程序/控制错误被掩埋）；B. 按异常消息/字符串判断是否重试（文案即契约，脆弱）；C. 显式错误分类表 + 只重试 DataMismatch（选定）。
- **后果**：容错行为可预测、`SelectError` 可诊断，Ctrl-C 等宿主信号不被吞；代价是部分与旧行为或上游 `construct` 的差异必须走 API 变更评审，并新增按类别参数化的测试。影响 L6b/L7；相关 QA-02、QA-05，AC-ARCH-04。
- **状态**：已接受（设计基线）；详见[所有权设计](design/ownership-and-ffi.md)第 8 章。

### DEC-10 Context 单一权威、可见性与候选回滚
- **背景**：同一 Context 若同时把可写 `PyDict` 与 owned 表达式槽位当权威，回调对 dict 的改写与表达式读到的槽位会分叉；Adapter 拿到的 context 可能因路径不同而是 `None`、半构造实例 `__dict__` 或独立 dict；`Select` 只回滚流会把失败候选的字段/槽位污染留下；包装器子 Context 中按名读取看不到外层字段而表达式能读。
- **决策**：
  1. 对编译后的消费者（表达式、条件键、校验/校验和等），`EnvFrame` 的 **owned 槽位是唯一权威**；实例/可见映射是本次调用的投影，不是第二事实源。
  2. Adapter 等用户回调收到的 `context` 必须是**形态一致、明确可见的映射视图**（不得因有无表达式而在 `None` 与 dict 之间变化）。本基线选择**只读快照/投影**：回调不得经该映射直接写权威值；若未来提供写入 API，必须同时、原子地更新槽位与投影并参与回滚。直接修改映射不是受支持路径。
  3. `Select`/`Peek` 的候选失败必须**回滚 Stream 与本次 Context 副作用**（本层槽位与投影/可见写入），成功候选提交；不得出现实例字段与表达式槽位值不一致的“parse 成功”。
  4. 按名读取字段的站点（`Switch` 的 FieldRef、`Probe.into`、`Checksum` 的 bytesfunc 等）必须与表达式使用**同一可见性规则**（可读只读父环境；越界/歧义在编译期报告），不得在父字段可见时静默 missing。
- **备选**：A. 保留 dict/槽位双权威，不保证候选回滚（可能产出不一致对象）；B. 回调直接写穿并给每个候选做全量快照/事务（成本高且要正式写 API）；C. 槽位权威 + 只读投影 + 候选回滚 + 按名与表达式同一可见性（选定，写入 API 另案）。
- **后果**：消除“实例值与消费字节/表达式值不一致”的对象；Adapter context 契约变成单一形态，属于 API 语义收敛（须同步 API/限制文档）；对 Select 候选引入状态回滚成本，对包装器子环境引入父字段可见性测试。影响 L6b/L6d/L7；相关 QA-02、QA-05、QA-06，AC-ARCH-02/04/08 及各特性设计 AC。
- **状态**：已接受（设计基线）；详见[表达式设计](design/expressions.md)与[所有权设计](design/ownership-and-ffi.md)。

### DEC-11 类型前向引用的产品决策（待决策）
- **背景**：生产入口不产生 `UnresolvedReference`，公开语法没有表达类型前向引用的手段；现有 lazy 桩/重编译路径只在人为触发或 monkeypatch 测试时可达，但文档/代码叙述仍把它当作能力。这不是已承诺功能，而是必须先决定“是否支持”的产品问题。
- **决策**：**待决策**。在决定前，系统不得把类型前向引用/延迟解析作为规范性义务或验收前提，也不得向用户宣称支持；现有 lazy 机制与测试按附录 A.5 的当前差距跟踪。若决定**支持**：先定义用户可表达的惰性引用语法（如显式 `Lazy(...)`/字符串引用）、编译/解析/计划发布时间、单管线与失败语义，再用 AC 锁定；若决定**不支持**：删除延迟桩/锁/对应 monkeypatch 测试，修正模块 docstring/错误文案，并在用户限制文档明确不支持。
- **备选**：A. 支持前向引用（须新语法、单管线与 AC）；B. 明确不支持并删除相关机制（推荐在无实际需求时采用）；C. 继续保留不可达代码但当作承诺（不采用）。
- **后果**：在决策前不投入“统一 lazy 管线”作为目标义务；若支持，需独立设计/评审语法与解析时机；若不支持，删除死代码/测试并修正公开叙述。关联 L2a/L5a/L5b/L6b；附录 A.5 AR-04、AR-11。
- **状态**：待决策（开放）；不影响已接受的其他设计决策。

### DEC-12 描述符独立执行协议：本基线明确不支持
- **背景**：用户可能把描述符对象当成可直接 `parse`/`build` 的独立执行器；历史 docstring 示例与“Adapter 可独立调用”的语义造成两种扩展模型，而描述符内部参数/子槽位只对 Struct 编译路径有完整上下文。
- **决策**：本基线**明确不支持任何描述符对象独立 `parse`/`build`**。唯一受支持的执行入口是 `StructMixin`/`BitStructMixin` 的 `parse`/`build`；`Adapter` 等用户回调只在嵌入结构编译后由 L7 回调端口调用。描述符的公共接口、docstring 与错误信息必须与此一致，不得展示不存在的 `d.parse()` 示例。若未来需要统一“任意描述符可独立编译”，必须作为新特性设计：定义独立上下文/路径/错误语义与完整 AC，再统一替换，不在本基线保留两套隐含语义。
- **备选**：A. 统一为所有描述符可独立编译（新增 plan/上下文/错误语义，成本高）；B. 明确不支持独立调用（选定）；C. 维持“Adapter 独立可用、其它不可用”的双语义（不采用）。
- **后果**：扩展协议清晰、不再有独立调用的模糊承诺；代价是需清理文档/错误文案并引导用户用 Struct 包装；现有 `Adapter` 独立调用不再属于支持面。影响 L1/L2c；相关 QA-06。
- **状态**：已接受（设计基线）；证据与需同步的文档见附录 A.5 AR-11。

### DEC-13 常量整数参数不构成 `ExprSite`
- **背景**：若构造器参数中的整数字面量也被编译为运行期 `Const` 表达式程序，`Bytes(2)` 这类字段会被当作表达式派生，字段默认值从 Required 降为 Optional/`kw_only/default=None`，整个 Struct 也被迫走表达式路径与槽位初始化；这是由编译策略意外改变用户可见的实例化与热路径。
- **决策**：构造器参数中的**编译期整数字面量是静态参数，不是 `ExprSite`**，不得生成 `ExprProgram`、站点程序或把 `uses_expr`/`expr_derived` 置真；只有字段引用/表达式 AST（或构造器 spec 明确声明的表达式参数）才构成站点。`Bytes(2)`/`Array(2, X)`/`Aligned(4, X)` 等使用常量路径；字段必填性与表达式路径由参数种类决定，而不是被“冗余的 Const 包装”改变。`Default`/`Check` 等以常量提供的表达式值由该构造器 spec 明确声明其编译策略；任何常量折叠须保持字段计划/默认值不变。
- **备选**：A. 所有整数参数都编译为 Const 程序（当前副作用：Optional/整 Struct 表达式路径）；B. 严格区分常量参数与 `ExprSite`（选定）；C. 仅在运行时判定是否常量（类型/计划不稳定，不采用）。
- **后果**：`Bytes(2)` 等恢复为普通必填字段且不触发表达式路径；`Bytes(count)`（字段引用）仍为表达式站点并可能降低输入默认值要求；需增加“常量参数 vs 表达式参数”的编译/默认值/热路径测试，并检查 `ValuePolicy::Instance{expr_derived}` 推导。影响 L3/L4/L5b/L6；相关 QA-04、QA-07，AC-ARCH-05；各特性设计 AC。
- **状态**：已接受（设计基线）；详见[表达式设计](design/expressions.md)与[描述符设计](design/descriptors-and-extensibility.md)。

### DEC-14 声明协议校验：`@dataclass`、`InitVar` 与 `__post_init__`
- **背景**：类创建钩子先于 `@dataclass` 执行；遗漏装饰器时类仍可编译/parse/build，却没有正常生成的 `__init__`/`repr`/`eq`；`InitVar` 与带参数的 `__post_init__` 只在 parse 时以 TypeError 失败，而非编译期信号。
- **决策**：系统必须在编译期（若装饰器顺序使其不可判定，则最迟在首次 parse/build 前）校验声明协议：类必须被 `@dataclass` 正确装饰且字段配置与编译字段一致；`InitVar` 字段、需要参数的 `__post_init__` 以及不支持的 `@dataclass(slots=True)` 必须以带原因的编译错误拒绝；不得静默产生没有正常 `__init__` 的“可用”类。`parse` 绕过 `__init__`、只在字段写入后调用**无参** `__post_init__`，必须在 API/契约中明确。
- **备选**：A. 保持沉默/只靠运行期 TypeError（不采用）；B. 在编译/首次使用前显式校验并报错（选定）；C. 支持完整 dataclass `InitVar` 语义（不在本基线；如需要另行设计）。
- **后果**：声明错误提前、可诊断；用户需遵循 `@dataclass` 顺序/无参 post-init；测试须覆盖缺失装饰器、slots、InitVar、带参 post-init 等负例。影响 L2a/L3；相关 QA-05、QA-06；描述符设计 FR-DESC-14/AC-DESC-14。
- **状态**：已接受（设计基线）。

### DEC-15 `sizeof` 与静态大小计算的 GIL 边界
- **背景**：`Construct::sizeof` 的签名不携带 Python 令牌，无法求值含嵌套 `StructRef` 的大小；嵌套结构因此没有 `static_size` 预分配，公共用户 `sizeof` 也不存在。若继续在无 GIL 的接口上假设静态大小，会误报预分配覆盖率或迫使调用方理解内部限制。
- **决策**：静态大小计算必须能访问 Python 上下文：`sizeof`/大小计算接口必须接受 Python 令牌与 Context（如 `sizeof(py, ctx)`），或由 L5a/L5b 在计划构建时以类令牌/`SchemaResolver` 解析嵌套引用得到 plan 级 `static_size`；无法确定时必须返回“未知”并放弃预分配，不得用虚假大小。公共用户 `sizeof` API 是独立决策，不在本基线强行开放；`StructRef` 的大小必须可解析或显式未知，且在性能说明中准确描述预分配覆盖。
- **备选**：A. 保持无 GIL 签名（嵌套恒 Unknown，记录限制）；B. 给 `sizeof` 增加 `py` 并支持 StructRef 解析（选定目标形态）；C. 计划级静态大小由编译器解析类引用（可选实现）；公共 API 暂不开放。
- **后果**：嵌套结构可获得预分配、`sizeof` 语义自洽；接口/编译器需要类令牌/解析器协作，且要在基准中验证收益；公共 API 与错误类别需另行设计。影响 L5a/L5b/L6；相关 QA-01。
- **状态**：已接受（设计基线）；当前差距（`sizeof` 无 `py`、StructRef 恒 Err、无公共 API）见附录 A.5/R-13。

### DEC-16 CPython ABI 与 PyO3 版本策略
- **背景**：实现依赖 CPython 内部布局与 cpython 子模块（非 abi3），并锁定 PyO3 0.22；因此每个受支持 CPython 小版本都需要独立扩展构建，升级 PyO3/CPython 都不是透明操作。此前只有约束陈述，没有版本与 ABI 取舍记录。
- **决策**：本基线保持**非 abi3**构建、仅支持 CPython 3.10–3.13，并为每个受支持 CPython 小版本/平台构建独立 wheel；PyO3 固定在本基线验证过的 0.22 系列。任何切换到 abi3、升级 PyO3 主/次版本或声明 free-threaded Python 支持，必须先有独立 DEC：列出收益（wheel 矩阵/性能/可维护性）、兼容性与性能证据、完整测试矩阵与回滚方案。非 abi3 的内部 ABI/unsafe 访问只允许在经审查的热点并列入清单（见附录 A.6），不得扩散到新节点。
- **备选**：A. 现在转 abi3（缩小 wheel 矩阵，但失去 `ob_sval`/KnownHash/直接 dict 等优化，需基准证明可接受）；B. 保持非 abi3 + 每 Python 小版本 wheel（选定基线）；C. 升级 PyO3/追新 CPython（须单独评估，不在基线中顺手做）。
- **后果**：明确发布矩阵和升级成本；新 CPython 版本需要显式支持工作；内部 ABI 清单成为审视对象；任何 ABI 变化不能作为顺带修改。影响 L5a/L6d/L7；相关 QA-01、QA-08。
- **状态**：已接受（设计基线）；当前 PyO3 版本/构建事实见附录 A.4。

### DEC-17 可执行质量门禁（GC、错误保真、性能与分歧登记）
- **背景**：质量需求若只“引用指标/测试文档”而无 CI 或固定夜间的自动门禁，就无法阻止回退；GC 弱引用、回调异常穿透（含子类/BaseException/原因链）与性能预算需要成为可执行验收项，已知 parity 分歧也需要唯一登记。
- **决策**：每一个 QA 的验证必须对应可执行的自动门禁或明确的人工审查：GC 用 `weakref` + 多次 `gc.collect()` 的回归（覆盖普通类、`AlignedStruct`、含 Adapter、嵌套 `StructRef`）作为门禁；用户回调异常用参数化测试覆盖 `ExplicitError`/`CancelParsing` 子类、`KeyboardInterrupt`、`SystemExit`、普通 `Exception`、`__cause__`、`Select`/`Peek` 策略并作为门禁；性能用固定环境/固定依赖的 CI 或 nightly 基准 job 与回归预算（含豁免/负责人）作为门禁。门禁失败应阻断合并/发布；尚未建立的门禁必须作为差距与路线跟踪。已知 parity 语义分歧登记在唯一表（关联 DEC 与测试），未登记差异不得作为“兼容”发布。
- **备选**：A. 依赖文档指标/人工检查（不采用）；B. 用自动门禁 + 可审计豁免流程（选定）；C. 只做 nightly 不做合并门禁（仅作为补充，不替代阻断项）。
- **后果**：质量属性可执行、可阻断回退；需要 CI/基准基础设施与维护预算，需要为每个豁免记录负责人；新增测试若未进门禁不算验证。影响治理/全部层；相关 QA-01/02/03/05/06/07/08、AC-ARCH-01/03/04/07/08。
- **状态**：已接受（设计基线）；当前门禁缺口与证据见附录 A.5/R-14。

**DEC → 影响层 / 质量需求对应（追溯）**

| DEC | 主要影响层 | 相关 QA / AC |
|-----|------------|--------------|
| DEC-01 | L4、L5a、L5b、L6 | QA-01、QA-06 / AC-ARCH-01、AC-ARCH-07 |
| DEC-02 | L1–L7 | QA-01、QA-06 / AC-ARCH-01、AC-ARCH-07 |
| DEC-03 | L3、L4、L5b | QA-04、QA-07 / AC-ARCH-05 |
| DEC-04 | L3、L4、L6c、L6d | QA-02、QA-05 / AC-ARCH-02、AC-ARCH-04 |
| DEC-05 | L5a、L5b、L6b、L7 | QA-03 / AC-ARCH-03 |
| DEC-06 | L6、L7 | QA-05 / AC-ARCH-04 |
| DEC-07 | L3、L4、L5b、L6 | QA-04、QA-07 / AC-ARCH-05 |
| DEC-08 | L5a、L7 | QA-08 / AC-ARCH-06 |
| DEC-09 | L6b、L7 | QA-02、QA-05 / AC-ARCH-04、AC-ARCH-10 |
| DEC-10 | L6b、L6d、L7 | QA-02、QA-05、QA-06 / AC-ARCH-02、AC-ARCH-04、AC-ARCH-10 |
| DEC-11 | L2a、L5a、L5b、L6b | 开放决策，无已接受 AC；见附录 A.5 AR-04 |
| DEC-12 | L1、L2c | QA-06 / 接口评审；见附录 A.5 AR-11 |
| DEC-13 | L3、L4、L5b、L6 | QA-04、QA-07 / AC-ARCH-05；特性设计 AC |
| DEC-14 | L2a、L3 | QA-05、QA-06 / 特性设计 AC |
| DEC-15 | L5a、L5b、L6 | QA-01 / AC-ARCH-07 |
| DEC-16 | L5a、L6d、L7 | QA-01、QA-08 / AC-ARCH-06、AC-ARCH-07 |
| DEC-17 | 全部层（治理） | QA-01/02/03/05/06/07/08 / AC-ARCH-01/03/04/07/08 |

## 10. 质量需求与验收场景

### 10.1 质量需求

每一项 QA 的验证必须对应可执行的自动门禁（CI 或固定环境的 nightly job）或明确的人工审查；仅“参见测试/性能文档”不构成验证。门禁必须固定环境/依赖、给出阈值或失败基线、记录豁免及负责人；尚未建立的门禁列为差距与路线（附录 A.5），不得当作已满足。

| 编号 | 质量属性 | 场景与可度量响应 | 验证方法 |
|------|----------|------------------|----------|
| QA-01 | 性能 | 对代表性结构（含大数组、嵌套、表达式、循环），在固定环境与基准套件下，parse/build 吞吐必须达到[性能](performance.md)定义的门槛；性能敏感变更必须报告对照结果，不得未经说明回退。 | 固定环境/依赖的**自动 CI 或 nightly 基准 job** + 回归预算/豁免/负责人；[基准套件](../bench/README.md)、[性能](performance.md) |
| QA-02 | 安全/内存 | 任意输入字节序列（截断、超大计数、恶意对象/回调）必须返回构造错误或完成，不得崩溃、panic、越界或释放后使用；GIL 约束下的并发/重入调用不得破坏每次调用的 Context 隔离（当前测试缺口见 A.5）。 | Rust 测试、错误路径/压力/fuzz 测试 + 并发/重入用例；[验收标准](acceptance-criteria.md) |
| QA-03 | GC/资源 | 动态创建并丢弃用户类及其句柄后，重复 `gc.collect()` 必须回收该类（`weakref` 失效）；重复定义/丢弃不得线性泄漏（覆盖普通类、`AlignedStruct`、含 Adapter/嵌套 StructRef）。 | **CI 门禁**中的 `weakref` + 多次 `gc.collect()` 生命周期回归测试，失败即阻断 |
| QA-04 | 可扩展性 | 新增带表达式的构造器只改 `ConstructorSpec`、族 builder、`Node`、Python 门面和测试；不得修改全局 `has_expressions`/`ValueKind`/`_EXPR_SLOT_NAMES` 镜像清单。 | 注册表双向覆盖/扩展检查清单（CI 覆盖测试）；评审 |
| QA-05 | 可诊断性 | 失败必须带可区分错误类别、字段/索引 path；`ExplicitError`/`CancelParsing` 子类、`BaseException`、普通异常及 `__cause__` 必须按 DEC-06/09 处理；表达式错误可定位到 `ExprSite`；`SelectError` 带候选链。 | **CI 门禁**中的参数化回调异常/分类/候选链测试；错误路径测试 |
| QA-06 | 兼容性 | 公开 API、线格式与错误类别契约保持有效；parity/system 套件通过；文档声明的差异与限制得到保留或显式更新；**已知 parity 语义分歧必须在唯一登记表中记录并关联 DEC/测试**。 | [API 参考](api/README.md)、[验收标准](acceptance-criteria.md)；兼容性差异登记检查 |
| QA-07 | 可维护性 | 语义决定不依赖通配分支或消息子串；每个构造器/节点/op/错误在注册表或映射中有且只有一条登记；覆盖测试对缺登记失败。 | **CI 覆盖测试** + 编译期穷尽检查 + 评审 |
| QA-08 | 构建/部署 | 受支持 CPython 版本的 wheel 可构建并可加载；扩展缺失、ABI 不匹配或异常类初始化失败时导入立即给出可操作错误。 | CI 构建矩阵 + 导入失败测试；支持矩阵见 DEC-16 |

**需求追溯（architecture 级）**：QA-01→AC-ARCH-01/07；QA-02→AC-ARCH-02/09；QA-03→AC-ARCH-03；QA-04→AC-ARCH-05；QA-05→AC-ARCH-04/10；QA-06→AC-ARCH-01/07/08；QA-07→AC-ARCH-05；QA-08→AC-ARCH-06。详细测试用例与结果文档见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)（ISO/IEC/IEEE 29119-3 文档集的唯一事实源）。

### 10.2 验收场景

| 编号 | Given / When / Then | 关联 |
|------|----------------------|------|
| AC-ARCH-01 | Given 用代表性构造器声明的结构，When 执行 build 后 parse，Then 字段值/字节/错误语义与 API 契约一致且与参考实现 parity 通过 | QA-01、QA-06 |
| AC-ARCH-02 | Given 含长度/条件表达式、超过 16 个字段的结构与引用 Index/Element 的 RepeatUntil，When 执行 parse/build 且索引 >256，Then 结果正确且无生命周期错误 | QA-02、QA-04 |
| AC-ARCH-03 | Given 动态定义并持有实例的类（含 `AlignedStruct`、含 Adapter、嵌套 `StructRef`），When 删除外部引用并反复 `gc.collect()`，Then 类弱引用失效且无 GC 不可见强引用环；该场景必须作为自动 CI 门禁（当前失败基线见附录 A.5） | QA-03 |
| AC-ARCH-04 | Given 用户回调在 Adapter、post-init、hashfunc、factory、Enum/Hex、属性读取等路径抛出 `ExplicitError`/`CancelParsing` 的子类、`KeyboardInterrupt`、`SystemExit`、普通 `ValueError`，When 执行 parse/build 及 `Select`/`Peek` 候选，Then 子类控制流保真、BaseException 原样传播、普通异常带 path/site 且 `__cause__` 保留、`SelectError` 带候选链；此参数化测试必须作为 CI 门禁 | QA-05 |
| AC-ARCH-05 | Given 仅按扩展检查清单新增一个测试构造器，When 编译并运行覆盖测试，Then 无需修改全局镜像清单；删除任一注册/元数据条目会使覆盖测试失败 | QA-04、QA-07 |
| AC-ARCH-06 | Given 在受支持 CPython 上安装 wheel，When 导入并执行代表性 parse/build，Then 成功；扩展缺失/ABI 不匹配/异常类初始化失败时导入立即失败并给出可操作消息 | QA-08 |
| AC-ARCH-07 | Given 一次性能敏感的内部重构，When 运行固定环境/依赖的自动 CI 或 nightly 基准 job 与测试门槛，Then 结果可复现且无未说明的回归；owned 槽位的引用计数成本按设计记录（低于预算或带负责人豁免） | QA-01、QA-06 |
| AC-ARCH-08 | Given 任一已知 parity 语义分歧（如 context 快照、错误/取消策略），When 运行兼容性登记检查/评审，Then 它在唯一登记表中有条目，关联 DEC、理由与测试，并与 API 文档一致；未登记差异不得作为兼容发布 | QA-06 |
| AC-ARCH-09 | Given 在 GIL 约束下并发调用同一只读计划及回调重入 `parse`/`build`，When 运行并发/重入测试（含当前缺口回归），Then 每次调用 Context/Stream/Path 隔离、计划不被修改、无共享可变状态破坏；该测试纳入自动门禁 | QA-02 |
| AC-ARCH-10 | Given 一个含表达式与一个仅原子字段的 Struct，When 分别通过 Adapter 读取 context 或在 `Select` 候选失败后检查实例与表达式值，Then Adapter context 形态一致、失败候选的流与 Context 全部回滚、实例字段与槽位值一致、父环境按名读取与表达式可见性一致 | QA-02、QA-05 |

## 11. 风险与技术债

| 编号 | 风险/技术债 | 影响 | 缓解/处置 | 触发条件/负责 |
|------|-------------|------|-----------|----------------|
| R-01 | owned 槽位写入的引用计数成本可能影响循环热路径 | 吞吐下降 | 接受为正确性代价；仅在基准证明必要时引入不逃逸的 `EvalView`，不得回退借用指针 | 性能门禁；维护者评审 |
| R-02 | GC 协议与共享计划交互复杂；`__clear__` 可能释放其他持有者仍在用的数据 | 内存安全/泄漏 | 优先通过计划/类解耦与弱引用消除环；必须实现 GC 协议时用生命周期测试覆盖多持有者，禁止随意清空共享计划 | 发现无法拆环的强边时 |
| R-03 | Python/Rust 两侧的 ID、站点、子槽位或 op 表漂移 | 静默错误或运行期失败 | 生成单源或初始化/测试双向校验；注册表覆盖；新增项检查清单 | 任一构造器/op 变更 |
| R-04 | 注册表/编译器分族迁移期间新旧路径并存 | 双源漂移、行为差异 | 每族迁完即删除旧分支；等价性测试与覆盖测试；不长期双轨 | 迁移期间 |
| R-05 | FFI/unsafe 热点、用户数据导致的 panic 或重入 | 崩溃或未定义行为 | 审查 unsafe 并写 SAFETY；用户输入返回 `Result`；禁止 `expect` 数据查找；fuzz/压力测试；重入使用独立 Context | 安全评审与测试 |
| R-06 | fail-fast 导入对“无扩展开发”用户是破坏性变化 | 安装/体验问题 | 在 API/安装文档中说明；提供明确的构建提示；纯 Python 开发走独立显式入口 | 发布前文档/兼容性评审 |
| R-07 | 用户回调点遗漏统一边界 | 控制流异常被降级 | 回调清单 + 覆盖测试；静态审查所有 Rust→Python 调用 | 新增回调点时 |
| R-08 | 类型前向引用仍为开放决策；现有 lazy 机制/测试与生产入口不匹配，文档容易把死代码当成承诺 | 维护负担/误导 | 按 DEC-11 先决策：不支持则删除并修文档，支持则先定义显式语法与单管线 AC；决策前不作为义务 | DEC-11 决策/路线图 |
| R-09 | 错误语义收敛（isinstance 子类、`BaseException` 直通、`__cause__`、`Select`/`Peek` 只重试 DataMismatch）可能改变既有行为 | 控制流被降级或兼容性回归 | DEC-06/09 + 参数化穿透测试作为 CI 门禁 + API 变更评审 | 迁移/发布 |
| R-10 | Context 双权威/Adapter 三形态/候选不回滚会产生实例值与表达式值不一致，且现有测试未覆盖 | 数据不一致/用户可观察差异 | DEC-10 的槽位权威、单一映射、候选回滚；快照语义与 parity 差异登记 | Context/Select 变更时 |
| R-11 | 常量整数参数被当作表达式会导致字段 Required→Optional、整 Struct 走表达式路径 | 默认值/性能/实例化行为变化 | DEC-13；常量 vs 表达式站点/默认值矩阵测试 | 编译/默认值实现迁移时 |
| R-12 | 声明协议未校验（缺 `@dataclass`、`InitVar`、带参 `__post_init__`、`slots=True`）可能静默或运行期失败 | 声明错误晚/不可诊断 | DEC-14 的编译/首次使用校验与负例测试 | 声明/装饰器变更 |
| R-13 | `sizeof` 无 GIL、嵌套 `StructRef` 恒 Unknown、无公共 API，导致预分配覆盖与性能说明不准确 | 性能宣称/能力缺失 | DEC-15 的 `sizeof(py, ctx)`/plan 级 static_size 设计；基准评估 | 性能/大小计算变更 |
| R-14 | 质量门禁未在 CI 执行：无性能 job、无 GC 弱引用/回调异常穿透自动门禁；线程/重入未验证 | 回退/控制流缺陷无法阻断 | DEC-17 + QA/AC 门禁建设；附录 A.5 当前缺口 | 每个发布周期 |
| R-15 | parity 已知语义分歧无统一登记，可能被误当兼容 | 迁移行为差异 | QA-06/AC-ARCH-08 的唯一登记表 + DEC/测试关联 | 兼容性评审 |
| R-16 | 非 abi3/PyO3 0.22 锁定的升级、CPython 3.14/free-threading 支持是必然变化轴 | 构建矩阵/性能/兼容 | DEC-16：升级/转 abi3 必须独立 DEC 与完整矩阵，不顺手修改 | 依赖/平台升级 |
| R-17 | 内部辅助类型重复定义（`EnumInteger*`）与异常 `args` 双路径（低优先一致性债） | 身份判断/维护混乱 | 单源化内部类型；`args` 差异仅作低优先一致性改进，不宣告为稳定契约 | 相关模块重构时 |
| R-18 | CPython 互操作边界不完整（R6 伪层）：unsafe/私有 ABI/运行期 import/回调散落在多个节点 | 审计点分散/错误分类遗漏 | DEC-06/17 与 L7 实体化；附录 A.6 的清单作为迁移前 as-built 证据与迁移后 allowlist | 每个新节点/回调点 |

有意延期/接受的设计债：`EvalView` overlay（仅当性能基准证明必要）、注册表/op 表的完全生成式实现（先以单源声明 + 校验满足需求）、第三方描述符 ABI（非目标）、运行时 schema 热重载（非目标）。这些取舍不改变正文的规范性要求。

## 12. 术语

| 术语 | 定义 |
|------|------|
| 架构 / 架构描述 | 架构是系统的根本组织（构建块、关系、约束关系的原则）；本文是架构描述（利益相关者、视点/视图、对应关系、决策与理由），不是系统本身。 |
| 视点 / 视图 | 视点是一套约定（关注点、元素、关系、约束）；视图是按视点产生的实际描述（本文的章节/图/表）。 |
| 层（L1–L7） / 子层 | 本架构的逻辑分层单位；子层（如 L2a、L5b、L6a）是在同一大层内具有独立变化轴/边界的部分。 |
| 描述符 / 构造器 | 声明一种二进制结构或值变换的 Python 对象；用于 `field(subcon)` 或作为其他构造器的子构造器。`Descriptor` 是门面，`ConstructorSpec` 是其编译期元数据。 |
| `ConstructorSpec` | 每个构造器的单一机读声明：稳定 ID、族、参数、表达式站点、子槽位、值策略、builder/门面等信息。 |
| `ConstructorId` | 构造器的稳定语义标识（不是 Python 类名）；用于注册表分派与覆盖检查。 |
| `ExprSite` | 某个构造器参数位置上对表达式的消费点：拥有字段、构造器、唯一站点的 `SiteId`、期望类型。 |
| `ExprEnv` | 编译期的表达式作用域模式：槽位（字段/循环元素/循环下标）与可选的只读父环境。 |
| `ExprProgram` | 编译后的表达式：op 序列、`ExprEnv`/`ExprSite`、最大栈深等元数据。 |
| `EnvFrame` / `EvalView` | 运行期某层作用域的 owned 槽位存储；可选、只读、不可逃逸的瞬时叠加视图（借用当前调用栈的临时值，不改变所有权基线）。 |
| `ExecutionPlan` / `CompiledSchema` | 不可变执行计划（节点树、字段计划、摘要；不持用户类强引用）；绑定到用户类的 Python 句柄（`Arc<ExecutionPlan>` + 类弱引用/类令牌），由入口与 `SchemaResolver` 使用。 |
| `SchemaResolver` | 嵌套类型/计划解析器；以弱引用或类型键解析，不作为强根。 |
| `NodeMeta` / `PlanSummary` | 节点在构造时产出的元数据 / 整个 Struct 计划的汇总（是否使用表达式、环境摘要、静态大小等）。 |
| `ValuePolicy` | 字段 build 值来源的声明式策略（实例/常量补值/计算/透传/控制/Index 等）。 |
| `call_user` / `CallSite` | Rust→Python 用户回调的唯一调用/错误分类入口；调用点类别（Adapter decode/encode、post-init、hashfunc、factory、属性读取等）的数据标签。按 Python `isinstance`/子类语义识别 `ExplicitError`/`CancelParsing` 及其子类；`BaseException` 直通；普通 `Exception` 包装并保留 `__cause__`。 |
| 错误分类学 / `ErrorCategory` | L7 对 `ConstructError` 的唯一分类：**DataMismatch**（候选可重试的数据不匹配）、**Program**（不可重试的程序/编译/表达式不变量错误）、**Control**（ExplicitError/CancelParsing 及子类）、**Host**（非 Exception 的 BaseException）、**User**（回调普通异常，包装后不参与重试）。`Select`/`Peek` 只重试 DataMismatch（DEC-09）。 |
| Context 权威 / 投影 / 回滚 | 对编译消费者，owned 槽位是唯一权威；可见实例/回调映射是投影，不是第二事实源。Adapter context 必须是形态一致的映射视图（本基线为只读快照/投影），回调不得直接改写权威值；`Select`/`Peek` 候选失败必须回滚 Stream 与 Context 副作用（DEC-10）。 |
| 声明协议（`@dataclass` / `InitVar`） | 类必须被 `@dataclass` 正确装饰；`InitVar`、带参 `__post_init__`、不支持的 `slots=True` 必须被明确拒绝；`parse` 绕过 `__init__`、只调用无参 `__post_init__`（DEC-14）。 |
| owned / borrowed | owned：持有强引用（`Py<T>`，clone 增计数、drop 释放）；borrowed：仅在当前调用/GIL 作用域内的借用（`Bound<'py,T>`）。 |
| GIL / GC 协议 | CPython 全局解释器锁 / 对象参与的循环 GC 协议（`__traverse__`、`__clear__`、`tp_traverse`/`tp_clear`）。 |
| `path` | 错误定位的字段/索引路径（如 `root.items[2]`）；与 `ExprSite` 一起用于诊断。 |
| 前向引用（表达式） / 类型前向引用 | 对同层后序字段的引用编译期必须拒绝（表达式规则）。**类型前向引用**（引用尚未定义/编译的嵌套类型）当前无公开表达语法，是否支持是开放产品决策 DEC-11；在决策前不作为义务，也不把 lazy/`UnresolvedReferenceError` 当作已承诺能力。 |
| L1–L7 速查 | L1 用户 API 门面；L2 声明与 Python 扩展（L2a 字段/dataclass、L2b 宏、L2c Adapter）；L3 描述符/构造器库；L4 表达式前端与编译；L5 编译与桥接（L5a FFI/入口、L5b Schema 编译）；L6 执行与运行时（L6a 原子节点、L6b 复合/Struct、L6c VM、L6d Stream/Context/Path）；L7 CPython 互操作与错误诊断。 |

## 附录 A（非规范）：现状差距与迁移

> 本附录不属于规范性要求；记录当前实现、与正文的差距、迁移阶段和验证/测量。实现变化时同步本附录。

### A.1 已落地基线

- **owned 表达式槽位**：`Context` 的表达式槽位为 `Option<Py<PyAny>>`（前 16 个内联，超出放溢出 `Vec`，不再截断）；`set_expr_value_raw`/`expr_value_ptr` 等借用指针 setter 已删除。`RepeatUntil` 的 Index/Element 使用 owned 写入；`inject_fields`/`take_fields`/`init_expr_values` 清空旧槽。`Sequence`/`Union`/`FocusedSeq` 已通过 `new_child_inherit_expr` 的 `clone_ref` 继承外层表达式环境。
- `Node::has_expressions` 已去掉通配并覆盖 `Bytes(Expr)`/`Computed` 等变体（但仍为手写汇总，见 A.2）。
- `__post_init__`/Adapter 的回调错误仅按精确异常类做了初步分类（子类、`BaseException`、原因链不满足 DEC-06/09，见 A.5 AR-05）。
- `Union::build` 已去掉重复查找的 `expect`；`_descriptors` 与 `_conditional` 的循环导入已通过移动 `Renamed` 解除。
- 详见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)的验证基线。

### A.2 与规范正文的差距

| 编号 | 当前实现 | 与正文的差距/目标 |
|------|----------|-------------------|
| G-ARCH-01 | owned 槽位已落地；但 `Sequence`/`Union`/`FocusedSeq` 仍整份复制父槽位并用 `inherit_expr` 抑制写入；`RepeatUntil` 把 Index/Element 写进字段槽位；无 `EvalView`（`src/context.rs`、`src/nodes/repeat_until.rs`、`src/nodes/sequence.rs` 等） | 目标为显式 `ExprEnv` 父链 + 循环虚拟槽位；`EvalView` 可选；不得回退 owned 基线（见[表达式设计](design/expressions.md)附录 A） |
| G-ARCH-02 | 编译产物/节点/用户类形成 GC 不可见强环：`CompiledSchema` 与 `StructNode` 均强持 `cls`，`StructRefNode` 强缓存对端 schema，Adapter 节点持 bound method；PyO3 类型未实现 `__traverse__`/`__clear__`。`gc.is_tracked(schema)==False`；动态类 weakref 经 `gc.collect()` 仍存活；宏生成的类/含 Adapter 的类亦泄漏（A.5 AR-01、A.6） | DEC-05：计划不持类、句柄弱引用/入口令牌、`SchemaResolver` 弱缓存，必要时 GC 协议；GC weakref 门禁（DEC-17） |
| G-ARCH-03 | 元数据镜像：`ValueKind::classify` 有 `_ =>` 兜底；`Node::has_expressions` 为手写全变体 `match` + 节点级方法；`compile_schema` 用两条来源（`expr_programs` 与树扫描）OR 合成 `has_expressions`；`try_eval_simple_cmp` 复制 VM 语义；`InitDefault` 以 0/1/2 魔数跨 FFI；错误类指针数组手写（结构测量见 A.4） | DEC-07：节点元数据/`PlanSummary`/`ValuePolicy` 派生，单一 op 表，语义性通配消失 |
| G-ARCH-04 | 描述符→节点按 Python 简单类名字符串/duck typing 分派（另有少量 Rust pyclass `extract` 分支）；表达式参数为扁平键 + 全局槽位名，部分包装器透传 `&[]` 丢失已收集表达式；`_expr_params`、`_EXPR_SLOT_NAMES`、Python/Rust 两份 opcode 表并存（A.5 AR-02/03） | DEC-03/04：`ConstructorId`/`ConstructorSpec` 注册表、显式 `ExprSite`/子槽位、按族拆分与单一 op 表（见[描述符设计](design/descriptors-and-extensibility.md)附录 A） |
| G-ARCH-05 | 仅少数回调点显式调用 `classify_user_pyerr`，且按精确类对象指针；`Checksum` hashfunc、`NamedTuple` factory、`EnumInteger`、`Hex*`、`getattr` 等直接 `map_err`；用户子类被吞/包装，`KeyboardInterrupt` 被吞或包装为 Generic，`__cause__` 丢失；`Select`/`Peek` 把非 Explicit 全部当候选失败、无候选链（A.5 AR-05/06） | DEC-06/09：统一 `call_user` + isinstance/子类 + BaseException 直通 + cause；错误分类学与 `Select`/`Peek` 容错策略 |
| G-ARCH-06 | 类型前向引用/lazy：公开语法没有前向引用入口，`compile_schema` 生产路径不产生 `UnresolvedReference`，lazy 桩只在 monkeypatch 测试可达；扩展缺失时并非半可用，而是在深栈以普通 `ConstructError` 失败（不是可操作的 `ImportError`），多处 `try/except ImportError` 是无效策略，`__all__` 无校验（A.5 AR-04、A.6） | 前向引用按 DEC-11 先决策（不支持则删除桩/测试，支持则先定义语法与单管线 AC）；扩展按 DEC-08 fail-fast；不得把 lazy 当既定目标 |
| G-ARCH-07 | 无独立不可变 `ExecutionPlan`/`SchemaResolver`/统一 Resolver：`StructRefNode` 运行期读 `cls._construct_compiled` 并 `OnceLock` 强缓存；目标类型的语义环 `schema → Node → StructRef → CompiledSchema`；`Context` 以 `inject_fields` 借用实例 dict（`src/schema.rs`、`src/nodes/struct_ref.rs`、`src/context.rs`、`src/nodes/struct_node.rs`）；`_mixin.py` 同文件承载 L1/L2a/L4 等 | DEC-05/10 + 第 5–6 章：计划/解析器/运行时分层；Context 在边界同步实例 dict；语义环消除；按变化轴拆分 |
| G-ARCH-08 | 表达式能力：`ExprOp` 仅 i64 栈 + `GetInt`；字符串 key 走 `SwitchKey::FieldRef(FieldName)`、`Probe.into` 走字段名，无 `GetField`；VM 栈槽上限只在运行期检查（深层合法表达式可编译、parse 才失败）；常量整数参数被编为 `Const` 程序；包装器子 Context 中按名读取看不到外层字段；`Select` 失败候选不回滚 Context（A.5 AR-03/09/10/12/16） | DEC-04/09/10/13 + [表达式设计](design/expressions.md)附录 A |
| G-ARCH-09 | 声明/接口/身份不一致：缺 `@dataclass` 可静默编译，`InitVar`/带参 `__post_init__` 只在运行期失败；`sizeof` 无 GIL、嵌套 `StructRef` 恒 Err、无公共 API；`EnumInteger*` 在两处定义、类型 identity 不同；异常 `args` 有两条构造路径（低优先一致性债）；PyO3/非 abi3 无专门决策（A.5 AR-13/14/15/19） | DEC-14（声明校验）、DEC-15（sizeof/GIL）、DEC-07（单一定义）、DEC-16（ABI/PyO3）；见[描述符设计](design/descriptors-and-extensibility.md)与[所有权设计](design/ownership-and-ffi.md)附录 A |
| G-ARCH-10 | 质量治理：CI 无性能/GC/异常穿透门禁；测试中无 GC weakref 类回收、无 `ExplicitError` 子类/`KeyboardInterrupt`/`SystemExit` 用例；线程/重入未验证；parity 已知语义分歧无统一登记（A.5 AR-18） | DEC-17：各类门禁可执行且阻断回退；QA-01/02/03/05/06 的验证方式与 AC-ARCH-03/04/07/08/09；线程/重入纳入自动门禁 |

### A.3 迁移阶段与出口标准

| 阶段 | 范围 | 出口标准 |
|------|------|----------|
| **A 安全与语义保真** | owned 槽位（已落地，保持）；统一 `call_user` 与错误分类学（DEC-06/09：isinstance 子类、BaseException 直通、cause、Select/Peek 仅重试 DataMismatch、SelectError 候选链）；打破 GC 强引用环；Context 权威/投影/回滚（DEC-10）；用户数据不触发 panic/重复查找 `expect`；同时按 DEC-17 建设 GC/异常/性能自动门禁 | 弱引用 GC 门禁、参数化异常穿透门禁、Context 回滚/一致性测试通过并进入 CI；所有权/错误边界不变量通过；性能无明显回退；当前失败基线见 A.5/A.6 |
| **B 单一元数据与声明/接口** | 引入 `ConstructorId`/`ConstructorSpec`、`ExprSite`/子槽位、`ExprEnv`/`GetField`/循环虚拟槽位；`has_expressions`/`ValueKind` 从元数据派生；`compile.rs` 与 Python 描述符按族拆分；按 DEC-11 决策前向引用（不支持则删机制，支持则先定义语法与单管线 AC）；常量参数边界（DEC-13）；声明协议校验（DEC-14）；`sizeof`/GIL 设计（DEC-15）；描述符独立执行明确不支持（DEC-12）；扩展导入 fail-fast | 新增构造器检查清单不再改全局镜像；注册表双向覆盖通过；旧路径按族删除；parity/system 测试不回归；声明/常量/尺寸接口的 AC 通过 |
| **C 结构与性能深化** | `ExecutionPlan` 用 `Arc` 共享并引入 `SchemaResolver`；可选 `EvalView`；op 表/注册表进一步生成或运行时校验；节点访问器可由宏派生；按 DEC-16 评估 ABI/PyO3 升级 | 性能达到[性能](performance.md)门槛并被自动门禁守住；无 GC 泄漏；热路径分配/引用计数不退化；升级有独立 DEC 与矩阵 |

质量门禁建设（DEC-17）应与阶段 A 并行启动：先用 A.5/A.6 的失败探针建立 GC/异常/性能基线，再随修复转绿；缺少可执行门禁的 QA 不能算完成。迁移方法：新注册表/新编译路径与旧分支并行引入，由一致性测试保证等价，每迁完一个族就删除旧分支；按族切换（先无表达式族，再表达式消费族，最后特殊值策略族）；每个阶段以不变量、parity、错误路径与性能门槛为出口。DEC-11 决策前不投入 lazy/延迟解析目标；当前实现的详细迁移记录见各特性设计附录 A。

### A.4 测量与基线（非规范）

- 独立审视/交叉复核时的结构测量（属快照，不作规范常量，代码变化时重测）：`ConstructError` **34 个变体**（不是 35）；`Node` **61 个变体**；公共描述符类 **59 个**（55 个 Python 类 + 4 个 Rust pyclass）；`_descriptors.py` 内 48 个 `*Descriptor` 类；`compile.rs` 约 7,896 行（入口与全部 builder 混在一起）；`src/` 约 28 处 `unsafe {`；表达式 VM 运行期常量 `VM_STACK_SLOTS = 32`。
- owned 槽位落地后的 `set_field_at` 微基准约为 **8.5ns → 20.5ns**（引用计数成本）；该成本作为正确性代价接受，`EvalView` 不在该轮范围，后续按基准再评估。
- 审视时 CI 只有 3 个 job（`commitlint`、`rust-checks`、`python-tests`），**没有性能 job、GC weakref 门禁、回调异常穿透/子类/BaseException 参数化门禁**；测试中也没有 GC 弱引用回收、`ExplicitError`/`CancelParsing` 子类、`KeyboardInterrupt`/`SystemExit` 用例；线程/重入未验证；parity 无已知分歧登记表。目标门禁见 QA/AC/DEC-17。
- 当前完整的测试分层、环境与门槛见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)；性能数据与复现方法见[性能](performance.md)与[基准套件](../bench/README.md)。

### A.5 独立架构审视确认项（非规范）

> 来源：双模型独立架构审视 + 交叉复核 + Lead 裁决。ID 为本文档的确认项编号；证据为独立审视的静态核查/运行探针摘要（失败基线见 A.6.5），归属指回正文决策/需求/AC。严重度为本次审视判断，不是规范等级。

| ID | 确认项（证据摘要） | 严重度 | 归属（DEC/FR/AC） | 开放决策 |
|----|--------------------|--------|-------------------|----------|
| AR-01 | **GC 不可见强环**：`CompiledSchema`/`StructNode` 持 `cls`，`StructRef` 强缓存 schema，Adapter 节点持 bound method，无 `__traverse__`/`__clear__`；`gc.is_tracked(schema)==False`，动态类 weakref 经多次 `gc.collect()` 仍存活，`AlignedStruct`/含 Adapter 的类同样泄漏 | 严重（P0） | DEC-05；FR-OWN-05/06；AC-ARCH-03、AC-OWN-01 | —（已接受） |
| AR-02 | **类名字符串分派 + duck typing**：按简单类名分派、`hasattr("_construct_compiled")`/`_decode/_encode` 猜 StructMixin/Adapter；无关同名类可被劫持，描述符子类反被拒 | 高 | DEC-03；FR-DESC-02；AC-DESC-02 | — |
| AR-03 | **表达式扁平键 + 透传不对称**：`expr_programs[field]["param"]` 同名冲突（如两个 `Bytes` 的 length）；Enum/FlagsEnum/Mapping/OneOf/NoneOf/NamedTuple 的 inner 编译传 `&[]`，Python 已收集的表达式被丢弃且报错归因错误 | 高 | DEC-04；FR-EXPR-03/05/15；AC-EXPR-03/15；[表达式设计](design/expressions.md)附录 A | — |
| AR-04 | **类型前向引用/lazy 生产不可达**：`compile_schema` 生产路径不构造 `UnresolvedReference`，该错误只在运行期 `StructRefNode` 或手工篡改类属性时出现；公开语法无法表达前向引用（类体 `NameError`）；lazy 测试全靠 monkeypatch；代码/文档叙述却把它当能力 | 高（决策风险） | DEC-11（替换原“延迟解析”前提）；DEC-08 改写；A.2 G-ARCH-06；FR-DESC-12/AC-DESC-12 改为开放条款 | **待决策（DEC-11）** |
| AR-05 | **回调边界与异常语义**：仅少数调用点显式分类且按精确类对象指针比较；`ExplicitError`/`CancelParsing` 子类在 Select 被吞/在 `__post_init__` 被包成 Generic；`KeyboardInterrupt` 在 Select 被吞、在字段根/`__post_init__` 被包成 Generic；普通异常 `__cause__` 为 None；`hashfunc` 抛 `CancelParsing` 变成 `ChecksumError` | 高 | DEC-06/09；FR-OWN-08/09；AC-ARCH-04、AC-OWN-05/06/13 | — |
| AR-06 | **`Select`/`Peek` 吞非候选错误且无候选链**：除 Explicit 外一律回退；`Compilation`/`UnresolvedReference`/表达式不变量/`CancelParsing`/KBI 均可被吞；`SelectError` 不带候选错误列表；缺错误分类学 | 高 | DEC-09；FR-OWN-09/13；AC-OWN-06/13 | — |
| AR-07 | **元数据镜像与双表**：`ValueKind::classify` 通配兜底、`has_expressions` 手写全变体 `match` + 节点级方法 + 两路 OR 合成、opcode 两份字符串表、`try_eval_simple_cmp` 复制 VM 语义、`InitDefault` 0/1/2 魔数、错误类指针数组；有漏项导致运行期失败的缺陷类 | 中高 | DEC-07；FR-EXPR-11；FR-DESC-06；AC-EXPR-08；AC-DESC-06/10 | — |
| AR-08 | **Context 双权威 + Adapter context 三形态**：字段 dict 与 owned 槽位可合法分叉；只读原子字段时 Adapter context 为 `None`，含表达式时 parse 为实例 `__dict__`、build 为独立 dict；后序 Adapter 写 `a=99` 时 `inst.a==99` 而 `Bytes(a)` 仍读旧槽位；与上游 construct 写穿语义不同 | 中高 | DEC-10；FR-OWN-03/14；AC-OWN-03/12、AC-ARCH-10 | — |
| AR-09 | **`Select` 失败只回滚流，不回滚 Context**：失败候选改写的 dict/槽位保留，随后表达式/字段读取得到“parse 成功但实例与表达式值不一致”的对象（`x=99` vs 槽位/尾部长度 7 的探针） | 高 | DEC-10；FR-OWN-14；AC-OWN-11、AC-ARCH-10 | — |
| AR-10 | **包装器子 Context 按名读取看不到外层字段**：同一结构表达式 `Bytes(x)` 能在子 Context 读外层字段，`Probe(into="x")`/`Checksum(bytesfunc=...)` 的按名读取却报 missing（`get_field` 不沿父环境） | 中 | DEC-10；FR-EXPR-14；AC-EXPR-13、AC-ARCH-10 | — |
| AR-11 | **R6 仅部分隔离**：`instance.rs`/`error.rs` 只覆盖部分 CPython 辅助；节点直接 `call1`/`getattr`/`import_bound`/创建 PyLong/PyFloat 等；unsafe/私有 ABI 访问也在 `schema.rs`/`error.rs`/`instance.rs` | 中高 | DEC-06/17；目标 L7；FR-OWN-08；A.6.4 清单 | —（以 unsafe/私有 ABI/运行期 import 清单为准，不以 `use pyo3` 计数） |
| AR-12 | **VM 32 槽上限只在运行期检查**：40 层嵌套表达式可编译，parse 才抛 Generic `max_stack 41 exceeds VM_STACK_SLOTS 32`；31 层正常；无编译期拒绝 | 中 | DEC-04；FR-EXPR-15；AC-EXPR-14 | — |
| AR-13 | **声明协议缺口**：缺少 `@dataclass` 仍可静默编译/parse/build（无正常 `__init__`/`repr`/`eq`）；`InitVar` + 带参 `__post_init__` 只在 parse 时 TypeError；无编译期校验 | 中 | DEC-14；FR-DESC-14；AC-DESC-14 | — |
| AR-14 | **`sizeof` 缺 GIL/嵌套恒 Err/无公共 API**：`Construct::sizeof` 无 Python 令牌，StructRef 恒 Unsupported；嵌套结构无 `static_size` 预分配；公共用户 `sizeof` 暂不存在 | 中 | DEC-15；A.4；[所有权设计](design/ownership-and-ffi.md)附录 A | — |
| AR-15 | **`EnumInteger*` 双定义**：`_internals.py` 与 `_descriptors.py` 各定义/使用一套，类 identity 不一致；文档/类型说明漂移 | 中低 | DEC-07；FR-DESC-15；AC-DESC-15；[描述符设计](design/descriptors-and-extensibility.md)附录 A | — |
| AR-16 | **常量整型参数被编为 `Const` 程序**：`Bytes(2)` 字段在 `dataclasses.fields` 显示 `kw_only=True, default=None`； `P(n=1).build()` 报缺值；整 Struct 被迫走表达式路径；`Bytes(count)` 与 `Bytes(2)` 行为被混同 | 中 | DEC-13；FR-EXPR-13；FR-DESC-13；AC-EXPR-12、AC-DESC-13 | —（已决策：常量参数不是 `ExprSite`） |
| AR-17 | **Adapter 独立/嵌入两套语义**：描述符/Adapter 无独立 `parse`/`build` 完整上下文；历史 docstring/示例给出不存在的 `d.parse()`；API 文档限制独立调用；嵌入 Struct 才可用 | 中 | DEC-12；FR-DESC-01/02 边界；[描述符设计](design/descriptors-and-extensibility.md)附录 A | **已决策：本基线明确不支持独立调用**（DEC-12） |
| AR-18 | **治理/质量门禁缺口**：CI 无性能 job、无 GC weakref、无回调子类/`BaseException` 参数化门禁；无弱引用/相关用例；线程/重入未验证；parity 已知语义分歧无统一登记 | 中 | DEC-17；QA-01/02/03/05/06；AC-ARCH-03/04/07/08/09；A.4 | — |
| AR-19 | **不列为缺陷的两项**：`Probe` 向 stdout 打印是已文档化契约（不算 bug；只需保持文档一致）；异常 `args` 有两条构造路径是低优先一致性债，不是稳定契约（异常类/path/`str(e)` 才是契约） | — / 低（一致性债） | 不新建缺陷；`args` 的一致性可在相关重构中统一；Probe 契约见 API 文档 | — |
| AR-20 | **CPython ABI/PyO3 策略缺决策**：非 abi3 + 每 CPython 小版本 wheel、PyO3 0.22 锁定、unsafe 热点收益未量化，之前仅有约束陈述 | 中低（治理） | DEC-16；C-01；A.6.4 | —（已接受基线；升级/转 abi3 需独立 DEC） |
| AR-21 | **as-built 依赖违反目标层规则**：Python 侧 `_conditional`↔`_mixin` 双向依赖、`_mixin` 同文件混合 L1/L2a/L4、`_descriptors` 定义分散；Rust 侧 `schema ↔ nodes(struct_ref)` 成环、`compile.rs` 入口与 builder 混居、节点直接使用 CPython | 中 | A.6.1–A.6.3；DEC-03/05；迁移阶段 B | — |
| AR-22 | **扩展缺失导入与导出校验**：`__init__.py`/`_mixin.py` 的 `try/except ImportError` 并未提供真实纯 Python 降级；缺扩展时首次类编译在深栈以普通 `ConstructError` 失败（不是可操作的 `ImportError`）；`__all__` 为手写且无覆盖校验，无法证明与真实导出一致 | 中 | DEC-08；FR-OWN-11；AC-OWN-08；A.2 G-ARCH-06；A.6.5 | — |

### A.6 as-built 依赖、违规边与失败证据（非规范）

#### A.6.1 Python 侧 as-built 模块依赖（摘要）

```text
__init__.py ──► _errors, _mixin, _descriptors, _conditional, _adapters, _macros, _hashalgo
_mixin ──► _errors；局部/延迟 import _descriptors（RepeatUntil/Element/Index 等）
_conditional ──► _descriptors, _errors, _mixin
_descriptors ──► _errors, _neoconstruct_core（Rust 扩展）
_adapters ──► _errors（以及公开上下文/结果约定）
_macros ──► _descriptors, _errors, _mixin；（函数内）_adapters
_hashalgo ──► 标准库 enum
```

相对目标层的主要违规/耦合边：
- `_conditional`（目标 L3 描述符库）依赖 `_mixin`（目标 L2a/L4），`_mixin` 又局部依赖 `_descriptors`（L3）：L3 与 L2a/L4 没有清晰边界，且同一事实分散在表述/表达式中。
- `_mixin.py` 同时承载 L1 公共方法、L2a 字段/dataclass 集成、L4 表达式前端与编译、部分 L3 描述符定义（`Tell/Computed`）；不能按层独立变化与测试。
- `__init__.py` 静态导入全部族、`__all__` 手写且无覆盖校验；没有注册表/清单驱动导出。
- `_descriptors` ↔ `_conditional` 的直接模块环已通过移动 `Renamed` 解除，但上述反向依赖与文件混居仍在。

#### A.6.2 Rust 侧 as-built 模块/类型依赖（摘要）

```text
lib.rs ──► compile, schema, descriptors, nodes::format_field, error（模块注册/初始化）
compile.rs ──► 几乎全部 nodes::*；schema::CompiledSchema；error, expr, stream
schema.rs ──► context, error, nodes::{Construct, Node, struct_node::InitDefault}, path, stream
nodes/struct_ref.rs ──► schema::CompiledSchema（运行时由 cls._construct_compiled 取得并 OnceLock 强缓存）
nodes/* ──► context, error, expr, instance, path, stream；多数节点还直接 use pyo3 / 调用 CPython
```

相对目标层的违规/耦合边：
- **语义/类型环**：`schema.rs`（`CompiledSchema` 持 `Node`）→ `nodes`（`StructNode` 持类、`StructRefNode` 持 `Py<PyType>`）→ `struct_ref.rs`（缓存 `Py<CompiledSchema>`）→ 回到 `schema.rs`。Rust 同 crate 可互相引用，故不是编译错，但破坏“计划/解析器/运行时”分层；目标用 `ExecutionPlan`（不持类）+ `SchemaResolver` 打破。
- **编译入口与 builder 混居**：`compile.rs` 同时是 L5a 的 `compile_schema` 入口与 L5b 全部族 builder；按 `type(desc).__name__` 分派并读取描述符属性。
- **`StructRefNode` 反向依赖类生命周期**：运行期读 `_construct_compiled` 并强缓存 schema；没有独立 Resolver，导致 GC 环与模块环。
- **节点直连 CPython/用户代码**：多数节点绕过目标 L7，直接 `call1`/`getattr`/`setattr`/创建 `PyLong`/`PyFloat`、读取 `__dict__` 或调用 Python 函数；L7 只是“应有职责+部分模块”，不是真实隔离层。

#### A.6.3 目标层 vs as-built 违规边（对照）

| 目标规则（5.5） | as-built 违反点（证据） | 处置 |
|-----------------|--------------------------|------|
| D-01/D-02：L1 只依赖声明的层；L3 不依赖 L2a/L4 | `_conditional`→`_mixin`→`_descriptors` 反向依赖；`_mixin` 混合多层 | 阶段 B 按族拆分并重导出；`_spec` 成为 L3 叶子 |
| D-03/D-04：L5b 不依赖 Python 用户类；L5a/L5b 入口分离 | `compile.rs` 入口+builder 同文件；`CompiledSchema`/`StructNode`/`StructRef` 环 | DEC-03/05；拆分 `compile/`，ExecutionPlan+Resolver |
| D-05：L6 不依赖 CPython/Python 用户代码（经 L7） | 多数节点直接 PyO3/CPython/Python 调用；Private ABI 访问 | A.6.4 清单逐步集中到 L7；`call_user` 统一端口 |
| D-06：L7 不反向依赖节点/VM/编译 | 目前功能散落在节点与 `schema.rs`/`error.rs`/`instance.rs`；`instance.rs`/`error.rs` 只覆盖部分 | 迁移阶段 A 建立 `call_user`/错误分类表；A.6.4 证据 |
| D-09/D-10：计划只读、Context 权威、候选回滚 | 有表达式时 Adapter context 是活 `__dict__`；Select 不回滚 Context；`inject_fields` 借用实例 dict | DEC-10；Context/Adapter 契约与回滚测试 |

#### A.6.4 CPython 互操作/隔离现状（R6 证据清单）

不以“`use pyo3` 的文件计数”作为隔离证据；以下三类清单作为迁移前 as-built 证据与迁移后 allowlist 基础：
- **unsafe / 私有/内部 ABI 访问**：`schema.rs` 直接按 `PyBytesObject.ob_sval`/`ob_size` 取输入 slice；`instance.rs` 使用 `_PyDict_SetItem_KnownHash`/`PyObject_GenericGetDict`；`error.rs` 用 `PyType_GenericAlloc` + 原生 SetAttr 构造异常 fast path；`src/` 约 28 处 `unsafe {`（A.4 测量）。这些访问只应为受审查热点，且目标集中在 L7/明确列出的辅助模块。
- **运行期 Python 调用/import**（示例，非穷尽）：`probe.rs` 调用 `builtins.print`；`hex.rs`/`hex_dump.rs` 构造 `neoconstruct.lib.hex` 对象；`enum_node.rs` 使用 `neoconstruct._internals`；`bytes_integer.rs` 调用 `int.from_bytes`/`to_bytes`；`named_tuple.rs` 调用 factory；`checksum.rs` 调用用户 hashfunc；`adapter_callback.rs` 调用 `_decode/_encode`；`struct_node.rs` 调用 `__post_init__` 与属性/dict；`varint.rs` 大整数回退等。
- **目标**：把 CPython 值辅助（类型转换、dict/attr、异常构造）、异常映射与用户回调调用集中到 L7；节点只使用安全辅助/`call_user`/`invoke`。KBI/子类/原因链的缺口见 AR-05；未集中前不宣称 R6 已完成。

#### A.6.5 失败基线探针（独立审视复现）

| 探针 | 结果（失败基线） | 关联 |
|------|------------------|------|
| GC/weakref | 动态 `StructMixin` 类经两次 `gc.collect()` 仍存活；`AlignedStruct` 200/200、含 Adapter 50/50 泄漏且 Adapter 实例一并泄漏；清掉 `_construct_compiled` 后可回收 | AR-01；AC-ARCH-03 |
| 嵌套表达式 40 层 | 编译成功；parse 抛 Generic：`expression max_stack 41 exceeds VM_STACK_SLOTS 32`；31 层正常 | AR-12；AC-EXPR-14 |
| 回调异常 | `class MyExpl(ExplicitError)` 在 Select 候选内被吞；Adapter 内 `KeyboardInterrupt` 在 Select 被吞、在字段根/`__post_init__` 被包成 Generic；`ValueError` 包装后 `__cause__ is None`；hashfunc 抛 `CancelParsing` → `ChecksumError` | AR-05；AC-OWN-05/06 |
| Context 形态 | 仅原子字段时 Adapter context parse/build 均为 `None`；含表达式时 parse 为实例 `__dict__`、build 为独立 dict；后序 Adapter 写 `a=99` 后 `inst.a==99`，`Bytes(a)` 仍读槽位 2 | AR-08；AC-OWN-03/12 |
| Select 回滚 | 失败候选把 `x` 改成 99 后，parse 仍成功，实例的 `x==99` 而槽位/后续 `Bytes(x)` 使用 7 | AR-09；AC-OWN-11 |
| 外层字段按名读取 | 表达式 `Bytes(x)` 能读外层字段；包装器子 context 的 `Probe(into="x")`/按名读取报 missing | AR-10；AC-EXPR-13 |
| 常量参数 | `Bytes(2)` 字段 `dataclasses.fields` 为 `kw_only=True, default=None`；`P(n=1).build()` 报缺值；整 Struct 走表达式路径 | AR-16；AC-EXPR-12 |
| 声明协议 | 缺 `@dataclass` 仍可编译/parse/build；`InitVar` + 带参 `__post_init__(scale)` 在 parse 抛 TypeError（missing arg） | AR-13；AC-DESC-14 |
| `sizeof` | `StructRef` 的 sizeof Err；嵌套 `static_size` 无（需预分配）；无公共用户 `sizeof` | AR-14；DEC-15 |
| 身份/重复 | `_internals.EnumIntegerString` 与 `_descriptors` 使用的类型非同一类对象（`is` 为假）；异常 `args` 两条构造路径 | AR-15/AR-19 |
| 门禁现状 | CI 无 bench/GC/异常穿透 job；测试无弱引用回收/子类/KBI 用例；线程/重入未验证；parity 无分歧登记 | AR-18；DEC-17 |
| 缺扩展导入/导出 | 无扩展时导入在模块加载期必然失败（`BitStructMixin` 类创建触发编译），但错误是深栈 `ConstructError`（非可操作 `ImportError`）；`__all__` 未校验 | AR-22；DEC-08 |
