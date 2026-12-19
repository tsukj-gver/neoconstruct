# 表达式子系统特性设计说明书

| 项 | 内容 |
|----|------|
| 文档编号 | FEAT-EXPR-001 |
| 特性名称 | 表达式子系统 |
| 文档状态 | 设计基线（规范性正文；实现状态见附录 A） |
| 版本 | 2.1 |
| 负责人 | 架构维护者（协作规则见[贡献指南](../../CONTRIBUTING.md)） |
| 读者 | 实现者、维护者、测试者、评审者、AI 编码代理 |
| 关联架构 | [架构说明书](../architecture.md)（分层 L3/L4/L5b/L6c/L6d；DEC-04、DEC-07） |
| 关联文档 | [所有权、GC 与 FFI 边界设计](ownership-and-ffi.md)、[描述符与可扩展性设计](descriptors-and-extensibility.md)、[API 参考](../api/README.md)、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md)、[已知限制](../limitations.md) |
| 规范用语 | 必须 / 必须不 / 应当 / 不应当 / 可以；附录 A 非规范 |

### 修订记录

| 版本 | 说明 |
|------|------|
| 2.0 | 按特性设计说明书模板重写；增加需求/验收/视点/追溯；规范正文与附录 A 分离 |
| 1.0 | 初版（目标表达式设计、当前差距与迁移） |

## 依据、参考标准与裁剪说明

**本文是什么**：本文是表达式子系统的**特性设计说明书**（规范性设计描述）。第 1–14 章定义需求、设计、接口、错误、验证与决策；当前实现、差距、迁移与测量只在**附录 A（非规范）**。架构层级与视点定义见[架构说明书](../architecture.md)。

