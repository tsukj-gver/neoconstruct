# 所有权、GC 与 FFI 边界设计（目标）

> 本文回答三件事：Rust 执行期间谁拥有 Python 对象、哪些强引用会让 CPython GC 看不见环、以及 Python 回调的错误如何跨 FFI 保真。目标是**让一整类悬空指针、泄漏和异常降级无法被写出来**，而不是在事后补守卫。
>
> 相关：[架构总览](../architecture.md)、[表达式设计](expressions.md)、[描述符设计](descriptors-and-extensibility.md)。

## 1. 目标与非目标

**目标**

- 所有跨越一次 Python 调用存活的对象都由 Rust **owned** 持有；借用只在当前调用栈内有效。代码中不出现“这个注释保证对象还活着”的长期裸指针槽位。
- 每次 `parse`/`build` 的 Context 只持有本次操作的状态；操作结束或出错时所有 owned 引用按正确顺序释放，不留下指向已释放对象的槽位。
- Rust→Python 的强引用边与 Python→Rust 的属性边不组成 GC 看不见的环；确实需要环的 pyclass 明确实现 `__traverse__`/`__clear__`，或者改掉强边。
- 所有用户回调经唯一的调用边界；`ExplicitError`/`CancelParsing` 等控制流异常保持类型，其他异常包装成带 field path 的构造错误，原始异常可作为原因保留。
- `import neoconstruct` 的扩展依赖是显式的：缺扩展、ABI/异常类初始化失败时不产生“半可用的包”，而是在导入时给出明确错误。
- 用户数据不导致 panic；正常错误全部走 `Result`/`ConstructError`。

**非目标**

- 不承诺没有 FFI：每次公共入口进入 Rust 一次，用户回调与部分 CPython API（dict、PyLong、类型创建等）仍会调用 CPython；不以此文作为性能宣传口径，实测见[性能](../performance.md)。
- 不要求 Rust 自己重新实现 CPython 的对象系统或 GC；使用 PyO3 的 owned/borrowed 类型与 CPython 的 GC 协议。
- 不在本文规定具体借用检查器技巧；只规定所有权不变量与接口方向。

## 2. 基本规则：借用短命，存下来的 owned

| 类型 | 含义 | 能否保存 | 使用规则 |
|------|------|----------|----------|
| `Bound<'py, T>` | 某次 `Python<'py>` 作用域内的借用 | 否 | 只在调用栈内使用；不能放进 Context/Node/计划/缓存；调用结束时失效 |
| `Py<T>` | owned 强引用（INCREF） | 是 | clone 即增加引用计数，Drop 释放；写入槽位、缓存、节点持有的值都用它 |
| `Option<Py<PyAny>>` | 可空 owned 槽位 | 是（Context） | 替换/清空/重置必须释放旧值；不能用空值表示“借用未保活” |
| `*mut ffi::PyObject` / `PyObject*` | 裸指针 | 仅限经过审计的热点 `unsafe` | 不得作为长期字段；若必须出现，SAFETY 注释必须写明谁保活及最长生命周期，并有对应测试 |

由此得出两条硬规则：

1. **跨调用保存 = owned**。任何字段/局部变量若活得比一次 `Python::with_gil`/`#[pymethods]` 调用更久，类型必须能表达所有权（`Py<T>`），不能只留一个裸地址。
2. **借用不升级为事实上的所有权**。`Bound` 可以传给 `set_field_at` 之类 API，由该 API 立即 clone 成 owned；不能把 `Bound::as_ptr()` 写进长期槽位再由调用方“保证还活着”。当前 `src/context.rs` 的表达式槽位已经从后者改成前者，这是 P0 的基准形态，不应回退。

对 CPython 的引用计数操作本身必须在 GIL 下执行；使用 PyO3 的 clone/drop 时由它负责这一点（必要时延迟释放），不要手写裸 `ffi` 计数。手工 `ffi::Py_INCREF/Py_DECREF` 只允许出现在有 SAFETY 说明和测试覆盖的热点，且不得与 `Py<T>` 的所有权混用造成双重释放。

