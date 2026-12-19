# 表达式子系统设计（目标）

> 表达式是**结构描述的一部分**：字段引用、长度/计数/偏移/条件/校验范围等消费者参数，编译期解析成静态程序，执行期只对已绑定的槽位求值。本文定义目标模型与约束，不逐行复述当前实现；现状与迁移状态见文末。
>
> 相关：[架构总览](../architecture.md)、[所有权、GC 与 FFI 边界](ownership-and-ffi.md)、[描述符与可扩展性](descriptors-and-extensibility.md)、[已知限制](../limitations.md)。

## 1. 目标与非目标

**目标**

- 表达式是编译期构造的静态图：Python 运算符重载只负责构建 AST；名称解析、作用域与类型检查在编译期一次完成；运行期没有 Python `eval`、没有按字段名的运行期查找。
- 每个表达式程序绑定确定的**作用域（`ExprEnv`）**和**消费站点（`ExprSite`）**；字段引用解析成稳定槽位，不依赖描述符对象 identity 或可变字典键。
- 值存储的所有权清晰：长期存在的表达式值都是 owned 引用；需要每轮临时绑定时用不逃逸的瞬时视图（`EvalView`），不以借用裸指针换取性能。
- 表达式是否改变 Struct 执行路径这一问题由编译期元数据回答；不再由每个 Stage 手写一份“是否包含表达式”的镜像清单。
- 编译错误在定义/编译时尽早报告；运行错误带字段路径和站点，语义明确（类型错、缺槽、除零、溢出）。

**非目标**

- 不支持任意 Python 表达式、函数调用、`and`/`or` 短路、浮点运算或一般对象算术；这些应写成 `Adapter`（用户回调）等明确的扩展点，而不是让表达式 VM 退化成 Python 解释器。
- 不把用户 Python 回调归类为表达式；回调经[所有权设计](ownership-and-ffi.md)中的统一边界调用。
- 不以“表达式零开销”为目标；目标是可预测的开销（理想路径无额外分配，临时绑定最多一次引用计数操作）并用基准验证。

## 2. 编译期模型

### 2.1 AST 与字段引用

Python 前端只产生两类节点：

```text
ExprAst := Const(int)
         | FieldRef(FieldId)
         | Unary(Op, ExprAst)
         | Binary(Op, ExprAst, ExprAst)
```

`FieldRef` 在字段收集时绑定到当前类的**字段索引/身份**；编译降级后只保留 `FieldId`/`SlotId`，Python 描述符对象的 `id()` 不再进入任何持久结构。字段名只用于诊断，不用于运行期解析。`bool`（`int` 子类）与浮点常量在目标模型中仍被拒绝，理由与当前实现相同：整数协议上的隐式转换容易掩盖语义错误；需要时显式写成整数或回调。

### 2.2 ExprEnv 与 ExprSite

```rust
// 编译期：作用域模式与站点描述，不携带值
enum ExprSlot { Field(FieldId), IterElement(LoopId), IterIndex(LoopId) }

struct ExprEnv {
    slots: Vec<ExprSlot>,       // 本层槽位，按稳定 SlotId 编号
    parent: Option<ExprEnvId>,  // 词法外层（若允许读取外层字段）
}

struct ExprSite {
    owner_field: FieldId,       // 哪个字段的 subcon
    consumer: ConstructorId,    // 哪个构造器/节点
    param: SiteId,              // 该构造器声明的一个表达式站点（每个站点唯一）
    expected: ExprType,         // Int(i64) / Bool / Object ...
}

struct ExprProgram {
    ops: Box<[ExprOp]>,
    env: ExprEnvId,
    site: ExprSite,             // 错误定位与类型检查都依赖它
    max_stack: u16,
}
```

