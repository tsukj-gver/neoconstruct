# neoconstruct 目标架构

> 本文是**目标架构说明书**：描述系统应当长成什么样、为什么这样分层、边界与不变量是什么，以及如何从当前实现演进过去。它不是对现有目录的逐文件转述；目标与现状的差距集中在「当前实现与目标的差距」。
>
> 配套设计：[表达式子系统](design/expressions.md)、[所有权、GC 与 FFI 边界](design/ownership-and-ffi.md)、[描述符模型与可扩展性](design/descriptors-and-extensibility.md)。

## 1. 目标与非目标

### 1.1 目标

1. **单一事实源的结构定义**：用户用 `@dataclass` + `field(subcon)` 声明一次，`parse` 与 `build` 共享同一份编译产物；字段顺序、模式、默认值和值来源只在这个产物里决定一次。
2. **编译一次，执行多次**：schema 编译是冷路径；`parse`/`build` 是对不可变执行计划（execution plan）的遍历。执行期间不修改计划，也不从 Python 重新读取结构元数据。
3. **Python 负责意图，Rust 负责执行**：Python 层构造描述符、表达式 AST 和用户回调；Rust 层校验、降级（lower）并执行二进制语义。内置构造器的热路径不把中间 dict/AST 作为跨层结果返回。
4. **性能是设计约束，不是宣传口号**：公共 `parse`/`build` 入口只调用扩展一次；内置路径尽量只做字节游标、owned 值和栈式表达式求值。实测口径与数据见[性能](performance.md)。
5. **安全是类型与所有权问题**：不让借用检查器之外的裸指针接管 Python 对象生命周期；GC 能看见 Rust 持有的环，或从结构上不制造环；用户异常的语义跨 FFI 不丢失；用户输入不触发 panic。
6. **可扩展性可检查**：新增构造器、表达式操作、节点或错误类别有唯一接入点和清单；漏接应当导致编译失败或一致性测试失败，而不是运行时静默跳过。
7. **可诊断**：错误携带稳定类别、字段路径、表达式站点（site）与来源；Rust 内部错误到 Python 异常的转换是集中映射。

### 1.2 非目标

- **不追求与 Python `construct` 的内部结构一致**：对齐的是公开行为与线格式（由 API 参考与 parity 测试约束），不是实现方式。
- **不把用户 Python 回调搬进 Rust**：`Adapter` 的 `_decode`/`_encode`、`__post_init__`、自定义 `hashfunc` 等本来就是 Python 代码；它们经有限边界被调用，并接受额外的一次跨层调用代价。
- **不承诺“零 FFI”或“一次 FFI”**：用户回调和部分值转换仍会调用 Python/CPython API；准确描述见[功能覆盖](features.md)的实现说明及[性能](performance.md)。
- **不支持运行时改写或热重载 schema**：结构变化等价于重新编译（定义新类或重新触发编译）；运行中的计划不可变。
- **本期不开放第三方自定义描述符 ABI**：协议先服务仓库内构造器；未来是否开放、如何版本化是 API 决策，不在本文承诺。
- **不在此处重复 API 签名、功能清单、限制与测试细节**：分别见[API 参考](api/README.md)、[功能覆盖](features.md)、[已知限制](limitations.md)、[测试](testing.md)。

## 2. 质量属性与架构策略

| 属性 | 目标 | 架构手段 | 验证方式 |
|------|------|----------|----------|
| 性能 | 内置路径吞吐稳定，不因结构元数据维护而退化 | 不可变计划；编译期消解字段索引/站点；内联表达式槽位 + 溢出区；不做运行期描述符识别 | [基准套件](../bench/README.md)与[性能说明](performance.md)；关键改动附 A/B 结果 |
| 内存与所有权安全 | 不存在跨调用借用的 Python 指针；槽位写入与清理对称 | 长期保存一律 owned `Py<T>`；借用的 `Bound<'py, T>` 只活在调用栈；需要临时绑定时用不逃逸的 `EvalView` | Rust 单测覆盖丢弃、重置、GC 与压力场景；`unsafe` 逐处 SAFETY 注释 |
| GC 健康 | 删除用户类后，类和 schema 能被回收 | 计划不持有用户类强引用；类 → 句柄强、句柄 → 类弱；解析器缓存弱引用；否则 pyclass 实现 `__traverse__`/`__clear__` | `weakref` + `gc.collect()` 生命周期测试 |
| 可扩展性 | 新增构造器主要写“这一个构造器”，不维护全局镜像清单 | 单一 `ConstructorSpec` 注册表；声明式 `ExprSite`/子槽位；按族拆分的编译器；节点在构造时产出元数据 | 注册表双向覆盖测试；穷尽 `match`；新增项检查清单 |
| 可维护性 | 语义决定不靠多份手写清单保持一致 | 每个事实只定义一次；其余方从元数据派生或生成；禁止用消息子串/简单类名作语义判断 | 编译期穷尽检查 + 一致性测试 + 代码评审清单 |
| 可诊断性 | 定位到字段、表达式消费者和原始异常 | 错误含 structured path 与 site；所有用户回调经统一的错误分类边界；保留异常链 | 错误路径测试；异常类别与 path 断言 |
| 兼容性 | 公开 Python API 与线格式稳定 | 内部重构不改变用户可见语义；以 parity、系统测试和 API 参考为契约 | parity/system/acceptance 套件（见[测试](testing.md)、[验收标准](acceptance-criteria.md)） |

