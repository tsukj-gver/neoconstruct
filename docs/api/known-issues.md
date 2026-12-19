# ⚠️ 已知问题（非承诺）

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页记录当前实现中**已确认、但不应被当作长期 API 承诺**的行为：既有能力边界，也有会误导用户或丢失错误语义的已知缺陷。标记为 **⚠️ 已知问题（非承诺）** 的项目不是目标设计；修复后应同步更新本页、[limitations.md](../limitations.md)、[compatibility.md](compatibility.md) 与相应测试。

这里只写用户可观察的行为和当前应对；架构根因与目标设计由架构/设计文档负责。没有标为已知问题的行为，仍按 [struct.md](struct.md)、[descriptors.md](descriptors.md)、[expressions.md](expressions.md)、[errors.md](errors.md)、[macros.md](macros.md) 的契约理解。

<a id="expr-forwarding"></a>
## 1. 表达式透传：部分包装器会丢失 inner 的表达式程序

**⚠️ 已知问题（非承诺）**：下列包装器的 `subcon` 在编译时收到的是空表达式程序，Python 前端虽已收集到外层字段表达式，Rust builder 却丢弃了它：

`Enum`、`FlagsEnum`、`Mapping`、`OneOf`、`NoneOf`、`NamedTuple`。

可观察结果：

```python
@dataclass
class P(StructMixin):
    n: int = field(Byte)
    v: Any = field(Enum(Bytes(n), A=1))
```

类创建时报 `CompilationError`，消息是 `Bytes field has non-constant length but no expression program was provided`。这不是因为用户没有写表达式，而是该包装器编译 inner 时把表达式程序丢掉了；错误归因具有误导性。同样的问题出现在 `FlagsEnum`、`Mapping`、`OneOf`、`NoneOf`，以及 `NamedTuple(..., Sequence(Bytes(n), ...))`。常量形式（如 `Enum(Bytes(2), A=1)`）可以编译，因为 `Bytes` 走常量长度路径。