- **`ExprSite` 必须按站点而非按参数名区分**。同一字段内可以有两个 `Switch`，各自有 `key` 站点；目标用唯一 `SiteId` 取代扁平 `{param_name: ops}` 合并。这样不需要“同名不同程序”冲突报错，也不会把 A 站点的程序拿去执行 B 站点。
- **一个站点一个程序**。构造器 spec 声明自己有哪些站点（参数名、期望类型、是否可缺省为常量）；编译器校验每个站点恰好被处理一次，缺程序或多程序都是编译错误。
- **作用域是显式词法链**。一个 Struct 建立自己的 `ExprEnv`；包装器（如 `Sequence`/`Union`/`FocusedSeq`）若需要读取外层字段，使用带 `parent` 的显式子环境，只读父帧；嵌套 `StructRef` 建立独立环境，不隐式读取外层（这与现有“嵌套类体无法引用外层字段”的边界一致，见[已知限制](../limitations.md)）。当前用 `inherit_expr` 布尔值 + 复制全部父槽位表达继承；目标是显式父环境链，运行期按需解析父帧，不复制整份值。

**作用域规则（编译期应拒绝的情形）**

| 情形 | 目标行为 |
|------|----------|
| 引用后序声明的字段（parse 时尚未写入） | 编译错误，带字段/站点。不能等到运行期变成 `ExprFieldMissing` |
| 引用 WO 字段 | 编译错误（WO 字段的槽位不会写入值） |
| 引用不在可见 `ExprEnv` 链中的字段 | 编译错误（嵌套结构、循环外引用迭代变量等） |
| `Element` 出现在 `RepeatUntil` 之外，或 `Index` 不在索引作用域内 | 编译错误（若是目标新增的静态检查） |
| 同一站点缺程序/多程序；未知参数名 | 编译错误 |
| 对 `GetField` 结果做算术/位运算；对 `GetInt` 结果调用对象方法 | 编译错误（由站点期望类型与 op 类型规则决定） |

### 2.3 操作集：GetInt、GetField 与对象消费者

目标 VM 仍以整数栈为主，但把“取整数字段”和“取对象字段”分开，不再为每个非整数消费者发明特例路径。

| 指令 | 语义 | 约束 |
|------|------|------|
| `Const(i64)` | 压入常量 | 常量必须是 i64 范围内的整数；溢出在编译期报错 |
| `GetInt(SlotId)` | 读取槽位的整数值，压入 i64 | 槽位存在且为整数；失败为 `ExprFieldMissing` / `ExprType` |
| `GetField(SlotId)` | 读取槽位的 owned/临时对象，作为对象句柄交给当前消费者 | 只允许在 `expected` 为 `Object`/`Any` 的站点；VM 不对其做算术；句柄生命周期不超过该站点求值 |
| 算术/位运算（`Add`…`Shr`，`Neg`/`Not`） | i64 栈运算 | checked 语义；除零/溢出/负移位返回结构化错误 |
| 比较（`Eq`…`Ge`） | i64 上产生 0/1 | 仅整数操作数；对象相等由对象消费者自行定义 |
| `RepeatUntil` 终止条件等布尔站点 | 求值为 0/1（或显式布尔类型） | 由站点期望类型约束 |

`Switch` 的字符串/bytes 字段引用、`Probe.into` 等对象消费者，在目标中统一走 `GetField` 站点（或者由构造器协议声明的等价对象访问接口），不再各自维护 `SwitchKey::FieldRef(FieldName)` 之类的运行期按名查找路径。

**`Element` / `Index` 不是 opcode**。它们是循环构造器声明的虚拟槽位：`RepeatUntil` 声明“当前元素”和“当前下标”两个槽位，运行时每轮把值绑定到该循环的帧里；表达式用 `GetInt(slot)`/`GetField(slot)` 读取。这样不需要专门的 `GetElem` 指令、不需要每轮去改写用户字段的槽位，也不会在循环结束后遗留“最后一个元素”的槽位语义。

## 3. 运行期值模型

### 3.1 权威值：owned 槽位