## 3. 系统上下文

```text
                  用户 / 集成代码 / agent
                            │
             @dataclass + field(...) / 构造器 / 表达式
                            ▼
        ┌──────────────────────────────────────────┐
        │ Python 用户面与 DSL 前端                  │
        │ StructMixin、field 声明、表达式 AST、      │
        │ 构造器门面、公共异常、用户回调             │
        └────────────────┬─────────────────────────┘
                         │ SchemaSpec（描述符、字段、表达式 AST）
                         ▼
        ┌──────────────────────────────────────────┐
        │ Schema 编译（Rust）                       │
        │ 校验 → 表达式/构造器降级 → ExecutionPlan  │
        └────────────────┬─────────────────────────┘
                         │ 绑定到类的句柄（CompiledSchema）
                         ▼
     bytes ──► ParseStream ─┐        ┌─► 用户对象（dataclass 实例等）
                            ├─► 执行计划 ─►
 用户对象 ──► BuildStream ──┘        └─► bytes
                            │
                            ├─► Context / ExprEnv / EvalView（每次调用）
                            ├─► Path / ConstructError
                            └─► 用户回调边界 ──► Python（Adapter、__post_init__ 等）

外部依赖：CPython 3.10–3.13（PyO3，非 abi3）；Python construct 2.10.70 仅作 parity/基准参考；maturin 负责构建扩展。
```

系统边界很清楚：**用户只描述结构**；**Python 前端只表达意图**；**编译器把意图变成计划**；**运行时只执行计划**；**边界层负责 Python 互操作与错误映射**。用户回调是唯一从 Rust 执行内重新进入 Python 的正常路径，必须可枚举、可审计。

## 4. 组件与责任边界

### 4.1 职责划分

| 组件 | 目标职责 | 明确不负责 |
|------|----------|------------|
| Python 用户 API / DSL 前端（`python/neoconstruct/`） | `StructMixin` 生命周期挂接；`field`/`rfield`/`wfield` 声明；用运算符重载构建表达式 **AST**；构造器门面；公共异常类；`AlignedStruct`/`Timestamp` 等宏展开；用户 `Adapter`、`__post_init__` 的实现入口 | 不做 parse/build 语义；不凭 `getattr` 猜测描述符结构；不维护自己的字段索引/作用域副本；合法性最终由编译器裁决 |
| 描述符模型与注册表（目标：单一协议 + 元数据） | 为每个构造器声明稳定 `ConstructorId`、参数、表达式站点（`ExprSite`）、子描述符槽位、值策略与编译入口；表达式收集器与编译器读同一份元数据 | 不执行 parse/build；不持有操作期状态；不依赖描述符的 Python 简单类名 |
| Schema 编译器（目标：按族拆分的 `compile` 模块） | 校验字段/参数/表达式；把描述符降级为节点树；计算 `PlanSummary`（是否使用表达式、静态大小、字段元数据等）；把错误定位到字段与站点 | 不解析字节；不调用用户回调；不修改已生成的计划 |
| 执行计划与节点（`nodes/`） | 不可变的 `parse`/`build`/`sizeof` 树；通过 `Construct` 风格接口分派到原子/复合节点；只读写 Stream、Context、Path | 不识别 Python 描述符类名；不持有用户类所有权；不做 schema 热修改；不实现属性默认值推导之外的 Python 数据模型策略 |
| 表达式运行时（`expr`，目标含 `ExprEnv`/`ExprSite`） | 栈式 `ExprProgram` 的执行；按编译期槽位读取 owned 值或瞬时视图；类型化整数/对象访问；溢出等语义错误 | 不解析 Python AST；不按字段名在运行期查表（目标）；不把 Python dict 当权威值存储 |
| Context / 作用域帧（`context`） | 每次操作的值存储、表达式槽位、父环境链、数组迭代的 Index/Element 虚拟槽位；清理与重置 | 不保存 schema；不跨操作复用未清空的状态；不拥有用户类 |
| Stream（`stream`） | 字节/位游标；parse 借用输入切片，build 拥有输出缓冲；seek/对齐/字节序辅助 | 不持有 Python 对象；不解释字段语义 |
| Path 与错误（`path`、`error`） | 累积字段/索引路径；结构化 `ConstructError`；到 Python 异常的唯一映射 | 不决定“哪些用户异常被吞/被转成 None”（那是入口策略）；不拼接不可恢复的半成品错误 |
| Python/Rust 边界（FFI 入口与 `call_user`） | 扩展入口（编译、parse、build）；类/实例创建；所有用户回调的统一调用与 `PyErr` 分类；扩展导入契约 | 不承载构造器语义；不允许各节点私自 `map_err` 成别的错误类别后丢失语义 |