## 3. Context 的所有权模型

### 3.1 一次操作的所有权图（目标）

```text
Python 入口 _parse_raw(data) / _build_raw(obj)
   │  入口借用 data / obj（Bound，仅本次调用）
   ▼
ParseStream / BuildStream      纯 Rust；parse 借输入切片，build 拥有输出 Vec
Path                           纯 Rust 路径栈
Context<'py>                   栈上，本次操作的状态
   ├─ EnvFrame 栈
   │    ├─ 字段槽位: Option<Py<PyAny>>（owned；内联 16 + overflow）
   │    ├─ 循环/作用域虚拟槽位（owned）
   │    └─ parent: 只读外层引用（编译期确定）
   └─ 与实例 dict 的同步：仅在 StructNode 边界；不长期借用用户实例
   ▼
返回值: Py<PyAny>（新实例/值） 或 bytes；均为 owned，离开入口时移交 Python
```

**关键点**

- Context 是 Rust 栈上的临时结构，不是 Python 对象，不参与 GC；因此它里面的每个 Python 引用都必须自己配对，不能依赖循环回收。
- 目标中 Context 的**权威值**在 `EnvFrame` 的 owned 槽位里；字段写入时同时投影到用户实例的 `__dict__`（parse），或从实例读取后写入帧（build）。Context 不再通过 `inject_fields` 长期借用实例的 dict 作为值来源；这解除 `Context → 实例` 的反向耦合。
- 一次操作结束（成功、`?` 提前返回或错误）时 Context 的 Drop 释放所有槽位；下一次操作使用全新的 Context，不复用上次状态。重试/嵌套（如 `StructRef`、`Sequence` 子上下文）只通过显式父子帧共享，不复制出会过期的一整份槽位。
- 嵌套 Struct 的表达式环境是独立 `ExprEnv`；只有声明了父环境（如包装器读取外层字段）的子环境才持有只读父引用。这是[表达式设计](expressions.md)的编译期模型在运行期的落点。

### 3.2 写入、替换与读取的约定

- `set_*`（字段写入、build 解析值、表达式回填）只接受 owned 值或立即 clone 的 `Bound`；写入槽位后槽位本身对该对象持有强引用。替换槽位时旧值在 GIL 下释放。
- `clear_*`/`reset`（初始化、清空、操作结束）必须释放所有内联与溢出槽位，并把长度归零；不允许留下“长度还在但值是旧对象/空壳”的状态。
- **快照语义**：表达式读取的是上一次受支持写入的快照，不是实例 `__dict__` 的实时视图。用户通过 `Adapter` 等拿到可见 dict 后直接 `context["x"] = ...`，不会改写表达式槽位；当前实现也是这一语义（owned 槽位不受 dict 改写影响）。如果未来要支持回调写值，必须提供同时更新 dict 与槽位的正式 API，而不是让回调直接改 dict。
- **Element/Index**：目标用循环帧的虚拟槽位 + RAII 绑定，不再把临时下标写进用户字段槽位；如果过渡期仍写真实槽位，必须 owned clone 并在退出时恢复快照。超过 CPython 小整数缓存的整数（例如 300）是必测用例，不能用“小整数不会释放”的假设掩盖生命周期错误。

### 3.3 EvalView（不逃逸的瞬时视图）

对于循环每轮绑定的临时值，owned 写入是正确但可能多两次引用计数操作。目标可选：

```rust
struct EvalView<'a> {
    base: &'a EnvFrame,
    overlay: SmallVec<[(SlotId, Bound<'a, PyAny>); 2]>,
}
```

