# 公共输入类型与接口契约特性设计说明书

| 项 | 内容 |
|----|------|
| 文档编号 | FEAT-IFC-001 |
| 特性名称 | 公共输入类型与接口契约（Python 值契约、归一化归属、L5/L6/L7 职责边界） |
| 文档状态 | 设计基线（规范性正文；实现状态见[实现证据](../architecture-evidence.md)） |
| 版本 | 1.0 |
| 负责人 | 架构维护者（协作规则见[贡献指南](../../CONTRIBUTING.md)） |
| 读者 | 实现者、维护者、测试者、评审者、AI 编码代理 |
| 关联架构 | [架构说明书](../architecture.md)（L1/L3/L5a/L5b/L6/L7 层卡与 D 规则；DEC-02、DEC-06、DEC-09、DEC-18） |
| 架构视图对应 | 本文件是架构说明书 **V-08 代码/详细设计视图**的共享 view component；遵循 **VP-08**，使用 **MK-08、MK-09**。本文 §7.1（公共类型词汇/值契约）、§7.5（不变量）与 §8（输入错误分类）也被架构 **V-05** 列为共享组件。 |
| 关联文档 | [所有权、GC 与 FFI 边界设计](ownership-and-ffi.md)（`call_user`、错误分类学、FR-OWN-16 值契约）、[描述符与可扩展性设计](descriptors-and-extensibility.md)（声明期参数归一化的落点）、[API 参考](../api/README.md)（具体构造器的参数与异常）、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md) |
| 规范用语 | 必须 / 必须不 / 应当 / 不应当 / 可以；本文只写目标设计，不记录实现过程 |

### 修订记录

| 版本 | 说明 |
|------|------|
| 1.0 | 初版：公共类型词汇、声明期/运行期归一化归属、L5/L6/L7 值契约、输入错误分类、兼容性影响与追溯 |

## 依据、参考标准与裁剪说明

**本文是什么**：本文是“公共输入类型与接口契约”的**特性设计说明书**（规范性设计描述）。它定义 Python 值进入 Rust 内核时允许的形态、由谁归一化、非精确类型如何处理、输入错误如何分类，以及这些规则对 L5/L6/L7 职责边界的约束。具体构造器接受哪些参数由[API 参考](../api/README.md)负责；本文只定义公共词汇与规则，不逐构造器枚举。当前实现、差距与证据只在[实现证据](../architecture-evidence.md)（非规范）。

| 依据 | 类型 | 本特性的采纳与裁剪 |
|------|------|----------------------|
| [ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html) | 正式国际标准 | 采用架构说明书的视点/视图与 DEC 结构；本文以 L1/L3/L5/L6/L7 分层定位值契约，不重复上下文/部署视图。 |
| [IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/) | 历史参考标准（inactive/reserved） | 仅参考其设计视点组织详细设计（7.0 给出映射）；不作为合规依据。 |
| [ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html) | 正式标准 | FR/NFR 唯一编号、可验证陈述、理由与验证方式；AC 与 §12 建立追溯。 |
| [ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/) | 正式标准 | 测试用例与结果以[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md)为唯一事实源。 |
| Python 数据模型（CPython 文档“Data Model”“Emulating numeric types”“`operator.index`”） | 语言规范 | 本文的 `Int`/`BytesLike`/`Sequence` 归一化语义以 CPython 的 `operator.index`、`bytes()`、`list()` 规则为准；不支持 `__int__`/`__trunc__` 等非 `__index__` 的数值转换途径。 |
| arc42 / C4 / ADR 实践 | 实践模型/方法 | 架构级取舍在架构说明书第 9 章以 DEC-18 记录；本文 §6.2 记录特性级取舍。 |

**裁剪说明**：本特性只涉及进程内 Python→Rust 的值边界，不涉及服务、持久化或部署。`interface` 视点聚焦值契约与归一化端口，`dependency` 视点聚焦 L6/L7 的职责收缩；不适用项在 7.0 说明。

## 1. 背景与问题

Rust 内核要把用户提供的 Python 值变成可用数据：字段值、`parse(data)` 的输入、构造器参数（长度、计数、常量、映射表、callable）。CPython 允许任意对象通过数据模型协议参与这些转换——`__index__`、`__float__`、`__buffer__`、`__iter__`/`__next__`、`__hash__`/`__eq__`、`__repr__`、`__getattr__` 等。若 Rust 在运行期对这些协议逐点适配，就必须为每个协议判断“它是否执行用户代码”，而这个判断本身是 Python 语义，清单是开放集合：每轮评审都能再找到一个入口，用户在协议方法中抛出的 `KeyboardInterrupt`/`ExplicitError` 也容易在某个入口被折叠成通用错误。

本特性要解决的问题：
- **值契约**：L6 允许直接触碰哪些 Python 对象；非精确内置对象如何进入内核。
- **归一化归属**：Python 数据模型协议由谁执行、在哪一层执行、何时执行（声明期一次 vs 运行期惰性）。
- **职责边界**：L5 只接收规范类型、L6 不执行隐式协议、L7 只保留“显式回调”与“归一化端口”两扇门与一张异常分类表。
- **错误分类**：“类型根本不支持”与“用户代码在协议中抛错”必须区分：前者是可重试的 DataMismatch，后者是 User/Control/Host。
- **兼容性**：`int` 子类、`IntEnum`、numpy 标量、生成器、bytes-like 等常见输入继续可用；变化必须可登记。

## 2. 目标与非目标