每个 Struct 执行时建立一个 `EnvFrame`（本次操作内），槽位按编译期 `SlotId` 编号：

- 存储为 `Option<Py<PyAny>>`（owned 强引用）；前 16 个槽位内联，更多槽位放溢出区。字段数不得被截断。
- 写入（解析字段、build 从实例取值、回填有效值）在拥有 GIL 时 clone 一个强引用；替换时旧值随之释放；清空/重置时释放全部旧值。
- `GetInt`/`GetField` 读取的是槽位持有的对象，槽位自己保活；不是对实例 `__dict__` 或局部变量的借用。
- 用户可见的实例 dict 是“结果投影”，不是槽位的借用来源。表达式消费者读取槽位快照；直接改写实例 dict 不会更新已写入的槽位（除非通过定义好的写 API）。这一点是语义约定，不只是安全补丁。

### 3.2 临时绑定：EvalView

有些值只在一次求值内有效：迭代变量（Python 循环局部值）、临时下标 PyLong、循环内的对象。为它们每轮对真实槽位做 owned 写入是安全的（P0 现状），但会引入额外的 INCREF/DECREF。目标允许一个**不可逃逸的只读叠加视图**：

```rust
struct EvalView<'a> {
    base: &'a EnvFrame,                     // 已持久化的 owned 槽位
    overlay: SmallVec<[(SlotId, Bound<'a, PyAny>); 2]>, // 本次求值临时覆盖
}
```

- `EvalView` 只从 `&EnvFrame` 和当前调用栈上的 `Bound<'py, PyAny>` 借用构造；它的生命周期不能超过这次 `eval_*` 调用。
- 它不能存入计划、节点、Context、缓存或任何 Python 对象；求值结束即失效。`EvalView` 是覆盖视图，不是所有权的替代：正常字段值仍用 owned 槽位。
- 若引用计数成本可接受，可以完全不用 overlay，继续用 owned 临时写入；`EvalView` 是 P2 的优化选项，不是正确性的前提（详见[所有权设计](ownership-and-ffi.md)）。

### 3.3 循环槽位与绑定规则

- `RepeatUntil` 进入时建立循环帧；每轮解析出元素后，把“当前元素”与当前下标绑定到该帧的虚拟槽位；终止表达式在绑定后的视图上求值。
- 绑定通过 RAII guard 安装/恢复：求值结束、提前返回或出错都不会留下指向已失效临时值的槽位。下标大于 CPython 小整数缓存（例如 >256）也必须安全——这由 owned 写入或受生命周期约束的 overlay 保证，而不是靠小整数缓存“碰巧还活着”。
- 循环结束后虚拟槽位失效（或保留为 owned 值也无语义影响）；不覆盖用户字段的真实槽位。当前实现的下标快照/恢复与 Element 写字段槽位是过渡方案，见下节。

## 4. `has_expressions` 的消除与穷尽约束

当前实现需要用 `has_expressions` 决定是否给 Struct 初始化表达式槽位、是否注入实例 dict；这份信息由 `Node` 上的手写递归查询提供。目标不是“再加一条更完整的清单”，而是**让清单不存在**：

1. **构造时产出元数据**。每个节点/构造器 builder 在编译期知道自己有哪些表达式站点、子节点是否带环境需求；这些信息随节点/字段计划保存，Struct 计划汇总为 `PlanSummary { uses_expr, envs, ... }`。执行入口只读摘要。
2. **子节点遍历集中且穷尽**。如果仍需查询子树（例如诊断/优化），通过一个集中定义的 `children()`/`visit` 遍历，而不是在汇总函数里手工展开 61 个变体；每个节点通过 `NodeMeta`（或等价的构造器 spec）提供自己的站点与需求。新增带表达式的节点若未登记，覆盖测试/编译期检查失败。
3. **不得用通配分支兜底语义**。用于决定“是否需要环境”的 `match` 不得有 `_ => false`；迁移期若暂时保留穷尽 `match`，可以接受，但必须同时有覆盖测试，并且不能新增第二份手写镜像（例如在 `compile_schema` 里再按 `expr_programs` 与树扫描合成一次）。
4. **“是否有表达式”只是派生的优化信息**，不是语义本身。缺少某个站点程序时应当由站点校验报编译错误，而不是因为 `has_expressions` 碰巧为 false 而在运行期静默跳过。