### 4.2 边界规则

- **描述符识别归注册表**：编译器按 `ConstructorId` 找构造器；不按 `type(desc).__name__` 的字符串、也不按“有没有某个属性”决定语义。属性读取只发生在该构造器的 builder 内，并受 spec 的参数声明约束。
- **字段值来源归元数据**：一个字段 build 时“必须取实例值 / 可由常量补 / 计算得出 / 透传给控制节点”，由构造器 spec 的 `ValuePolicy` 在编译期决定；不应由一个带通配分支的 `classify` 再猜一次。
- **表达式作用域归编译器**：名称解析、前向引用、WO 字段、外层环境可见性在编译期确定；运行时只按稳定槽位索引读写。
- **用户错误的分类归边界**：节点只返回 `ConstructError`；用户 Python 回调的 `PyErr` 只在 `call_user` 中分类一次。`ExplicitError`/`CancelParsing` 不能被局部 `map_err` 降级成普通包装错误。
- **类生命周期归句柄/解析器**：执行计划不拥有用户类；类到编译句柄的强引用、句柄到类的弱引用（或调用入口传入类），由所有权设计统一处理。
- **GC 归 pyclass 契约**：任何 Rust 对象若强引用可回指它的 Python 对象，就必须参与 GC 或改掉强边；不能依赖“通常不会形成环”。

### 4.3 现有代码落点（用于对照，不是目标结构本身）

| 责任 | 当前主要落点 | 说明 |
|------|--------------|------|
| Python DSL / 描述符门面 | `python/neoconstruct/_mixin.py`、`_descriptors.py`、`_conditional.py`、`_adapters.py`、`_macros.py` | 描述符定义目前按历史原因分散；目标布局见[描述符设计](design/descriptors-and-extensibility.md) |
| Rust 描述符 pyclass | `src/descriptors/mod.rs` | 4 个原子/字节类描述符 |
| 编译与总线 | `src/compile.rs`、`src/schema.rs` | `compile_schema` 入口、`CompiledSchema` 句柄与 `_parse_raw`/`_build_raw` |
| 执行节点 | `src/nodes/mod.rs`、`src/nodes/*.rs` | 原子/复合节点、`Construct` 接口、`StructRef` 等 |
| 表达式 | `src/expr.rs`（运行期 VM）；表达式的 Python AST 与收集在 `_mixin.py` | 目标增加独立的编译期 `ExprEnv`/`ExprSite` 层 |
| Context 与作用域 | `src/context.rs` | 每次操作的字段值/表达式槽位、Index 上下文 |
| Stream / Path / 错误 | `src/stream.rs`、`src/path.rs`、`src/error.rs` | 错误类别与 Python 异常类定义在 `python/neoconstruct/_errors.py` |
| CPython 实例/字典辅助 | `src/instance.rs`、`src/lib.rs` | `create_class`、KnownHash 写入等热点辅助；模块初始化在 `lib.rs` |

## 5. 编译与执行数据流

### 5.1 编译（一次、冷路径）