### 2.1 目标
- Rust 内核只对**精确内置类型**做 C 级转换/比较/查找；非精确对象要么在 Python 层归一化，要么作为 opaque 只持有/传递。
- 所有 Python 数据模型协议（`__index__`、buffer、`__iter__` 等）只在 Python 代码中执行（`neoconstruct._normalize`），由 CPython 自己的解释器语义完成；Rust 不探测、不触发、不判断协议是否执行用户代码。
- 声明期参数在 Python 构造器中一次性归一化；运行期字段值走“精确类型快路径 + L7 归一化门”的惰性路径，热路径零额外成本。
- “协议不存在/类型不符”（Mismatch）是节点自己的 DataMismatch 错误，可被 `Select`/`Peek` 重试；“协议中抛出的用户异常”按 DEC-06/09 分类为 User/Control/Host，不重试。
- 公开输入兼容性可预测：精确内置、`int` 子类、`IntEnum`、具备 `__index__` 的标量、bytes-like、可迭代序列值（定义 `__iter__` 且非 `str`/`bytes`/`bytearray`/`memoryview`/`dict`）继续可用；有意变更进入 parity 登记。

### 2.2 非目标
- 不在 Rust 中重新实现或探测任何 Python 协议；不以 `hasattr`/协议名字符串判断对象能力。
- 不逐构造器定义参数形态（由 API 参考与描述符设计负责）；本文只定义公共词汇与归属规则。
- 不改变 `Adapter`/`__post_init__` 等显式回调的调用语义（DEC-06）。
- 不承诺元类级动态属性（元类 `__getattr__`）对协议探测的影响（见 §9）。
- **dataclass 字段注解不参与运行期校验、转换或编译期检查**（`InitVar` 的声明协议拒绝除外）：注解只供静态类型检查与 `@dataclass` 字段识别，运行期一律按本章值契约归一化；`x: int` 不意味着只接受精确 `int`。按注解的静态一致性检查/警告是未来可选项，当前未实现，不作为现状或承诺。

## 3. 范围与术语

### 3.1 范围
- 包含：公共输入类型词汇（§7.1）；声明期参数与运行期值的归一化归属（§7.2）；L5a/L5b/L6/L7 的值契约与禁止事项（§7.3）；归一化端口与异常分类（§8）；兼容性影响（§9）。
- 不包含：具体构造器参数列表、表达式作用域（[表达式设计](expressions.md)）、所有权/GC（[所有权设计](ownership-and-ffi.md) §7.1）。

### 3.2 术语

| 术语 | 定义 |
|------|------|
| 精确内置对象 | `type(v)` 恰为 `int`/`float`/`bool`/`bytes`/`bytearray`/`str`/`NoneType`/`list`/`tuple`/`dict`（及计划自建对象）；子类实例**不是**精确内置。 |
| 规范值 | 精确内置对象或 opaque 对象；Rust L5b/L6 只接收这两种形态。 |
| 归一化 | 把非精确对象转换为规范值的 Python 过程（`int()`/`bytes()`/`list()` 等），在 L7 的 Python 侧 helper `neoconstruct._normalize` 中执行。 |
| 归一化门 | L7 的 `normalize` 端口：L6 对非精确对象唯一允许的操作，内部只调用包内 Python 归一化函数。 |
| 显式回调 | 用户或包有意提供的 callable；调用它就是目的（Adapter `_decode/_encode`、`__post_init__`、hashfunc、factory、Probe print、Hex 显示类、用户实例属性读取）。 |
| 隐式协议 | Rust 为了“把值变成可用数据”而触发的数据模型调用（`__index__`/`__float__`/`__buffer__`/`__iter__`/`__next__`/`__hash__`/`__eq__`/`__bool__`/`__contains__`/`__getitem__`/`__repr__`/`__getattribute__`）。**不在 Rust 触发**。 |
| Opaque 对象 | Rust 只持有/传递、不解释的 owned `Py<PyAny>`（subcon、callable、用户 Enum 类、表达式字符串、回调收到的 obj/context）。 |
| Mismatch | “协议不存在/类型不符”的判定结果（如 `str` 传给整数字段、无 `__index__`）；它不是异常，是节点的 DataMismatch 错误。 |

## 4. 需求

### 4.1 功能需求

