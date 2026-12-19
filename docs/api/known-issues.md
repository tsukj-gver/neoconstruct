# ⚠️ 已知问题（非承诺）

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页记录当前实现中**已确认、但不应被当作长期 API 承诺**的行为：既有能力边界，也有会误导用户或丢失错误语义的已知缺陷。标记为 **⚠️ 已知问题（非承诺）** 的项目不是目标设计；修复后应同步更新本页、[limitations.md](../limitations.md)、[compatibility.md](compatibility.md) 与相应测试。标注 **✅ 已修复** 的小节保留编号以便追溯，描述当前已验收行为及其测试证据。

本页仅记录用户可观察的行为与当前应对方式；架构根因与目标设计由架构/设计文档负责。没有标为已知问题的行为，仍按 [struct.md](struct.md)、[descriptors.md](descriptors.md)、[expressions.md](expressions.md)、[errors.md](errors.md)、[macros.md](macros.md) 的契约理解。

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

类创建时报 `CompilationError`，消息是 `Bytes field has non-constant length but no expression program was provided`。原因不是用户未写表达式，而是该包装器编译 inner 时丢弃了表达式程序；错误归因具有误导性。同样的问题出现在 `FlagsEnum`、`Mapping`、`OneOf`、`NoneOf`，以及 `NamedTuple(..., Sequence(Bytes(n), ...))`。常量形式（如 `Enum(Bytes(2), A=1)`）可以编译，因为 `Bytes` 走常量长度路径。