```text
用户定义 class X(StructMixin)
  │  类创建时触发（当前触发点为 __init_subclass__；目标不要求改变触发点）
  ▼
收集有序字段 FieldSpec { name, descriptor, mode, default }
  │
  ├─ 表达式收集：按每个描述符 spec 声明的 ExprSite 取 AST
  │     → AST 名称解析为 FieldId/SlotId → 类型检查/作用域检查
  │     → 每个 site 一个 ExprProgram { ops, env, site }
  │
  ▼
SchemaSpec { fields, exprs, constraints }
  │
  ├─ 校验（长度/模式/重复参数/前向引用/WO 引用/站点完整性）
  ├─ 按 ConstructorId 分派到族 builder → Node，同时产出节点元数据
  ├─ 由字段元数据计算 ValuePolicy / 默认值三态 / PlanSummary
  ▼
ExecutionPlan（不可变） ──包装为──► CompiledSchema（绑定到 X 的句柄）
  │
  └─ 由计划导出 dataclass 字段配置（默认值、kw_only 等），不反向推导语义
```

要点：

- **编译所需的一切都来自 `SchemaSpec` 和 `ConstructorSpec`**；编译器不回头扫描用户的 `__dataclass_fields__`、不靠 `hasattr` 探测私有属性。
- 表达式降级与构造器降级读取的是同一份站点/子槽位声明，因此不会出现“表达式收集器认识某个新参数，但 Rust 编译器不认识”的半同步状态。
- `PlanSummary` 在编译期一次算好并随计划保存；运行期需要“这个 Struct 是否要初始化表达式环境/注入字段 dict”时读摘要，而不再递归扫树。
- 编译失败必须发生在用户定义类时或显式编译时，错误信息包含字段名与站点；不允许等到 parse 才报“表达式程序缺失”。

### 5.2 执行（每次 parse/build 的热路径）

```text
parse(bytes):
  ParseStream::new(bytes) → Context（本次操作）→ Path
    → plan.root.parse(py, stream, ctx, path)
        ├─ 字段节点读取/写入流
        ├─ 读取表达式值：GetInt/GetField(slot) → 栈式 ExprProgram
        ├─ 需要时经边界调用用户回调
        └─ StructNode 在 Rust 内创建实例、填充字段、可选调用 __post_init__
    → 返回用户对象（或标量/容器）

build(obj) 与上面对称：
  plan.root.build(py, obj, stream, ctx, path)
    字段值解析（ValuePolicy）→ 可选的表达式写回 → 节点编码
    → BuildStream → bytes
```

执行期的硬约束：

- 计划、节点、编译期元数据只读。每次调用只有 `Context`、`Stream`、`Path` 是可变的。
- 内置路径不返回中间 `dict` 给 Python，也不在 Python 中遍历结构（见[功能覆盖](features.md)的实现说明）。
- 表达式取值来自当前作用域的槽位；用户回调对可见 dict 的随意改写不能使槽位悬空，也不能被当作受支持的作用域修改方式。
- 顶层 `CancelParsing` 的返回策略（当前 parse 返回 `None`，build 作为异常传播）在入口处统一决定，节点内部不各自处理。
- 任何 `PyErr` 离开 Rust 前必须已经是带类别与 path 的 `ConstructError`（或是有意的顶层用户异常）。

### 5.3 目标接口形状（示意，不是稳定 ABI）

```rust
// 计划：不绑定用户类，可共享、不可变
pub struct ExecutionPlan {
    root: Node,
    fields: Box<[FieldPlan]>,     // 模式、值来源、默认值类别
    summary: PlanSummary,         // uses_expr、环境摘要、静态大小等
}

// 表达式：site 与 env 是类型的一部分，不再是裸 ops + 字符串键
pub struct ExprProgram {
    ops: Box<[ExprOp]>,
    env: ExprEnvId,
    site: ExprSite,
    max_stack: u16,
}

// 上下文：owned 槽位 + 显式作用域；无裸指针
fn eval_int(program: &ExprProgram, frame: &EvalFrame<'_>) -> Result<i64, ConstructError>;
```

具体形状由[表达式设计](design/expressions.md)和[所有权设计](design/ownership-and-ffi.md)约束；此处只表达方向。

## 6. 关键不变量

