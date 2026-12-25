# 所有权、GC 与 FFI 边界特性设计说明书

| 项 | 内容 |
|----|------|
| 文档编号 | FEAT-OWN-001 |
| 特性名称 | 所有权、GC 与 FFI 边界 |
| 文档状态 | 设计基线（规范性正文；实现状态见[实现证据](../architecture-evidence.md)） |
| 版本 | 2.5 |
| 负责人 | 架构维护者（协作规则见[贡献指南](../../CONTRIBUTING.md)） |
| 读者 | 实现者、维护者、测试者、评审者、AI 编码代理 |
| 关联架构 | [架构说明书](../architecture.md)（L5a/L6d/L7、L2c 回调端口；DEC-05、DEC-06、DEC-08、DEC-18） |
| 架构视图对应 | 本文件是架构说明书 **V-08 代码/详细设计视图**的共享 view component；遵循 **VP-08**，使用 **MK-08、MK-09**。本文 §7.1（数据结构/所有权规则/GC 强边）、§7.5（不变量）与 §8（错误分类/回调）也被架构 **V-05** 列为共享组件。 |
| 关联文档 | [公共输入类型与接口契约设计](interface-contract.md)（值契约、归一化门、公共类型词汇）、[表达式设计](expressions.md)、[描述符设计](descriptors-and-extensibility.md)、[API 参考](../api/README.md)、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md) |
| 规范用语 | 必须 / 必须不 / 应当 / 不应当 / 可以；附录 A 仅为迁移指针、非规范 |

### 修订记录

| 版本 | 说明 |
|------|------|
| 2.5 | 按产品决定删除默认 `SelectError` 候选链契约：FR-OWN-09/13、AC-OWN-13、INV-OWN-10 改为 base message/path/类别；移除 `CandidateFailure`；重试/传播语义不变 |
| 2.4 | 修订 FR-OWN-08/13、AC-OWN-05/13 的职责边界（显式回调 vs 隐式协议/输入归一化）；新增 FR-OWN-16 值契约、AC-OWN-15、INV-OWN-13、R-OWN-13 与追溯；引用接口契约设计（DEC-18） |
| 2.3 | 将原附录 A 的现状/证据/测量迁至 architecture-evidence.md；正文引用改链，保留目标设计与 V-08 映射 |
| 2.2 | 补充架构视图对应：本文件是架构说明书 V-08 代码/详细设计视图的共享组件（遵循 VP-08；使用 MK-08、MK-09） |
| 2.0 | 按特性设计说明书模板重写；增加需求/验收/视点/追溯；规范正文与原附录 A（已迁出）分离 |
| 1.0 | 初版（所有权、GC 与 FFI 目标设计、当前差距与迁移） |

## 依据、参考标准与裁剪说明

**本文是什么**：本文是“所有权、GC 与 FFI 边界”的**特性设计说明书**（规范性设计描述）。第 1–14 章定义需求、设计、接口、错误、验证与决策；当前实现、差距、迁移与测量只在**[实现证据](../architecture-evidence.md)（非规范）**。架构层级见[架构说明书](../architecture.md)。