| 依据 | 类型 | 本特性的采纳与裁剪 |
|------|------|----------------------|
| [ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html) | 正式国际标准 | 采用架构说明书的利益相关者/关注点、视点/视图与 DEC 结构；本文以其 L1–L7 分层和视点索引定位表达式（L4/L5b/L6c/L6d），不重复上下文/部署视图。 |
| [IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/) | 正式标准 | 采用设计视点组织详细设计；7.0 给出 context/composition/logical/dependency/information/interface/structure/interaction/state dynamics/algorithm/resource 的映射与不适用说明。 |
| [ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html) | 正式标准 | FR/NFR 唯一编号，使用“系统必须/应当…”陈述并给出理由/来源、优先级与验证方式；AC 可验证，§12 给出需求→设计→验证追溯。 |
| [ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/) | 正式标准 | 测试策略/计划/设计/用例/结果以[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)为唯一事实源；本文仅定义需求、验收条件与验证类别，不复制测试用例/结果。 |
| [arc42](https://arc42.org/) / [C4 model](https://c4model.com/) / [SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf) | 广泛采用的实践模型 | 结构/上下文/部署/动态视图由架构说明书承载；本文引用其分层与视点，不重画系统上下文或部署图。视图理由与取舍见 §6.2、§13 与架构 DEC。 |
| ADR（Architecture Decision Record）实践 | 广泛采用的实践方法 | 本特性的重要取舍在 §6.2 记录（备选/取舍/结论），架构级决策在架构说明书第 9 章以 DEC-xxx 记录。 |

**裁剪说明**：本特性是库内部编译/运行机制，没有独立服务、数据库或网络部署；`context` 视点聚焦表达式在 L3→L4→L5b→L6 的边界，`resource` 视点聚焦内存、引用计数与栈，部署/运行拓扑由架构说明书第 7 章覆盖。不适用项在 7.0 明确标注，不以“凑齐视点”为由重复架构内容。

## 1. 背景与问题

二进制协议中的长度、计数、偏移、条件键、校验范围和循环终止条件通常依赖其他字段。用户希望直接写字段引用和简单算术，例如 `Bytes(count)`、`IfThenElse(tag == 1, …)`，而不是手写 Python 回调。表达式因此是**结构描述的一部分**：它必须在编译期被检查、在运行时以可预测的代价求值，并服从字段解析/构建顺序与值作用域。

本特性要解决的问题：
- 表达式如何从 Python 可写的语法变成可静态检查、可执行的数据（AST → 站点程序 → VM 指令），而不是运行期 `eval` 或按字段名查字典。
- 同一个字段可能出现多个表达式消费者（如两个 `Switch`）；它们如何拥有独立的站点，而不因参数同名互相覆盖。
- 包装器、循环、嵌套结构中的字段引用各自“能看见什么”，如何避免隐式作用域导致的运行期 `ExprFieldMissing`。
- 表达式值的生命周期如何与 Python 对象所有权一致，避免借用指针悬空；如何支持长度、计数等常见整数值与 `Switch`/`Probe` 需要的对象值。
- 新增表达式操作或消费者时，如何让遗漏在编译期/覆盖测试中暴露，而不是在某个组合场景下静默出错。

## 2. 目标与非目标

### 2.1 目标
- 表达式是编译期构造的静态图；名称、作用域、站点与类型在编译期确定；运行期只对绑定槽位求值，不进行 Python `eval`、不按字段名查找。
- 每个表达式程序绑定确定的 `ExprEnv` 与 `ExprSite`；字段引用解析为稳定槽位，不依赖 Python 描述符 identity 或可变字典键。
- 值存储所有权清晰：长期存在的表达式值是 owned 引用；需要每轮临时绑定时使用不逃逸的瞬时视图（`EvalView`），不以借用裸指针换取性能。
- 是否使用表达式、需要哪些环境，由编译期元数据/计划摘要回答，不依赖节点层手写镜像清单。
- 编译错误尽量在类定义/编译时报告；运行错误带字段路径和站点，语义明确（类型错、缺槽、除零、溢出）。

### 2.2 非目标
- 不支持任意 Python 表达式、函数调用、`and`/`or` 短路、浮点运算或一般对象算术；这些写成 `Adapter`（用户回调）等明确的扩展点。
- 不把用户 Python 回调归类为表达式；回调经[所有权设计](ownership-and-ffi.md)中的统一边界调用。
- 不以“表达式零开销”为目标；目标是可预测的开销（无额外堆分配、理想路径无每轮 Python 调用）并用基准验证。
- 不把表达式 VM 扩展为通用对象语言；对象值的比较/解释由声明了对象期望类型的消费者决定。

## 3. 范围与术语

### 3.1 范围
- 包含：表达式 AST（`ExprAst`）、表达式站点（`ExprSite`）、作用域（`ExprEnv`）、编译后的表达式程序（`ExprProgram`）、`Const`/`GetInt`/`GetField` 与 i64 算术/位/比较操作、运行期 `EnvFrame` 的 owned 槽位、循环虚拟槽位、可选 `EvalView`、编译期/运行期校验与错误诊断。
- 不包含：Python 用户回调内部语义（[所有权设计](ownership-and-ffi.md)）、构造器参数与注册表（[描述符设计](descriptors-and-extensibility.md)）、流/对象类型的完整编解码语义（[API 参考](../api/README.md)与特性文档）。表达式在架构中的层归属：**L4 前端与编译 → L5b 编入计划 → L6c VM / L6d Context**；站点元数据来自 L3。

### 3.2 术语

| 术语 | 定义 |
|------|------|
| `ExprAst` | 编译期表达式语法树：整数常量、字段引用、一元/二元允许运算。 |
| `ExprSite` | 一个表达式消费点：拥有字段 `owner_field`、消费构造器 `ConstructorId`、站点参数 `SiteId`、期望类型 `ExprType`。 |
| `SiteId` | 某构造器内唯一的站点标识；同一字段内多个同类消费者各自拥有站点。 |
| `ExprEnv` | 编译期的表达式作用域模式：有序槽位（字段/循环元素/循环下标）与可选只读父环境。 |
| `ExprSlot` | 槽位种类：`Field(FieldId)`、`IterElement(LoopId)`、`IterIndex(LoopId)`。 |
| `SlotId` / `FieldId` | 槽位/字段在所属环境/结构中的稳定编号；字段名只用于诊断。 |
| `ExprProgram` | 编译后的表达式：op 序列、`ExprEnvId`、`ExprSite`、`max_stack` 等。 |
| `EnvFrame` | 某层作用域的运行期槽位存储；槽位保存 owned `Option<Py<PyAny>>`。 |
| `EvalView` | 可选的只读、不可逃逸瞬时叠加视图：借用当前调用栈的临时值覆盖槽位；不改变 owned 基线。 |
| owned 槽位 / 快照语义 | 槽位自己持有强引用；表达式读到最近一次受支持写入的快照，不依赖 dict/局部变量的生命周期。 |
| `GetInt` / `GetField` | 整数槽位读取（压入 i64）/ 对象槽位读取（交给声明了对象期望类型的消费者，不做算术）。 |
| `PlanSummary` / `NodeMeta` | 计划级摘要（是否使用表达式、环境摘要、静态大小等）/ 节点构造时产出的元数据。 |

## 4. 需求

### 4.1 功能需求

| 编号 | 系统必须/应当满足的要求 | 理由/来源 | 优先级 | 验证方式 |
|------|--------------------------|-----------|--------|----------|
| FR-EXPR-01 | 系统必须把表达式建模为编译期静态图：字段引用解析为 `FieldId`/`SlotId`，运行期不得使用 Python `eval` 或按字段名查找值。 | 确定性、性能、可静态检查 | 高 | 代码检查；把字段名仅用于诊断的测试；禁止运行期 name lookup 的评审 |
| FR-EXPR-02 | 系统必须支持整数常量、字段引用、一元 `-`/`~`、二元算术 `+ - * // %`、按位与/或/异或、移位 `<<`/`>>` 与比较 `== != < <= > >=`；必须拒绝布尔/浮点常量、`/`、`**`、`and`/`or` 短路、任意函数调用/属性访问，并在编译期报告。 | 协议计算是整数语义；不把 VM 退化为 Python 解释器 | 高 | 编译期拒绝对照测试；运算符表覆盖 |
| FR-EXPR-03 | 每个表达式消费点必须声明唯一 `ExprSite`（站点 ID、拥有字段、消费构造器、参数、期望类型）；每个站点必须恰好有一份 `ExprProgram`；同一字段内多个同名参数的消费者必须互不冲突。 | 消除扁平 `{param: ops}` 合并冲突，错误可定位到站点 | 高 | 编译期站点完整性/重复站点测试；双 `Switch` 同字段测试 |
| FR-EXPR-04 | 作用域必须由编译期 `ExprEnv` 决定：同层只可引用前序字段（后序字段在解析时尚未写入）；WO 字段、不可见外层槽位、循环外虚拟槽位必须被拒绝；包装器只读父帧；嵌套 `StructRef` 使用独立环境。违规必须在编译期报错。 | 消除运行期“有时能解析”的隐式作用域 | 高 | 编译期拒绝测试；嵌套包装器/嵌套结构测试 |
| FR-EXPR-05 | Python 侧表达式编译（L4）必须读取 L3 的站点元数据，把 AST 降级为站点程序数据（op 列表、`ExprEnv`/`ExprSite` 描述、`max_stack`）；Rust 编译（L5b）必须校验程序（op 合法、类型/栈深、站点）并把 `ExprProgram` 编入 `Node`/计划。 | 编译与执行分离；元数据单一来源 | 高 | 编译/加载测试；程序合法性负例；AST 不进入运行期 |
| FR-EXPR-06 | VM 必须支持 `Const(i64)`、`GetInt(SlotId)`、`GetField(SlotId)`、表中算术/位/比较操作；算术/移位采用 checked 语义：除零、`i64` 溢出、非法移位必须返回结构化错误而不得静默回绕；比较产生 0/1。 | 协议计算不可静默错值；运行期语义可预测 | 高 | 操作语义与边界测试；溢出/除零/负移位测试 |
| FR-EXPR-07 | 对象值消费者（如 `Switch` 的字段 key、`Probe.into`）必须通过 `GetField` 或构造器协议声明的等价对象站点读取槽位；`GetField` 只允许在期望 `Object`/`Any` 的站点，不得对其做算术；对象值的解释/相等由该消费者定义。按名字段读取（`Switch` FieldRef、`Probe.into`、`Checksum` bytesfunc 等）必须在编译期解析到与表达式相同的可见环境（含只读父环境）；越界/歧义是编译错误，不得静默 missing。 | 统一对象访问与可见性，VM 不成为对象语言 | 中 | 对象站点/外层字段测试；类型不匹配与越界的编译期拒绝 |
| FR-EXPR-08 | 运行期 `EnvFrame` 槽位必须是 owned `Option<Py<PyAny>>`：前 16 个可内联，超出必须放溢出存储且不得截断；写入必须 clone 强引用；替换/清空/重置必须释放旧值；读取必须来自槽位自身持有（或受约束的 overlay）。对编译后的消费者，owned 槽位是唯一权威，实例/回调映射只是投影；用户回调不得直接改写权威槽位，必须收到形态一致、只读快照/投影语义的映射（不得因是否含表达式而为 `None`）。 | 消除悬空指针；生命周期与权威来源可证明 | 高 | >16 字段的 parse/build 测试；Adapter context 形态/改写/快照测试；重置/清空测试 |
| FR-EXPR-09 | 循环构造器（RepeatUntil）必须声明 Element/Index 虚拟槽位并在每轮绑定时使用 RAII；绑定必须在正常结束、提前返回、错误时恢复/清除；不得覆盖用户字段槽位；下标 > CPython 小整数缓存（>256）时必须安全。 | 循环临时值的生命周期与语义清晰 | 高 | Index/Element >256、discard=True 的 parse/build 测试；错误路径 guard 测试 |
| FR-EXPR-10 | 若实现 `EvalView` overlay，它必须是只读、借用当前调用栈临时值的视图，不得存入计划/节点/Context/缓存或 Python 对象，不得逃逸本次求值；正确性不得依赖 overlay（必须有不使用它的 owned 路径）。 | 安全前提下可选优化；不把性能与正确性绑死 | 中 | 借用检查/生命周期审查；无 overlay 回退测试 |
| FR-EXPR-11 | `uses_expr`、环境需求等必须由节点构造元数据汇总为 `PlanSummary`，不得依赖节点层手写 `has_expressions` 镜像清单；缺少站点程序/环境需求必须在编译期失败；用于语义决定的 `match` 不得用通配分支兜底。 | 漏接必须可检测，不产生运行期静默错误 | 高 | 元数据覆盖测试；新节点漏登记失败测试；穷尽 `match` 审查 |
| FR-EXPR-12 | 编译期错误必须带字段与站点并拒绝非法程序；运行期错误必须为 `ExprFieldMissing`/`ExprType`/`ExprDivByZero`/`ExprOverflow` 等结构化类别（含字段 path 与站点），不得以 panic 或泛化错误掩盖；Python 异常类映射以[API 参考](../api/README.md)为准。 | 可诊断、可恢复、API 契约 | 高 | 错误类别/path/站点断言；panic-free 与异常映射测试 |
| FR-EXPR-13 | 常量整型参数（如 `Bytes(2)`、`Array(2, X)`）是编译期静态参数，**不是 `ExprSite`**，不得生成 `ExprProgram`、不得置 `uses_expr`/`expr_derived`，也不得改变字段的必填性/默认值；只有字段引用/表达式 AST（或 spec 明确声明的表达式参数）才构成站点。 | 消除“常量参数意外 Optional/整 Struct 表达式路径”的语义副作用（DEC-13） | 高 | `Bytes(2)` 默认值/热路径/无表达式路径测试；常量 vs 字段引用矩阵 |
| FR-EXPR-14 | 同一字段内多个表达式消费者（包括不同包装器中的同类子构造器）必须各自保留自己的站点程序；任何包装器都不得因 builder 自行丢弃表达式数据而导致“表达式丢失”或把编译期缺失误报为用户未提供；被丢弃的表达式在编译期报错。 | 消除扁平键冲突与逐包装器 `&[]` 不对称（DEC-04） | 高 | 六类包装器（`Enum/FlagsEnum/Mapping/OneOf/NoneOf/NamedTuple`）内嵌 `Bytes(n)` 实参测试；同名双 `Bytes` 站点测试 |
| FR-EXPR-15 | 表达式 VM 的资源上限（如最大栈槽/`max_stack`）必须在编译期校验；超过上限的合法 AST 必须在编译期以带字段/站点的 `CompilationError` 拒绝，不得延迟到 parse/build 才以 Generic 错误失败。 | 避免“能编译但必然运行期失败”的声明（DEC-04） | 高 | 深层嵌套表达式（如 40 层）编译期拒绝测试；边界值（允许的最大深度）通过测试 |

### 4.2 非功能需求

| 编号 | 质量属性 | 要求（可度量） | 验证方式 |
|------|----------|----------------|----------|
| NFR-EXPR-01 | 性能 | 常见表达式求值不得进行运行期 Python `eval`、字段名查找或每求值一次 Python 堆分配；`max_stack` 必须在编译期计算；不可用不安全的借用换取性能。 | 基准/剖析；代码检查；性能文档 |
| NFR-EXPR-02 | 安全/可靠性 | 不得存在跨调用借用的表达式槽位；用户输入/错误值不得触发 panic、越界、未定义行为；槽位写入/清空对称。 | 生命周期/压力测试；Rust 测试/审查 |
| NFR-EXPR-03 | 可维护性 | 站点、op 与语义决定必须有单一来源或生成/校验；禁止第二份手写 `has_expressions`/opcode 镜像与语义性通配分支。 | 覆盖测试；编译期穷尽检查；评审 |
| NFR-EXPR-04 | 可诊断性 | 错误必须定位到字段/索引 path 与 `ExprSite`；解析器/编译器的错误位置稳定、不依赖文案逐字一致。 | 错误路径测试；诊断格式检查 |
| NFR-EXPR-05 | 兼容性 | 现有表达式的公开语法、允许运算与语义保持可用；拒绝的写法与错误类别变更需按 API/验收流程评审。 | [API 参考](../api/README.md)、[验收标准](../acceptance-criteria.md)、parity/system 测试 |

## 5. 验收标准

| 编号 | Given / When / Then | 关联需求 |
|------|----------------------|----------|
| AC-EXPR-01 | Given 结构含前序整数字段与依赖它的长度/条件表达式，When 编译并 parse/build，Then 结果正确且不调用运行期 Python `eval`/按名查值。 | FR-EXPR-01、FR-EXPR-05、FR-EXPR-06 |
| AC-EXPR-02 | Given 表达式引用后序字段/WO 字段/不可见槽位，或使用布尔/浮点常量、不支持的运算符/调用，When 编译，Then 在定义/编译阶段失败并报字段/站点。 | FR-EXPR-02、FR-EXPR-04 |
| AC-EXPR-03 | Given 同一字段内有两个同名参数的表达式消费者，When 编译并执行，Then 各自使用自己的站点程序且无冲突/串用。 | FR-EXPR-03 |
| AC-EXPR-04 | Given 一个至少 18 个字段的结构且表达式引用最后字段，When parse/build，Then 不截断并正确求值。 | FR-EXPR-08 |
| AC-EXPR-05 | Given RepeatUntil 的终止表达式引用 Index 或 Element（含 discard=True），When 迭代超过 256 轮并随后使用表达式值，Then parse/build 正确且无悬空。 | FR-EXPR-09 |
| AC-EXPR-06 | Given 用户 Adapter 收到 context 并试图通过该映射写值（或制造堆 churn），When 后续表达式读取槽位/实例，Then 映射为一致形态的只读快照/投影：写不改变权威槽位与实例字段，表达式读原快照，不崩溃/不读到随机值；Select 候选失败时 Context 回滚见 AC-OWN-11。 | FR-EXPR-08 |
| AC-EXPR-07 | Given 重置/清空/注入/取出槽位或丢弃 Context，When 执行相应操作，Then 旧槽位被释放、无残留引用；后续读取不再返回旧对象。 | FR-EXPR-08 |
| AC-EXPR-08 | Given 任意合法 Schema，When 执行入口根据 `PlanSummary` 初始化所需环境；新增带表达式的节点/构造器若未登记站点或元数据，Then 覆盖测试失败，合法 Schema 不得出现“expr_values not initialized”。 | FR-EXPR-11 |
| AC-EXPR-09 | Given `Switch` 的字符串 key 或 `Probe.into` 等对象消费者，When parse，Then 通过对象站点读取字段并与对应语义一致；对 `GetField` 做算术在编译期被拒绝。 | FR-EXPR-07 |
| AC-EXPR-10 | Given 表达式出现缺槽、非整数、除零、溢出或非法移位，When 求值，Then 返回对应结构化错误并带 path/site，进程不 panic；Python 异常类别符合 API 参考。 | FR-EXPR-06、FR-EXPR-12 |
| AC-EXPR-11 | Given 实现 `EvalView` 的版本，When 对临时绑定做求值并在求值后尝试复用/逃逸，Then 借用检查不允许逃逸；关闭 overlay 的 owned 路径仍满足 AC-EXPR-05/07。 | FR-EXPR-10、NFR-EXPR-02 |
| AC-EXPR-12 | Given 一个 `Bytes(2)`/`Array(2, X)` 字段和一个 `Bytes(count)` 字段，When 编译并查看字段默认值/计划摘要，Then 常量参数不是站点、不产生 `ExprProgram`、字段保持常量路径与 Required；字段引用才产生站点并允许其输入默认值降低；`Bytes(2)` 不因常量而被设为 `kw_only/default=None`。 | FR-EXPR-13 |
| AC-EXPR-13 | Given 外层字段 `x` 与包装器（`Prefixed`/`Sequence` 等）内的 `Probe.into="x"`/`Checksum` 按名读取，When parse，Then 与表达式 `Bytes(x)` 使用同一父环境可见性：外层字段可读，越界/歧义在编译期报错，不静默 missing。 | FR-EXPR-07 |
| AC-EXPR-14 | Given 需要超过 VM 栈槽上限的深层表达式（如 40 层嵌套）与处于上限内的表达式，When 编译，Then 前者在类定义/编译期得到带字段/站点的 `CompilationError`（不是编译成功后在 parse 才抛 Generic），后者正常。 | FR-EXPR-15 |
| AC-EXPR-15 | Given `Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`/`NamedTuple` 的 inner 含 `Bytes(n)`，When 编译并 parse/build，Then 表达式站点被子构造器保留并正确求值（或按规范明确拒绝），不得因 Rust builder 传 `&[]` 丢弃；`Select(Bytes(a), Bytes(b))` 等价的双站点场景不因同名 `length` 冲突。 | FR-EXPR-14 |

## 6. 总体设计

### 6.1 方案概述

表达式子系统沿架构的层链工作：

```text
L3 描述符/构造器库 ── ExprSiteSpec/期望类型 ──► L4 表达式前端与编译
   （构造函数参数中保存的字段引用/表达式对象）       │ AST 绑定 FieldId/SlotId
                                                      │ 站点收集、静态检查、降级
                                                      ▼
                                          站点程序数据（ops + env/site + max_stack）
                                                      │ 经 L5a compile_schema 传入
                                                      ▼
L5b Schema 编译/降级 ◄── 校验站点/程序/类型/栈深 ──► 生成 `ExprProgram` + Node/PlanSummary
                                                      │
                                                      ▼ 运行期
L6c 表达式 VM ◄── 读取槽位 ── L6d EnvFrame（owned 槽位） ◄── L6b 节点/循环写入
                                                      │
                                                      └─ 对象期望类型的站点可经 GetField 取得对象值
```

设计原则：**编译期固定、运行期只跑静态程序；整数与对象访问分离；槽位有明确所有权；站点/元数据单源**。

### 6.2 备选方案与取舍

| 方案 | 思路 | 优点 | 代价/风险 | 结论 |
|------|------|------|-----------|------|
| A 运行期 Python 求值 | 把表达式保留为 Python 对象，运行时 `eval`/按字段名查 dict | 实现快、灵活 | 慢、错误晚、不可预测、难以满足安全/性能目标 | 不采用 |
| B 仅字段索引的 i64 栈 | 把字段索引与整数运算编成栈指令，无站点/显式作用域 | 简单、快 | 作用域靠隐式索引与 `has_expressions` 镜像；同名站点冲突；对象/嵌套作用域难验证 | 仅作为基线兼容路径；不满足本设计 |
| C 通用对象 VM | 所有值都是 Python 对象，支持任意运算/方法 | 表达力强 | 类型/溢出/错误语义不可控，退化为慢速解释器；无法保证协议语义 | 不采用（非目标） |
| D 类型化静态 IR + 受控 VM（选定） | `ExprAst` → 站点程序 → i64 栈 + 受约束 `GetField`；`ExprEnv`/`ExprSite` 显式；owned 槽位 | 可静态校验、可预测、对象访问可控、可优化 | 编译/元数据设施复杂；需要站点与作用域建模 | **采用（设计基线）** |
| E 编译到 Rust 闭包/原生代码 | 为每个表达式生成原生代码 | 运行时最快 | 动态描述符/不确定类型引用下编译成本与代码规模高；可验证性/内存安全维护复杂 | 作为未来可能优化，不纳入基线 |
| F EvalView overlay 作为默认 | 所有临时绑定都用借用 overlay | 少引用计数操作 | 借用逃逸难以证明；正确性被性能结构绑死 | 可选优化（后续按基准评估），不作为正确性依赖 |

### 6.3 组件与数据流
- **L3 元数据**：`ConstructorSpec` 声明每个构造器的 `ExprSiteSpec`（唯一站点、期望类型）、参数与子槽位；表达式子系统是这些元数据的消费者。
- **L4 前端与编译**：`ExprAst`（编译期）、站点收集、静态检查、降级为站点程序数据；输出不包含 Python 描述符/运行期对象。
- **L5b 编入计划**：校验站点程序并生成 `ExprProgram`，嵌入节点；汇总 `PlanSummary`。运行期节点通过 `ExprProgram` 与 `ExprEnv` 描述执行，不再接触 AST。
- **L6c VM / L6d Context**：VM 只读槽位/overlay；Context 持有 owned 槽位与作用域帧；循环节点（`RepeatUntil`）管理虚拟槽位绑定（RAII）。
- **L7 边界**：表达式本身不调用用户代码；若操作数是用户对象值（`GetField`），只把对象交给消费者；任何对象转换/异常由调用点按 L7 规则处理。

## 7. 详细设计

### 7.0 设计视点映射（IEEE 1016）

| 视点 | 适用性 | 本文落点 |
|------|--------|----------|
| context | 适用 | 第 1、3 章及架构 5.2、5.4（表达式位于 L4→L5b→L6c/L6d） |
| composition | 适用 | 6.1、6.3：前端、站点/程序、Envelope/Frame、VM；数据流图 |
| logical | 适用 | 7.1 类型与数据、7.6 不变量；整数/对象类型规则 |
| dependency | 适用 | 6.3、7.2 接口；L3→L4→L5b→L6c/L6d；禁止 L4/L6c 互相依赖 |
| information | 适用 | 7.1 `ExprAst`/`ExprEnv`/`ExprSite`/`ExprProgram`/`EnvFrame`、槽位与快照语义 |
| interface | 适用 | 7.2 编译/求值/槽位接口；第 8 章错误接口 |
| structure | 适用 | 7.1/7.3 作用域链、循环帧、栈机结构、程序布局 |
| interaction | 适用 | 7.3 编译/求值/循环绑定流程；架构 6.1–6.3 |
| state dynamics | 适用 | 7.3/7.5 槽位写入/替换/清空、overlay 生命周期、RAII 恢复 |
| algorithm | 适用 | 7.4 操作语义/栈机/checked 算术/类型检查 |
| resource | 适用 | 第 10 章 内联/溢出槽位、`max_stack`、无每求值 Python 分配 |

### 7.1 数据结构与类型

```rust
// 编译期（L3/L4）
enum ExprSlot { Field(FieldId), IterElement(LoopId), IterIndex(LoopId) }

struct ExprEnv {
    slots: Vec<ExprSlot>,        // 本层槽位，按稳定 SlotId 编号
    parent: Option<ExprEnvId>,   // 词法外层；只读
}

enum ExprType { Int, Bool, Object }   // 站点期望类型的三个基本类别

struct ExprSite {
    owner_field: FieldId,
    consumer: ConstructorId,
    param: SiteId,               // 每个构造器内唯一
    expected: ExprType,
}

struct ExprProgram {
    ops: Box<[ExprOp]>,
    env: ExprEnvId,
    site: ExprSite,
    max_stack: u16,
}
```

- `ExprAst` 的节点类别：`Const(int)`、`FieldRef(FieldId)`（编译绑定后为 `SlotId`）、`Unary(Op, ExprAst)`、`Binary(Op, ExprAst, ExprAst)`。`FieldRef` 在字段收集时绑定到当前类字段；编译降级后仅保留 `FieldId`/`SlotId`，字段名只用于诊断。
- 运行期 `EnvFrame` 按 `SlotId` 存 `Option<Py<PyAny>>`；前 16 个槽位可内联，超出部分进入溢出存储。**不得截断字段数**。写入 clone 强引用，替换/清空/重置释放旧值。
- `EvalView`（若实现）为只读叠加视图：`base: &'a EnvFrame` + 本次求值的临时覆盖（借用 `Bound<'a, PyAny>`），生命周期不能超过本次 `eval_*` 调用；不存于计划/节点/Context/缓存/Python 对象。
- `NodeMeta`/`PlanSummary`（由 L5b 生成）记录本节点直接消费的表达式站点、子节点环境需求，以及 Struct 的 `uses_expr`、环境摘要、静态大小等。`PlanSummary` 是运行期是否初始化表达式环境的唯一依据。

### 7.2 接口签名

以下为语义接口示意（具体名称/模块可随实现，规范性约束是签名表达的前置/后置条件）：

```rust
// L4 编译（Python）：输入 AST 与站点/环境元数据，输出可跨 FFI 的站点程序数据
fn compile_expr(ast: &ExprAst, env: &ExprEnv, site: ExprSite)
    -> Result<CompiledSiteProgram, CompileError>;

// L5b：把站点程序数据校验并落入计划
fn validate_program(program: &CompiledSiteProgram) -> Result<ExprProgram, CompileError>;

// L6c 求值：程序 + 只读槽位源；返回 i64 / 对象 / 错误
fn eval_int(program: &ExprProgram, ctx: EvalContext<'_>) -> Result<i64, ConstructError>;
fn eval_object<'a>(program: &ExprProgram, py: Python<'a>, ctx: EvalContext<'a>)
    -> Result<Bound<'a, PyAny>, ConstructError>;

enum EvalContext<'a> {
    Frame(&'a EnvFrame),
    View(&'a EvalView<'a>),      // 仅当实现、仅当本次求值
}
```

- **前置条件**：`compile_expr` 的 `env` 必须由拥有该站点的编译上下文构建；`site` 必须属于该字段；`ExprProgram.env/site` 必须与站点一致。**后置条件**：合法程序求值不访问 Python 名称空间/描述符对象，只读 `EvalContext` 槽位；失败返回结构化 `ConstructError`。`compile_expr`/`validate_program` 必须在编译期拒绝超过 VM 栈槽/栈深上限的程序（带字段/站点），运行期不得首次发现该限制。
- **槽位接口**：`get_owned(slot)`（读取 owned 引用或临时视图，借用不超过求值）、`set_owned(slot, value)`（owned clone）、`clear/reset()`（释放全部槽位）。对槽位的所有写入/清理必须经这些接口；不得把 dict/局部变量地址作为槽位借用来源。
- **循环帧接口**：`LoopFrame::bind_element/index(...) -> Guard`；`Guard` 在 Drop/显式 restore 时恢复或清除绑定；Guard 的生命周期覆盖终止表达式求值。若使用 `EvalView`，其 overlay 必须覆盖同一 RAII 范围。

### 7.3 流程与时序

**编译流程（L3→L4→L5b）**

1. L2a 收集字段并构造描述符参数；表达式参数（如 `Bytes(count)` 的 `count`）保留为字段引用/AST；常量整数参数（如 `Bytes(2)`）保留为静态参数，不创建站点（DEC-13）。
2. L3 `ConstructorSpec` 给出站点：站点 ID、参数名、拥有字段、消费构造器、期望类型；子槽位声明决定嵌套表达式的遍历边界。
3. L4 对每个站点收集 AST，解析字段引用为 `FieldId`/`SlotId` 并绑定到当前 `ExprEnv`（必要时父环境）；执行静态检查（FR-EXPR-02/03/04）；生成站点程序数据（op + env/site + 栈深）。
4. L5b 校验程序（op 合法、栈深/类型、站点完整性、VM 资源上限），生成 `ExprProgram` 并嵌入节点；计算 `PlanSummary`。运行期只保存 `ExprProgram`；超过资源上限的程序在编译期以 `CompilationError` 拒绝。

**求值流程（L6b→L6c→L6d）**

1. Struct 节点按字段顺序解析/构建，把每个有效值写入本层 `EnvFrame` 的 owned 槽位（RW/RO；WO 不写）。
2. 表达式消费者把 `ExprProgram` 与当前 `EvalContext` 交给 L6c；VM 为程序分配一个小的 i64 栈（容量取 `max_stack`），逐 op 执行。
3. `GetInt(slot)` 从 `EnvFrame`/`EvalView` 读取值并转 i64；`GetField(slot)` 取得对象交给期望对象类型的消费者；算术/比较在 i64 上 checked 执行。
4. 求值成功返回 i64/对象给节点；值错误由 L6c 返回结构化错误（带 site/path），由 L6/入口映射到 Python 异常。对循环帧的临时绑定由 RAII 在离开时恢复/清除。

**循环绑定示例（RepeatUntil）**：进入循环帧 → 解析元素 → `bind_element(index)`/`bind_index(i)`（owned 写入或 `EvalView` overlay）→ 终止表达式求值 → 若非零终止，否则继续 → Guard 恢复/清除，虚拟槽位失效。任何提前返回/错误都经过同一 guard。

### 7.4 操作语义（算法视点）

| 指令 | 栈效果 | 语义与边界 |
|------|--------|------------|
| `Const(i64)` | push 1 | 常量必须在 i64 范围内；越界为编译期错误 |
| `GetInt(SlotId)` | push 1 | 槽位必须存在且值为整数；空/未设置为 `ExprFieldMissing`，不能转 i64 为 `ExprType` |
| `GetField(SlotId)` | push 1（对象） | 只允许在期望 `Object`/`Any` 的站点；VM 不做算术；对象生命周期至多覆盖该站点求值 |
| `Add/Sub/Mul` | pop 2，push 1 | checked i64；溢出返回 `ExprOverflow`，不得回绕 |
| `FloorDiv/Mod` | pop 2，push 1 | 对齐 Python 的向下取整/符号语义；除数为 0 → `ExprDivByZero`；`i64::MIN / -1` → `ExprOverflow` |
| `BitAnd/BitOr/BitXor` | pop 2，push 1 | 按位 i64 |
| `Shl/Shr` | pop 2，push 1 | 负移位数或 ≥64 属于错误（按语义返回溢出/移位错误）；不得静默按模 64 截断 |
| `Neg/Not` | pop 1，push 1 | `Neg` checked（`i64::MIN` 溢出）；`Not` 按位取反 |
| `Eq/Ne/Lt/Le/Gt/Ge` | pop 2，push 1（0/1） | 仅 i64 比较；对象相等由对象消费者自行定义 |

- 比较结果是整数 0/1；布尔站点（如 RepeatUntil 终止条件）按站点期望类型解释。`bool` 常量与浮点常量不是合法 AST 常量。
- 所有可能溢出的操作必须 checked；不得静默回绕或依赖宿主语言未检查行为。
- 类型检查在编译期决定“哪个 op 可用于哪个类型”（`GetInt` → i64 运算；`GetField` 不能进入算术）；运行期只做必要的值转换/检查。
- **VM 资源上限**：VM 的栈槽/栈深上限是编译期约束（`max_stack` 必须不超过上限）；`validate_program` 必须在 L5b 检查并给出带字段/站点的 `CompilationError`，不得让超过上限的程序编译成功后运行期才抛 Generic。
- **常量不是表达式**：`Bytes(2)` 的 `2` 是编译期静态参数，不产生 `ExprSite`/`ExprProgram`，不置 `uses_expr`，也不改变字段默认值/必填性（DEC-13）；只有字段引用/表达式 AST 才走本节的 VM。

### 7.5 边界条件
- **字段数**：0 个字段合法；≥16 个字段仍必须正确；≥18 个字段且表达式引用最后字段必须工作，不得截断。槽位容量由编译期字段数决定；溢出存储仅按需增长。
- **顺序/可见性**：同层后序字段引用在编译期拒绝；WO 字段不可引用；包装器子环境可读取父帧但不写回；嵌套结构无隐式外层引用；循环元素/下标仅在循环内可见。
- **非法 AST/程序**：bool/float 常量、`/`、`**`、`and`/`or`、函数调用/属性访问在 AST 降级阶段（L4）拒绝；op 未知/栈深不足/程序与站点不匹配在 L5b 拒绝；空程序在求值时返回错误而不是 panic。
- **资源上限**：超过 VM 栈槽/栈深上限的 AST 必须在编译期被拒绝（`CompilationError`，带站点）；允许的边界值必须通过。该上限属于规范资源约束，不能在解析阶段才以 Generic 错误出现。
- **常量参数**：`Bytes(2)`/`Array(2, X)` 等常量参数不产生表达式站点/程序，不置 `expr_derived`，字段保持其静态参数语义；只有字段引用或表达式 AST 才建立站点并影响字段计划。任何“常量折叠后仍保留站点/可选默认”的实现都必须消除。
- **运行时值**：槽位为 None/未设置；非整数导致 `ExprType`；`i64` 溢出/除零/非法移位分别报错；对象站点得到非对象值或消费者不匹配时返回对应结构化错误。
- **循环临时值**：下标 >256、元素被 `discard` 丢弃后再被后置表达式读取，必须有 owned 生命周期或受约束 overlay 保活；循环结束/异常后槽位不得指向失效临时值；不得依赖 CPython 小整数缓存。
- **用户回调与 Context**：`Adapter` 收到的 `context` 必须是形态一致、只读快照/投影语义的映射（不得因无表达式而为 `None`）；回调不能通过该映射直接写权威槽位或实例；直接改写的尝试不改变槽位/实例，也不得造成 UAF/随机读。若未来提供写入 API，它必须同时更新槽位与投影并参与回滚；`Select` 候选失败必须回滚 Stream 与 Context（DEC-10，见[所有权设计](ownership-and-ffi.md)）。
- **按名读取的可见性**：`Switch` FieldRef、`Probe.into`、`Checksum` bytesfunc 等按名读取与表达式使用同一 `ExprEnv` 可见性（含只读父环境）；越界/歧义在编译期报告，不得在父字段可见时静默 missing。
- **重入/嵌套**：嵌套 Struct 拥有独立环境与实例；回调重入 `parse`/`build` 使用新的 Context/EvalFrame，不共享外层可变槽位。

### 7.6 不变量

| 编号 | 不变量 | 执行点/验证 |
|------|--------|-------------|
| INV-EXPR-01 | 表达式读取的每个值来自 owned 槽位或不逃逸的 `EvalView`；不存在跨调用借用的槽位。 | `EnvFrame` API；生命周期测试；review |
| INV-EXPR-02 | 每个 `ExprSite` 绑定唯一 `ExprProgram` 与 `ExprEnv`；运行期不按名称查找字段/属性。 | 站点校验；编译测试；代码检查 |
| INV-EXPR-03 | 每个站点的作用域在编译期确定；被拒绝的引用不得留到运行期；`Element`/`Index` 只在循环环境可见。 | 编译期负例；作用域测试 |
| INV-EXPR-04 | `uses_expr`/环境需求来自元数据/`PlanSummary`，不是独立手写清单；省略站点登记会使覆盖测试失败。 | 元数据覆盖；新变体审查 |
| INV-EXPR-05 | VM 的整数运算 checked；`GetInt` 与 `GetField` 的类型分离不可绕过；对象值不得参与算术。 | 操作语义测试；类型规则审查 |
| INV-EXPR-06 | 槽位写入/替换/清空对称；字段数不被截断；循环绑定在正常/提前/错误退出时恢复或清除。 | 重置/丢弃/错误路径测试 |

## 8. 错误处理与诊断

| 条件 | 检测阶段 | 错误类别/表现 | 必须包含的诊断信息 |
|------|----------|----------------|--------------------|
| 未知字段、后序引用、WO 引用、不可见作用域、非法虚拟槽位 | L4 编译 | `CompilationError` | 字段、站点、原因 |
| bool/float 常量、不支持运算符/调用、类型与站点不匹配 | L4 编译 | `CompilationError` | 字段、站点、表达式片段/类型 |
| 站点缺失/多出、未知站点、未知参数、重复站点 ID | L5b 编译校验 | 编译错误（`CompilationError`） | 字段、构造器、站点 ID |
| 未知 opcode、操作数非法、栈深不足/超限 | L5b 校验 | 编译错误（不得运行期 panic） | 站点、程序位置/op |
| 槽位未设置/None；非整数；除零；溢出；非法移位；栈异常（理论上不应发生） | L6c 运行期 | `ExprFieldMissing` / `ExprType` / `ExprDivByZero` / `ExprOverflow` / 内部错误 | 字段 path、`ExprSite`、槽位/值摘要 |
| 用户回调异常（表达式本身不调用；对象消费者/入口可能经 L7） | 运行期 | 按[所有权设计](ownership-and-ffi.md)统一分类 | `CallSite`、path、原因链 |
| `Select`/`Peek` 候选失败 | L6b 运行期 | 只对 DataMismatch 类错误重试；最终 `SelectError` 必须带候选错误链（候选索引、类别、path、原因）；Program/Control/Host/User 不重试并传播 | 候选序号、字段 path、错误类别、原因 |

- 错误消息必须同时给出**字段路径**与**站点**（例如 `root.len 的 Bytes.length`、`root.items 的 RepeatUntil.terminator`）；`path` 保持用户可读的字段/索引路径。既有 `Expr*` 内部变体映射到 `ConstructError` 家族；具体 Python 异常类别以[API 参考](../api/README.md)为准；若未来新增专用表达式异常类，属于 API 变更评审。类型前向引用（`UnresolvedReferenceError`）当前无公开触发语法，是否支持见 DEC-11；不得把它列入当前表达式能力的承诺。
- 不得把错误文案逐字当作契约；调用方按异常类别与 path 断言。
- 错误不得通过 `panic`、未初始化指针读取或 `unwrap` 表达；所有异常路径必须释放本次调用持有的槽位/临时绑定。

## 9. 兼容性、迁移与配置
- **兼容性**：公开表达式语法（字段引用、受支持运算符、已有 `Bytes(count)`/`IfThenElse`/`Switch`/`RepeatUntil` 等用法）与语义必须保持；`bool`/float/不支持的运算符保持被拒绝。现有行为以[API 参考](../api/README.md)与[验收标准](../acceptance-criteria.md)为准。内部从字段索引/隐式继承迁移到 `ExprEnv`/`ExprSite` 不得改变用户可见结果。任何有意改变旧行为/上游 `construct` 语义的决定（如 context 只读快照、`Select`/`Peek` 只重试 DataMismatch、常量参数不再成为站点）必须进入 parity/兼容性分歧登记与 API 变更评审，并同步 API/限制文档；未登记差异不得作为兼容承诺。
- **迁移/弃用**：旧表达式能力向显式站点/作用域迁移分阶段进行；旧路径仅作为过渡（见附录 A），每族迁完即删除。迁移期间新能力必须同时在旧/新路径有等价测试；禁止长期双源。
- **配置**：表达式子系统没有用户可配置开关；不支持在运行时切换作用域/求值模式。任何兼容开关只能作为开发期临时构建选项并在发布前移除。

## 10. 性能与资源
- 槽位存储：前 16 个内联（避免热路径堆分配），超出放溢出 `Vec`；字段数不截断。每个 `ExprProgram` 预计算 `max_stack`；求值用小栈（无需每 op 扩容）。
- 热路径禁止：Python `eval`、字段名字符串查找、Python dict 当权威值存储、每次求值一次 Python 堆分配。
- 引用计数成本：owned 槽位每次写入/替换需 clone/drop（见所有权设计）；这是正确性的代价，接受为基线。`EvalView` 仅在基准证明必要时作为可选优化，不得使正确性依赖它。
- 常量参数：`Bytes(2)` 等常量构造器参数不得生成 `ExprProgram`/占位站点或触发表达式路径；`uses_expr` 只反映真正的字段引用/表达式站点，从而不把常量字段默认值降为 Optional，也不为整个 Struct 初始化表达式环境。
- 批量/循环：循环绑定使用 RAII 且避免不必要的整份环境复制；对大型循环的表达式求值应可通过基准测量。性能门槛/测量口径见[性能](../performance.md)与[基准套件](../../bench/README.md)；实测数据不进规范正文（见附录 A）。

## 11. 安全与可靠性
- **内存所有权**：槽位只保存 owned 引用或受借用检查约束的 overlay；生命周期与 `pyo3::Python`/GIL 绑定；不得保存跨调用的 `Bound` 或裸指针。
- **输入/值校验**：所有可能溢出的 i64 运算 checked；除数为 0、非法移位、类型不匹配返回错误；数组长度/计数消费者对负值/过大值执行自身范围校验，表达式不得绕过。
- **可重入/嵌套**：每次逻辑调用使用独立 `EnvFrame`；回调重入使用新 Context；共享的只有只读计划/元数据。
- **panic 与失败**：用户值、程序缺失或非法输入不得触发 panic/越界；错误路径清理槽位与 guard；`Drop` 不做会失败的 Python 调用（仅引用计数）。

## 12. 测试与验收

测试策略、测试计划、测试设计与结果文档以[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)为唯一事实源（ISO/IEC/IEEE 29119-3 文档集）；本节定义验证类别与追溯，不复制测试用例/结果。列出的验证类别必须进入自动 CI 门禁或固定 nightly job（DEC-17）；没有门禁的条目不算已满足（当前缺口见附录 A）。

| 测试类别 | 覆盖内容 | 对应 AC |
|----------|----------|---------|
| 编译期/单元 | 运算符/常量、站点唯一性、作用域规则、AST→程序、栈深/类型、错误消息；常量参数不是站点；VM 资源上限编译期拒绝 | AC-EXPR-01/02/03/08/09/10/12/14 |
| 运行时语义 | `Const`/`GetInt`/`GetField`、checked 算术、除零/溢出/负移位、整数/对象站点 | AC-EXPR-01/09/10 |
| 生命周期/所有权 | >16 字段、槽位重置/清空/注入/取出、>256 循环下标、Element discard、Adapter 改 dict、堆 churn | AC-EXPR-04/05/06/07 |
| 站点/包装器 | 六类包装器内嵌表达式透传、同名字段站点、常量 `Bytes(2)` 与字段引用 `Bytes(count)` 的默认值/路径差异 | AC-EXPR-03/12/15 |
| 按名可见性/Context | 外层字段对 `Probe.into`/`Checksum` 与表达式同可见；Adapter context 仅为只读快照/投影、不改变槽位；`Select` 回滚由所有权设计 AC 覆盖 | AC-EXPR-06/13；AC-OWN-11 |
| 元数据覆盖 | `PlanSummary` 派生、新节点/站点漏登记失败、无 `has_expressions` 镜像、穷尽 match | AC-EXPR-08 |
| 集成/parity | 包装器/嵌套结构、条件/循环/长度表达式的 parse/build 与参考实现对照 | AC-EXPR-01/02/04/05/09 |
| 可选优化 | `EvalView` 不逃逸、关闭 overlay 的 owned 回退 | AC-EXPR-11 |

**需求→设计→验证追溯矩阵**

| 需求 | 验收标准 | 设计落点 | 验证类别/来源 |
|------|----------|----------|----------------|
| FR-EXPR-01、FR-EXPR-05、FR-EXPR-06 | AC-EXPR-01/10 | 6.2 D、7.1–7.4 | 单元/集成/语义；[测试策略](../testing.md) |
| FR-EXPR-02、FR-EXPR-04 | AC-EXPR-02 | 7.3、7.5、8 | 编译期负例/作用域测试 |
| FR-EXPR-03 | AC-EXPR-03 | 7.1–7.3 | 站点唯一/双 Switch 测试 |
| FR-EXPR-07 | AC-EXPR-09 | 7.1、7.4 | 对象站点测试/编译拒绝 |
| FR-EXPR-08 | AC-EXPR-04/06/07 | 7.1、7.3、7.5 | 生命周期/所有权测试 |
| FR-EXPR-09 | AC-EXPR-05 | 7.2–7.3、7.5 | 循环 RAII/索引测试 |
| FR-EXPR-10 | AC-EXPR-11 | 7.1–7.2 | 生命周期/回退测试（若实现） |
| FR-EXPR-11 | AC-EXPR-08 | 7.1、7.3 | 元数据覆盖/穷尽检查 |
| FR-EXPR-12 | AC-EXPR-10 | 7.4、第 8 章 | 错误类别/path/site 测试 |
| FR-EXPR-13 | AC-EXPR-12 | 7.2–7.5、10 | 常量 vs 字段引用/默认值矩阵 |
| FR-EXPR-14 | AC-EXPR-15 | 7.1–7.3、7.5 | 包装器透传/双站点测试 |
| FR-EXPR-15 | AC-EXPR-14 | 7.2–7.4、8 | 编译期资源上限测试 |
| NFR-EXPR-01/02/03/04/05 | AC-EXPR-01/07/08/10 | 第 8、10、11 章 | 基准/压力/覆盖/兼容测试 |

## 13. 风险与未决问题

| 编号 | 风险/未决问题 | 影响 | 处置/需谁决策 | 触发条件 |
|------|----------------|------|----------------|----------|
| R-EXPR-01 | `EvalView` 的借用模型/性能收益尚未验证 | 过度设计或实现风险 | 仅当基准证明 owned 写入成本显著时再实现；先有 owned 安全路径；作架构评审 | 性能门禁/实现前评审 |
| R-EXPR-02 | 对象值的比较/相等语义由消费者各自定义，可能与 VM 的整数比较产生理解偏差 | 兼容性/可维护性 | 站点期望类型显式声明；对象相等行为写入对应构造器文档与测试 | 新增对象消费者时 |
| R-EXPR-03 | 类型化 IR/站点机制增加编译期与元数据设施复杂度 | 交付成本 | 先以元数据 + 校验单源实现；生成式只作可选优化 | 迁移计划 |
| R-EXPR-04 | 未来需要浮点/大整数/更多类型时 i64 VM 的扩展方式未定 | 泛化能力 | 明确当前非目标；新增类型须评估 op/站点/错误/性能，不静默转换 | 新需求提出时 |
| R-EXPR-05 | 表达式站点与构造器注册表迁移不同步 | 编译期错误或漏接 | 单一 `ConstructorSpec` 元数据 + 注册表覆盖测试；禁止双源 | 新增/迁移构造器时 |
| R-EXPR-06 | 运行期对象消费者或 `EvalView` 可能让 Python 引用生命周期复杂化 | 安全/GC | 站点只持有 owned 引用/受约束借用；遵循所有权设计；测试覆盖 | 实现/评审时 |
| R-EXPR-07 | 常量参数/默认值语义变更（`Bytes(2)` 不再是表达式派生）可能改变旧实例化行为或与历史测试期望不一致 | 兼容性/默认值 | DEC-13；常量 vs 字段引用矩阵；兼容性登记与 API 评审 | 编译/默认值实现迁移时 |
| R-EXPR-08 | 站点 ID/包装器透传迁移期间新旧路径并存，`&[]` 类知识不对称可能局部残留 | 表达式丢失/串用 | 构造器 spec 声明子站点与透传策略；六类包装器回归；迁移完成即删旧路径 | 构造器注册表迁移期间 |
| R-EXPR-09 | VM 资源上限（栈槽）若只运行期检查，会导致“合法声明、parse 才失败”；上限调整可能误拒旧表达式 | 可用性/性能 | 编译期检查并给出带站点错误；记录上限边界与允许深度；变更上限按 API/性能评审 | 深层表达式/上限调整 |
| R-EXPR-10 | Context 只读投影 + 候选回滚 + 按名外层可见性改变旧行为（与上游/旧文档可能不同） | 兼容性/性能 | DEC-10；回滚/context 形态/可见性测试；parity 分歧登记与 API 文档同步；回滚成本评估 | Context/Select 实现与发布 |

## 14. 参考与修订记录

### 14.1 参考文档
- 架构与相邻特性：[架构说明书](../architecture.md)、[所有权、GC 与 FFI 边界设计](ownership-and-ffi.md)、[描述符与可扩展性设计](descriptors-and-extensibility.md)。
- 公开契约与验证：[API 参考](../api/README.md)（尤其 `expressions.md`）、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md)、[性能](../performance.md)、[基准套件](../../bench/README.md)、[已知限制](../limitations.md)。
- 参考标准/模型：[ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html)、[IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/)、[ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html)、[ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/)、[arc42](https://arc42.org/)、[C4 model](https://c4model.com/)、[SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf)。

### 14.2 修订记录

| 版本 | 变更说明 | 作者/评审 |
|------|----------|-----------|
| 2.1 | 回灌独立审视：常量参数边界、包装器透传、VM 资源上限、按名可见性、Context 语义与 FR/AC 追溯；附录 A 证据 | 架构维护者 |
| 2.0 | 按特性设计说明书模板重写；FR/NFR/AC、IEEE 1016 视点映射、标准与追踪、规范正文/附录 A 分离 | 架构维护者 |
| 1.0 | 初版（目标表达式设计、现状差距与迁移） | 架构维护者 |

## 附录 A（非规范）：现状差距与迁移

> 本附录不属于规范性要求；记录当前实现、差距、迁移步骤与验证/测量。实现变化时同步本附录。

### A.1 已落地基线
- owned 槽位与内联/溢出存储（前 16 内联、超出 overflow；字段数不截断）；`GetInt` 从 owned 槽位取值；`set_expr_value_raw`/`expr_value_ptr` 等裸指针 setter 已删除。
- `RepeatUntil` 的 Index/Element 已使用 owned 槽位保活；>256 下标、`discard=True`、Adapter 改写 dict 后读槽位快照等场景已有回归测试。
- `Node::has_expressions` 已去掉通配并覆盖 `Bytes(Expr)`/`Computed` 等；`Sequence`/`Union`/`FocusedSeq` 已能读取外层字段。
- 显式 `ExprEnv`/`ExprSite`/站点 ID、包装器透传策略、`GetField`、循环虚拟槽位、`EvalView`、VM 资源上限的编译期校验、常量参数为静态路径、按名读取与表达式同可见性、Context 只读投影/回滚 **尚未落地**，仍属目标设计。

### A.2 与规范正文的差距

| 差距 | 当前实现（已核实） | 规范落点/目标 |
|------|--------------------|----------------|
| AST 来源 | `_ExprMixin`/`_FieldDescriptor`/`_ExprRef` 运算符重载产生 Python 树；`_compile_expr_tree`/`_emit_expr_ops` 后序遍历成 tuple 列表（`_mixin.py`） | FR-EXPR-01/05；保留 AST 层，但站点由 L3 metadata 声明，不再递归猜属性 |
| 程序与站点 | 程序是纯 `ExprOp` 列表；`expr_programs` 为扁平 `{field_index: {param_name: [ops]}}`；同名参数冲突靠 `_merge_expr_param` 报错（`_mixin.py`）。Rust 侧 `Enum/FlagsEnum/Mapping/OneOf/NoneOf/NamedTuple` 的 inner 编译传 `&[]`，Python 已收集的表达式被丢弃且报“no expression program”；`Select(Bytes(a), Bytes(b))` 因同名 `length` 编译失败 | FR-EXPR-03/14；每站点一份程序，带 env/site；包装器按 spec 透传，不丢表达式/不误归因 |
| 作用域与 Context | Struct 槽位为字段索引；`Sequence`/`Union`/`FocusedSeq` 通过 `new_child_inherit_expr` 复制父槽位并置 `inherit_expr`；`RepeatUntil` 把 Index/Element 写进字段槽位（`src/context.rs`、`src/nodes/repeat_until.rs`、`sequence.rs`、`union.rs`、`focused_seq.rs`）。Context 的 dict 与槽位是双事实源，Adapter context 有三种形态（见[所有权设计](ownership-and-ffi.md) A.5 AR-08/09）；包装器子 Context 的 `Probe.into`/`Checksum` 按名读取看不到外层字段（AR-10） | FR-EXPR-04/09/07/08；显式 `ExprEnv` 父链（只读）+ 循环虚拟槽位；槽位权威/只读投影/回滚；按名与表达式同可见性 |
| 操作集与资源 | `ExprOp` 为 i64 栈 + `GetInt(usize)`；字符串 key 走 `SwitchKey::FieldRef(FieldName)`、`Probe.into` 走字段名，无 `GetField`；VM 栈槽上限只在运行期检查（40 层嵌套可编译、parse 才失败；31 层正常）；常量整数参数被编为 `Const` 程序（见 A.4 测量） | FR-EXPR-06/07/13/15；`GetField` 对象站点；VM 上限编译期拒绝；常量不是 `ExprSite` |
| 槽位所有权 | **已落地**：`Context` 槽位为 owned `Option<Py<PyAny>>`，内联 16 + overflow；`GetInt` 从 owned 槽位取对象；裸指针 setter 已删除 | FR-EXPR-08 的槽位部分已满足；不要退回 borrowed 槽位；投影/回滚仍是目标 |
| 元数据 | `Node::has_expressions` 是手写全变体 `match` + 节点级方法；`ValueKind::classify` 用 `_ =>` 兜底；`compile_schema` 按 `expr_programs` 与树扫描两路合成 `has_expressions`（结构测量见 A.4；`src/nodes/mod.rs`、`src/nodes/struct_node.rs`、`src/compile.rs`） | FR-EXPR-11；构造期元数据/`PlanSummary`；`has_expressions` 派生；移除 `ValueKind` 通配与两路合成 |
| 校验 | 同层前向/WO 引用/运算符支持检查在 Python（`_check_forward_reference`、`_check_wo_reference`、`_emit_expr_ops`）；程序解析与运行期槽位检查在 Rust | FR-EXPR-02/04/12；源码级校验归 L4，IR/栈/类型校验归 L5b；类型前向引用按 DEC-11 开放，不属于表达式同层引用 |
| 原生对象路径 | `Switch` 与 `Probe` 的对象读取各有一套按名路径（`src/nodes/switch.rs`、`probe.rs`）；`Probe.into`/`Checksum` 按名读取不沿父环境 | FR-EXPR-07/14；统一为对象站点（`GetField`/等价声明式访问）；按名可见性统一 |
| 常量参数 | `Bytes(2)` 等常量整数参数会生成 `Const` 程序，字段变为 `kw_only/default=None`（表达式派生），整 Struct 走表达式路径；`Bytes(count)` 与 `Bytes(2)` 未区分（A.4 测量） | FR-EXPR-13；常量参数为静态路径、不产生站点、不改变默认值/表达式路径 |

### A.3 迁移步骤与出口标准

| 阶段 | 内容 | 出口标准 |
|------|------|----------|
| 1（已落地，保持） | owned 槽位/内联溢出/裸指针 setter 删除；RepeatUntil owned；清槽；Sequence/Union/FocusedSeq 的 clone_ref 继承；has_expressions 穷尽 | 现有生命周期/快照/循环测试通过 |
| 2（元数据与站点） | 描述符 spec 引入 `ExprSite`/`ExprEnv`；L4 改为读 spec 并产出带 env/site 的程序；移除递归猜属性/扁平参数合并；包装器按 spec/站点透传（六类 `&[]` 修复）；常量参数转为静态路径（DEC-13） | 站点测试、双 Switch、六类包装器内嵌表达式、常量/字段引用默认值矩阵、编译期拒绝测试；旧收集代码删除 |
| 3（对象站点、循环槽位与可见性） | 引入受约束 `GetField`；RepeatUntil 声明 Element/Index 虚拟槽位并改为循环帧绑定；Switch/Probe/Checksum 对象与按名消费者迁移；作用域父链替代快照；按名读取与表达式同可见性（DEC-10）；VM 栈槽上限编译期校验 | 对象站点测试、循环 >256/非缓存对象测试、按名外层字段测试、深层表达式编译期拒绝测试；作用域测试 |
| 4（元数据派生与错误） | `has_expressions` 改为构造时元数据/`PlanSummary`；移除 `ValueKind` 通配与双路合成；L4/L5b 校验/错误带站点；覆盖测试保证每个 Node/站点登记 | 新节点/构造器漏登记即失败；错误 path/site 测试 |
| 5（性能可选） | 仅当基准显示 owned 写入成本是瓶颈时实现 `EvalView`；op 表如继续由 Python 侧生成则单表/生成校验 | 有/无 overlay 均满足安全/兼容测试；性能门槛 |

**迁移测试最低集合**：编译期拒绝同层后序/WO/不可见字段/错误站点；同名字段站点与六类包装器内嵌表达式；嵌套包装器与外层字段；`Probe.into`/`Checksum` 按名与表达式同可见性；RepeatUntil 的 Index/Element 在 >256 与非缓存对象下 parse/build；常量 `Bytes(2)` 的默认值/路径与 `Bytes(count)` 的差异；VM 栈槽上限编译期拒绝；Adapter 只读 context 不改变槽位、`Select` 候选回滚由所有权设计覆盖；GC/丢弃后无悬空；现有 parity/system 用例不回归，已知分歧登记。详细测试分层见[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)。

### A.4 验证与测量记录
- 结构/行为测量（独立审视快照，不作规范常量）：表达式 VM 运行期栈槽上限为 32；40 层嵌套表达式可编译并在 parse 抛 Generic（`max_stack 41 exceeds VM_STACK_SLOTS 32`），31 层正常；`has_expressions` 为手写全变体 `match` + 节点级方法（具体计数见[架构说明书](../architecture.md) A.4）；Python/Rust 两份 opcode 名称表；存在包装器 `&[]` 丢表达式、常量 `Bytes(2)` 变为 `kw_only/default=None` 的探针。
- owned 槽位的 `set_field_at` 微基准约为 **8.5ns → 20.5ns**（引用计数成本，详见[所有权设计](ownership-and-ffi.md)附录 A）；作为正确性代价接受。
- 当前测试/验收状态见[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)；性能数据见[性能](../performance.md)。表达式相关的新门禁（VM 编译期上限、包装器透传、常量路径、按名可见性、Context 只读/回滚）当前均未建立，属差距与路线。