| 不变量 | 内容 | 为什么 | 执行/验证点 |
|--------|------|--------|-------------|
| INV-OWN-1 | 跨 Python 调用保存的值必须是 owned `Py<T>`；`Bound<'py, T>` 只作调用栈内的借用 | CPython 不会因为 Rust 持有裸指针而保活对象；悬空指针产生的是 UB 而不是可捕获异常 | 所有权设计；Context/节点状态评审；丢弃与重置单测 |
| INV-OWN-2 | 表达式槽位只能通过拥有/替换其值的写 API 修改；清空路径必须释放旧槽位；用户可见 dict 不是槽位的借用来源 | 避免“dict 已换对象，槽位仍指向旧对象”与悬空 | Context API 只暴露 owned 写入；Adapter 回调不得直接改内部槽位；回归测试覆盖 dict 改写后的快照语义 |
| INV-OWN-3 | 临时叠加（如迭代 Index/Element）只能以不逃逸的 `EvalView` 或 owned 写入表达；求值结束即失效 | 在保证安全的同时避免每轮 INCREF/DECREF 开销 | EvalView 生命周期由 Rust 借用检查；若未实现 overlay，必须走 owned 路径 |
| INV-GC-1 | Rust→Python 的强引用不得与 Python→Rust 的属性边组成 GC 看不见的环；否则该 pyclass 必须实现 GC 协议 | PyO3 pyclass 默认不被 CPython GC 跟踪；环会让类、schema 和缓存永久泄漏 | weakref + `gc.collect()` 测试；所有权设计中的边表 |
| INV-IMM-1 | 编译产物在发布后不可变；每次调用的可变状态仅限 Context/Stream/Path | 并发共享（GIL 约束下）与可重复执行依赖这一点；缓存不能改变语义 | 所有计划字段私有、frozen pyclass；`OnceLock` 等内部缓存只存可证明与执行结果等价的值，且不引入类强引用 |
| INV-SCOPE-1 | 每个表达式都绑定到编译期确定的 `ExprEnv`/槽位与 `ExprSite`；前向引用、WO 引用、不可见槽位在编译期报错 | 运行期按名字探索作用域会产生不一致的“有时能解析”行为，也难优化 | 作用域构建与静态检查；表达式错误测试 |
| INV-EXH-1 | 语义性判断（是否含表达式、值来源、op 语义、节点分派、错误映射）必须穷尽枚举或由 spec 生成，不使用 `_ =>` 兜底 | 新变体漏接时应当编译失败；通配分支会把遗漏变成静默错误 | Rust 穷尽 `match` + 注册表覆盖测试 |
| INV-SINGLE-1 | 每个构造器的事实（ID、参数、表达式站点、子槽位、值策略）只声明一次；其他模块读取，不复制 | 多处手抄是类名/属性/opcode 漂移的根源 | `ConstructorSpec` 注册表；双向覆盖测试；禁止按简单类名字符串分派 |
| INV-ERR-1 | 所有 Rust→Python 用户调用经统一边界；`ExplicitError`/`CancelParsing` 语义保留；其余异常带上下文包装；用户输入不 panic | 局部 `map_err` 会把控制流异常降级为普通错误，破坏 Select/取消语义 | `call_user` 唯一入口；回调清单测试；错误分类表 |
| INV-API-1 | 内部重构不改变公开 API、线格式、错误类别承诺 | 用户代码与 parity 测试依赖这些契约 | [API 参考](api/README.md)、[验收标准](acceptance-criteria.md)、parity/system 测试 |

## 7. 扩展点

| 要新增什么 | 目标接入点 | 不应再做的事 |
|------------|------------|--------------|
| 构造器（descriptor） | 在注册表加一条 `ConstructorSpec`（ID、参数、表达式站点、子槽位、值策略）→ 在对应族的编译器模块实现 builder（产出 Node + 节点元数据）→ 加 Node 与 `Construct` 实现 → 加 Python 门面并导出 → 补测试 | 不向 `compile.rs` 的类名 `match` 加 arm；不新增 `_expr_params` 分支或 `_EXPR_SLOT_NAMES` 名字；不手改 `has_expressions`/`ValueKind` 镜像清单 |
| 表达式操作（op） | 在单一 op 定义/表中声明名称、编码、元数、栈效应、类型规则与求值语义 → 实现求值分支 → 由同一表驱动 Python AST 降级或生成常量 → 补类型/溢出/错误测试 | 不同时手写 Rust 字符串解析表和 Python `_OP_TO_EXPROP` 表；不新增只有 Python 知道的 op 编码 |
| 节点（无新门面时） | 加 Node 变体与 `Construct` 实现；通过 builder 注册子节点/表达式站点等元数据；在访问器/分发处保持穷尽 | 不在 `has_expressions` 这类汇总函数里再加一条手写判断；不用 `_ =>` 掩盖新变体 |
| 错误类别 | `ConstructError` 加变体 → 在 Python 异常层定义公共类 → 在唯一错误映射中补映射 → 通过边界包装原始上下文 → 补错误路径测试与 API 文档 | 不在某个节点里 `map_err` 成 Generic 后丢失语义 |
| 用户扩展（Adapter 等） | 走 Python 用户面；Rust 只经 `call_user` 边界调用；不改变内置构造器路径 | 不为个别回调在节点内增加私有 `PyErr` 处理；不假设回调可访问内部 Context |
| 流原语 | 在 Stream 模块增加游标/位操作能力；节点只用公开流 API | 不在节点里绕过 Stream 直接操纵输入/输出缓冲 |