- overlay 的值借用自当前调用栈（循环局部变量、临时 PyLong），并与 `base` 共用同一个 `'a`；Rust 借用检查把它约束在本次求值内。`EvalView` 不可保存、不可返回、不可放入 Context 的长期字段。
- 没有 overlay 时继续用 owned 写入即可保证安全；因此 EvalView 是 P2 性能选项，不是正确性依赖。详见[表达式设计](expressions.md)。

## 4. GC 与编译产物/类生命周期

### 4.1 CPython GC 的事实

CPython 的循环 GC 只能遍历实现了 GC 协议（`Py_TPFLAGS_HAVE_GC` + `tp_traverse`/`tp_clear`）的对象。PyO3 pyclass 若没有定义 `__traverse__`/`__clear__`，即使它持有任意 `Py<T>`，CPython 也不会把它当作 GC 节点。Rust 侧看起来有强引用环时，CPython 无法发现并回收它。

当前实现的相关强边（已核实）：

```text
用户类 X ── _construct_compiled ──► CompiledSchema
                                         ├─ cls ─────────────► X（Py<PyType>）
                                         └─ root: Node
                                              └─ StructNode.cls ─► X
                                              └─ StructRefNode.cls ─► 另一个类
                                                   └─ schema_cache: OnceLock<Py<CompiledSchema>> ─► 内层 schema（首次解析后）
```

`CompiledSchema`/节点当前没有 GC 协议接入。动态创建的用户类即使外部引用全部删除，仍可能被环保活；`gc.collect()` 看不到它。

### 4.2 目标：拆掉环，而不是靠 GC 兜底

1. **执行计划与用户类解耦**。`ExecutionPlan`/节点只描述“如何执行”和“需要哪些编译期元数据”，不持有用户类的强引用；类身份在实例化入口由调用帧提供（例如 `cls.parse(...)` 把类作为 `ClassToken` 传给 Rust，或句柄弱引用类）。
2. **类 → 句柄强，句柄 → 类弱**。用户类持有 `CompiledSchema` 句柄；句柄保存 `Arc<ExecutionPlan>` 与类的弱引用/类型键。没有 `handle → class → handle` 的强环。`StructRef` 用 `TypeRef`（弱引用或类型键）经 `SchemaResolver` 解析为计划；不要在节点里长期保存 `Py<CompiledSchema>` 的 `OnceLock` 缓存。
3. **解析器缓存弱/可清理**。`SchemaResolver` 的映射缓存不能成为新的强根。解析可在编译期完成的无前向引用场景直接连好；需要延迟解析时，在调用期解析并仅缓存弱引用/计划身份，GC 后重新解析或报未解析。
4. **无法拆环的 pyclass 才上 GC 协议**。如果某个 pyclass 必须持有可回指它的强引用（例如用户对象字段与计划之间），该 pyclass 必须实现 `__traverse__` 与 `__clear__`，并明确哪些缓存可在清理时释放。对共享的不可变计划使用 `__clear__` 要特别小心：不能从一个实例清空所有共享者仍在用的数据；优先用弱引用/外部注册表消除环。
5. **计划不可变、可共享**。用 `Arc<ExecutionPlan>` 共享；`#[pyclass(frozen)]` 只读暴露。并发调用（GIL 约束下）不依赖“先 clone 一份计划”才能安全。

目标形状（示意）：

```rust
pub struct ExecutionPlan {           // class-agnostic；不持有 Py<PyType>
    root: Node,
    fields: Box<[FieldPlan]>,
    summary: PlanSummary,            // uses_expr, env 摘要, static_size…
}

#[pyclass(frozen, name = "CompiledSchema", module = "neoconstruct")]
pub struct CompiledSchema {
    plan: Arc<ExecutionPlan>,
    // 类本身不在此处强持有：由调用入口传入类，或保存 Python weakref
}
```