| 编号 | 系统必须/应当满足的要求 | 理由/来源 | 优先级 | 验证方式 |
|------|--------------------------|-----------|--------|----------|
| FR-IFC-01 | Rust 内核（L5b/L6）必须只对精确内置对象执行 C 级转换、比较、查找与迭代；对非精确对象，L6 必须只做两件事之一：交 L7 归一化门，或作为 opaque 持有/传递。L5b/L6 禁止对任何非精确对象调用 `extract`/`repr`/`iter`/`next`/`contains`/`get_item`/`RichCompare`/buffer/`getattr`。 | 协议适配进 Rust 使入口清单开放、用户代码语义无法在 Rust 判定 | 高 | 静态门禁（禁止的 API/协议名字符串只允许出现在 L7 固定文件）；对抗性对象测试 |
| FR-IFC-02 | 系统**必须不**在 Rust 中探测或执行隐式协议：禁止 `hasattr` 式协议探测、协议名字符串查找、`__index__` 之外的数值转换途径（`__int__`/`__trunc__`）。所有协议语义只在 Python 归一化模块中由 CPython 执行。 | “是否执行用户代码”是 Python 语义，Rust 判定必然出错 | 高 | 静态门禁；`__index__`/`__float__`/`__buffer__` 抛 KBI/Explicit/ValueError 的参数化测试 |
| FR-IFC-03 | 归一化模块（`neoconstruct._normalize`）必须是 L7 的 Python 侧 helper（包内叶子模块，无依赖），提供按 §7.1 词汇定义的归一化函数（含 `Bool`）与 `safe_repr`；每个函数必须按“精确类型快路径 → 在类型对象上查协议是否定义（不触发实例代码）→ 调用 CPython 转换”的顺序实现；协议不存在必须返回 Mismatch，协议内异常必须原样传播。 | Mismatch 与 User 的区分依赖“先查类型、后调用”；元类 `__getattr__` 不在支持范围 | 高 | 5 类异常 × 2 类输入的参数化测试；`IntSub` 覆写 `__float__` 的探针 |
| FR-IFC-04 | 声明期参数（构造器的 int/bytes/集合/callable 参数）必须在 Python 构造器（L3 门面）中一次性归一化：int 型参数经 `operator.index`、bytes 型参数经 `bytes()`、映射/集合复制为精确 `dict`/`frozenset`、callable 参数经 `callable()` 校验；失败在构造器中以带参数名/期望契约/实际类型/建议的 Python 异常抛出。Rust 载体只保存规范值。 | 一次性、零运行期成本；编译器不再接触用户对象 | 高 | `Bytes(EvilIndex())` 的 `__index__` 不在编译期被调用的测试；构造器错误消息测试 |
| FR-IFC-05 | `StructMixin.parse(data)` 入口（L1）必须把 bytes-like 输入归一化为精确 `bytes`（精确 `bytes` 直接使用；`bytearray`/`memoryview`/其它定义 `__bytes__`/`__buffer__` 的对象经 `bytes(data)`，不接受 bytes-like 的类型在 L1 抛出）；`build` 入口**不得**对全部字段做 Python 层预扫描；运行期字段值的归一化必须由 L6 的精确类型判断触发并经 L7 归一化门完成（惰性，只对非精确类型付一次 Python 调用）。 | Python 入口预扫描对多字段 Struct 有可测回退；Rust 精确类型判断是一次指针比较 | 高 | 入口归一化测试；性能对照（精确值路径零额外成本） |
| FR-IFC-06 | L7 必须只保留两扇门与一张表：① `call_user`（显式回调，DEC-06）；② `normalize`（归一化门，只调用包内 Python 归一化函数）；③ `ErrorCategory` 分类表与 Host/Control 直通（DEC-09）。L7 自身**必须不**实现任何 Python 协议，不得新增“值提取/迭代/成员/真值/相等/表示”类调用点。 | 两扇门都可枚举；三扇以上的门会重新变成开放清单 | 高 | `CallSite` 集合与参数化测试行集合相等的门禁；评审清单 |
| FR-IFC-07 | 隐式协议执行产生的异常必须按 DEC-06/09 分类：归一化器抛出的非 `Exception` 的 `BaseException` → Host 直通；`ExplicitError`/`CancelParsing` 及其子类 → Control；其他 `Exception` → User（带 `call_site="value_normalize"`、path、`__cause__`）。Mismatch 必须作为节点自己的 DataMismatch 错误（可被 `Select`/`Peek` 重试），不得包装为异常。 | `Select(Int8ub, CString)` 等 build 候选拆分依赖“值不是 int”是可重试的 | 高 | 分类参数化测试；Select build 按类型拆分回归 |
| FR-IFC-08 | 节点对内置/计划对象的 pyo3 调用失败必须视为内部不变量破坏（Program 类）；**必须不**存在 `PyErr` → `ConstructError` 的隐式转换，也**必须不**以丢弃 `PyErr` 的方式映射错误；需要用户代码语义的失败必须显式经 ① 或 ②。 | `?` 隐式折叠把程序错误/用户异常变成通用错误 | 高 | 静态门禁（禁用隐式 `From<PyErr>` 与丢异常的 `map_err`）；错误类别测试 |
| FR-IFC-09 | 显式回调中的用户实例属性读取（`AttributeRead`）必须保留并经 `call_user`：它是唯一允许对 opaque 用户实例做 `getattr` 的站点（property/`__getattribute__` 生效，与上游一致）；其余对非精确对象的属性读取禁止。 | 直接 build 时字段值来自实例属性；只读 `__dict__` 会忽略 property | 中 | property 字段 build 测试；属性读取抛 KBI/Explicit 的分类测试 |
| FR-IFC-10 | 诊断信息中的 `repr` 必须经归一化器的 `safe_repr` 获得；`repr` 抛出的异常统一按 User 类错误处理（不降级为类型名、不吞）；Rust **必须不**直接对非精确对象调用 `repr()`。 | 诊断不应成为第二个执行用户代码的入口 | 中 | 恶意 `__repr__` 测试；诊断格式测试 |
| FR-IFC-11 | 公共输入类型词汇（§7.1）必须是 API 参考与描述符设计描述参数形态的唯一术语来源；API 参考可以逐构造器引用这些词汇，但**必须不**定义与之冲突的归一化规则。 | 单一事实源（COR-11） | 中 | 术语对照；文档评审 |

### 4.2 非功能需求