## 5. 校验与错误

| 阶段 | 检查 | 典型错误 |
|------|------|----------|
| AST 构建 | 只允许受支持的运算符/整数常量/布尔拒绝/浮点拒绝；节点类型正确 | `CompilationError`（具体类型以 API 参考为准） |
| 名称解析 | 字段存在、在可见环境内、非后序、非 WO、虚拟槽位在正确作用域 | `CompilationError`（字段/站点位置）；延迟前向引用仍属于 `UnresolvedReferenceError`，由唯一编译管线决定重试 |
| 类型/站点 | 每个站点恰好一份程序；期望类型与 AST 结果类型匹配；对象站点不做整数运算 | `CompilationError` |
| 程序构建 | opcode 可识别、栈深足够、无非法操作数；编译期算出 `max_stack` | `CompilationError`（不得在运行期栈下溢/panic） |
| 运行期 | 槽位未设置/为 None；值不能转 i64；除零；checked 溢出；负移位；栈异常（理论上不应出现） | `ExprFieldMissing` / `ExprType` / `ExprDivByZero` / `ExprOverflow` / 内部错误；全部带字段 path 与站点 |

错误消息要同时给出**字段路径**与**站点**（例如 `root.len 的 Bytes.length`、`root.items 的 RepeatUntil.terminator`），但 `path` 仍是用户可读的字段/索引路径。当前 `Expr*` 变体映射到基类 `ConstructError`（`src/error.rs` 的映射），目标保留这一兼容行为；是否新增公开的 `ExpressionError` 子类是 API 决策，不在设计文档里先行承诺。

## 6. 当前实现与目标差距

| 方面 | 当前实现（已核实） | 目标差距 |
|------|--------------------|----------|
| AST 来源 | `_ExprMixin`/`_FieldDescriptor`/`_ExprRef` 运算符重载产生 Python 树；`_compile_expr_tree`/`_emit_expr_ops` 后序遍历成 tuple 列表（`python/neoconstruct/_mixin.py`） | 保留 AST 层，但目标由描述符 spec 声明站点；AST 降级只认显式站点，不再靠递归遍历任意属性找表达式 |
| 程序与站点 | 程序是纯 `ExprOp` 列表；`expr_programs` 是扁平 `{field_index: {param_name: [ops]}}`；同名参数冲突靠 `_merge_expr_param` 报错（`_mixin.py`） | 每个 `ExprSite` 一份程序；`ExprProgram` 带 `env`/`site`，不依赖参数字典键 |
| 作用域 | Struct 的槽位是字段索引；`Sequence`/`Union`/`FocusedSeq` 通过 `new_child_inherit_expr` 复制父槽位并置 `inherit_expr`；`RepeatUntil` 把 Index/Element 写进字段槽位（`src/context.rs`、`src/nodes/repeat_until.rs`、`src/nodes/sequence.rs`、`src/nodes/union.rs`、`src/nodes/focused_seq.rs`） | `ExprEnv` 编译期模式 + 只读父帧 + 循环虚拟槽位；去掉 `inherit_expr` 标志与整份快照复制 |
| 操作集 | `ExprOp` 为 i64 栈 + `GetInt(usize)`（`src/expr.rs`）；字符串 key 走 `SwitchKey::FieldRef(FieldName)`，`Probe.into` 走字段名，无 `GetField` 指令 | 增加受约束的 `GetField(SlotId)` 并让对象消费者共用；VM 不做对象算术 |
| 槽位所有权 | **已落地**：`Context` 的表达式槽位是 owned `Option<Py<PyAny>>`，内联 16 + overflow；`GetInt` 从 owned 槽位取对象；`set_expr_value_raw` 等裸指针 setter 已删除（`src/context.rs`） | 剩余是作用域模型与 `EvalView`（可选）与循环虚拟槽位；不要退回 borrowed 槽位 |
| 元数据 | `Node::has_expressions` 是 61 变体的穷尽手写 `match`；24 个节点级 `has_expressions` 方法 + 汇总；`ValueKind::classify` 有 `_ =>` 兜底；`compile_schema` 又按 `expr_programs` 与树扫描合成 `has_expressions`（`src/nodes/mod.rs`、`src/nodes/struct_node.rs`、`src/compile.rs`） | 编译期元数据/`PlanSummary`；`has_expressions` 由构造器声明派生；移除 `ValueKind` 通配与两路合成 |
| 校验 | 前向引用/WO 引用/运算符支持检查在 Python（`_check_forward_reference`、`_check_wo_reference`、`_emit_expr_ops`）；程序解析与运行期槽位检查在 Rust | 校验单点在编译期（Rust 编译器或单一编译模块）；Python 只构造 AST；所有错误带站点 |
| 原生对象路径 | `Switch` 与 `Probe` 的对象读取各有一套按名路径（`src/nodes/switch.rs`、`src/nodes/probe.rs`） | 统一为对象站点（`GetField` 或等价声明式访问），减少特例 |