**生命周期走查（目标）**：定义类 X → 收集字段 → 编译得到 `Arc<ExecutionPlan>` → 把句柄存到 X 的类属性。调用 `X.parse` 时入口把 X 作为类令牌传入；嵌套引用经 resolver 找到内层计划并用内层类令牌实例化。删除所有外部对 X 的引用后，X 与句柄之间没有强环，二者可被回收；resolver 的弱缓存随之为空。**验证测试**：动态创建类 → 取 `weakref.ref(X)` → 删除强引用与类属性可达路径 → `gc.collect()` 多次 → `ref() is None`；嵌套/循环引用同样覆盖。当前实现尚未接入这条路径（见第 8 节）。

## 5. FFI 边界、用户回调与错误

### 5.1 入口与职责

| 入口 | 职责 | 不做什么 |
|------|------|----------|
| `compile_schema(...)` | 校验并编译描述符/表达式为计划，返回句柄 | 不解析字节、不执行用户回调 |
| `CompiledSchema._parse_raw(data)` | 创建 parse 流/Context/Path，执行计划，返回对象 | 不重新编译 schema |
| `CompiledSchema._build_raw(obj)` | 创建 build 流/Context/Path，执行计划，返回 bytes | 同上 |
| `CompiledSchema._init_defaults()` | 把编译期默认值三态交给 Python dataclass 配置 | 不反向决定字段语义 |
| `version()` 等辅助入口 | 元信息/调试 | 不参与语义 |

公开 `StructMixin.parse/build` 只调用上述入口一次；编译触发在类定义时发生，热路径不重新收集字段或重新编译。用户回调会在执行内部导致额外的 Rust→Python 调用，这是允许且被计量的，不属于“入口多次”。

### 5.2 用户回调必须经 `call_user`

目标把“调用 Python 用户代码 → 分类 `PyErr`”收敛成一个函数；节点代码不应各自决定什么异常算什么类别：

```rust
fn call_user<T>(
    py: Python<'_>,
    site: CallSite,             // Adapter decode/encode、post_init、hashfunc…
    path: &Path,
    f: impl FnOnce() -> PyResult<T>,
) -> Result<T, ConstructError> {
    f().map_err(|e| user_pyerr_to_construct(e, py, site, path))
}

fn user_pyerr_to_construct(e: PyErr, py: Python<'_>, site: CallSite, path: &Path) -> ConstructError {
    match classify_user_pyerr(&e, py) {        // ExplicitError / CancelParsing：按类对象身份识别
        Some(control) => control,               // 保持控制流语义，不包成 Generic/Checksum
        None => ConstructError::from_user_site(e, site, path), // 带 site/path 的普通错误；保留 cause
    }
}
```

- 分类依据是异常类的身份（与 Python 侧异常类对象一致），不是异常消息子串；消息文本不能驱动控制流。
- `ExplicitError` 必须透传到 `Select`/`Peek` 等容错节点（它们不得吞掉）；`CancelParsing` 的最终去向由入口策略决定（当前 parse 顶层返回 `None`，build 照常传播异常；迁移不改该公开行为）。
- 其他用户异常（`ValueError`、`KeyError`、`OSError` 等）包装成调用点合适的 `ConstructError` 类别，并带字段 path 与调用点信息；原始异常链应保留，而不是只拼进字符串。这样调用方能找到被包装的原始异常。
- 目标**所有可能执行用户代码**的 Rust→Python 调用都走这一入口：`Adapter._decode/_encode`、`__post_init__`、`Checksum` 的自定义 `hashfunc`、`NamedTuple` 的 factory、`EnumInteger` 构造、`Hex`/`HexDump` 的格式化对象调用、读取用户对象属性（`getattr` 可能触发用户 `__getattr__`/property）、`Probe` 的 `print` 等。内部纯 CPython 内置类型转换（如 `int.from_bytes` 的参数错误）可以走更窄的错误映射，但也不应绕过控制流异常的保真检查。

**回调清单与当前状态（迁移用）**