端到端检查清单见[描述符与可扩展性设计](design/descriptors-and-extensibility.md)。

## 8. 当前实现与目标的差距

> 这些是当前实现中已经核实的结构性差距，按影响排序；已完成的局部修复不在此重复。它们不是“重写一切”的理由：每一项都能以测试保护的渐进迁移收敛。

| 编号 | 当前现状（证据） | 目标方向 |
|------|------------------|----------|
| G1 | **Context 表达式槽位**：已从 borrowed 裸指针改为 owned `Option<Py<PyAny>>`（内联 16 槽 + 溢出 `Vec`，字段数不再截断；`set_expr_value_raw`/裸指针 setter 已删除）。但 `Sequence`/`Union`/`FocusedSeq` 仍通过 `new_child_inherit_expr` 整份复制父槽位并用 `inherit_expr` 布尔值抑制写入；`EvalView` 尚不存在；`RepeatUntil` 的 Index/Element 仍通过写字段槽位实现（`src/context.rs`、`src/nodes/repeat_until.rs`、`src/nodes/sequence.rs`、`src/nodes/union.rs`、`src/nodes/focused_seq.rs`） | owned 槽位保留；父子作用域用显式 `ExprEnv` 链（只读父帧），循环虚拟槽位；需要时再加 EvalView overlay（详见[所有权](design/ownership-and-ffi.md)与[表达式](design/expressions.md)） |
| G2 | **GC 不可见强引用环**：`CompiledSchema` 持有 `root` 与 `cls: Py<PyType>`；`StructNode` 也持 `cls`；`StructRefNode.schema_cache: OnceLock<Py<CompiledSchema>>` 在运行期缓存对端 schema；用户类通过 `_construct_compiled` 强引用 schema。`CompiledSchema`/节点类型没有 `__traverse__`/`__clear__`，源码中也没有 GC 跟踪接入（`src/schema.rs`、`src/nodes/struct_node.rs`、`src/nodes/struct_ref.rs`）。动态类与 schema 会形成 GC 不可见的环 | 执行计划与用户类解耦；计划不持有类强引用；句柄对类弱引用或由入口传入；`SchemaResolver` 用弱/可清理缓存；无法避免强环的 pyclass 实现 GC 协议 |
| G3 | **手写元数据镜像**：`Node` 有 61 个变体，根汇总 `Node::has_expressions` 是 61 臂的 `match`（已穷尽；另有 24 个节点级 `has_expressions` 方法，加汇总共 25 个实现）；`ValueKind::classify` 末尾用 `_ => Instance { .. }` 兜底；表达式作用域继承靠 `inherit_expr` 标志；`compile_schema` 又按 `expr_programs` 与节点扫描两路合成 `has_expressions`（`src/nodes/mod.rs`、`src/nodes/struct_node.rs`、`src/compile.rs`） | 构造/降级时记录节点元数据并汇总进 `PlanSummary`；含表达式查询变成查元数据/访问器；`ValuePolicy` 来自构造器 spec；新节点不登记元数据即失败（编译期或覆盖测试） |
| G4 | **描述符协议与编译分派**：共 59 个描述符类——55 个 Python 类（`_descriptors.py`、`_conditional.py`、`_adapters.py`、`_mixin.py` 中的 `Tell`/`Computed`）加 4 个 Rust pyclass（`src/descriptors/mod.rs`）；`compile.rs` 先做 4 个 `extract::<Py<...Descriptor>>` 分支，再对 55 个 **简单类名字符串** 做 `match`；`_expr_params` 属性协议、递归槽位名元组 `_EXPR_SLOT_NAMES`、扁平 `{param: ops}` 合并规则、Python/Rust 两份 opcode 字符串表并存。`src/compile.rs` 单文件约 7,900 行，`build_node_from_descriptor` 是巨型分派函数 | 单一 `ConstructorSpec` 注册表 + 稳定 ID 分派；`ExprSite` 显式声明站点与子槽位；按族拆分编译器；op 表单一来源。详见[描述符设计](design/descriptors-and-extensibility.md) |
| G5 | **用户回调错误分类不完整**：只有 `AdapterCallback` 与 `StructNode` 的 `__post_init__` 显式调用 `classify_user_pyerr`；`Checksum` 的 Python `hashfunc`、`NamedTuple` 的 factory、`EnumInteger` 构造、`Hex`/`HexDump` 的构造/格式化、`getattr` 用户对象等位置直接把 `PyErr` 包装成各自的错误变体（如 `src/nodes/checksum.rs`、`src/nodes/named_tuple.rs`、`src/nodes/hex.rs`、`src/nodes/enum_node.rs`）。`From<PyErr>` 虽会识别 `ExplicitError`/`CancelParsing`，但局部 `map_err` 绕过了它，可能把语义异常降级为普通错误 | 所有 Rust→Python 调用走 `call_user` 唯一入口，先分类再包装；保留原始异常链；入口策略集中 |
| G6 | **双编译路径与宽松导入**：`__init_subclass__` 路径在未解析前向引用时安装 lazy stub，首次 parse/build 时用 `_cached_descriptors` 再跑一遍表达式编译/`compile_schema`（必要时才重新收集描述符）；这与首次编译路径重复。`__init__.py` 与 `_mixin.py` 用 `try/except ImportError` 允许“没有扩展也能导入”，把失败推迟到类定义或首次调用 | 编译/重试只有一条管线（延迟只是解析时机，不是另一套编译逻辑）；扩展是必需的 import 依赖，缺失时在 `import neoconstruct` 立刻给出可操作错误 |
| G7 | **模块与生命周期耦合**：`StructRefNode` 在运行期通过 `cls._construct_compiled` 解析并缓存 schema；`schema.rs` 暴露 `root()` 给 `struct_ref.rs` 递归执行，形成 schema↔struct_ref 的模块环；`Context::inject_fields` 借用实例的 `__dict__`，Context 与用户实例耦合（`src/schema.rs`、`src/nodes/struct_ref.rs`、`src/context.rs`、`src/nodes/struct_node.rs`） | 执行计划不依赖 Python 类；`SchemaResolver` 解析嵌套计划；Context 自己持有槽位值，实例 dict 只在 StructNode 边界同步。模块环随职责拆分消失，而非靠“允许循环”维持 |
| G8 | **表达式能力是整数特例的集合**：`ExprOp` 只有 `GetInt` 与 i64 运算（`src/expr.rs`）；非整数字段引用另走 `SwitchKey::FieldRef(FieldName)`、`Probe.into` 等独立路径；校验分散在 Python（前向引用/WO 引用/不支持的操作符）与 Rust（程序解析、槽位初始化）两侧 | 统一 `ExprProgram` + `ExprEnv`/`ExprSite`；增加受控的 `GetField`（对象值）站点；校验在编译期单点完成；详见[表达式设计](design/expressions.md) |