| 编号 | 质量属性 | 要求（可度量） | 验证方式 |
|------|----------|----------------|----------|
| NFR-IFC-01 | 性能 | 精确内置值路径不引入额外 Python 调用或属性访问；归一化只在非精确类型路径付一次 Python 调用；声明期归一化成本一次性。 | 基准对照（固定环境）：精确值 Struct parse/build 无可测回退 |
| NFR-IFC-02 | 安全/可靠性 | 用户对象在协议方法中抛出的任何 `BaseException` 原样传播；无 panic、无丢弃的 `PyErr`、无悬空访问。 | 参数化异常穿透测试（KBI/SystemExit/Explicit/Cancel/ValueError） |
| NFR-IFC-03 | 可审计性 | L7 之外不得出现协议执行 API；`CallSite` 与参数化测试行集合相等；静态门禁失败即阻断。 | 静态门禁脚本 + CI；评审清单 |
| NFR-IFC-04 | 兼容性 | 精确内置、`int` 子类、`IntEnum`、具备 `__index__` 的标量（如 numpy 整数）、bytes-like、可迭代序列值（定义 `__iter__` 且排除 `str`/`bytes`/`bytearray`/`memoryview`/`dict`）作为 build 值继续可用；§9 列出的有意变更进入 parity 登记。 | 兼容性测试；[验收标准](../acceptance-criteria.md)；parity 分歧登记 |

## 5. 验收标准

| 编号 | Given / When / Then | 关联需求 |
|------|----------------------|----------|
| AC-IFC-01 | Given `int` 子类覆写 `__float__`（抛 `KeyboardInterrupt`/`ExplicitError`/`ValueError`）、一次性 `__index__` 对象、`__buffer__` 抛 `KeyboardInterrupt` 的对象作为字段值，When parse/build，Then 不在 Rust 执行协议；Host 原样传播、Control 保真、User 带 `call_site="value_normalize"`/path/`__cause__`；无 Generic 折叠。 | FR-IFC-01/02/07 |
| AC-IFC-02 | Given `Select(Int8ub, CString)` 与一个非 int/非 str 的值，When build，Then 候选按 Mismatch（DataMismatch）拆分并选择正确候选；全部不匹配时抛只含 base message/path/类别的 `SelectError`（无候选链）。 | FR-IFC-07 |
| AC-IFC-03 | Given `Bytes(EvilIndex())`（`__index__` 抛 `KeyboardInterrupt`）与 `Bytes(object())`，When 调用构造器，Then 前者 KBI 原样穿出构造器、编译器不接触该对象；后者在构造器抛出带参数名/期望契约/实际类型/建议的异常；Rust 载体只保存规范值。 | FR-IFC-04 |
| AC-IFC-04 | Given 精确 `int`/`bytes`/`list` 字段值与 numpy 标量/`IntEnum`/生成器/`memoryview` 字段值，When parse/build，Then 精确值路径无额外 Python 调用；非精确值经归一化得到相同结果；`parse(data)` 对 `bytearray`/`memoryview`/bytes-like 输入归一化为精确 `bytes`。 | FR-IFC-05、NFR-IFC-01/04 |
| AC-IFC-05 | Given `CallSite` 枚举全集与异常穿透参数化测试的站点集合，When 运行门禁，Then 两集合相等；`src` 中不存在协议名字符串探测、隐式 `From<PyErr>` 与丢异常的 `map_err`；禁用的协议 API 只出现在 L7 固定文件清单。 | FR-IFC-06/08、NFR-IFC-03 |
| AC-IFC-06 | Given 带 property 字段与 `__getattribute__` 副作用的用户实例，When build，Then 属性读取经 `call_user`（property 生效）；属性读取抛 KBI/Explicit 时类别为 Host/Control；带恶意 `__repr__` 的对象出现在诊断中时不执行 Rust 侧 `repr()`。 | FR-IFC-09/10 |
| AC-IFC-07 | Given 映射/集合型构造器参数为 `dict` 子类或自定义可迭代对象，When 构造，Then 复制为精确 `dict`/`frozenset`（值经 `Int` 归一化），后续查找不调用用户的 `__missing__`/`__getitem__`/`__hash__`。 | FR-IFC-04 |

## 6. 总体设计

### 6.1 方案概述

**最小规则**：精确内置直接用；非精确要么在 Python 归一化，要么 opaque 只传递；Rust 不跑 Python 协议。

| 层 | 输入 | 输出 | 拥有/允许 | 禁止 |
|----|------|------|-----------|------|
| L1 用户 API 门面 | `parse(data)` / `build(obj)` | bytes / 实例 | `data` 归一化为精确 `bytes`（经 L7 helper `_normalize.to_bytes`）；build 异常原样交给用户 | 解释字段值；吞任何异常（含 BaseException） |
| L3 描述符/构造器（Python 门面 + Rust 载体） | 构造器参数 | `ConstructorSpec`、只含规范数据的载体 | 声明期归一化（`operator.index`/`bytes()`/复制为精确容器/`callable()`）；失败在构造器抛出 | 在 Rust 载体构造/属性读取中 `extract` 用户对象 |
| L5a 引擎入口/句柄 | 规范编译数据；运行期 bytes、实例 | 计划；实例/bytes | 建立 Context/Stream；顶层 CancelParsing→None | 直接读属性/dict；调用用户回调 |
| L5b Schema 编译 | L3 规范数据 | Node 树、字段计划、摘要 | 只用精确类型读载体；非精确 = 内部不变量破坏 → `CompilationError`（Program） | 对参数对象 `extract::<…>()` |
| L6 执行/运行时 | 计划 + 规范值 | 结果 | 对精确内置对象做 C 级转换/比较/查找；对非精确对象只交 L7 归一化门或 opaque 传递 | 协议 API 作用于非精确对象；`From<PyErr>` 隐式折叠 |
| L7 宿主互操作（出站端口；含 Python 侧 helper `_normalize`） | callable+参数；或（归一化种类, 非精确值, path） | 返回值 / `ConstructError` / 规范值或 Mismatch | 两扇门（`call_user`、`normalize`）+ 一张分类表；`normalize` 只调用同属 L7 的 Python helper `neoconstruct._normalize` | 探测/执行协议；按消息分类；决定编译/执行语义 |