常见包装器中，`Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、`Select`（**单个**消费者）、`Sequence`、`Union` 分支、`FocusedSeq` 等会把表达式程序继续传给 inner；测试/探针覆盖了其中多种组合，但不应将该列表外推到任意深层组合。

相关限制：**同一字段内多个同名、不同 ops 的表达式参数**会在编译期报错（例如 `Any = field(Select(Bytes(a), Bytes(b)))` 的两个 `length`）。`Select(Bytes(a), Byte)` 这类只有一个该参数消费者的写法可用；需要多个不同长度时应拆分为多个字段。这是 [expressions.md](expressions.md#limits) 已描述的扁平参数限制，不是 `Select` 完全不支持表达式。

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

**普通异常成为 `GenericConstructError` 后没有结构化原因**：`__cause__` 与 `__context__` 都是 `None`，原始异常只出现在消息文本中（如 `Adapter _decode callback failed: ValueError: ...`）。不应依赖 `raise ... from` 或 `exc.__cause__` 遍历原因链；只能解析 `message`/`str(exc)` 或在外层保留审计记录。

**`Select` / `Peek` 会吞掉非精确 `ExplicitError` 的一切失败**，不仅是“长度不匹配”：

- 程序错误（如表达式求值失败、`UnresolvedReference` 等）、普通 Python 异常、`KeyboardInterrupt`/`SystemExit` 都可被当作候选失败；
- `Select` 全部候选失败时只看得到 `SelectError("no subconstruct matched")`，它**不携带候选错误列表/原因链**，原始失败信息丢失；
- `Peek` 的普通失败返回 `None`（不报错），与从未尝试解析不可区分；
- `GreedyRange` 也吞掉子错误（包括精确 `ExplicitError`）并回退终止。

因此不应将 `Select`/`Peek` 视为“只过滤数据类错误”的容错机制，也不应在其中放置必须传播的程序错误或进程控制异常。`Select` 只对精确 `ExplicitError` 立即透传；`Peek` 也一样，但还会吞掉精确 `CancelParsing` 并返回 `None`。

**低优先级一致性说明（不是已承诺契约）**：内核 fast path 抛出的异常 `args` 可能只有 `(message,)`，而用户手工构造或慢路径实例的 `args` 是拼接了 path 的完整字符串。公开契约是异常类、`message`/`path` 与 `str(e)`，不是 `args`/`repr`；不应对 `args` 做精确断言。

**不是缺陷**：`Probe` 在 parse/build 时写 stdout 是其文档化行为（[descriptors.md](descriptors.md#value-control)），不是未声明副作用；只是当前没有注入输出通道的参数。

<a id="context"></a>
## 3. Context：快照、三种形态与失败回滚

**⚠️ 已知问题（非承诺）**：Adapter/`__post_init__` 看到的 `context` 不是一个恒定的“字段字典”，表达式也不一定读取其显示的最新值。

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

不应假设回调中 `context` 总是 dict 且总是可写；访问字段前应先判断 `context is None`。独立调用 `Adapter.parse/build` 时则是 `dict(kw)`（见 [macros.md](macros.md#adapter)）。

### 3.3 `Select` 失败候选不回滚 context

`Select` 回滚的是流位置，不是 context。失败候选的回调可以先把 `context["x"] = 99`，再抛错让 `Select` 尝试下一候选；最终 parse 成功时，实例中的 `x` 可能是被改写的 `99`，而后面的表达式槽位仍是原值（例如 `Bytes(x)` 读到 7）。结果是实例字段、字节消费和校验逻辑可以互相矛盾。不应在容错候选中修改 context 作为提交状态。

### 3.4 子上下文按名读取看不到外层字段

`Sequence` / `Union` / `FocusedSeq` 等进入子上下文时，表达式通过继承的槽位可以读取外层前序字段；但 `context.get_field(name)` 这类**按名查 dict** 的消费者只看当前层 dict。因此：

- 在 `Sequence(Int8ub, Probe(into="x"))` 里，即使外层 Struct 有 `x`，`Probe(into="x")` 也会打印 `<field x missing>`；
- 在包装器内部用 `Checksum(..., bytesfunc="x")` 引用外层字段名，可能得到 `ChecksumError: bytes field 'x' missing in context`；
- 同一字段的 `Bytes(x)` / `Switch(x, ...)` 等表达式消费者却可能正常工作。

这是当前作用域的已知不一致，不应以“表达式能读”推断“按名也能读”。`Checksum` 的 `bytesfunc` 应引用同一子上下文能按名取得的 bytes 字段，或改用 `start/end`+外层可求值字段（在当前子层也按表达式槽位读）。

<a id="vm-and-declarations"></a>
## 4. VM、声明协议、常量参数与静态大小

### 4.1 表达式 VM 的 32 槽上限仅在运行期检查

**⚠️ 已知问题（非承诺）**：表达式程序在 VM 中最多使用 32 个槽位，但类创建时不会拒绝超限表达式。嵌套较深的表达式树（例如把 `1 + (... + x)` 右结合嵌套 40 层并由 `Bytes(expr)` 消费）会**编译成功**，首次 parse 才抛 `GenericConstructError`，消息含 `max_stack ... exceeds VM_STACK_SLOTS 32`；不是 `CompilationError`，也不是不会发生的运行期资源问题。当前没有编译期深度提示；应保持表达式浅层，或拆分为多个 `Computed` 字段。

### 4.2 缺少 `@dataclass` 的拒绝（✅ 已修复）

`@dataclass` 是必需的声明方式。缺少装饰器时类定义本身仍成功（`__init_subclass__` 先于 `@dataclass` 执行，此时无法区分），但**首次 `parse`/`build` 以带原因的 `CompilationError` 拒绝**（消息含 `缺少 @dataclass`），且类没有生成的 `__init__`/`repr`/`eq`。作为嵌套字段使用时，在外层类编译期即被拒绝。测试：`tests/unit/test_declaration_protocol.py`。

### 4.3 `InitVar` / 带必需参数的 `__post_init__` 在类定义期拒绝（✅ 已修复）

parse 直接填充实例，随后**无参**调用 `__post_init__()`；`@dataclass` 的 `InitVar`（含字符串注解形式）不会在 parse 通路获得参数。当前实现已在**类定义期**以带原因的 `CompilationError` 拒绝：`InitVar` 伪字段、带必需位置参数的 `__post_init__`（含 `staticmethod`/`classmethod`、仅位置参数）、`slots=True`/手写空 `__slots__`。带默认值参数、`*args`/`**kwargs`、无必需参数的 `staticmethod`/`classmethod`/可调用对象的 `__post_init__` 正常可用。parse 后的计算应使用无参 `__post_init__` 或 `rfield(Computed(...))`。测试：`tests/unit/test_declaration_protocol.py`。

### 4.4 没有公共 `sizeof`；含嵌套 StructMixin 时静态大小不可用

**⚠️ 已知问题（非承诺）**：没有公开的 `.sizeof()`/`sizeof()` API；`SizeofError` 是预留异常面。内部 `sizeof` 实现不接收 Python GIL，因此嵌套 `StructMixin`（`StructRef`）的静态大小求值总是失败；含嵌套用户结构的 schema 无法获得静态大小，构建时无法使用基于静态大小的预分配。当前不把这个“预分配缺失”反映为 parse/build 正确性错误；需要大小时应按协议自行计算，或记录 `Tell` 前后位置。

### 4.5 常量长度/计数参数是静态参数；spec 表达式型参数保留站点（✅ 已修复）

静态参数位上的整型常量（`Bytes(2)`、`Array(2, X)`、`BitsInteger(8)`、`PaddedString(4, "utf8")`、`Aligned(4, …)`、`Pointer(0, Bytes(1))` 内层等）**不再生成 `ExprProgram`/站点**：字段保持必需 positional，整个 Struct 不因这类常量走表达式路径（静态场景下 Adapter `context` 仍为 `None`）。

构造器 spec 明确声明的**表达式型参数**（`Default.value`、`Rebuild`/`Computed`/`Check.func`、`IfThenElse`/`StopIf.cond`、`Checksum.start/end`；`RepeatUntil.terminator` 走专门分支）上的整型常量**保留为单条 `Const` 站点**：`Default(Byte, 1)` 的默认值为 `1`（kw_only）；`If(1, Byte)`、`Checksum(start=0, end=2)` 的默认值为 `None`（kw_only）。字段引用形式（`Bytes(count)`、`Array(count, X)`）仍为站点，默认 `None`。

边界：负常量（`Bytes(-1)`）可编译，parse/build 时报 `FieldLengthError`；超出 `usize` 的常量（如 `Bytes(2**100)`）在类编译时报 `CompilationError`（`constant length must be a non-negative integer`）。测试：`tests/integration/test_constant_int_params.py`；默认值矩阵见 [struct.md](struct.md#value-resolution)。

### 4.6 `EnumInteger` / `EnumIntegerString` 单一定义（✅ 已修复）

`EnumInteger` / `EnumIntegerString` 由 `neoconstruct._internals` 单一定义，`neoconstruct._descriptors` 导入并重导出；两个模块中的名字是同一类对象（`is` 为真）。这些类型仍**未从 `neoconstruct.__all__` 导出**，用户不应导入或依赖它们；`int(obj)`、字符串比较、`.intvalue` 的公开行为按 [descriptors.md](descriptors.md#mapping) 执行。测试：`tests/unit/test_enum_integer_identity.py`、`tests/integration/test_enum_integer_single_source.py`。

<a id="interfaces"></a>
## 5. 扩展接口与前向引用

### 5.1 Adapter 独立调用与嵌入字段是两套语义

**⚠️ 已知限制**：`Adapter.parse/build` 的独立入口只对同时具有 `.parse`/`.build` 的 `subcon` 可用（另一个 Adapter 或 Struct 类）；它直接把 `**kw` 传给 `subcon`，故障/取消/验证异常的包装也与嵌入 Rust 字段不同。嵌入 Struct 时走 native 回调路径：`context` 可能为 `None`，普通异常被包成 `GenericConstructError`，`Validator` 的失败也会在回调边界被包装。两条路径不应相互类比；详见 [macros.md](macros.md#adapter) 和上述异常/context 边界。另：目标设计中的 [DEC-12](../architecture.md) 将独立描述符 `parse`/`build` 明确划出支持面，只保留 `StructMixin`/`BitStructMixin` 入口与嵌入式 Adapter 回调；当前的两套语义是待移除的过渡行为，不应视为长期承诺。

### 5.2 前向引用/延迟编译当前没有生产触发路径

**⚠️ 已知状态（非承诺）**：`UnresolvedReferenceError` 和延迟编译桩是保留机制，但当前公开类体语法不能表达“引用尚未定义的类”（会先得到 Python `NameError`），`compile_schema` 的正常生产路径也不会产生该错误。现有延迟桩测试通过 monkeypatch 伪造该异常。**内部可达路径**：仅持有 `CompiledSchema` 而其类已被 GC 回收时，调用内部 `_parse_raw`/`_build_raw` 或经嵌套 `StructRef` 访问会抛结构化的 `UnresolvedReferenceError`（消息含 `no longer alive`），不是悬空访问（见 §6）。不应依赖前向引用、自引用或“先写名字、稍后补定义”的写法；应先定义被引用的类，再以组合方式嵌套。

<a id="lifecycle"></a>
## 6. 生命周期：动态定义的结构类可被 GC 回收（✅ 已修复，最小 BL-02）

`CompiledSchema` 计划对用户类持有弱引用并实现 CPython GC 遍历协议（`gc.is_tracked(schema)` 为真）；未实现 `__clear__`，以保护共享计划。已验收行为：动态定义的 `StructMixin` 类、`AlignedStruct` 生成的类、含 Adapter 字段的类、嵌套/自引用/互相引用的类，以及计划持有任意 Python 对象回指类形成的环，在没有外部强引用时经 `gc.collect()` 可被回收；类仍有实例或子类等引用时不会被提前回收。

**限制**：仅持有 `CompiledSchema`（类已回收）时，内部 `_parse_raw`/`_build_raw` 与嵌套 `StructRef` 抛 `UnresolvedReferenceError`（结构化错误），不会访问悬空对象。长期方案（`ExecutionPlan`/`SchemaResolver`，BL-10）与 CI GC 门禁仍在进行，见 [architecture-evidence.md](../architecture-evidence.md)。测试：`tests/unit/test_gc_class_reclamation.py`。

<a id="not-bugs"></a>
## 7. 不属于缺陷的已文档化行为

- `Probe` 写 stdout 是其用途，见上文；需要无输出调试时可暂时移除探针。
- 解析成功不要求消费全部输入；需要 EOF 断言时显式 `rfield(Terminated)`。
- `GreedyRange` 在子解析失败或 EOF 时正常结束（这是容器语义）；`RepeatUntil` 的 EOF 才是错误。
- `CString(consume=...)` 当前被忽略、`FlagsEnum(*merge)` 只展开 dict、`Union(parsefrom=表达式)` 被拒绝等，均见 [compatibility.md](compatibility.md) 与对应构造器页。
- 异常 `args`/`repr` 的路径差异仅是低优先级一致性事项；不应据此编写契约断言。