| 依据 | 类型 | 本特性的采纳与裁剪 |
|------|------|----------------------|
| [ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html) | 正式国际标准 | 采用架构说明书的利益相关者/关注点、视点/视图与 DEC 结构；本文以其 L5a/L6d/L7 分层和视点索引定位所有权、GC、FFI 与回调边界。 |
| [IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/) | 历史参考标准（inactive/reserved） | 仅参考其设计视点组织详细设计；7.0 给出 11 个设计视点的落点/不适用说明。不将它作为当前合规依据或 42010 合规声明。 |
| [ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html) | 正式标准 | FR/NFR 唯一编号、可验证陈述、理由/来源、验证方式；AC 与 §12 建立需求→设计→验证追溯。 |
| [ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/) | 正式标准 | 测试策略/计划/设计/用例/结果以[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)为唯一事实源；本文只定义验证类别与追溯，不复制用例/结果。 |
| [arc42](https://arc42.org/) / [C4 model](https://c4model.com/) / [SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf) | 广泛采用的实践模型 | 系统上下文、容器/分层视图由架构说明书承载；本文引用 L 层与视点，不重画上下文/部署图。视图理由与取舍见 §6.2、§13 与架构 DEC。 |
| ADR（Architecture Decision Record）实践 | 广泛采用的实践方法 | 本特性的取舍在 §6.2 记录；架构级决策见架构说明书第 9 章（DEC-05/06/08）。 |

**裁剪说明**：本特性关注 CPython 对象所有权、GC 环、用户回调错误与 FFI 边界，不涉及独立服务、持久化或部署拓扑；`context` 视点聚焦 L5a/L6d/L7 与 L2c 回调端口，`resource` 视点聚焦引用计数与槽位内存。不适用项在 7.0 说明。

## 1. 背景与问题

neoconstruct 的 Rust 内核在每次 `parse`/`build` 中创建、读写和丢弃大量 Python 对象：字节流输入/输出、用户实例/字段值、用户回调的返回值与异常。Rust 需要长期保存其中一部分（表达式槽位、计划、缓存、句柄），而 CPython 只理解自己的引用计数与循环 GC；PyO3 的 borrowed `Bound<'py, T>` 也不允许跨 GIL/调用作用域保存。

本特性解决的问题：
- **生命周期**：哪些 Python 引用可以保存、存多久、由谁释放；借用何时失效；临时循环值如何安全高效地绑定。
- **GC**：Rust 侧的强引用（类↔句柄→schema/计划、嵌套类型缓存）如何不形成 CPython GC 看不见的环；若无法拆环，何时必须实现 GC 协议。
- **FFI 边界**：哪些入口从 Python 进入 Rust、哪些数据借用/拥有、何时释放；用户 Python 回调如何被调用。
- **错误保真**：`ExplicitError`/`CancelParsing` 等控制流异常如何在所有回调点保持类型；其余异常如何带上下文包装而不丢失原因。
- **导入与初始化**：扩展/异常类缺失或初始化失败时如何 fail fast，而不是留下半可用状态。

## 2. 目标与非目标

### 2.1 目标
- 所有跨越一次 Python 调用存活的 Python 对象都由 Rust **owned** 持有；借用只在当前调用/GIL 作用域内有效。
- 每次 `parse`/`build` 的 Context 只持有本次操作状态；操作结束或出错时释放所有 owned 引用；没有指向已释放对象的槽位。
- Rust→Python 强引用边与 Python→Rust 属性边不组成 GC 看不见的环；无法拆环的 pyclass 明确实现 `__traverse__`/`__clear__`。
- 所有显式用户回调经唯一 `call_user` 边界；隐式 Python 协议不在 Rust 执行，非精确值只经 L7 归一化门（[接口契约设计](interface-contract.md)）；控制流异常保持类型；其他异常带 `CallSite`/path 包装并保留原因链。
- `import neoconstruct` 的扩展依赖是显式的：缺扩展、ABI 不匹配或异常类初始化失败时导入立即失败并给出可操作提示。
- 用户数据不导致 panic；正常错误全部返回 `Result`/`ConstructError`。

### 2.2 非目标
- 不承诺没有 FFI：每次公共入口进入 Rust 一次，用户回调与部分 CPython API（dict、PyLong、类型创建等）仍会调用 CPython；不以此作为性能宣传口径（实测见[性能](../performance.md)）。
- 不要求 Rust 重新实现 CPython 对象系统/GC；使用 PyO3 的 owned/borrowed 类型与 CPython 的 GC 协议。
- 不在本文规定具体借用检查器技巧；只规定所有权不变量、接口方向与行为契约。
- 不把用户 Python 回调搬进 Rust；不改变 `Adapter`/`__post_init__` 等用户语义。

## 3. 范围与术语

### 3.1 范围
- 包含：`Py<T>`/`Bound<'py,T>` 的所有权规则；Context/`EnvFrame` 槽位与作用域生命周期；`EvalView` 约束；GC 强引用边与类/计划生命周期；`CompiledSchema` 句柄与 `SchemaResolver`；FFI 入口；`call_user` 回调端口、归一化门与异常分类；L5b/L6 的值契约；导入契约；CPython 互操作/错误映射层的职责（公共类型词汇与归一化函数本身由[接口契约设计](interface-contract.md)定义）。层归属：**L5a（FFI 入口/生命周期）、L6d（Context/槽位）、L7（CPython 互操作/错误/call_user/normalize）、L2c（用户回调的 Python 接口）**。
- 不包含：表达式求值算法（[表达式设计](expressions.md)）、构造器/节点语义（[描述符设计](descriptors-and-extensibility.md)及 API）、部署/构建细节（架构第 7 章）。

### 3.2 术语

| 术语 | 定义 |
|------|------|
| `Bound<'py, T>` | PyO3 借用：绑定到当前 `Python<'py>`/GIL 作用域的对象引用；不得长期保存。 |
| `Py<T>` | PyO3 owned 强引用：clone 增加引用计数，Drop 释放；可在多次调用间保存。 |
| owned / borrowed | 持有强引用 / 仅在当前调用或作用域内的借用。 |
| Context / `EnvFrame` | 每次 parse/build 的运行时状态 / 某层作用域的表达式槽位集合。 |
| `ExecutionPlan` / `CompiledSchema` | 不可变执行计划 / 绑定到用户类的 Python 句柄（计划 + 类弱引用/类令牌）。 |
| `SchemaResolver` | 嵌套类型/计划解析器；弱引用或类型键解析，不作为强根。 |
| GC 协议 | CPython 循环 GC 的对象协议：`__traverse__`/`__clear__`（`Py_TPFLAGS_HAVE_GC`、`tp_traverse`/`tp_clear`）。 |
| `call_user` / `CallSite` | 显式用户 Python 回调的唯一调用与错误分类入口 / 调用点类别标签（AdapterDecode/AdapterEncode、PostInit、Hashfunc、NamedTupleFactory、EnumInteger、HexDisplay、AttributeRead、ProbePrint、InstanceCreate 等显式回调站点，以及归一化门 `ValueNormalize`）；集合与异常穿透参数化测试行相等。 |
| 归一化门 / `normalize` | L7 的第二扇门：L6 对非精确内置对象唯一允许的操作；只调用同属 L7 的 Python 侧 helper（`neoconstruct._normalize`，包内叶子模块），不实现任何 Python 协议。 |
| 规范值 / Mismatch | 精确内置对象或 opaque 对象（L5b/L6 只接收此形态）/ “类型不支持、协议不存在”的判定结果，是节点的 DataMismatch 错误而非异常。 |
| `ExplicitError` / `CancelParsing` | 用户控制流异常：前者透传并被 Select/Peek 等容错路径保留；后者由顶层 parse 转为 `None`（build 不转）。 |
| `PyErr` | CPython/PyO3 的 Python 异常对象；进入 Rust 后必须被分类/包装为 `ConstructError`。 |
| GIL | CPython 全局解释器锁；所有 Python 对象/引用计数操作必须在 GIL 下进行。 |

## 4. 需求

### 4.1 功能需求

| 编号 | 系统必须/应当满足的要求 | 理由/来源 | 优先级 | 验证方式 |
|------|--------------------------|-----------|--------|----------|
| FR-OWN-01 | 跨 Python 调用保存的 Python 引用必须是 owned（`Py<T>` 等）；`Bound<'py,T>` 只可在调用栈内使用；长期字段不得保存裸 `*mut PyObject`/未保活指针；允许 `unsafe` 仅限有 SAFETY 说明、被测试覆盖的热点。 | CPython 不因 Rust 持有裸地址而保活对象；裸指针悬空是 UB | 高 | 所有权审查；Rust 单测/丢弃测试；SAFETY 审查 |
| FR-OWN-02 | 一次 `parse`/`build` 的 Context 必须只持有本次操作状态：`EnvFrame` 槽位为 owned `Option<Py<PyAny>>`（内联 16 + 溢出，不截断）；写入 clone、替换/清空/重置释放旧值；操作结束/错误时释放；下一次调用使用新 Context，不复用旧状态。 | 生命周期与失败恢复 | 高 | 槽位重置/丢弃/错误提前返回测试；>16 字段测试；重复调用隔离测试 |
| FR-OWN-03 | Context 必须只有一个权威来源：对编译后的消费者（表达式、条件键、校验/校验和等），`EnvFrame` 的 owned 槽位是权威值；实例/可见映射是投影。Adapter 等用户回调收到的 `context` 必须是形态一致、明确可见的映射（不得因有无表达式而为 `None`）；本基线选择只读快照/投影语义，回调不得通过该映射直接写权威值（如未来提供写 API，须原子更新槽位与投影并参与回滚）。直接改写实例 dict 不得造成悬空或使表达式读到旧/随机值。 | 消除 dict/槽位双权威、Adapter context 三形态与快照不一致 | 高 | Adapter context 形态/只读/快照/堆 churn 测试；Context 权威与投影一致性审查 |
| FR-OWN-04 | 若实现 `EvalView`：它必须是只读、借用当前调用栈临时值的瞬时 overlay，不得存入计划/节点/Context/缓存或 Python 对象，不得逃逸本次求值；正确性不得依赖它，必须保留 owned 写入回退。 | 可选优化不能削弱安全性 | 中 | 借用/生命周期审查；无 overlay 回退测试 |
| FR-OWN-05 | Rust→Python 强引用不得与 Python 属性边组成 GC 不可见环：执行计划必须不持有用户类强引用；类→句柄强、句柄→类弱或由入口传入类令牌；嵌套引用经 `SchemaResolver` 弱解析/缓存；无法拆环的 pyclass 必须实现 `__traverse__`/`__clear__`，且不得随意清空共享不可变计划。 | PyO3 pyclass 默认不被 GC 跟踪；环导致类/schema 泄漏 | 高 | `weakref` + `gc.collect()` 生命周期测试；GC 边/缓存审查；多持有者测试 |
| FR-OWN-06 | 执行入口必须使用不可变计划（目标共享用 `Arc<ExecutionPlan>`）；`CompiledSchema` 句柄必须绑定计划并安全关联类；计划发布后不可变；缓存不得成为新的强根或改变执行语义；嵌套类型通过 `SchemaResolver` 解析。 | 可重复执行/并发共享/GC | 高 | 句柄/解析器测试；计划只读审查；嵌套/类型引用解析测试 |
| FR-OWN-07 | FFI 入口必须限于：`compile_schema`、`CompiledSchema._parse_raw(data, cls=None)`、`_build_raw(obj, cls=None)`、`_init_defaults()`（及版本/调试辅助）；公共 `parse`/`build` 只调用扩展入口一次；`cls` 为可选调用期强保活/令牌；输入借用仅限调用，返回值 owned；编译不调用用户回调、不解析字节。 | 清晰边界与可审查的数据所有权 | 高 | 入口审查；借用/返回所有权审查；调用路径测试；令牌/重编译测试 |
| FR-OWN-08 | 所有显式用户回调的 Rust→Python 调用必须经唯一的 `call_user(py, site, path, f)`；隐式 Python 数据模型协议不属于回调清单，非精确值只经 L7 归一化门（`normalize`）；按 Python `isinstance`/子类型语义（而非精确类指针/消息子串）识别 `ExplicitError`/`CancelParsing` 及其用户子类并保真；`BaseException`（`KeyboardInterrupt`、`SystemExit` 等非 `Exception` 派生）原样传播、不包装、不参与重试；其他 `Exception` 包装为带 `CallSite`/path 的构造错误并保留原始异常为 `__cause__`。覆盖 Adapter、`__post_init__`、hashfunc、factory、EnumInteger、Hex/HexDump、用户实例属性读取（`AttributeRead`，唯一允许对 opaque 用户实例 `getattr` 的站点）、Probe print 等所有显式回调点。隐式数据模型协议（`__index__`/`__float__`/buffer/`__iter__`/`__hash__`/`__eq__`/`__repr__` 等）不属于回调清单：Rust 不探测、不执行；非精确值只能经 L7 归一化门，其异常按同一分类表处理（见 FR-OWN-16 与[接口契约设计](interface-contract.md)）。 | 控制流异常不能被子类/精确类型判断/BaseException 处理破坏；原因可追踪；协议适配进 Rust 使入口清单开放 | 高 | 参数化回调清单覆盖测试（子类/KBI/SystemExit/普通异常/`__cause__`）；`CallSite` 集合与参数化行相等门禁；Select/Peek/Cancel/Explicit 回归；归一化门参数化测试 |
| FR-OWN-09 | 顶层返回策略必须集中：parse 顶层 `CancelParsing` 返回 `None`；build 不转 `None`、按异常传播。`Select`/`Peek` 只重试 DataMismatch 类候选错误；Program/Control/Host/User 类错误不得被吞/重试；`SelectError` 默认只携带 base message、path 与 DataMismatch 类别，**不收集候选链**（产品决定；如需候选诊断须显式 opt-in，当前不承诺）。策略不得散落到各节点。 | 公开控制流语义一致；错误对象轻量 | 高 | parse/build 顶层语义测试；Select/Peek 负例回归；`SelectError` 契约测试；入口审查 |
| FR-OWN-10 | 正常错误路径不得 panic：用户输入/回调返回/`getattr`/dict/数值转换返回 `Err`；不得对可能变化的数据做“先查后 `expect`”；`Drop` 中不调用可能失败的 Python API（仅引用计数）；Rust panic 不作为 API 错误语义。 | 防止崩溃/UB/不可恢复状态 | 高 | 对抗性用户对象/异常/变更 hash/eq 测试；错误路径审查；fuzz 候选 |
| FR-OWN-11 | 扩展 `_neoconstruct_core` 必须是 `import neoconstruct` 的硬依赖：缺失、ABI 不匹配或异常类初始化失败时导入立即失败并给出构建/安装提示；不得保留半可用导入或运行时再失败；异常类必须在执行前缓存/校验。 | 避免半可用状态与错误类型降级 | 高 | 无扩展/ABI/异常初始化失败导入测试；模块初始化审查 |
| FR-OWN-12 | 所有 Python 对象访问/引用计数在 GIL 下进行；计划可只读共享，但每次调用使用独立 Context/Stream/Path；回调重入 `parse`/`build` 使用新的独立 Context，不共享外层可变状态。 | 并发/重入正确性 | 高 | 重入回调测试；并发共享计划测试；GIL/线程审查 |
| FR-OWN-13 | 系统必须维护唯一的错误分类学（DataMismatch/Program/Control/Host/User，见 DEC-09）；分类由 L7 的映射表给出，节点不得按消息/局部异常类型猜测。输入归一化产生的结果按同一分类表处理：类型不支持（Mismatch）是节点自己的 DataMismatch；归一化器内抛出的 `BaseException`/`ExplicitError`/`CancelParsing` 及子类/普通异常分别为 Host/Control/User。`Select`/`Peek` 仅对 DataMismatch 重试/返回空；其他类别传播；`SelectError` 只含 base message/path/类别，不包含候选列表（DEC-09）。 | 错误类别与容错行为可预测、可审计 | 高 | 分类表覆盖测试；Select/Peek/KBI/子类/普通异常参数化测试 |
| FR-OWN-14 | `Select`/`Peek` 候选必须作为事务处理：任一步失败（DataMismatch 或其它类别）时，除了恢复 Stream 位置，还必须回滚该候选造成的 Context 副作用（本层槽位、投影/可见映射）；成功候选提交；不得出现实例字段与表达式槽位值不一致的“parse 成功”。 | 消除候选污染导致的对象不一致 | 高 | 候选改写 context 后失败的回滚测试；实例/槽位一致性断言 |
| FR-OWN-15 | 静态大小/`sizeof` 计算必须能访问 Python 上下文：`sizeof`/大小计算接口接受 `py`/Context，或由 L5a/L5b 在计划构建期以类令牌/`SchemaResolver` 解析嵌套引用得到 plan 级 `static_size`；无法确定时必须显式返回未知并放弃预分配，不得使用虚假大小；公共用户 `sizeof` API 只有独立决策后才开放。 | 嵌套结构预分配与大小语义自洽（DEC-15） | 中 | 嵌套 `StructRef` 大小测试；未知大小不预分配；公共 API 评审 |
| FR-OWN-16 | 系统必须维持值契约：L5b/L6 只对精确内置对象执行 C 级转换/比较/查找/迭代；非精确对象只能经 L7 归一化门（Python 归一化）或作为 opaque 持有/传递；Rust 必须不探测/执行隐式 Python 协议（协议名字符串、`hasattr` 式探测、`__index__` 之外的数值途径），必须不存在 `PyErr`→`ConstructError` 的隐式转换或丢弃 `PyErr` 的映射；内置/计划对象的 pyo3 调用失败是 Program 类内部错误；声明期参数在 L3 Python 构造器内归一化，编译器不执行用户代码。公共类型词汇与归一化函数由接口契约设计定义。 | 协议适配进 Rust 使入口清单开放；“是否执行用户代码”是 Python 语义，Rust 判定必错（DEC-18） | 高 | 静态门禁（禁用 API/协议字符串/隐式转换只允许在 L7 固定文件）；对抗性对象（覆写 `__float__` 的 int 子类、`__buffer__`、一次性 `__index__`）参数化测试；`CallSite` 集合门禁 |

### 4.2 非功能需求

| 编号 | 质量属性 | 要求（可度量） | 验证方式 |
|------|----------|----------------|----------|
| NFR-OWN-01 | 安全/可靠性 | 不发生悬空引用、双重释放、GC 不可见泄漏、未定义行为；所有 Python 引用操作配对；错误路径不 panic。 | 生命周期/压力测试；Rust 审查；fuzz 候选 |
| NFR-OWN-02 | GC/资源 | 动态创建并丢弃用户类/句柄后，重复 `gc.collect()` 必须回收（`weakref` 失效）；重复定义不线性泄漏；缓存不成为强根。 | **CI 门禁**中的 `weakref` + 多次 `gc.collect()` 生命周期测试；内存增长观察 |
| NFR-OWN-03 | 可诊断性 | 错误带可区分的类别/调用点/path；用户控制流异常保持类别；普通异常包装保留原始原因。 | 错误路径测试；异常类别断言 |
| NFR-OWN-04 | 性能 | 槽位存储使用内联+溢出避免常态堆分配；公共入口单次扩展调用；用户回调跨层成本按次计量；owned 写入的引用计数成本被记录、不得回退借用指针。 | 基准/剖析；[性能](../performance.md)、[基准套件](../../bench/README.md) |
| NFR-OWN-05 | 兼容性 | 公开异常类别、parse/build 的 `CancelParsing` 策略、`Adapter`/`__post_init__` 用户接口保持；精确内置、`int` 子类/`IntEnum`、具备 `__index__` 的标量、bytes-like、可迭代对象作为输入继续可用，值契约带来的有意变更（`call_site` 收敛、声明期错误前移到构造器、公开构造器形态、`parse` 接受 bytes-like 并归一化为精确 bytes）按接口契约设计 §9 登记；导入 fail-fast、context 只读投影、`Select`/`Peek` 策略等有意变更须在 API/安装/限制文档中说明并进入唯一 parity 分歧登记（QA-06/AC-ARCH-08）；未登记差异不得宣称兼容。 | [API 参考](../api/README.md)、[验收标准](../acceptance-criteria.md)、回归测试 |

## 5. 验收标准

| 编号 | Given / When / Then | 关联需求 |
|------|----------------------|----------|
| AC-OWN-01 | Given 动态创建的用户类被实例/弱引用持有，When 删除所有外部引用并反复 `gc.collect()`，Then 类弱引用失效（含嵌套/引用其他类的场景）。 | FR-OWN-05、FR-OWN-06 |
| AC-OWN-02 | Given RepeatUntil 的 Index/Element 在 >256 下标、`discard=True` 或非缓存对象场景，When parse/build 或中途出错，Then 无悬空读取，循环后槽位不指向失效临时值。 | FR-OWN-02、FR-OWN-04、FR-OWN-12 |
| AC-OWN-03 | Given Adapter 收到 context 并试图通过该映射写值（或制造堆 churn），When 后续表达式/实例读取，Then 映射为一致形态的只读快照/投影：写不改变权威槽位与实例字段，表达式继续读原快照，无 UAF/随机值；`Select` 候选回滚见 AC-OWN-11。 | FR-OWN-03 |
| AC-OWN-04 | Given 一个结构有 >16 字段，When 重置/清空/注入/取出槽位或完成 parse/build，Then 所有内联/溢出槽位被正确释放，后续读取不再返回旧对象。 | FR-OWN-02 |
| AC-OWN-05 | Given 用户回调在 Adapter、post-init、hashfunc、factory、EnumInteger、Hex/HexDump 显示、属性读取、Probe print、实例创建等显式回调站点（`CallSite` 全集须与参数化测试行集合相等）抛出 `ExplicitError`/`CancelParsing` 的**子类**、`KeyboardInterrupt`、`SystemExit`、普通 `ValueError`，When 执行，Then 子类控制流保真、BaseException 原样传播且不包装、普通异常带 `CallSite`/path 且 `__cause__` 保留；该参数化测试必须作为自动 CI 门禁。 | FR-OWN-08、FR-OWN-13 |
| AC-OWN-06 | Given parse 顶层或 build 顶层遇到 `CancelParsing`（含子类），When 返回/抛出到用户代码，Then parse 返回 `None`、build 传播异常；`Select`/`Peek` 不吞 `ExplicitError`/`CancelParsing` 与 Program/Host/User 类错误，只对 DataMismatch 返回空/重试。 | FR-OWN-09、FR-OWN-13 |
| AC-OWN-07 | Given 用户对象在两次查找间改变 `__hash__`/`__eq__`、返回异常或触发重入，When 执行 parse/build，Then 不 panic、不出现二次查找 `expect` 崩溃；重入使用独立 Context。 | FR-OWN-10、FR-OWN-12 |
| AC-OWN-08 | Given 无扩展、ABI 不匹配或异常类初始化失败的安装环境，When `import neoconstruct`，Then 导入立即失败并给出可操作提示；成功后所有公共入口可用。 | FR-OWN-11 |
| AC-OWN-09 | Given 计划被多个调用共享，When 在 GIL 约束下并发/重入调用 parse/build（`tests/unit/test_plan_concurrency.py`，共享计划/线程持有见 `tests/unit/test_plan_shared_gc.py`；仅 GIL 约束、非 free-threaded），Then 每次调用状态隔离、计划不被修改、结果正确；失败不影响其他调用的状态；该场景随全量 pytest 运行。 | FR-OWN-06、FR-OWN-12 |
| AC-OWN-10 | Given 实现 `EvalView` 的版本，When 把 overlay 带出求值作用域，Then 编译期/借用检查阻止逃逸；关闭 overlay 的 owned 路径仍满足 AC-OWN-02/AC-OWN-03。 | FR-OWN-04 |
| AC-OWN-11 | Given `Select`/`Peek` 的候选在失败前已改写可见映射/槽位并制造堆 churn，When 候选失败并回退到下一候选或最终返回 `SelectError`，Then Stream 与 Context 的所有该候选副作用被回滚，后续候选/后续字段看到候选前状态；不得出现实例 `x=99` 而表达式槽位仍为 7 的“parse 成功”；测试纳入 CI 门禁。 | FR-OWN-14、FR-OWN-03 |
| AC-OWN-12 | Given 同一 Struct 分别只有原子字段/含表达式字段，并在 parse 与 build 中调用 Adapter，When 回调读取 `context`，Then 四种路径的 context 都是同一种已定义的映射形态（非 `None`、非按路径不同的实例 dict/独立 dict），可见字段一致且为只读快照/投影；直接写入不改变权威值。 | FR-OWN-03、FR-OWN-08 |
| AC-OWN-13 | Given 各错误类别（含归一化门产生的 Mismatch=DataMismatch 与协议内异常=Host/Control/User）经过 `Select`/`Peek` 和顶层入口，When 执行，Then 只有 DataMismatch 被重试/返回空，Program/Control/Host/User 按 DEC-09 传播；最终 `SelectError` 只含 base message（parse `no subconstruct matched`，build `no subconstruct matched: <obj>`）、path 与 DataMismatch 类别，且无 `candidates` 属性；空 `Select` 仍抛 `SelectError`；分类表覆盖测试与参数化测试进门禁。 | FR-OWN-09、FR-OWN-13 |
| AC-OWN-14 | Given 一个含嵌套 `StructRef` 的结构与一个未知大小结构，When 计划构建/大小计算，Then 可解析的大小通过 `py`/Context 或计划级解析得到（嵌套不再恒 Err）；未知大小明确放弃预分配且不伪造数值；公共用户 API 未决前不暴露。 | FR-OWN-15 |
| AC-OWN-15 | Given 覆写 `__float__` 的 `int` 子类、一次性 `__index__` 对象、`__buffer__` 抛 `KeyboardInterrupt` 的对象与 `Bytes(EvilIndex())`（`__index__` 抛 KBI），When 作为运行期字段值或构造器参数并执行构造/parse/build，Then Rust 不执行协议：运行期类型不支持为 DataMismatch、协议内异常为 Host/Control/User（`call_site="value_normalize"`、cause 保留），声明期异常在构造器原样穿出且编译器不接触该对象；`Select(Int8ub, CString)` build 仍能按类型拆分候选。 | FR-OWN-16、FR-OWN-13 |

## 6. 总体设计

### 6.1 方案概述

**最小规则**：借用的活不过一次调用；要留下来的必须是 owned；跨层只经一个回调端口；类与计划不互相强持有。

- 数据统一用 PyO3 类型表达所有权：`Bound<'py,T>` 借用（调用内）、`Py<T>` owned（可保存）、`Option<Py<PyAny>>` 可空槽位；裸指针只在经过 SAFETY 审查的极少数热点出现。
- 每次 parse/build 在 L5a 入口创建 L6d 的 Context/Stream/Path；L6 节点读写槽位和流，只持有本次调用状态；L7 提供 CPython 互操作和 `call_user`，在调用用户代码后把结果/异常带回。
- GC 环通过架构而不是 GC 收割：执行计划不持有用户类强引用；用户类经 `CompiledSchema` 句柄关联计划，句柄对类弱引用/由入口传入类令牌；嵌套类型通过 `SchemaResolver` 弱解析；只有无法拆环的 pyclass 才上 GC 协议（`__traverse__`/`__clear__`）。
- 用户回调只经 `call_user`；非精确值只经 L7 归一化门（Python 归一化，Rust 不执行协议）；异常按 Python `isinstance`/子类型语义分类（不按消息文本或精确类指针）；`ExplicitError`/`CancelParsing` 的子类保持语义，`BaseException`（如 `KeyboardInterrupt`）不包装、不吞；普通异常保留 `__cause__`。`CancelParsing` 的顶层策略在 parse/build 入口集中决定。

### 6.2 备选方案与取舍

| 方案 | 思路 | 优点 | 代价/风险 | 结论 |
|------|------|------|-----------|------|
| A 借用指针槽位 + 局部 guard | 槽位存 borrowed `*mut PyObject`，用 guard 保活/恢复 | 省引用计数 | 生命周期靠注释/局部约定；循环/Adapter/嵌套组合下易悬空；真实 UB 风险 | 不采用（owned 槽位为基线） |
| B 所有值全部 owned 写入（选定，基线） | 每轮/每次写入 clone 强引用，槽位自己保活 | 生命周期可证明、简单、错误恢复容易 | 写入有 INCREF/DECREF 成本；热循环需基准评估 | **采用为正确性基线** |
| C 借用 overlay（`EvalView`）作为默认 | 临时值以借用视图叠加，不写入 owned 槽位 | 减少引用计数操作 | 借用逃逸/生命周期证明复杂；与正确性绑死 | 可选优化（后续按基准评估），不作为基线/正确性依赖 |
| D 所有 pyclass 上 GC 协议 | 给所有相关 pyclass 实现 `__traverse__`/`__clear__` | 可回收强环 | 共享不可变计划被 `__clear__` 清理的风险；性能/复杂度；仍可能有跨语言边难枚举 | 不采用；仅在无法拆环时兜底 |
| E 计划/类解耦 + 弱引用/入口类令牌（选定） | 计划不持类；类→句柄强、句柄→类弱/入口令牌；`SchemaResolver` 弱缓存 | 环从结构上消失、可预测回收 | 需要解析器/类令牌；类型前向引用按 DEC-11 | **采用（设计基线）** |
| F 各节点直接 `map_err` 包装 `PyErr` | 每个调用点自行决定异常类别 | 实现直接 | 控制流异常被降级；语义/分类不一致；难以覆盖 | 不采用 |
| H Rust 逐点适配 Python 协议并判断“是否执行用户代码” | 每个协议入口接 `call_user` 并判定协议 | 不改 Python 侧 | 入口清单开放；判定本身是 Python 语义；用户异常易被折叠 | 不采用（见接口契约设计 §6.2） |
| G 统一 `call_user` + isinstance/子类语义分类（选定） | 唯一端口、`CallSite` 数据；`BaseException` 直通；先分类再包装并保留 cause | 语义一致、可审查、可测试 | 每个回调点需声明 site；需要覆盖清单 | **采用（设计基线）** |

### 6.3 组件与数据流

```text
L5a FFI 入口/生命周期                 L6d Context/EnvFrame（本次调用，栈上）
  │ compile_schema / _parse_raw         ├─ owned 槽位：Option<Py<PyAny>>（内联16+溢出）
  │ _build_raw / _init_defaults         ├─ 作用域帧/父环境/循环虚拟槽位
  │                                     └─ 与实例 dict 只在 StructNode 边界同步
  ▼
ExecutionPlan（不可变，Arc 共享） ──► L6 节点树（原子/复合）/L6c VM
  ▲                                     │
  │ 弱解析                               │ call_user(py, site, path, callable, args)
  │                                     ▼
SchemaResolver / 类令牌              L7 CPython 互操作与错误诊断
                                        ├─ CPython 类/实例/属性/dict/PyLong 等辅助
                                        ├─ call_user：显式回调；按 isinstance/子类语义分类；BaseException 直通
                                         ├─ normalize：归一化门，只调用 L7 Python helper _normalize；不实现协议
                                        ├─ ConstructError ↔ PyErr 的单一映射；异常类缓存
                                        └─ 不 import L5b/L6 内部（仅作为服务被调用）
```

- **入口（L5a）**：持有 `CompiledSchema` 句柄；解析/取类令牌/`SchemaResolver`；创建 Stream/Context/Path；调用 L6；将结果/错误返回 Python（错误映射由 L7 提供）。不解释节点语义。
- **运行时基础（L6d）**：Context/EnvFrame 持有 owned 值；Stream 纯 Rust；Path 纯值；一次操作结束/错误时释放；不得跨操作复用。
- **CPython 互操作/错误诊断（L7）**：所有 CPython 辅助/显式用户回调/归一化门/异常映射的集中地；使用它的 L5a/L6 只负责传入 callable/非精确值与参数，不自行分类 `PyErr`，不对非精确对象执行协议。

## 7. 详细设计

### 7.0 设计视点映射（IEEE 1016）

| 视点 | 适用性 | 本文落点 |
|------|--------|----------|
| context | 适用 | 第 1、3 章；架构 L5a/L6d/L7 与 L2c 回调端口 |
| composition | 适用 | 6.1、6.3：入口、计划/句柄、Context/EnvFrame、L7 边界、回调端口 |
| logical | 适用 | 7.1 类型/所有权规则、7.5 安全不变量 |
| dependency | 适用 | 6.3、7.2；L6→L7 服务依赖与回调依赖倒置；禁止 L7→L5b/L6 |
| information | 适用 | 7.1 owned/borrowed、GC 边、引用计数与槽位内存 |
| interface | 适用 | 7.2 `call_user`、FFI 入口、计划/句柄/槽位接口；第 8 章错误 |
| structure | 适用 | 7.1 Context/EnvFrame、句柄与解析器结构、GC 边；7.3 生命周期 |
| interaction | 适用 | 7.3 parse/build 回调、错误分类、GC 生命周期流程；架构 6.x |
| state dynamics | 适用 | 7.3/7.4 操作生命周期、引用计数、槽位写入/清理、EvalView 临时生命周期 |
| algorithm | 适用 | 7.3/8 异常分类、弱解析、槽位所有权维护算法（非数值算法） |
| resource | 适用 | 第 10 章 内联/溢出槽位、引用计数成本、堆分配与缓存 |

### 7.1 数据结构与类型

```rust
// 基本类型（PyO3 既有类型）
// Bound<'py, T>  : 仅本次调用/GIL 作用域借用，不能保存
// Py<T>          : owned 强引用，clone 增计数、Drop 释放
// Option<Py<PyAny>>: 可空 owned 槽位

struct EnvFrame {                 // L6d：每层作用域（本次调用内）
    slots: SlotStorage,           // 前 16 个内联；溢出 Vec；Option<Py<PyAny>>
    parent: Option<SharedEnvRef>, // 只读父环境（编译期确定）
    // 循环虚拟槽位（IterElement/IterIndex）由循环帧绑定，RAII 恢复
}

pub struct ExecutionPlan {         // 不可变；不持有用户类强引用
    root: Node,
    fields: Box<[FieldPlan]>,
    summary: PlanSummary,          // uses_expr, env 摘要, static_size…
}

#[pyclass(frozen, name = "CompiledSchema", module = "neoconstruct")]
pub struct CompiledSchema {
    plan: Arc<ExecutionPlan>,
    // 类的弱引用/类型键或由入口传入类令牌；不得强持有可回指它的类
}

struct SchemaResolver {            // 弱解析/缓存；不作为强根
    // TypeKey/weak ref -> Arc<ExecutionPlan>（缓存不得强持有类）
}

enum CallSite {                    // L7 数据标签：与实现的唯一表一致；集合须与异常穿透参数化测试行相等
    // A 类：显式回调
    AdapterDecode, AdapterEncode, PostInit, Hashfunc, NamedTupleFactory,
    EnumInteger, HexDisplay, AttributeRead, ProbePrint, InstanceCreate,
    // B 类：隐式协议的唯一入口（调用 L7 Python helper `_normalize`）
    ValueNormalize,
}

enum ErrorCategory {               // L7 唯一分类表（DEC-09）
    DataMismatch, Program, Control, Host, User,
}

// SelectError：默认不收集候选链（无 CandidateFailure）；仅 base message/path/DataMismatch 类别。

// L7 归一化门（示意）：L6 对非精确内置对象唯一允许的操作；只调用 L7 的 Python 侧 helper `_normalize`
// enum NormalizeKind { Int, Float, BytesLike, Sequence, Mapping, EnumValue, Repr }
// enum NormalizeOutcome<T> { Value(T), Mismatch }   // Mismatch → 节点 DataMismatch
// fn normalize<T>(py, kind, obj, path) -> Result<NormalizeOutcome<T>, UserCallError>

// 本基线：Adapter context 是每次回调的只读映射快照/投影（不是 None、不是活 __dict__）
// 由 L6d 生成，由 L7 传给用户 callable；回调不能经它写权威槽位。
```

- **所有权规则表**：`Bound` 不可保存；`Py<T>` 可保存；`Option<Py<PyAny>>` 是槽位基线；裸指针仅限审查热点（SAFETY/测试）。
- **Context** 是栈上非 Python 对象，不参与 GC；其内所有引用必须由 Rust 配对释放。对编译后的消费者，Context 的权威值在 `EnvFrame` owned 槽位中；实例 dict/可见映射只是投影，不再作为第二权威或长期借用来源；parse 的字段写入向实例投影，build 从实例读取后写入帧。`Select`/`Peek` 候选失败必须回滚 Stream 与 Context（槽位/投影）到候选前状态（DEC-10）。
- **Adapter context 契约**：所有回调路径收到的 `context` 必须是同一种已定义的映射形态（本基线为只读快照/投影，不得为 `None` 或按路径变化的 Live dict）；可见字段的内容与解析进度一致，回调不能经该映射直接写权威值。若未来增加写 API，必须同时更新槽位与投影并纳入候选回滚。
- **EvalView**（可选）：`base: &'a EnvFrame` + 借用 `Bound<'a, PyAny>` 的 overlay；`'a` 限定在本次求值内；不可存入计划/节点/Context/缓存/Python 对象。无 overlay 时必须走 owned 写入。
- **GC 边（目标形态）**：

```text
用户类 X ── _construct_compiled（强）──► CompiledSchema ──► Arc<ExecutionPlan>
   ▲                                           │
   └──────── 弱引用/类令牌（不增加强引用）────────┘
   SchemaResolver ── 弱引用/类型键 ──► 内层 ExecutionPlan / 类
   ExecutionPlan/Node：不持有用户类强引用；缓存不是强根
```

- **错误分类学与候选链**：L7 用唯一映射把错误分为 DataMismatch/Program/Control/Host/User（DEC-09）；`Select`/`Peek` 只对 DataMismatch 重试/返回空，其他类别传播。`SelectError` 默认只含 base message/path/类别，不携带候选列表（产品决定，DEC-09）；该错误仅在所有候选均以 DataMismatch 失败时产生。

### 7.2 接口签名

```rust
// L5a 入口（Python 可见；内部协议不是稳定第三方 ABI）
#[pyfunction(name = "compile_schema")]
#[pyo3(signature = (cls, field_names, descriptors, modes=None, bitwise=false, site_programs=None))]
fn compile_schema_py(py, cls, field_names, descriptors, modes, bitwise, site_programs)
    -> PyResult<CompiledSchema>;
impl CompiledSchema {
    fn _parse_raw(&self, py, data: &Bound<PyBytes>, cls: Option<&Bound<PyType>>) -> PyResult<Py<PyAny>>;
    fn _build_raw(&self, py, obj: &Bound<PyAny>, cls: Option<&Bound<PyType>>) -> PyResult<Bound<PyBytes>>;
    fn _init_defaults(&self, py) -> Vec<(Py<PyAny>, Option<Py<PyAny>>)>; // 标签字符串 + 默认值
}

// L6d
impl EnvFrame {
    fn set_owned(&mut self, slot: SlotId, value: Bound<'_, PyAny>); // 立即 clone 成 owned
    fn get(&self, slot: SlotId) -> Option<&Py<PyAny>>;              // 借用不超过访问
    fn clear(&mut self);                                            // 释放全部内联/溢出槽位
}

// L7：唯一用户回调端口（示意）
enum UserCallError { Construct(ConstructError), Host(PyErr) }

fn call_user<T>(
    py: Python<'_>,
    site: CallSite,
    path: &Path,
    f: impl FnOnce() -> PyResult<T>,
) -> Result<T, UserCallError> {
    f().map_err(|e| user_pyerr_to_user_error(e, py, site, path))
}

fn user_pyerr_to_user_error(e: PyErr, py: Python<'_>, site: CallSite, path: &Path)
    -> UserCallError
{
    if is_non_exception_base_exception(&e, py) { // KeyboardInterrupt/SystemExit 等
        return UserCallError::Host(e);           // 不包装、不吞、不参与重试
    }
    if let Some(control) = classify_control_isinstance(&e, py) {
        return UserCallError::Construct(control); // Explicit/Cancel 及其用户子类保真
    }
    UserCallError::Construct(ConstructError::from_user_site(e, site, path)) // 保留 cause/path
}
```

- **FFI 入口契约**：`compile_schema` 校验并编译计划，不解析字节/不调用用户回调；`_parse_raw`/`_build_raw` 使用已发布计划，不重新编译；返回 owned 对象/bytes；输入 `Bound` 只在调用内有效。`_parse_raw`/`_build_raw` 可选 `cls` 为调用期强保活令牌：非 PyType/异类（含基类/子类）→`TypeError`；同类重编译后旧句柄→`CompilationError`（stale）；`_construct_compiled` 为 None/非句柄时不判 stale，旧无 `cls` 内部调用兼容。`_parse_raw` 的顶层 `CancelParsing` 返回 `None`；`_build_raw` 不捕获为 `None`。入口对 Host 异常（`UserCallError::Host`）直接还原为原 `PyErr`/traceback，不转为 `ConstructError`。
- **归一化门契约**：`normalize` 只调用包内 Python 归一化函数；输入借用仅限调用；返回规范值（owned）或 Mismatch；函数内异常按 `call_user` 同一分类表处理（`call_site="value_normalize"`）。L6 必须先做精确类型判断，只有非精确对象才调用；不得以 `hasattr`/协议字符串探测对象。
- **`call_user` 前置/后置：`f` 只包含一次用户 Python 调用；`site` 必须准确标明类别；`path` 为当前字段/索引路径。`ExplicitError`/`CancelParsing` 必须按 `isinstance`/子类型（含用户子类）保真，不得包装为其他错误或重试；`BaseException` 必须走 Host 直通，不包装、不吞；其他 `Exception` 必须包装为带 `CallSite`/path 的构造错误并把原异常保存为 `__cause__`（traceback 可追溯）。`call_user` 不保存 `f` 的调用期借用到返回之后。
- **错误分类与候选策略**：`UserCallError` 进入统一的分类表（DataMismatch/Program/Control/Host/User）；`Select`/`Peek` 只对 DataMismatch 重试/返回空，Program/Control/Host/User 传播；`SelectError` 默认只报告 base message/path/类别，不保留每个候选的错误（DEC-09）。
- **`SchemaResolver`**：`resolve(TypeKey) -> Result<Arc<ExecutionPlan>, UnresolvedReference>`；缓存弱/可清理；不得强持有类或 schema 使其无法回收；解析失败应给出可诊断的 `UnresolvedReference`（其是否为当前功能取决于 DEC-11；不得据此把类型前向引用当承诺）。
- **发布与缓存的当前实现**：快路径按类地址、注册表 epoch 与类弱引用目标命中 `Weak<ExecutionPlan>`；未命中或条目失效时回退当前 `_construct_compiled`，以计划身份校验并回填；`prune` 做全量校验。`publish_schema`/`unpublish_schema` 是支持的登记写点；直接 `setattr`/删除 `_construct_compiled` 不保证立即自愈。重编译成功赋值后发布，编译/赋值/发布失败恢复旧句柄并重新发布；入口可选类令牌拒绝异类或重编译后的旧句柄。共享计划 GC、发布/重编译事务、GIL 约束下的并发 parse/build 与 Adapter 重入分别由 `tests/unit/test_plan_shared_gc.py`、`test_plan_recompile.py`、`test_plan_token.py`、`test_plan_concurrency.py` 覆盖；不承诺 free-threaded Python。
- **`sizeof`/静态大小接口**：大小计算必须能访问 Python 上下文（`sizeof(py, ctx)`），或由 L5a/L5b 在计划构建期用类令牌/`SchemaResolver` 解析嵌套引用得到 `static_size`；无法确定时必须显式未知并放弃预分配。该要求已落地：`Construct::sizeof(py, ctx)` 可访问 Python 上下文并解析静态嵌套 `StructRef`（历史基线为无 `py` 的签名，嵌套恒 Err）；公共用户 `sizeof` API 仍按 DEC-15 仅在独立决策后开放。接口变化必须同步大小测试与预分配说明。

### 7.3 流程与时序

**A. 一次 parse/build 的 Context 生命周期**

1. L5a 入口接收 Python 输入（借用仅限调用；`parse(data)` 的输入已在 L1 归一化为精确 bytes），取得计划/类令牌，创建 `ParseStream`/`BuildStream`、`Context`（内含 `EnvFrame`）、`Path`。
2. L6 节点按计划执行；每次字段写入/值解析通过槽位 API 立即 clone 成 owned；遇到非精确内置的值时只交 L7 归一化门（或作为 opaque 传递），不对它执行协议；表达式读取槽位；临时循环绑定用 RAII guard（owned 或受约束 `EvalView`）。
3. 用户回调：L6 → L7 `call_user` → Python 代码 → 返回值/异常 → L7 分类/包装 → L6。
4. 成功返回：返回值 owned 移交 Python；Context Drop 释放槽位/临时绑定。错误返回：同样释放；L7 将 `ConstructError` 映射为 Python 异常（parse 顶层 `CancelParsing` 例外为 `None`）。

**B. 类/计划生命周期（GC）**

1. 用户类 X 定义 → L5a/L5b 编译计划 → `CompiledSchema` 句柄存到 X 的类属性（类→句柄强）。
2. 句柄持有 `Arc<ExecutionPlan>` 与类弱引用/类型键（不反持强引用）；嵌套类型通过 `SchemaResolver` 弱/类型键解析，不缓存强 schema 根。
3. 调用 `X.parse` 时入口传入/取得类令牌；嵌套引用经解析器找到内层计划并用内层类令牌实例化。
4. 删除外部对 X 的引用后，X/句柄/计划可被回收；弱缓存被清空/失效。验证：`weakref` + 多次 `gc.collect()`。

**C. 用户回调错误分类**

1. L6 在回调点构造 `CallSite` 与 `Path`，将 Python callable 与参数交给 L7 `call_user`（非精确值则交 `normalize`）；L6 不自行分类异常，也不在 Rust 执行 Python 协议。
2. L7 在 GIL 下调用；若返回 `PyErr`：
   - 非 `Exception` 的 `BaseException`（`KeyboardInterrupt`、`SystemExit` 等）→ 作为 **Host** 原样直通（保留 traceback，不包装、不吞、不重试）；
   - `isinstance` 为 `ExplicitError`/`CancelParsing` 的异常（含用户子类）→ 作为 **Control** 保真；`ExplicitError` 不被容错节点吞，`CancelParsing` 由解析顶层转 `None`/build 传播；
   - 其他 `Exception`（普通用户异常）→ 按调用点包装为带 `CallSite`/site/path 的 **User** 类构造错误并保留 `__cause__`/traceback。
3. 调用方按错误类别处理；L7 不按异常消息文本分类；`CallSite` 只影响包装上下文，不改变分类语义。
4. `Select`/`Peek` 的候选失败处理见 E；分类表（DataMismatch/Program/Control/Host/User）是唯一来源（DEC-09）。

**E. `Select`/`Peek` 候选事务与回滚**

1. 每个候选开始前，L6b 记录 Stream 位置与本次 Context 的回滚点（本层槽位、可见映射投影；若未来支持回调写 API，还包括其写记录）。
2. 候选失败：
   - **DataMismatch** → 回滚 Stream 位置与 Context 到候选前状态，尝试下一个候选（默认不记录候选错误）；
   - **Program/Control/Host/User** → 回滚候选副作用（至少保证对外状态不半提交）后按 DEC-09 传播，不得尝试下一候选，不得改写为“候选不匹配”。
3. 候选成功 → 提交其 Context/Stream 结果与任何合法副作用，不再回滚；后续字段看到提交后的状态。
4. 所有候选均以 DataMismatch 失败 → `SelectError`（base message/path/类别，无候选链）；`Peek` 在 DataMismatch 时回滚并返回 `None`，其他类别传播。不得出现实例字段与表达式槽位值不一致的“parse 成功”。

**D. 导入与初始化**

1. `import neoconstruct` 加载 `_neoconstruct_core` 扩展并初始化异常类缓存。
2. 任一步失败（模块缺失、ABI 不匹配、异常类不可用/初始化失败）→ 立即抛出明确错误（含构建/安装提示）；不产生“部分可用”的包对象。
3. 成功后公共入口可用；若提供纯 Python 开发模式，必须是独立、显式入口，不参与主包降级。

### 7.4 边界条件
- **GIL/引用计数**：所有 Python 对象访问/计数在 GIL 下；PyO3 的 clone/drop 负责配对（必要时延迟释放）；不得手写 `Py_INCREF/Py_DECREF` 与 `Py<T>` 混用。不假设 free-threaded Python。
- **槽位**：空槽（None）与“值就是 None”的语义由字段模式/类型决定；清空/重置必须释放全部内联与溢出槽位；超过 16 字段不得截断；错误提前返回/panic 隔离路径也必须清理（RAII）。
- **借用失效**：调用结束、Drop、数组重分配、dict 改写、临时对象 drop 后不得保留/解引用旧地址；`Bound` 不存字段。
- **GC**：计划/节点不得持有类强引用；句柄不得同时强持类（否则成环）；解析器缓存不得成为强根；`__clear__` 不得清空共享不可变计划；环无法避免时实现 `__traverse__`/`__clear__` 并测试多持有者。
- **值契约**：L5b/L6 只对精确内置对象执行协议 API；非精确对象只经 L7 归一化门或 opaque 传递；不存在 `PyErr`→`ConstructError` 隐式转换；声明期参数在 Python 构造器归一化，Rust 载体非精确即 Program（DEC-18、FR-OWN-16）。
- **回调异常**：`ExplicitError`/`CancelParsing` 及其用户子类在任意回调路径（含归一化门）都必须按 `isinstance`/子类型语义保真；`KeyboardInterrupt`/`SystemExit` 等非 `Exception` 的 `BaseException` 必须原样直通（保留 traceback），不得被当普通 `Exception` 包装、吞掉或参与候选重试；普通 `Exception` 包装必须带 `CallSite`/site/path 且保留 `__cause__`。`Select`/`Peek` 只重试 DataMismatch，其他类别传播；`SelectError` 默认只含 base message/path/类别（DEC-06/09）。
- **Context 权威/形态/回滚**：编译消费者只用 owned 槽位权威值；Adapter context 为形态一致（非 `None`）的只读快照/投影，不得暴露会分叉的活 dict；回调不能经 context 写权威值；`Select`/`Peek` 候选失败必须回滚 Stream 与 Context（槽位/投影），成功才提交。`Probe.into`/`Checksum` 等按名读取与表达式共享可见性（含只读父环境），不得静默 missing（DEC-10）。
- **重入**：回调重新调用 `parse`/`build` 必须使用新 Context/Stream/Path；不得复用外层可变状态或破坏外层 RAII 绑定。
- **类型前向引用**：是否支持、采用何种用户语法是开放决策 DEC-11；在决定前不得把 lazy/延迟解析当规范性义务或已承诺能力，也不得要求 `UnresolvedReference` 的“可重试”路径。决定支持时须先定义显式惰性语法、计划发布规则与单管线 AC；不支持则删除延迟机制/测试并修正文档。

### 7.5 不变量

| 编号 | 不变量 | 执行点/验证 |
|------|--------|-------------|
| INV-OWN-01 | 跨调用保存的 Python 引用都是 owned；借用的 `Bound` 只在当前调用内；无长期裸指针槽位。 | 类型/字段审查；SAFETY 审查；丢弃测试 |
| INV-OWN-02 | 槽位替换/清空/重置正确释放旧值；操作结束/错误后无残留引用；字段数不截断。 | RAII/Drop 审查；重置/错误路径测试 |
| INV-OWN-03 | 表达式读取的值来自 owned 槽位或不逃逸 `EvalView`；dict 改写不制造悬空。 | Context API 唯一入口；循环/Adapter 改写测试 |
| INV-OWN-04 | 不存在 GC 不可见的强引用环；若强环存在，相关 pyclass 实现 GC 协议；计划不持类强引用。 | 弱引用 + `gc.collect()` 测试；GC 边审查 |
| INV-OWN-05 | 所有显式用户回调经 `call_user`；`ExplicitError`/`CancelParsing` 及子类按 `isinstance` 语义保真；`BaseException` 直通不包装；普通异常可追溯（site/path/`__cause__`）；不按消息或精确类型指针分类；隐式协议不在 Rust 执行，非精确值只经归一化门。 | 回调参数化/子类/KBI/原因链测试；Select/Peek 回归；归一化门参数化测试 |
| INV-OWN-13 | L5b/L6 只对精确内置对象执行协议 API；Rust 无协议探测、无隐式 `PyErr` 转换；声明期参数在构造器归一化；`AttributeRead` 是唯一 opaque 实例 `getattr` 站点、`safe_repr` 是唯一获得对象表示的途径。 | 静态门禁（文件清单/禁用 API/协议字符串）；对抗性对象测试；构造器异常测试 |
| INV-OWN-06 | 正常错误不 panic；用户数据不触发 `expect`/二次查找/越界/UB；`Drop` 不做失败的 Python 调用。 | 对抗性对象测试；错误路径/审查 |
| INV-OWN-07 | 扩展缺失/初始化失败时导入立即失败；异常类在执行前已校验；运行期不降级错误类型。 | 导入失败测试；初始化审查 |
| INV-OWN-08 | 每次操作使用独立 Context/Stream/Path；计划/缓存不可变或弱持有；重入不共享可变状态。 | 重入/并发测试；计划只读审查 |
| INV-OWN-09 | 类→句柄强、句柄→类弱/入口令牌；`SchemaResolver` 弱缓存；不能通过强 cache 重新引入环。 | GC 生命周期测试；解析器审查 |
| INV-OWN-10 | 错误分类学（DataMismatch/Program/Control/Host/User）有唯一来源；`Select`/`Peek` 只重试 DataMismatch；`SelectError` 默认只含 base message/path/类别且无 `candidates` 属性；程序/控制/宿主/用户错误不被吞。 | 分类表覆盖；Select/Peek/KBI/子类测试 |
| INV-OWN-11 | 编译消费者只用 owned 槽位权威值；可见映射只是投影；Adapter context 形态一致（非 None、只读快照/投影）；候选失败回滚 Stream + Context；按名读取与表达式同可见性。 | Context/Adapter 形态测试；回滚/一致性测试；按名外层字段测试 |
| INV-OWN-12 | `sizeof`/静态大小计算有 Python 上下文或计划级解析；无法确定时显式未知、不伪造大小；公共 API 未决前不开放。 | 嵌套 StructRef 大小测试；未知大小不预分配；API 审查 |

## 8. 错误处理与诊断

| 条件 | 检测阶段 | 错误类别/表现 | 必须包含的诊断信息 |
|------|----------|----------------|--------------------|
| 扩展缺失/ABI 不匹配/异常类初始化失败 | 模块导入 | `ImportError`（或等价导入失败）；不留下半可用包 | 缺失项、构建/安装提示 |
| 编译错误（字段/模式/站点/`CompilationError`） | L5b/L4 编译 | 对应 Python 编译异常；类型前向引用是否支持见 DEC-11（若支持另定），不作为既有能力 | 字段、站点、类/类型 |
| 用户回调抛非 `Exception` 的 `BaseException`（KeyboardInterrupt/SystemExit 等） | 运行期 L7 | **Host**：原样直通（保留原 `PyErr`/traceback），不包装、不吞、不参与重试 | `CallSite`、path（如有）、traceback；不得改写为构造错误 |
| 用户回调抛 `ExplicitError`/`CancelParsing`（含用户子类） | 运行期 L7 | **Control**：按 `isinstance` 语义保真；`ExplicitError` 不被容错节点吞，`CancelParsing` 由 parse 顶层转 `None`/build 传播 | 用户提供的 path（若有）、控制流类别 |
| 用户回调抛普通 `Exception` | 运行期 L7 | **User**：带 `CallSite`/site/path 的构造错误；原异常必须保留为 `__cause__`（traceback 可追溯） | CallSite、path、原因链、回调类 |
| 读取用户属性失败/`getattr` 抛异常 | 运行期 L7 | 按普通异常边界处理；语义异常不降级 | 字段、CallSite、原因 |
| 运行期值类型不支持（归一化门 Mismatch） | 运行期 L7 → L6 节点 | **DataMismatch**：节点自己的错误（可被 Select/Peek 重试）；不是包装异常 | 字段 path、期望契约、实际类型 |
| 归一化器内用户代码抛 `BaseException`/Control/普通异常 | 运行期 L7 | **Host/Control/User**：与回调异常同一分类表，`call_site="value_normalize"` | call_site、path、原因链、traceback（Host） |
| L5b 载体出现非精确参数 | L5b 编译 | **Program**：`CompilationError`（内部不变量破坏）；声明期用户错误已在构造器抛出 | 字段、参数、实际类型 |
| `Select`/`Peek` 候选失败 | 运行期 L6b | 仅 DataMismatch 重试/返回空；Program/Control/Host/User 传播；`SelectError` 仅 base message/path/类别 | 字段 path、base message |
| 引用计数/槽位/GC 约束违反 | 运行期/测试 | 不返回给用户的 UB/泄漏；以断言/测试暴露；生产错误应结构化 | 调试信息（不泄漏用户敏感数据） |

**错误分类学（唯一来源，DEC-09）**

| 类别 | 定义与例子 | Select/Peek 行为 | 对外表现 |
|------|------------|------------------|----------|
| **DataMismatch** | 候选输入与候选构造器不匹配的数据校验失败（如流不足数据、格式/范围/检查不符），以及输入类型不支持（归一化门返回的 Mismatch） | 唯一允许重试/返回空的类别；不记录候选错误 | 候选全败 → `SelectError`（base message/path）；`Peek` → `None` |
| **Program** | 编译、未解析引用（若支持）、表达式不变量破坏、内部程序错误 | 不重试、不吞，传播 | 构造错误带 path/site |
| **Control** | `ExplicitError`、`CancelParsing` 及用户子类 | 不重试、不吞，传播；`CancelParsing` 顶层策略见入口 | 原控制流类别；parse 顶层可为 `None` |
| **Host** | `KeyboardInterrupt`、`SystemExit` 等非 `Exception` 的 `BaseException` | 不重试、不包装、不吞，原样传播 | 原 Python 异常/traceback |
| **User** | 回调或归一化器（Python 协议方法）中抛出的普通 `Exception`（如 `ValueError`） | 包装后不参与候选重试，传播 | 带 `CallSite`/path 的构造错误，`__cause__` 为原异常 |

- `ConstructError` 到 Python 异常类的映射只有一张表（L7 错误层与公共异常类契约）；新增错误类别必须补分类表/映射/测试。`Expr*` 等具体映射以[API 参考](../api/README.md)为准。
- 错误文案用于定位，不是逐字契约；调用方应按错误类别、path、`CallSite`、原因链断言。
- 错误路径不得 panic；若检测到内部不变量破坏，应返回结构化错误/记录测试失败，不在用户路径以未定义行为继续。`BaseException` 不属于 `ConstructError` 分类结果，不得改写成构造错误后丢失 traceback。

## 9. 兼容性、迁移与配置
- **兼容性**：公开异常类别、`CancelParsing` 在 parse/build 的差异、`ExplicitError` 在 Select/Peek 的透传、`Adapter`/`__post_init__` 的 Python 调用语义必须保持（除本设计明确决定的变化外）。以下有意变更必须走 API/验收评审并登记到唯一 parity 分歧表：`ExplicitError`/`CancelParsing` 改为 `isinstance`（含子类）、`BaseException` 直通、`Select`/`Peek` 只重试 DataMismatch、Adapter context 改为统一只读快照/投影、失败候选回滚 Context。未登记差异不得发布为兼容行为；导入 fail-fast 亦属有意契约变化，须在 API/安装提示中说明。
- **迁移/弃用**：任何所有权/错误边界迁移必须分阶段、保持旧/新路径行为等价；先处理安全与错误边界，再处理 GC/类生命周期；迁移顺序与出口见[实现证据](../architecture-evidence.md)。迁完一族删除旧路径，不得长期保留双编译实现。
- **配置**：运行时无行为配置开关；测试环境变量（`PC_PYTHON`、`CRS_PYTHON`、`PYO3_PYTHON`）只用于开发/测试，不进入运行时语义（见[测试策略](../testing.md)）。没有运行时开关可关闭 `call_user` 或 GC/所有权保护。

## 10. 性能与资源
- 槽位：前 16 个内联、溢出存储动态分配；避免常态热路径堆分配；字段数不截断。Context/Stream/Path 按调用创建，不跨调用复用（隔离性与清空成本）。
- 引用计数：owned 写入增加 clone/drop（INCREF/DECREF）；接受为正确性代价；`EvalView` 仅在基准证明必要时实现，不能以性能为由回退裸指针。
- 入口：公共 parse/build 单次进入扩展；用户回调/CPython API 调用另计；不宣称“零 FFI/仅一次 FFI”。
- GC 缓存：`SchemaResolver`/句柄缓存需弱/可清理，避免强根和泄漏；测试覆盖动态类回收与嵌套引用。
- `Select`/`Peek` 回滚与 Adapter context 快照/投影会增加复制或撤销记录成本；实现必须避免在无候选失败的热路径上无条件复制整份 Context，其成本以基准衡量并记录。`sizeof`/静态大小在计划级/带 `py` 的接口中计算，只有可解析时才预分配；不得用虚假大小隐藏成本（DEC-15）。
- 质量属性只有进入自动门禁才算验证（DEC-17）：GC weakref、错误穿透参数化测试、性能预算必须由 CI/nightly 门禁执行；没有门禁的“通过”不算验证。
- 性能口径与门槛见[性能](../performance.md)、[基准套件](../../bench/README.md)；测量数据在[实现证据](../architecture-evidence.md)，不进入规范正文。

## 11. 安全与可靠性
- **FFI 安全**：跨边界的输入/输出所有权明确；不保存跨调用借用；不手写未审查的 CPython 计数/内存操作；unsafe 处必须有 SAFETY 说明、限定已验证的 PyO3/CPython 布局并配测试。
- **错误边界**：显式回调唯一 `call_user`、非精确值唯一归一化门；Rust 不探测/执行隐式协议，无隐式 `PyErr` 转换；不按消息文本或精确类型指针分类；`ExplicitError`/`CancelParsing` 按 `isinstance`（含子类）保真；`BaseException` 原样直通、不包装/不吞；普通 `Exception` 带 `__cause__`；`Select`/`Peek` 只重试 DataMismatch，`SelectError` 默认只含 base message/path/类别；顶层策略仅在入口决定。
- **Context 安全**：权威值只在 owned 槽位；回调得到的是只读映射快照/投影；失败候选不得留下实例/槽位不一致的副作用；按名读取与表达式使用同一父环境可见性（DEC-10）。
- **GC/生命周期**：计划不持类、句柄弱引用/类令牌、解析器弱缓存；无法拆环时 GC 协议谨慎使用；共享不可变计划不得被 `__clear__` 破坏。
- **输入/重入/并发**：用户对象/回调可能改变行为或重入；不依赖两次查找一致，使用结果值而不是 `expect`；每次调用状态隔离。GIL 约束下的并发 parse/build、Adapter 重入和共享计划 GC 已由 `tests/unit/test_plan_concurrency.py`、`tests/unit/test_plan_shared_gc.py` 验证；仅覆盖 GIL 约束，不宣称 free-threaded。
- **导入/初始化**：失败 fail-fast；异常类缓存缺失不静默降级到 `ValueError` 等错误类别；初始化失败给出诊断。
- **拒绝静默降级**：不因缺少扩展、GC 协议、错误类缓存或 release/debug 差异而静默改变公开错误语义。

## 12. 测试与验收

测试策略/计划/设计/用例/结果见[测试策略](../testing.md)与[验收标准](../acceptance-criteria.md)（ISO/IEC/IEEE 29119-3 文档集的唯一事实源）；本节定义验证类别与追溯。以下验证类别必须进入 CI 或固定 nightly 自动门禁（DEC-17）；没有门禁的条目不算已满足，缺口见[实现证据](../architecture-evidence.md)。

| 测试类别 | 覆盖内容 | 对应 AC |
|----------|----------|---------|
| 生命周期/所有权 | 槽位写入/替换/清空/重置、>16 字段、>256 下标、Element discard、Adapter context 只读/形态一致、错误提前返回 | AC-OWN-02/03/04/10/12 |
| GC/类生命周期 | 动态类 + weakref + `gc.collect()`、嵌套/引用、解析器弱缓存、多持有者/`__clear__`（若实现） | AC-OWN-01/09 |
| 错误/回调 | Adapter/post-init/hashfunc/factory/Enum/Hex/属性读取/Probe 的 Explicit/Cancel 子类、KeyboardInterrupt、SystemExit、普通异常、`__cause__`；parse/build 顶层策略 | AC-OWN-05/06/07/13 |
| 值契约/归一化门 | 非精确值（int 子类覆写 `__float__`、一次性 `__index__`、`__buffer__` 抛 KBI）、构造器参数归一化、`CallSite` 集合、静态门禁（禁用 API/协议字符串/隐式转换） | AC-OWN-15、AC-IFC-01–07 |
| 错误分类/容错 | 分类表、Select/Peek 只重试 DataMismatch、Program/Control/Host/User 传播、SelectError 默认契约（无 candidates）、KBI 不被吞 | AC-OWN-06/13 |
| Context/候选回滚 | Adapter context 形态一致（非 None/只读）、候选改写后失败回滚（流+槽位+投影）、实例/槽位一致 | AC-OWN-03/11/12 |
| 声明/接口（`sizeof`） | 嵌套 StructRef 大小可解析、未知大小不预分配、公共 API 未决 | AC-OWN-14 |
| 健壮性 | 用户对象变 hash/eq、重入、异常、`Drop`/错误路径；无 panic/二次 `expect` | AC-OWN-07 |
| 导入/初始化 | 无扩展、ABI 不匹配、异常类初始化失败、成功导入后入口可用 | AC-OWN-08 |
| 并发/共享 | 计划共享与每次调用状态隔离、重入不共享 Context、GIL 约束（`tests/unit/test_plan_concurrency.py`、`test_plan_shared_gc.py`；非 free-threaded） | AC-OWN-09 |
| 性能/资源 | 槽位内联/溢出、引用计数成本、入口单次调用（基准） | NFR-OWN-04；性能文档 |

**需求→设计→验证追溯矩阵**

| 需求 | 验收标准 | 设计落点 | 验证类别/来源 |
|------|----------|----------|----------------|
| FR-OWN-01 | AC-OWN-03/09 | 7.1–7.3、11 | 所有权审查/丢弃测试 |
| FR-OWN-02 | AC-OWN-02/04 | 7.1–7.4 | 槽位生命周期测试 |
| FR-OWN-03 | AC-OWN-03/11/12 | 7.1、7.3、7.4 | Adapter context 形态/只读/回滚/堆 churn |
| FR-OWN-04 | AC-OWN-10 | 7.1–7.3 | 可选 overlay 回退测试 |
| FR-OWN-05 | AC-OWN-01/09 | 7.1、7.3 | GC 生命周期测试 |
| FR-OWN-06 | AC-OWN-01/09 | 7.1–7.3 | 句柄/解析器/共享测试 |
| FR-OWN-07 | AC-OWN-02/06 | 7.2–7.3 | 入口/顶层策略测试 |
| FR-OWN-08 | AC-OWN-05/12/15 | 7.2–7.3、8 | 参数化回调子类/KBI/cause 覆盖；`CallSite` 集合门禁 |
| FR-OWN-16 | AC-OWN-15、AC-ARCH-11 | 6.1、7.1–7.5、8、11；[接口契约设计](interface-contract.md) | 静态门禁/对抗性对象/归一化门参数化 |
| FR-OWN-09 | AC-OWN-05/06/13 | 7.3、8 | Select/Peek/Cancel/Explicit/SelectError 契约 |
| FR-OWN-10 | AC-OWN-07 | 7.4、11 | 对抗性对象/错误路径 |
| FR-OWN-11 | AC-OWN-08 | 7.3、8、11 | 导入失败测试 |
| FR-OWN-12 | AC-OWN-02/07/09 | 7.3–7.5 | 重入/并发/GIL 审查 |
| FR-OWN-13 | AC-OWN-05/06/13/15 | 7.2、8 | 分类表/SelectError 契约/归一化门参数化测试 |
| FR-OWN-14 | AC-OWN-11、AC-ARCH-10 | 7.1、7.3、7.4 | Select 回滚/实例-槽位一致性 |
| FR-OWN-15 | AC-OWN-14 | 7.2、10 | 嵌套大小/不预分配测试 |
| NFR-OWN-01/02/03/04/05 | AC-OWN 对应项 | 第 8、10、11 章 | 测试/基准/API 契约 |

## 13. 风险与未决问题

| 编号 | 风险/未决问题 | 影响 | 处置/需谁决策 | 触发条件 |
|------|----------------|------|----------------|----------|
| R-OWN-01 | owned 槽位引用计数成本可能影响循环热路径 | 性能 | 接受为正确性代价；仅基准证明必要时引入不逃逸 `EvalView` | 性能门禁 |
| R-OWN-02 | GC 协议与共享计划交互：`__clear__` 可能释放其他持有者仍用的数据 | 内存安全/泄漏 | 优先拆环/弱引用；必须 GC 时明确共享边界并测试多持有者 | 无法拆环时 |
| R-OWN-03 | 回调点（hashfunc/factory/Enum/Hex/属性读取/Probe 等）遗漏统一边界 | 控制流异常被降级 | 回调清单 + 覆盖测试 + 静态审查 | 新增回调点/实现迁移 |
| R-OWN-04 | fail-fast 导入改变“纯 Python 可导入”的历史便利 | 兼容性/使用体验 | 文档/安装提示；纯 Python 开发走独立显式入口 | 发布前/迁移 |
| R-OWN-05 | 类型前向引用是开放决策（DEC-11）；现有 lazy 机制/测试与生产入口不匹配，容易被误当已承诺能力 | 误导/维护负担 | DEC-11 先决策；不支持则删机制并修文档，支持则先定义用户语法与单管线 AC；不把延迟解析列为义务 | DEC-11 决策 |
| R-OWN-06 | `PyO3`/CPython 版本/布局变化影响 unsafe 热点 | 安全/兼容 | 限定受支持版本；SAFETY 审查；CI 矩阵；只在审查热点使用 unsafe | 依赖升级 |
| R-OWN-07 | 用户对象重入/重写方法导致非预期行为 | 崩溃/语义错误 | 每次调用独立 Context；不依赖二次查找；异常/重入测试 | 用户回调实现时 |
| R-OWN-08 | 错误边界改为 isinstance 子类/BaseException 直通/cause/Select 分类后会改变旧行为，可能漏测或与上游分歧 | 控制流被降级或兼容性回归 | DEC-06/09；参数化异常穿透测试进门禁；API/限制文档同步与 parity 分歧登记 | 迁移/发布 |
| R-OWN-09 | Context 只读投影 + 候选回滚改变回调契约并增加复制/回滚成本 | 兼容性/性能/内存 | DEC-10；只读 context 形态/回滚/实例-槽位一致性测试；按性能预算评估回滚实现 | Context/Select 实现 |
| R-OWN-10 | `sizeof` 缺少 Python 令牌、嵌套恒 Err、无公共 API（已由 sizeof(py, ctx)/计划级解析落地，公共 API 仍按 DEC-15 不开放；仅作回归风险） | 性能/能力 | DEC-15；带 `py`/plan 级大小计算；基准验证预分配收益 | 大小/性能相关变更 |
| R-OWN-11 | 质量门禁未全部建立：无 bench CI；GC weakref/异常穿透已有测试，并发/重入与共享计划 GC 已有 GIL 约束测试（随全量 pytest，非独立 CI job） | 回退/控制流/并发缺陷无法阻断 | DEC-17；CI/nightly 门禁与失败基线；当前缺口见[实现证据](../architecture-evidence.md) | 每个发布周期 |
| R-OWN-12 | CPython 互操作边界（L7）仍只是部分隔离：unsafe/私有 ABI/运行期 import/回调散落在节点 | 审计点分散/分类遗漏 | 按[实现证据](../architecture-evidence.md)的 L7 互操作清单集中到 L7；SAFETY/allowlist；测试覆盖；不得以“use pyo3 计数”代替清单 | 新节点/依赖升级 |
| R-OWN-13 | 值契约改造把声明期错误前移到构造器、公开构造器变为 Python 门面，并把多个 `call_site` 并入 `value_normalize`；`parse` 正式接受 bytes-like 并归一化为精确 bytes | 兼容性/文档 | 接口契约设计 §9 登记；API 参考/限制文档同步；parity 分歧登记（QA-06） | 构造器归一化/`_normalize` 落地 |

## 14. 参考与修订记录

### 14.1 参考文档
- 架构与相邻特性：[架构说明书](../architecture.md)、[公共输入类型与接口契约设计](interface-contract.md)、[表达式设计](expressions.md)、[描述符设计](descriptors-and-extensibility.md)。
- 公开契约/验证：[API 参考](../api/README.md)（尤其 `errors.md`）、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md)、[性能](../performance.md)、[基准套件](../../bench/README.md)。
- 参考标准/模型：[ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html)、[IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/)、[ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html)、[ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/)、[arc42](https://arc42.org/)、[C4 model](https://c4model.com/)、[SEI Views and Beyond](https://insights.sei.cmu.edu/documents/2546/2018_010_001_513864.pdf)。

### 14.2 修订记录

| 版本 | 变更说明 | 作者/评审 |
|------|----------|-----------|
| 2.5 | 删除默认 `SelectError` 候选链契约（产品决定）；重试/传播语义不变 | 架构维护者 |
| 2.4 | 职责边界修订（显式回调 vs 隐式协议/归一化门）；新增 FR-OWN-16/AC-OWN-15/INV-OWN-13/R-OWN-13；引用接口契约设计 | 架构维护者 |
| 2.3 | 原附录 A 的现状/证据迁出至 architecture-evidence.md；保留目标设计与风险 | 架构维护者 |
| 2.1 | 回灌独立审视：isinstance/BaseException/cause、错误分类学、Select 回滚、Context 权威、sizeof、测试门禁与 FR/AC 追溯；附录 A 证据 | 架构维护者 |
| 2.0 | 按特性设计说明书模板重写；FR/NFR/AC、IEEE 1016 视点映射、标准与追溯、规范正文/原附录 A（已迁出）分离 | 架构维护者 |
| 1.0 | 初版（所有权、GC 与 FFI 目标设计、差距与迁移） | 架构维护者 |

## 附录 A（非规范）：实现证据（已迁出）

本特性原来的现状差距、迁移步骤与测量证据已整体迁至[架构与设计实现证据](../architecture-evidence.md#ownership-evidence)（非规范）。本设计的规范正文（第 1–14 章）与第 13 章的设计级风险/开放问题仍在本文；实现现状、失败证据与测量只在 evidence。实现与测试遵循目标设计；**不得从证据反推设计**。