常见包装器中，`Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、`Select`（**单个**消费者）、`Sequence`、`Union` 分支、`FocusedSeq` 等会把表达式程序继续传给 inner；测试/探针覆盖了其中多种组合，但不要把这个列表外推到任意深层组合。

相关限制：**同一字段内多个同名、不同 ops 的表达式参数**会在编译期报错（例如 `Any = field(Select(Bytes(a), Bytes(b)))` 的两个 `length`）。`Select(Bytes(a), Byte)` 这类只有一个该参数消费者的写法可用；需要多个不同长度时拆成多个字段。这是 [expressions.md](expressions.md#limits) 已描述的扁平参数限制，不是 `Select` 完全不支持表达式。

没有为上述六类包装器保留独立回归测试；以上结果由当前源码和独立探针确认。

<a id="exceptions"></a>
## 2. 异常与控制流：精确类、BaseException 与原因链

**⚠️ 已知问题（非承诺）**：`ExplicitError` / `CancelParsing` 的控制流保真只对**精确类对象**生效。用户子类被视为普通异常：

| 场景 | 当前实际 |
|---|---|
| `class MyExplicit(ExplicitError)` 在 Adapter 回调中抛出，位于字段根 | 被包装为 `GenericConstructError`（`path` 到字段） |
| `class MyExplicit(ExplicitError)` 在 `Select` 候选内抛出 | 被当作候选失败吞掉，尝试下一候选，parse 可能“成功” |
| `class MyCancel(CancelParsing)` 在 Adapter / `__post_init__` 中抛出 | 被包装为 `GenericConstructError`；顶层 `parse` **不会**返回 `None` |
| 精确 `ExplicitError` 在 `Select`/`Peek` 中 | 仍按 [errors.md](errors.md#special-control-flow) 的透传规则处理 |
| 精确 `CancelParsing` 在顶层 parse | 仍返回 `None` |

**BaseException 也会被当普通异常**：在 Adapter、`__post_init__` 等嵌入回调中抛 `KeyboardInterrupt` 或 `SystemExit`，在字段根会变成 `GenericConstructError`；若位于 `Select` 候选内则被吞掉（可能继续匹配下一候选，parse 甚至“成功”）。这不等同于 Python 的 `except Exception` 语义；依赖 Ctrl-C/退出信号中断解析的调用方目前不能假设它们会原样传播。

**普通异常成为 `GenericConstructError` 后没有结构化原因**：`__cause__` 与 `__context__` 都是 `None`，原始异常只出现在消息文本中（如 `Adapter _decode callback failed: ValueError: ...`）。不要依赖 `raise ... from` 或 `exc.__cause__` 遍历原因链；只能解析 `message`/`str(exc)` 或保留自己的外层审计。

**`Select` / `Peek` 会吞掉非精确 `ExplicitError` 的一切失败**，不仅是“长度不匹配”：

- 程序错误（如表达式求值失败、`UnresolvedReference` 等）、普通 Python 异常、`KeyboardInterrupt`/`SystemExit` 都可被当作候选失败；
- `Select` 全部候选失败时只看得到 `SelectError("no subconstruct matched")`，它**不携带候选错误列表/原因链**，原始失败信息丢失；
- `Peek` 的普通失败返回 `None`（不报错），与从未尝试解析不可区分；
- `GreedyRange` 也吞掉子错误（包括精确 `ExplicitError`）并回退终止。

因此不要把 `Select`/`Peek` 当作“只过滤数据类错误”的容错机制，也不要在其中放置必须传播的程序错误或进程控制异常。`Select` 只对精确 `ExplicitError` 立即透传；`Peek` 也一样，但还会吞掉精确 `CancelParsing` 并返回 `None`。

**低优先级一致性说明（不是已承诺契约）**：内核 fast path 抛出的异常 `args` 可能只有 `(message,)`，而用户手工构造或慢路径实例的 `args` 是拼接了 path 的完整字符串。公开契约是异常类、`message`/`path` 与 `str(e)`，不是 `args`/`repr`；不要对 `args` 做精确断言。

**不是缺陷**：`Probe` 在 parse/build 时写 stdout 是其文档化行为（[descriptors.md](descriptors.md#value-control)），不是未声明副作用；只是当前没有注入输出通道的参数。

<a id="context"></a>
## 3. Context：快照、三种形态与失败回滚

**⚠️ 已知问题（非承诺）**：Adapter/`__post_init__` 看到的 `context` 不是一个恒定的“字段字典”，表达式也不一定读它所显示的最新值。

### 3.1 Adapter 修改 context 不更新表达式快照

当 Adapter 的 `_decode` / `_encode` 原地修改 `context["x"] = 99` 时：

- 后续表达式（`Bytes(x)`、`Switch(x, ...)`、`Computed(x + 1)` 等）仍读解析阶段写入的 owned 槽位快照（例如原来的 `2`），不会读到 `99`；
- Python `construct` 2.x 中共享的 context 会读到修改后的值；当前 neoconstruct 与它**不一致**；
- 若 parse 的 `context` 恰好是实例的 `__dict__`（见 3.2），把 `x` 改成 `99` 会让最终实例字段变成 `99`，而表达式仍按 `2` 消费字节，得到自相矛盾的对象。

### 3.2 context 的三种形态

| 场景 | 传给 Adapter 回调的 `context` |
|---|---|
| 该 Struct 没有表达式程序（只有普通原子字段等） | `None`（parse 与 build 都可能） |
| 有表达式程序的 Struct，parse | 正在构造的实例的 `__dict__` **同一个 dict 对象** |
| 有表达式程序的 Struct，build | 独立的 `dict`（不是实例 `__dict__`） |

不要假设回调里 `context` 总是 dict、也总可写；要访问字段时先判断 `context is None`。独立调用 `Adapter.parse/build` 时则是 `dict(kw)`（见 [macros.md](macros.md#adapter)）。

### 3.3 `Select` 失败候选不回滚 context

`Select` 回滚的是流位置，不是 context。失败候选的回调可以先把 `context["x"] = 99`，再抛错让 `Select` 尝试下一候选；最终 parse 成功时，实例中的 `x` 可能是被改写的 `99`，而后面的表达式槽位仍是原值（例如 `Bytes(x)` 读到 7）。结果是实例字段、字节消费和校验逻辑可以互相矛盾。不要在容错候选里修改 context 作为提交状态。

### 3.4 子上下文按名读取看不到外层字段

`Sequence` / `Union` / `FocusedSeq` 等进入子上下文时，表达式通过继承的槽位可以读取外层前序字段；但 `context.get_field(name)` 这类**按名查 dict** 的消费者只看当前层 dict。因此：

- 在 `Sequence(Int8ub, Probe(into="x"))` 里，即使外层 Struct 有 `x`，`Probe(into="x")` 也会打印 `<field x missing>`；
- 在包装器内部用 `Checksum(..., bytesfunc="x")` 引用外层字段名，可能得到 `ChecksumError: bytes field 'x' missing in context`；
- 同一字段的 `Bytes(x)` / `Switch(x, ...)` 等表达式消费者却可能正常工作。

这是当前作用域的已知不一致，不要用“表达式能读，所以按名也能读”推断。`Checksum` 的 `bytesfunc` 应引用同一子上下文能按名取得的 bytes 字段，或改用 `start/end`+外层可求值字段（在当前子层也按表达式槽位读）。

<a id="vm-and-declarations"></a>
## 4. VM、声明协议与静态大小

### 4.1 表达式 VM 的 32 槽上限仅在运行期检查

**⚠️ 已知问题（非承诺）**：表达式程序在 VM 中最多使用 32 个槽位，但类创建时不会拒绝超限表达式。嵌套较深的表达式树（例如把 `1 + (... + x)` 右结合嵌套 40 层并由 `Bytes(expr)` 消费）会**编译成功**，首次 parse 才抛 `GenericConstructError`，消息含 `max_stack ... exceeds VM_STACK_SLOTS 32`；不是 `CompilationError`，也不是不会发生的运行期资源问题。当前没有编译期深度提示；保持表达式浅层，或拆成多个 `Computed` 字段。

### 4.2 漏写 `@dataclass` 可静默编译

**⚠️ 已知问题（非承诺）**：`@dataclass` 是文档要求的声明方式，但当前不会强制检查。把 `@dataclass` 漏掉时类仍可完成编译，`Cls.parse(bytes)` 与实例 `.build()` 可用；但字段属性是 `dataclasses.Field` 对象、没有生成的 `__init__`，直接 `Cls(...)` 会 `TypeError`，也没有正常的 `repr`/`eq`。不要依赖无装饰器类作为受支持模式；请始终加 `@dataclass`。

### 4.3 `InitVar` / 带参 `__post_init__` 不支持

**⚠️ 已知问题（非承诺）**：parse 直接填充实例，随后无参调用 `__post_init__()`；`@dataclass` 的 `InitVar` 与带参 `__post_init__(self, initvar)` 不会在 parse 通路获得参数，运行期报 `GenericConstructError`，消息为 `__post_init__` 的 `TypeError: missing ... positional argument`。这在类定义/编译期没有提示。不要把 `InitVar` 当解析参数；在 parse 后计算时使用无参 `__post_init__` 或 `rfield(Computed(...))`。

### 4.4 没有公共 `sizeof`；含嵌套 StructMixin 时静态大小不可用

**⚠️ 已知问题（非承诺）**：没有公开的 `.sizeof()`/`sizeof()` API；`SizeofError` 是预留异常面。内部 `sizeof` 实现不接收 Python GIL，因此嵌套 `StructMixin`（`StructRef`）的静态大小求值总是失败；含嵌套用户结构的 schema 拿不到静态大小，构建时无法使用基于静态大小的预分配。当前不把这个“预分配缺失”反映为 parse/build 正确性错误；需要大小请自行按协议计算或记录 `Tell` 前后位置。

### 4.5 `Bytes(2)` 这类常量参数也是表达式程序

**⚠️ 已知行为（当前实现，非承诺）**：`Bytes` 的长度参数（包括常量 `Bytes(2)`）会被登记成一条 `Const` 表达式程序，而不是纯常量快路径。其直接后果：

- 该字段在 `__init__` 中是 keyword-only、默认 `None`（`kw_only=True, default=None`），不会像普通 `field(Int8ub)` 那样作为必需 positional 参数出现；
- 缺少值时错误推迟到 build 的 `FieldValueMissingError`；
- 整个 Struct 被标记为“含表达式”，parse/build 会走表达式槽位路径，Adapter 回调的 `context` 也从 `None` 变成 dict（见 §3.2）。

这不是“可以用 `None` 自动生成两个零字节”的承诺；需要明确 `payload` 值时请显式传入，或不要省略字段。`Array(2, ...)` / `Aligned(4, ...)` 等采用常量快速路径的构造器不一定有同样表现，不要从 `Bytes(2)` 外推；按实际构造器和 [struct.md](struct.md#value-resolution) 判断。

### 4.6 `EnumInteger` / `EnumIntegerString` 有两份内部定义

**⚠️ 已知问题（低影响，非公开 API）**：`neoconstruct._descriptors` 与 `neoconstruct._internals` 各自定义了一份 `EnumInteger` / `EnumIntegerString`。`Enum` 命中时返回 `_descriptors.EnumIntegerString`，未命中 fallback 是 `_internals.EnumInteger`；两者不是同一类对象，`isinstance` 用一个模块的类检查另一个模块的结果会为假。当前这些类型都**未从 `neoconstruct.__all__` 导出**，用户不应导入或依赖它们；`int(obj)`、字符串比较、`.intvalue` 的公开行为仍按 [descriptors.md](descriptors.md#mapping) 执行。

<a id="interfaces"></a>
## 5. 扩展接口与前向引用

### 5.1 Adapter 独立调用与嵌入字段是两套语义

**⚠️ 已知限制**：`Adapter.parse/build` 的独立入口只对同时具有 `.parse`/`.build` 的 `subcon` 可用（另一个 Adapter 或 Struct 类）；它直接把 `**kw` 传给 `subcon`，故障/取消/验证异常的包装也与嵌入 Rust 字段不同。嵌入 Struct 时走 native 回调路径：`context` 可能为 `None`，普通异常被包成 `GenericConstructError`，`Validator` 的失败也会在回调边界被包装。两条路径不要互相类比；详见 [macros.md](macros.md#adapter) 和上述异常/context 边界。另：目标设计中的 [DEC-12](../architecture.md) 将独立描述符 `parse`/`build` 明确划出支持面，只保留 `StructMixin`/`BitStructMixin` 入口与嵌入式 Adapter 回调；当前的两套语义是待移除的过渡行为，不应视为长期承诺。

### 5.2 前向引用/延迟编译当前没有生产触发路径

**⚠️ 已知状态（非承诺）**：`UnresolvedReferenceError` 和延迟编译桩是保留机制，但当前公开类体语法不能表达“引用尚未定义的类”（会先得到 Python `NameError`），`compile_schema` 的正常生产路径也不会产生该错误。现有延迟桩测试通过 monkeypatch 伪造该异常。不要依赖前向引用、自引用或“先写名字、稍后补定义”的写法；请先定义被引用的类，再用组合嵌套。

<a id="lifecycle"></a>
## 6. 生命周期：动态定义的结构类不能保证被 GC 回收

**⚠️ 已知问题（非承诺）**：`StructMixin` 编译产物（`CompiledSchema`）与用户类/嵌套 `StructRef`/Adapter bound method 之间形成 PyO3 强引用环，而该对象未实现 CPython GC 的 traverse/clear。实测在函数内临时定义的结构类，删除外部引用并多次 `gc.collect()` 后仍存活；`AlignedStruct` 批量生成以及含 Adapter 字段的类同样会累积。长期进程/测试/按需生成 schema 的场景不要假设类会被释放；这是当前资源限制，不是可依赖的缓存行为。

<a id="not-bugs"></a>
## 7. 不属于缺陷的已文档化行为

- `Probe` 写 stdout 是它的用途，见上；需要安静调试时暂时移除探针。
- 解析成功不要求消费全部输入；需要 EOF 断言时显式 `rfield(Terminated)`。
- `GreedyRange` 在子解析失败或 EOF 时正常结束（这是容器语义）；`RepeatUntil` 的 EOF 才是错误。
- `CString(consume=...)` 当前被忽略、`FlagsEnum(*merge)` 只展开 dict、`Union(parsefrom=表达式)` 被拒绝等，均见 [compatibility.md](compatibility.md) 与对应构造器页。
- 异常 `args`/`repr` 的路径差异仅是低优先级一致性事项；不要按它写契约断言。