| 调用点 | 谁在调用 | 现状（已核实） | 目标 |
|--------|----------|----------------|------|
| `AdapterCallbackNode` 的 `_decode`/`_encode` | 用户 `Adapter` | 已用 `classify_user_pyerr`（作为参考形态） | 改走 `call_user`，保持语义 |
| `StructNode` 的 `__post_init__` | 用户 dataclass 钩子 | 已分类 `ExplicitError`/`CancelParsing` | 改走 `call_user` |
| `Checksum` 的自定义 `hashfunc` | 用户可调用对象 | `call1(...).map_err(ConstructError::Checksum)`（`src/nodes/checksum.rs`） | 经 `call_user`，不把控制流异常变普通校验错 |
| `NamedTuple` 的 `factory` | 用户/`collections.namedtuple` | `call(...).map_err(ConstructError::NamedTuple)`（`src/nodes/named_tuple.rs`） | 经 `call_user` |
| `EnumInteger` 构造、`Hex`/`HexDump` 的 Python 对象调用 | 内部辅助类 | 许多位置直接 `map_err(Generic/...)`（`src/nodes/enum_node.rs`、`src/nodes/hex.rs`、`src/nodes/hex_dump.rs`） | 统一经边界；保留原始异常链 |
| build 时读取用户属性（`getattr`） | 用户对象/property | 包装成 `Generic`（`src/nodes/struct_node.rs` 的 `ValueKind` 分支） | 经 `call_user`，用户属性抛出的语义异常不丢 |
| parse/build 顶层 | 用户异常出口 | parse 顶层捕获 `CancelParsing` 返回 `None`；build 传播 | 入口策略集中，不分散到节点 |

### 5.3 无 panic 与无半成品错误

- 用户输入、可失败的 Python 调用、`getattr`/dict 访问、数值转换都返回 `Err`，不得用 `expect`/`unwrap`（仅对内部不可违反的不变量可在 debug 断言中用 `expect`，release 路径也应返回结构化错误）。
- 用户对象的重写方法可能在两次查找间改变行为（例如异常的 `__hash__`/`__eq__`）；不要把“第一次查到了、第二次再 `expect`”当不变量。当前 `Union::build` 已修掉一处此类逻辑，目标把它作为所有节点代码的规则。
- 禁止把 Rust panic 当作错误路径；PyO3 把 panic 变成 `PanicException` 只是最后的安全网，不是 API 语义。
- 错误路径本身也不能 panic：`Drop` 中不调用可能失败的 Python API；释放槽位只做引用计数，不触发用户代码。

### 5.4 导入契约与错误类初始化

- 目标：扩展 `_neoconstruct_core` 是 `import neoconstruct` 的**必需依赖**。扩展缺失、ABI 不匹配或异常类初始化失败时，顶层导入立即失败，错误信息给出构建/安装提示；不再用多层 `try/except ImportError` 把失败推迟到 `field()` 或类定义。
- 当前 `__init__.py`、`_mixin.py` 在扩展缺失时把 `_compile_schema` 置为 `None` 并在类编译时抛 `ConstructError`；`init_exception_classes` 失败只打印警告并回退到 `PyValueError`。目标是 fail-fast 的显式契约，避免出现“模块导入成功、API 半可用、错误类型还降级”的状态。
- 如果未来要提供纯 Python 开发模式，应当是独立的、显式命名的入口或构建配置，而不是主包里的静默降级。

## 6. 安全不变量