L7 的归一化门只是“调用一个包内 Python 函数”，因此 L7 自身不实现任何 Python 协议；所有协议语义都在 `_normalize` 中由 CPython 执行，异常以最自然的方式传播（Python 调 Python，traceback 完整）。

### 6.2 备选方案与取舍

| 方案 | 思路 | 优点 | 代价/风险 | 结论 |
|------|------|------|-----------|------|
| A Rust 逐点适配协议并判断“是否执行用户代码” | 每个 `extract`/`iter`/`contains` 入口接 `call_user` 并判定协议 | 不改 Python 侧 | 清单开放；“是否用户代码”是 Python 语义，Rust 判定必错；每轮评审新增入口 | 不采用 |
| B 只接受精确内置，其余 `TypeError` | 值契约最窄 | 实现最简单 | 破坏 numpy/`IntEnum`/bytes-like/生成器等常见输入，与上游差异大 | 不采用 |
| C 精确类型门 + Python 归一化（选定） | L6 精确快路径；非精确经 L7 归一化门；声明期在构造器归一化 | 协议语义归 Python；门可枚举；热路径零成本；兼容常见输入 | 需要归一化模块与构造器改造；公开构造器形态变化（§9） | **采用（设计基线）** |
| D 编译期经 `call_user` 归一化声明期参数 | 编译器用回调门包装 `extract` | 不改构造器 | 编译器仍接触用户对象；错误时机/类别不变 | 不采用 |
| E `repr` 只用类型名或失败时降级 | 诊断零用户代码/不报错 | 少一个门内函数 | 用户 `__repr__` 的异常被吞、信息略差 | 不采用：`safe_repr` 失败统一为 User，不降级（DEC-18） |

### 6.3 组件与数据流

```text
用户值 ──► L1 parse(data)：to_bytes（bytes-like）  ──► 精确 bytes
构造器参数 ──► L3 Python 门面：_normalize.*        ──► 规范值 ──► Rust 载体 ──► L5b 只读精确类型
字段值 ──► L6：type(obj) 精确？ ──是──► C 级转换/比较/查找
                         └──否──► L7 normalize(kind, obj, path) ──► _normalize.to_int/to_bytes/to_sequence…
                                        ├─ Mismatch 哨兵 ──► 节点 DataMismatch（可重试）
                                        └─ 异常 ──► 分类表：Host 直通 / Control 保真 / User 包装（cause）
显式回调 ──► L7 call_user(site, path, callable, args)（DEC-06/09）
```

## 7. 详细设计

### 7.0 设计视点映射（IEEE 1016 历史参考）

| 视点 | 适用性 | 本文落点 |
|------|--------|----------|
| context | 适用 | 第 1、3 章；L1/L3/L5/L6/L7 边界 |
| composition | 适用 | 6.1、6.3：层职责表、归一化门与两扇门 |
| logical | 适用 | 7.1 类型词汇、7.2 归一化归属、7.5 不变量 |
| dependency | 适用 | 7.3 值契约与 L6→L7 单向依赖；禁止 L7 反向依赖 |
| information | 适用 | 7.1 规范值/opaque/Mismatch；7.2 一次性 vs 惰性 |
| interface | 适用 | 7.4 归一化端口签名；第 8 章错误 |
| structure | 适用 | 7.3 层卡禁止事项 |
| interaction | 适用 | 6.3 数据流；7.2 流程 |
| state dynamics | 适用 | 声明期一次归一化 vs 运行期惰性归一化 |
| algorithm | 适用 | 7.1 归一化顺序（快路径→查类型→调用） |
| resource | 适用 | 第 10 章 归一化调用成本与拷贝 |

### 7.1 公共输入类型词汇

| 术语 | 定义（可执行） | 非精确类型时 |
|------|----------------|--------------|
| `ExactInt` | `type(v) is int`（`bool` 不算） | 见 `Int` |
| `Int` | `ExactInt`，或经 `operator.index(v)` 得到的 `ExactInt`（`__index__` 在 Python 内执行；类型未定义 `__index__` → Mismatch；`__index__` 抛异常 → 原样传播） | 归一化 |
| `Float` | `type(v) is float`，或精确 `int`（超出 float 可表示范围 → Mismatch），或类型定义 `__float__`（先）或 `__index__`（后）的对象经 `float(v)`（顺序同内置 `float()`；协议内异常原样传播）；皆无 → Mismatch | 归一化 |
| `BytesLike` | `type(v) in (bytes, bytearray, memoryview)`，或类型定义 `__bytes__`/`__buffer__`（或旧式 C buffer）的对象经 `bytes(v)`；皆无 → Mismatch | 归一化（一次拷贝） |
| `Sequence` | 精确 `list`/`tuple` 原样；`list`/`tuple` 子类与其它类型定义 `__iter__` 的对象（生成器/set/自定义可迭代）经 `list(v)` 一次物化；`str`/`bytes`/`bytearray`/`memoryview`/`dict` 及其子类明确排除（→ Mismatch）；无 `__iter__` → Mismatch | 归一化 |
| `Mapping` | 精确 `dict`（原样）；`dict` 子类或定义 `keys` + `__getitem__` 的映射对象经 `dict(v)` 复制为精确 `dict`（查找不再调用用户的 `__missing__`/`__getitem__`）；声明期映射表的值经 `Int`；其它类型 → Mismatch | 复制为精确 `dict` |
| `Bool` | `type(v) is bool`；其它类型经 `bool(v)`（`__bool__`/`__len__` 在 Python 内执行，异常原样传播）；诊断/flag 值归一化使用 | 归一化 |
| `Callable` | `callable(v)` 为真 | opaque；除显式调用外不做任何操作 |
| `Expression` | 字段引用/表达式 AST，或构造器 spec 声明的表达式型参数 | opaque → L4（见表达式设计） |
| Opaque | 其它一切 | 只持有/传递（incref/传参/原样返回）；不 extract、不 repr、不迭代、不比较 |
| Mismatch | “协议不存在/类型不符”的判定结果 | 不是异常；节点自己的 DataMismatch 错误 |