**已经走对的方向**：owned 表达式槽位、消除 `_descriptors` 与 `_conditional` 的导入环、`Sequence`/`Union`/`FocusedSeq` 继承外层环境、`__post_init__` 的语义异常分类、穷尽的 `Node::has_expressions`、`Union::build` 去掉重复查找的 `expect`。这些修复分别证明所有权、显式作用域、错误边界与穷尽约束是有效的；本架构要做的是把它们从局部补丁沉淀为系统性协议。

## 9. 迁移路线与优先级

| 阶段 | 内容 | 为什么先做 | 出口标准 |
|------|------|------------|----------|
| **P0 安全与语义保真** | ① owned 表达式槽位（已落地，保留）与内联/溢出存储；② 统一 `call_user` 边界并迁移所有用户回调点；③ 打破 GC 不可见强引用环（计划不持有类，或按 GC 协议接管）；④ 用户数据不触发 panic | 悬空指针、静默泄漏和错误降级都是正确性问题，且不改动公开语义即可修复；后续重构不应在错误基础上叠加 | 回归测试覆盖 UAF/GC/异常保真；所有权与错误边界设计中的不变量测试通过；基准无明显回退 |
| **P1 单一元数据与单一管线** | ① 引入 `ConstructorId` + `ConstructorSpec` 注册表与 `ExprSite`/子槽位声明；② 表达式编译改用 `ExprEnv`/`ExprSite`、`GetField`、循环虚拟槽位，并让 `has_expressions`/`ValueKind` 从元数据派生；③ `compile.rs` 按族拆分；④ 合并 lazy 重编译路径为一条管线；⑤ 扩展导入契约 fail-fast | 这是“新增功能易、少补丁”的主体；没有单一元数据，后续每加一个构造器都在复制漂移源 | 新构造器检查清单中不再需要改全局镜像清单；注册表双向覆盖测试；旧路径按族删除；所有现有 parity/system 测试保持通过 |
| **P2 结构与性能深化** | ① `ExecutionPlan` 用 `Arc` 共享并引入 `SchemaResolver`；② 可选 `EvalView` 瞬时 overlay（若基准证明 owned 写入成本显著）；③ op 表/注册表由构建期或运行时校验进一步生成；④ 节点“子节点/表达式站点”访问器可从宏派生 | 这些是 P1 协议稳定后的结构优化；在元数据与所有权未统一前做会重复迁移 | 基准与[性能](performance.md)目标达成；无 GC 泄漏；热路径分配/引用计数次数不退化 |