| 编号 | 不变量 | 执行点 |
|------|--------|--------|
| S1 | 任何跨调用保存的 Python 引用都是 owned；`Bound` 只活在一次调用内 | 所有权设计/代码评审；Context/节点字段不使用裸指针 |
| S2 | 每次槽位替换/清空/重置都正确释放旧值；操作结束无残留引用 | `EnvFrame`/Context 的 Drop 与重置测试；崩溃/错误早期返回路径 |
| S3 | 表达式读取的值来自 owned 槽位或不逃逸的 `EvalView`；dict 改写不制造悬空 | Context 写入 API 唯一入口；循环 >256 与 Adapter 改写回归 |
| S4 | 不存在 GC 不可见的强引用环；若存在强环，相关 pyclass 实现 GC 协议 | 弱引用 + `gc.collect()` 生命周期测试；边表评审 |
| S5 | 每个用户回调经 `call_user`；控制流异常不降级；原始错误可追溯 | 回调清单测试；Select/Peek/Cancel/Explicit 回归 |
| S6 | 正常错误不 panic；用户数据不触发 `expect`/越界/UB | 错误路径测试；Rust 单测/fuzz 候选；code review 检查 |
| S7 | 扩展缺失或初始化失败时导入立即失败 | 导入/初始化测试（无扩展环境/损坏异常表） |
| S8 | 每次操作的 Context 不复用上一次的可变状态；计划/缓存不可变或弱持有 | 并发/重复调用测试；计划只读评审 |

## 7. 迁移阶段与风险

| 阶段 | 内容 | 退出标准/风险 |
|------|------|----------------|
| **P0（已落地，保持）** | Context 表达式槽位改 owned（内联 16 + overflow）；删裸指针 setter；RepeatUntil Index/Element 用 owned 写入 | 现有 UAF 回归（>256 下标、Element discard、Adapter 改写）已通过；`set_field_at` 微基准约 8.5ns → 20.5ns 的引用计数成本已记录并接受（`EvalView` 不在本轮范围内），后续按基准评估 |
| **P0** | 引入 `call_user` 并迁移 Adapter、`__post_init__` 之外的 `Checksum`/`NamedTuple`/`EnumInteger`/`Hex*`/`getattr` 等回调 | 语义异常跨这些消费者保持类型；原始 cause 可取得；不改变正常错误类别 |
| **P0/P1** | 打破 GC 环：先给当前 pyclass 加可观测的 GC 生命周期测试并确定泄漏范围；再按“计划不持有类 + 弱句柄/`SchemaResolver`”迁移；如保留强边则实现 `__traverse__`/`__clear__` | 动态类弱引用可回收；nested/forward 引用重解析语义正确；不破坏 `OnceLock` 并发一次性语义或把它换成弱可清理缓存 |
| **P1** | 拆 `CompiledSchema`/`StructNode` 的类所有权：实例化由入口传类令牌或弱引用；Context 不再长期借用实例 dict；`SchemaResolver` 在编译期/调用期解析嵌套计划 | 去掉 `schema.rs` ↔ `struct_ref.rs` 的模块环；热路径无类属性查询；测试覆盖前向引用与解析失败 |
| **P1** | 单一编译管线 + fail-fast 导入 | lazy 前向引用仍可用但只走一条管线；无扩展/异常表失败时明确报错；移除 `_cached_descriptors` 这类临时缓存 |
| **P2** | `EvalView` 优化（若基准支持）；`Arc<ExecutionPlan>` 共享；移除遗留的 `OnceLock<Py<CompiledSchema>>` 型缓存 | 性能不退化；不引入新的借用逃逸路径 |

**主要风险**

- **性能回退**：owned 槽位每轮写入多一次 INCREF/DECREF，循环热路径可能受影响。保持正确性优先；只有在基准显示显著成本时才做 `EvalView`，且 overlay 不得逃逸。
- **GC 协议的清理语义**：`__clear__` 会释放共享对象；如果多个句柄共享计划，不能随便清空。优先拆环/弱引用；必须上 GC 时明确所有权边界并测试多个持有者。
- **行为兼容**：错误包装类别、`CancelParsing` 在 build 中的传播、`Select` 不吞 `ExplicitError` 都是公开行为；统一边界不能改变这些语义。以 parity/system/错误测试与[验收标准](../acceptance-criteria.md)为闸门。
- **前向引用**：拆环后的弱解析可能让“类已存在但 schema 未完成”窗口变大；只能通过单一编译管线和明确错误处理，不能重新引入第二套重编译逻辑（见[描述符设计](descriptors-and-extensibility.md)）。
- **异常类初始化**：fail-fast 导入意味着损坏环境下不能“先导入再说”；这是有意的契约变化，需在 API/安装文档中说明。