Mismatch 与 User 的区分方法：在**类型对象**上查协议是否定义（沿 MRO 查 `type(v).__index__`，不触发实例代码），而不是先调用再看报错。元类级 `__getattr__` 对协议探测的影响不在支持范围（§9）。

### 7.2 声明期参数与运行期值的归一化归属

| | 声明期（构造器）参数 | 运行期 build 值 / parse 输入 |
|---|---|---|
| 归一化层 | L3 Python 构造器：一次性、零运行期成本 | L1 入口（`parse(data)`）；L6→L7 归一化门（字段值：惰性、只对非精确类型触发） |
| Rust 看到什么 | 只会是精确内置或 opaque；非精确 = `CompilationError`（Program），不执行用户代码 | 精确内置直接用；否则先经归一化门 |
| 异常 | 构造器中 Python 异常原样抛出（含 `KeyboardInterrupt`）；`compile_schema` 不捕获用户协议异常 | 归一化器抛出 → L7 分类（Host/Control/User，`call_site="value_normalize"`）；Mismatch → 节点 DataMismatch |

`build` 入口不做全字段 Python 预扫描：精确类型判断在 Rust 是一次指针比较，归一化只在非精确路径付一次 Python 调用。

### 7.3 L5/L6/L7 值契约

- **L5a/L5b**：只接收规范值；参数载体非精确类型是内部不变量破坏（Program），不是用户错误。
- **L6**：对精确内置对象做 C 级转换/比较/查找/迭代；对非精确对象只允许“交归一化门”或“opaque 传递”；禁止 `extract`/`repr`/`iter`/`next`/`contains`/`get_item`/`RichCompare`/buffer/`getattr`；禁止 `From<PyErr>` 隐式折叠与丢异常的 `map_err`。
- **L7**：两扇门 + 一张表（`call_user`、`normalize`、`ErrorCategory`）；`AttributeRead` 是唯一允许对 opaque 用户实例做 `getattr` 的站点（经 `call_user`）；`safe_repr` 是唯一允许获得用户对象表示的途径（经归一化门）。L7 自身不实现任何 Python 协议。

### 7.4 接口签名

```rust
// L7 归一化门（示意）：只调用包内 Python 函数，不实现协议
enum NormalizeKind { Int, Float, Bool, BytesLike, Sequence, Mapping, EnumValue, Repr }

enum NormalizeOutcome<T> { Value(T), Mismatch }   // Mismatch → 节点 DataMismatch

fn normalize<T>(py, kind: NormalizeKind, obj: &Bound<'_, PyAny>, path: &Path)
    -> Result<NormalizeOutcome<T>, UserCallError>; // 异常分类复用 DEC-06/09 的表

// L6 值门（示意）：精确类型快路径 + 归一化门
fn exact_int(obj: &Bound<'_, PyAny>) -> Option<i64>;  // PyLong_CheckExact 后 as_long
```

```python
# neoconstruct._normalize（包内叶子模块，示意）
def to_int(v) -> int: ...          # 精确 int 快路径 → type(v).__index__ 是否定义 → operator.index(v)
def to_float(v) -> float: ...      # 精确 float/精确 int → __float__（先）→ __index__（后）
def to_bytes(v) -> bytes: ...       # bytes/bytearray/memoryview；__bytes__/__buffer__ → bytes(v)
def to_sequence(v) -> list: ...     # list/tuple 原样；str/bytes/bytearray/memoryview/dict → Mismatch；其它 __iter__ → list(v)
def to_mapping(v) -> dict: ...      # 精确 dict；dict 子类或 keys+__getitem__ → dict(v)
def to_bool(v) -> bool: ...         # 精确 bool；其它经 bool(v)（FlagsEnum 等 flag 值）
def enum_value(v, enum_cls=None) -> int: ...  # 查找键归一化为精确内置值
def safe_repr(v) -> str: ...       # repr 异常原样抛出，由 L7 分类为 User（不降级）
class Mismatch(Exception): ...     # 哨兵异常：类型不支持（Rust 侧映射为节点 DataMismatch）
```

- 归一化函数的错误消息必须含参数名（声明期）、期望契约、实际类型与建议（如“请显式 `int(x)`”）。
- `CallSite` 收敛为显式回调站点 + `ValueNormalize`；`_errors.py` 的 `call_site` 字符串表与之一致。

### 7.5 不变量