**迁移方法**：

1. **并行引入，不搞大爆炸重写**：新注册表/新编译路径与旧分支短暂并存，由双向一致性测试保证两者对同一描述符产出等价节点；每迁完一个构造器族就删掉对应旧分支，不留长期双源。
2. **按族切换**：先选语义简单、无表达式的族验证注册表和 builder，再迁表达式消费族（条件/数组/流等）；最后迁移值来源特殊的族。
3. **每个阶段以不变量为出口**：不变量测试、parity、错误路径和基准都通过才删除旧路径。测试导航见[测试](testing.md)与[验收标准](acceptance-criteria.md)。
4. **风险控制**：owned 写入引入 INCREF/DECREF 成本（已测得 `set_field_at` 微基准约 8.5ns → 20.5ns 的回归；接受为正确性代价，`EvalView` 后续按基准评估，不用裸指针换性能）；GC 协议若涉及 `__clear__` 必须确认不会清空共享的不可变计划；编译期元数据重构可能改变编译错误文案（保留字段/站点信息即可，不需保持字面文本）；Python 侧 `__all__` 与注册表要同步（由覆盖测试兜底）。

## 10. 文档导航与唯一事实源

| 想知道什么 | 唯一事实源 |
|------------|------------|
| 安装、快速开始、项目定位 | [README](../README.md) |
| 公共 API 的签名、参数与公开行为 | [API 参考](api/README.md) |
| 支持哪些构造器与能力 | [功能覆盖](features.md) |
| 已知限制与实现边界 | [已知限制](limitations.md) |
| 基准数据、测量口径与复现 | [性能](performance.md)、[基准套件](../bench/README.md) |
| 目标架构、边界与不变量、迁移路线 | 本文 |
| 表达式子系统：AST → 程序、作用域、owned 值/视图 | [表达式设计](design/expressions.md) |
| Context 所有权、CPython 引用计数、GC、类生命周期、回调错误分类 | [所有权、GC 与 FFI 边界](design/ownership-and-ffi.md) |
| 描述符协议、注册表、编译器拆分、新增项清单 | [描述符与可扩展性设计](design/descriptors-and-extensibility.md) |
| 怎样跑测试、测试分层与覆盖范围 | [测试](testing.md) |
| 发布/合并前必须满足什么 | [验收标准](acceptance-criteria.md) |
| 开发流程、构建命令、提交规范 | [CONTRIBUTING](../CONTRIBUTING.md) |
| 面向使用者的配方、陷阱、示例 | [技能总览](../skills/README.md)、[neoconstruct-usage](../skills/neoconstruct-usage/SKILL.md) |

维护原则：架构/设计文档描述**目标与理由**；API 参考与测试/验收文档描述**当前承诺**；一旦实现与目标出现差距，应在本文「当前实现与目标的差距」和对应设计文档的“迁移状态”中显式记录，而不是在两个地方各写一份互相矛盾的现状。功能清单、限制、性能数字、API 签名不要复制进架构文档；用法示例归 `skills/` 与 API 参考。