**已经落地的部分**：owned 槽位与内联/溢出存储；`Node::has_expressions` 已去掉通配并覆盖 `Bytes(Expr)`/`Computed` 等；`Sequence`/`Union`/`FocusedSeq` 已能读取外层字段；`RepeatUntil` 的 Index 临时对象生命周期与 Element 丢弃问题已由 owned 槽位消除。显式 `ExprEnv`/`ExprSite` 与 `EvalView` overlay 仍属后续目标，不在当前已落地范围内。迁移应在这些修复上继续，不要另起一套表达式模型。

## 7. 迁移步骤与测试

1. **P0（已落地，保持）**：Context 槽位改 owned、删除裸指针 API；循环/Adapter/嵌套包装器的悬空与快照回归测试保留。验证点见[测试](../testing.md)与[验收标准](../acceptance-criteria.md)。
2. **P1 元数据**：在描述符 spec 中引入 `ExprSite`（唯一站点 ID、期望类型）与 `ExprEnv`；编译期构建 `ExprEnv` 并为每个站点产出带 `env`/`site` 的 `ExprProgram`；Python 收集器改为读取 spec，不再递归猜属性或合并扁平参数。
3. **P1 对象站点与循环槽位**：引入受约束的 `GetField`；为 `RepeatUntil` 声明 Element/Index 虚拟槽位并改为循环帧绑定；`Switch`/`Probe` 的对象消费者迁移到同一接口。作用域继承改为显式父帧（或先保留快照但由 `ExprEnv` 描述，最终去除 `inherit_expr`）。
4. **P1 元数据派生**：把 `has_expressions` 改为构造时元数据/`PlanSummary`；移除 `ValueKind::classify` 的 `_` 兜底与 `compile_schema` 的双路合成；加覆盖测试保证每个 Node/构造器站点都被登记。
5. **P2 性能**：为循环临时绑定引入 `EvalView`（仅当基准显示引用计数写入是瓶颈）；`op` 表如继续由 Python 侧生成，使用单一表/生成代码并校验，避免新增漂移。

**迁移测试最低集合**：编译期拒绝后序/WO/不可见字段/错误站点；站点冲突不再误报；嵌套包装器与外层字段；`RepeatUntil` 的 Index/Element 在 >256 与非缓存对象下 parse/build；Adapter 修改 dict 之后表达式读快照的语义；GC/丢弃后无悬空；所有现有 parity/system 用例不回归。