| 编号 | 不变量 | 执行点/验证 |
|------|--------|-------------|
| INV-IFC-01 | L5b/L6 只对精确内置对象执行协议 API；非精确对象只经归一化门或 opaque 传递。 | 静态门禁（文件清单 + 禁用 API）；对抗性对象测试 |
| INV-IFC-02 | Rust 中不存在协议探测（协议名字符串/`hasattr`）；协议语义只在 `_normalize` 执行。 | 静态门禁 |
| INV-IFC-03 | 不存在 `PyErr` → `ConstructError` 的隐式转换；内置/计划对象失败是 Program；用户代码失败显式经 `call_user` 或 `normalize`。 | 静态门禁；错误类别测试 |
| INV-IFC-04 | Mismatch 是 DataMismatch（可重试）；协议内异常是 User/Control/Host（不重试）；两者不以“先调用再看报错”区分。 | Select/Peek 候选拆分测试；分类参数化测试 |
| INV-IFC-05 | 声明期参数在构造器内归一化；Rust 载体只含规范值；编译器不执行用户代码。 | 构造器异常测试；编译期无协议调用测试 |
| INV-IFC-06 | `AttributeRead` 是唯一对 opaque 实例的 `getattr` 站点；`safe_repr` 是唯一获得用户对象表示的途径。 | 静态门禁；property/恶意 `__repr__` 测试 |

## 8. 错误处理与诊断

| 条件 | 检测阶段 | 错误类别/表现 | 必须包含的诊断信息 |
|------|----------|----------------|--------------------|
| 声明期参数类型不支持/协议不存在 | L3 构造器 | Python 异常（构造器原样抛出，含 KBI）；不是 `CompilationError` | 参数名、期望契约、实际类型、建议 |
| 运行期值类型不支持（Mismatch） | L7 归一化门 → L6 节点 | **DataMismatch**：节点自己的错误（如 `FormatFieldError`/`FieldLengthError`），可被 `Select`/`Peek` 重试 | 字段 path、期望契约、实际类型 |
| 归一化器内用户代码抛非 `Exception` 的 `BaseException` | 运行期 L7 | **Host**：原样直通 | traceback；不得改写 |
| 归一化器内抛 `ExplicitError`/`CancelParsing` 及子类 | 运行期 L7 | **Control**：保真 | 控制流类别 |
| 归一化器内抛普通 `Exception` | 运行期 L7 | **User**：带 `call_site="value_normalize"`/path 的构造错误，`__cause__` 保留 | call_site、path、原因链 |
| 内置/计划对象的 pyo3 调用失败 | 运行期 L6/L7 | **Program**：内部不变量破坏 | 字段、站点、内部错误信息 |
| 载体出现非精确参数 | L5b 编译 | **Program**：`CompilationError` | 字段、参数、实际类型 |

错误分类学的唯一来源仍是 DEC-09；本特性只规定输入归一化场景落入哪一类。错误文案不是逐字契约。

## 9. 兼容性、迁移与配置

- **保持**：精确 `int`/`float`/`bytes`/`str`/`list`/`tuple`/`dict`、`memoryview`、`bytearray` 作为 build 值；`int` 子类/`IntEnum`/具备 `__index__` 的标量（如 numpy 整数）；bytes-like 对象；可迭代序列值（定义 `__iter__` 且非 `str`/`bytes`/`bytearray`/`memoryview`/`dict`，排除项为 Mismatch）；错误类别（Mismatch=DataMismatch、用户协议异常=User、KBI=Host、子类=Control）；`Select` build 按类型拆分。
- **有意变更（必须进入 API/验收评审与唯一 parity 分歧登记，QA-06/AC-ARCH-08）**：
  - `call_site` 值：`value_extract`/`iterable_read`/`mapping_read`/`set_membership`/`truthiness` 并入 `value_normalize`；`AttributeRead` 保留。
  - 声明期参数错误时机：从编译期 `CompilationError` 前移到构造器（如 `Bytes(object())` → `TypeError`），错误类不同但更早、更准。
  - **公开构造器形态**：为在 Python 构造器内完成声明期归一化，`Bytes`/`BytesInteger` 等公开构造器名字变为 Python 门面函数（或 Python 子类），不再与 `*Descriptor` Rust pyclass 是同一可构造类型对象；`Bytes(2)` 的调用方式、返回描述符行为、`__all__` 导出名不变。API 参考须同步“两名字指向同一可构造类型”的表述。
  - `dict` 子类/自定义 `__hash__` 对象作为映射/枚举查找表：构造期复制为精确 `dict`/`frozenset`，查找不再调用用户的 `__missing__`/`__getitem__`。
  - `parse(data)` 正式接受 bytes-like（`bytearray`/`memoryview`/定义 `__bytes__`/`__buffer__` 的对象）并在 L1 归一化为精确 `bytes`；此前非精确 `bytes` 输入为 `TypeError`。后续须同步 API 参考与 parity 登记。
  - 元类级动态属性（元类 `__getattr__`）影响协议探测：不支持，须在[已知限制](../limitations.md)登记。
- **明确拒绝（不交给 Rust 适配）**：非精确对象上的 `__eq__` 派发（`Const` 比较要求两侧为精确内置）；带副作用的 `__iter__` 用于序列值归一化以外的地方；`__index__` 之外的数值转换途径（`__int__`/`__trunc__`，与 CPython `__index__` 规则一致）。
- **配置**：无运行时开关可关闭归一化门或允许 Rust 执行协议。

## 10. 性能与资源

- 精确类型路径零额外成本（一次指针比较）；归一化只在非精确类型路径付一次 Python 调用；序列归一化一次 `list()`，不逐元素跨 FFI。
- 声明期归一化一次性完成，零运行期成本；映射/集合复制增加构造期内存，按构造次数计。
- 性能验收以固定环境基准为准（[性能](../performance.md)）；不得以性能为由回退到 Rust 执行协议。

## 11. 安全与可靠性