## 8. 当前实现与目标的差距（已核实）

| 差距 | 当前证据 | 目标 |
|------|----------|------|
| **GC 不可见环** | `CompiledSchema { root, cls: Py<PyType>, … }`；`StructNode` 另持 `cls`；`StructRefNode { cls, schema_cache: OnceLock<Py<CompiledSchema>> }`；用户类 `_construct_compiled` 强引用句柄。源码中没有 `__traverse__`/`__clear__` 或 GC 跟踪接入（`src/schema.rs`、`src/nodes/struct_node.rs`、`src/nodes/struct_ref.rs`） | 计划不持有类；句柄弱引用类或入口传类；`SchemaResolver` 弱缓存；必要时实现 GC 协议 |
| **Context 与实例耦合** | `Context` 的 `fields` 是 `Option<Bound<'py, PyDict>>`，StructNode parse 用 `inject_fields` 借用实例 `__dict__`；表达式值虽已 owned，dict 仍是同一次操作中的值视图（`src/context.rs`、`src/nodes/struct_node.rs`） | Context 自己持有权威槽位；实例 dict 只在 StructNode 边界同步；去掉反向依赖 |
| **错误分类只在部分回调点** | 仅 `adapter_callback.rs` 与 `struct_node.rs` 的 `__post_init__` 调用 `classify_user_pyerr`；`checksum.rs`、`named_tuple.rs`、`enum_node.rs`、`hex.rs` 等直接 `map_err` 成各自错误；`From<PyErr>` 的语义识别被局部 `map_err` 绕过 | 所有回调经 `call_user`；控制流异常统一保留；保留原始异常链 |
| **EvalView 尚未实现** | owned 槽位已落地且安全；没有 overlay 类型。`Sequence`/`Union`/`FocusedSeq` 仍用 `new_child_inherit_expr` 整份复制父槽位（`src/context.rs` 的 `new_child_inherit_expr` 与 `inherit_expr` 字段） | 显式父环境 + 循环虚拟槽位；可选 overlay 作为性能优化 |
| **双编译路径与宽松导入** | `_install_lazy_stubs` 中的 `_retry_compile` 用缓存的描述符重跑表达式编译/`compile_schema`（缺缓存时回退到重新收集）；类上保留 `_cached_descriptors`；`__init__.py` 多处 `try/except ImportError`，`_mixin.py` 把 `_compile_schema` 置 `None`（`python/neoconstruct/_mixin.py`、`__init__.py`） | 一条编译/重试管线；扩展依赖在 import 时显式失败；异常类初始化失败也不静默降级 |
| **模块与缓存边** | `schema.rs` 暴露 `root()` 给 `struct_ref.rs`，两者相互引用；`StructRefNode` 在运行期读 `cls._construct_compiled` 并缓存强引用 | 计划/解析器/运行时分层；解析通过 `SchemaResolver`，不通过用户类属性 |

**已落地的基础**：owned 表达式槽位（内联 16 + overflow，不再截断；`set_field_at` 微基准约 8.5ns → 20.5ns 的引用计数成本已记录）；`RepeatUntil` 的 Index/Element 由 owned 槽位保活（>256、discard=True 场景）；`__post_init__` 已分类语义异常；`Union::build` 已移除重复查找的 `expect`。本轮迁移已落地的范围是 owned 槽位及其调用点；显式 `ExprEnv`/`ExprSite`、`EvalView` overlay、统一 `call_user`、GC 强引用环与构造器注册表仍是后续目标。这些修复证明了方向；目标是把它们变成无法被后续改动破坏的接口和不变量。