- 用户对象可能在任何协议方法中抛出 `BaseException`、重入或改变状态：归一化门保证这些异常按 DEC-06/09 原样分类，不折叠、不吞、不参与候选重试。
- Rust 不探测协议，因此不存在“误判子类为内置”的问题；`int` 子类一律走归一化器。
- `safe_repr` 抛出的任何异常按 User 类错误处理，不降级为类型名、不吞（与归一化器其它函数同一分类表）。

## 12. 测试与验收

| 测试类别 | 覆盖内容 | 对应 AC |
|----------|----------|---------|
| 归一化模块 | 每个归一化函数 × 5 类异常（KBI/SystemExit/Explicit/Cancel/ValueError）× 2 类输入（支持/不支持类型） | AC-IFC-01/04 |
| 声明期归一化 | 构造器 int/bytes/集合/callable 参数；错误消息；编译期无协议调用 | AC-IFC-03/07 |
| 运行期值门 | 精确/非精确字段值；numpy/`IntEnum`/生成器/`memoryview`；Select build 拆分 | AC-IFC-01/02/04 |
| 静态门禁 | 禁用 API/协议字符串/隐式 `From<PyErr>`/丢异常 `map_err` 只允许出现在 L7 固定文件；`CallSite` 与参数化行集合相等 | AC-IFC-05 |
| 属性读取/诊断 | property 字段、`__getattribute__` 副作用、恶意 `__repr__` | AC-IFC-06 |
| 性能 | 精确值路径对照；非精确路径一次调用 | NFR-IFC-01 |

**需求→设计→验证追溯矩阵**

| 需求 | 验收标准 | 设计落点 | 验证类别/来源 |
|------|----------|----------|----------------|
| FR-IFC-01 | AC-IFC-01/05 | 6.1、7.3、7.5 | 静态门禁/对抗性对象 |
| FR-IFC-02 | AC-IFC-01/05 | 7.1、7.3 | 静态门禁/协议异常参数化 |
| FR-IFC-03 | AC-IFC-01/04 | 7.1、7.4 | 归一化模块测试 |
| FR-IFC-04 | AC-IFC-03/07 | 7.2、7.4 | 声明期归一化测试 |
| FR-IFC-05 | AC-IFC-04 | 7.2、7.4 | 入口归一化/性能对照 |
| FR-IFC-06 | AC-IFC-05 | 6.1、7.3、7.4 | `CallSite` 集合门禁 |
| FR-IFC-07 | AC-IFC-01/02 | 第 8 章 | 分类参数化/Select 回归 |
| FR-IFC-08 | AC-IFC-05 | 7.3、第 8 章 | 静态门禁/错误类别 |
| FR-IFC-09 | AC-IFC-06 | 7.3 | property/属性异常测试 |
| FR-IFC-10 | AC-IFC-06 | 7.1、7.4 | 恶意 `__repr__` 测试 |
| FR-IFC-11 | —（文档） | 7.1 | 术语对照/评审 |
| NFR-IFC-01/02/03/04 | AC-IFC 对应项 | 第 8、10、11 章 | 基准/参数化/静态门禁/兼容登记 |

## 13. 风险与未决问题

| 编号 | 风险/未决问题 | 影响 | 处置/需谁决策 | 触发条件 |
|------|----------------|------|----------------|----------|
| R-IFC-01 | 公开构造器变为 Python 门面函数/子类，`Bytes is BytesDescriptor` 类关系变化 | 兼容性/文档 | §9 登记；API 参考同步；parity 分歧登记 | 构造器改造 |
| R-IFC-02 | 声明期错误从 `CompilationError` 前移为构造器异常 | 兼容性 | §9 登记；错误消息含建议 | 构造器改造 |
| R-IFC-03 | 归一化对非精确类型引入一次 Python 调用与拷贝 | 性能 | 精确路径零成本；基准对照；不得回退 | 性能门禁 |
| R-IFC-04 | 元类 `__getattr__` 使协议探测在类型对象上得到错误答案 | 正确性（边缘） | 不支持并在限制文档登记 | 用户使用元类动态属性 |
| R-IFC-05 | 新节点/新 L7 调用点重新引入协议执行 | 边界回退 | 静态门禁 + `CallSite` 集合门禁 + 评审清单 | 新增节点/回调点 |

## 14. 参考与修订记录

### 14.1 参考文档
- 架构与相邻特性：[架构说明书](../architecture.md)（DEC-02/06/09/18、L5/L6/L7 层卡）、[所有权、GC 与 FFI 边界设计](ownership-and-ffi.md)、[描述符与可扩展性设计](descriptors-and-extensibility.md)、[表达式设计](expressions.md)。
- 公开契约/验证：[API 参考](../api/README.md)、[已知限制](../limitations.md)、[测试策略](../testing.md)、[验收标准](../acceptance-criteria.md)。
- 参考标准/模型：[ISO/IEC/IEEE 42010:2022](https://www.iso.org/standard/74393.html)、[IEEE 1016-2009](https://standards.ieee.org/ieee/1016/4502/)、[ISO/IEC/IEEE 29148:2018](https://www.iso.org/standard/72089.html)、[ISO/IEC/IEEE 29119-3:2021](https://standards.ieee.org/ieee/29119-3/7499/)；CPython 数据模型文档。

### 14.2 修订记录

| 版本 | 变更说明 | 作者/评审 |
|------|----------|-----------|
| 1.0 | 初版：公共类型词汇、归一化归属、L5/L6/L7 值契约、输入错误分类、兼容性与追溯 | 架构维护者 |

## 附录 A（非规范）：实现证据（已迁出）

本特性的实现现状、差距与证据只在[架构与设计实现证据](../architecture-evidence.md)（非规范）；本文不承载 as-built 证据，**不得从证据反推设计**。
