# ⚠️ 已知问题（非承诺）

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页记录当前实现中**已确认、但不应被当作长期 API 承诺**的行为：既有能力边界，也有会误导用户或丢失错误语义的已知缺陷。标记为 **⚠️ 已知问题（非承诺）** 的项目不是目标设计；修复后应同步更新本页、[limitations.md](../limitations.md)、[compatibility.md](compatibility.md) 与相应测试。标注 **✅ 已修复** 的小节保留编号以便追溯，描述当前已验收行为及其测试证据。输入值契约（声明期归一化、运行期归一化门、Mismatch 语义）见 §8。与 Python construct 的差异（有意差异、已知限制、待裁决项）统一登记在 [parity-divergences.md](parity-divergences.md)。

本页仅记录用户可观察的行为与当前应对方式；架构根因与目标设计由架构/设计文档负责。没有标为已知问题的行为，仍按 [struct.md](struct.md)、[descriptors.md](descriptors.md)、[expressions.md](expressions.md)、[errors.md](errors.md)、[macros.md](macros.md) 的契约理解。

<a id="expr-forwarding"></a>
## 1. 表达式站点与包装器 inner（✅ 已修复）

表达式程序按站点（消费者描述符身份 + `site_id`）归属：同一字段内多个同名站点各自独立（`Select(Bytes(a), Bytes(b))`、`Select(Switch(a, ...), Switch(b, ...))` 可用）；`Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 的 inner 表达式站点被保留（如 `Enum(Bytes(n), A=1)`）。旧的“六类包装器丢 inner 表达式 / 同名参数冲突 / 误导性 no expression program”限制已不再成立。规则见 [expressions.md](expressions.md#limits)；测试：[test_bl08_sites.py](../../tests/unit/test_bl08_sites.py)。

仍存在的限制：局部名值类型为 Object 时只能作为 Any 站点的终值或用于 `ToBool`；`Union` 多成员的局部名语义与 `FocusedSeq` 的表达式侧语义未扩展；`Sequence` 成员 `Seek` 的 build 失败（既有）。

<a id="exceptions"></a>
## 2. 异常与控制流：子类、BaseException 与原因链（✅ 已修复）

所有显式用户回调与值归一化经统一边界调用：`ExplicitError`/`CancelParsing` 及其用户子类按 `isinstance` 保真（Control 类）；`KeyboardInterrupt`/`SystemExit` 等非 `Exception` 的 `BaseException` 原样传播（Host 类，不包装、不吞、不参与候选重试）；普通用户异常包装为带 `__cause__`、`call_site`、`path` 的构造错误（User 类）。`Select`/`Peek`/`GreedyRange` 只把 DataMismatch 当候选失败；`SelectError` 只含 base message/`path`/类别（默认不保留候选链，无 `candidates` 属性；[test_select_error_contract.py](../../tests/errors/test_select_error_contract.py)）。顶层 parse 的 `CancelParsing`（含子类）返回 `None`，build 传播。完整规则见 [errors.md](errors.md#special-control-flow)。

值归一化（`call_site="value_normalize"`）遵循同一分类：`__index__`/`__float__`/`__bytes__`/`__buffer__`/`__iter__`/`repr` 等协议内抛出的异常分别为 Host/Control/User；类型不支持（Mismatch）是节点自己的 DataMismatch（可重试），不再出现“unhashable 被当作用户异常”的情况。非精确查找键/值不会触发用户的 `__hash__`/`__eq__`；`Const` 比较两侧要求精确内置。



测试：[test_error_boundary_taxonomy.py](../../tests/errors/test_error_boundary_taxonomy.py)、[test_boundary_value_gate_regressions.py](../../tests/errors/test_boundary_value_gate_regressions.py)、[test_normalize_contract.py](../../tests/errors/test_normalize_contract.py)。旧描述（精确类识别、KBI 被包装/吞、`__cause__` 为 `None`）已不再成立；默认 `SelectError` 不提供候选链（见 [test_select_error_contract.py](../../tests/errors/test_select_error_contract.py)）；有意变更已进入兼容性登记（见 [compatibility.md](compatibility.md)）。

<a id="context"></a>
## 3. Context：单一权威、只读快照与事务回滚（✅ 已修复）

当前行为（规范见 DEC-10 与[所有权设计](../design/ownership-and-ffi.md)）：

- **单一权威**：表达式槽位（`EnvFrame` owned 槽位）是编译消费者的唯一权威值；实例属性与 Adapter 可见映射都是它的单向投影，不会与槽位分叉。
- **只读快照**：Adapter 回调收到的 `context` 在所有路径（无/有表达式、parse/build）都是同一种只读 `MappingProxyType` 快照（公开别名 `ContextView`；从不为 `None`），内容为当前已可见字段的权威值；写入 `context[...]` 抛 `TypeError`（经回调边界分类为 User）。`Probe()` 不带 `into` 时打印的也是该只读快照。这是与 Python construct 的有意差异（construct 传递可写共享 dict）；写 context 不再是影响表达式的途径。
- **候选事务**：`Select`/`Peek`/`GreedyRange` 的每个候选/迭代是事务：以 DataMismatch 失败时回滚流位置与本候选的 Context 副作用后再重试/返回/终止；Control/Host/User/Program 类错误传播前同样回滚；`Peek` 成功时也回滚。`StopField` 穿过 `Select` 在提交后传播，`Peek` 不吞 `StopField`，`GreedyRange` 每迭代遇 `StopField`/DataMismatch 回滚后 seek 并结束。嵌套事务的撤销记录合并；无表达式 Struct 的占位上下文为 no-op。
- **编译期按名解析**：`Probe(into=...)`、`Checksum(bytesfunc=...)` 的字段名在**编译期**解析为宿主字段槽位（`ResolvedRef::Frame`）或包装器局部字段（`ResolvedRef::Local`）；`Switch` 的键是表达式程序（`SwitchKey::IntExpr`/`ConstInt`），不走按名解析：可见性为宿主 Struct 的前序字段加 `Sequence`/`Union`/`FocusedSeq` 等当前包装器的局部字段；名字缺失、宿主与局部同名（或多层局部同名）产生歧义、引用前向字段或 WO 字段 → `CompilationError`；嵌套 `StructMixin` 的字段不能按名跨层引用（StructRef 隔离）。`Checksum(bytesfunc=...)` 仍只是字段名字符串（不是 callable），其值须为 bytes-like。

有意行为变化：`Probe(into=...)`/`Checksum(bytesfunc=...)` 引用不存在的字段从运行期 `<field ... missing>`/`ChecksumError: ... missing in context` 改为**编译期 `CompilationError`**；Adapter 回调写 context 从“静默无效/写穿”改为 `TypeError`。

已知限制：`GreedyRange` 迭代内的 `Index()` 表达式当前不可用（既有 Index 语义限制）。测试：[test_context_view.py](../../tests/unit/test_context_view.py)、[test_context_transactions.py](../../tests/unit/test_context_transactions.py)、[test_context_by_name_resolution.py](../../tests/unit/test_context_by_name_resolution.py)。

<a id="vm-and-declarations"></a>
## 4. VM、声明协议、常量参数与静态大小

### 4.1 表达式 VM 的 32 槽上限（✅ 已修复：类创建期拒绝）

**✅ 已修复**：`load_site_program` 在类创建期检查 `max_stack > VM_STACK_SLOTS`（32），超限抛带字段/站点的 `CompilationError`（例如右结合 40 层 `1 + (... + x)` 由 `Bytes(expr)` 消费）；32 操作数可编译运行，33/40 操作数拒绝，左嵌套 64 操作数栈深浅仍通过。历史基线：曾可编译成功，首次 parse 才抛 `GenericConstructError`（`max_stack ... exceeds VM_STACK_SLOTS 32`）。回归：`tests/unit/test_bl08_sites.py`；仍应按表达式复杂度拆分，但超限不会留到运行期。

### 4.2 缺少 `@dataclass` 的拒绝（✅ 已修复）

`@dataclass` 是必需的声明方式。缺少装饰器时类定义本身仍成功（`__init_subclass__` 先于 `@dataclass` 执行，此时无法区分），但**首次 `parse`/`build` 以带原因的 `CompilationError` 拒绝**（消息含 `缺少 @dataclass`），且类没有生成的 `__init__`/`repr`/`eq`。作为嵌套字段使用时，在外层类编译期即被拒绝。测试：`tests/unit/test_declaration_protocol.py`。

### 4.3 `InitVar` / 带必需参数的 `__post_init__` 在类定义期拒绝（✅ 已修复）

parse 直接填充实例，随后**无参**调用 `__post_init__()`；`@dataclass` 的 `InitVar`（含字符串注解形式）不会在 parse 通路获得参数。当前实现已在**类定义期**以带原因的 `CompilationError` 拒绝：`InitVar` 伪字段、带必需位置参数的 `__post_init__`（含 `staticmethod`/`classmethod`、仅位置参数）、`slots=True`/手写空 `__slots__`。带默认值参数、`*args`/`**kwargs`、无必需参数的 `staticmethod`/`classmethod`/可调用对象的 `__post_init__` 正常可用。parse 后的计算应使用无参 `__post_init__` 或 `rfield(Computed(...))`。测试：`tests/unit/test_declaration_protocol.py`。

### 4.4 没有公共 `sizeof`；内部静态大小支持静态嵌套

没有公开的 `.sizeof()`/`sizeof()` API（DEC-15，公共 API 仍不开放）；`SizeofError` 是预留异常面。内部 `sizeof` 已改为 `Construct::sizeof(py, ctx)`（可访问 Python 上下文）：**静态嵌套** `StructMixin`（`StructRef` 读取对方当前 schema）的静态大小可算，`Bytewise(StructRef)`（如 16 bit）、`Array(Const 3, StructRef)`（= 6 字节）等原先失败的组合现在可算（有意变化）；未知/动态长度/表达式驱动/递归引用仍返回 `Sizeof` 错误。外层类的 `static_size` 是**编译期缓存**，不会因内层类重新编译而刷新（既有语义，与 parse/build 的执行树根缓存路径不同）。历史基线：旧实现 `sizeof` 不接收 GIL、嵌套 `StructRef` 恒失败。需要大小时仍应按协议自行计算，或记录 `Tell` 前后位置。

### 4.5 常量长度/计数参数是静态参数；spec 表达式型参数保留站点（✅ 已修复）

静态参数位上的整型常量（`Bytes(2)`、`Array(2, X)`、`BitsInteger(8)`、`PaddedString(4, "utf8")`、`Aligned(4, …)`、`Pointer(0, Bytes(1))` 内层等）**不再生成 `ExprProgram`/站点**：字段保持必需 positional，整个 Struct 不因这类常量走表达式路径（Adapter `context` 仍是同形态只读快照）。

构造器 spec 明确声明的**表达式型参数**（`Default.value`、`Rebuild`/`Computed`/`Check.func`、`IfThenElse`/`StopIf.cond`、`Checksum.start/end`；`RepeatUntil.terminator` 走专门分支）上的整型常量**保留为单条 `Const` 站点**：`Default(Byte, 1)` 的默认值为 `1`（kw_only）；`If(1, Byte)`、`Checksum(start=0, end=2)` 的默认值为 `None`（kw_only）。字段引用形式（`Bytes(count)`、`Array(count, X)`）仍为站点，默认 `None`。

边界：负常量（`Bytes(-1)`）可编译，parse/build 时报 `FieldLengthError`；超出 `usize` 的常量（如 `Bytes(2**100)`）在类编译时报 `CompilationError`（`constant length must be a non-negative integer`）。测试：`tests/integration/test_constant_int_params.py`；默认值矩阵见 [struct.md](struct.md#value-resolution)。

### 4.6 `EnumInteger` / `EnumIntegerString` 单一定义（✅ 已修复）

`EnumInteger` / `EnumIntegerString` 由 `neoconstruct._internals` 单一定义，`neoconstruct._descriptors` 导入并重导出；两个模块中的名字是同一类对象（`is` 为真）。这些类型仍**未从 `neoconstruct.__all__` 导出**，用户不应导入或依赖它们；`int(obj)`、字符串比较、`.intvalue` 的公开行为按 [descriptors.md](descriptors.md#mapping) 执行。测试：`tests/unit/test_enum_integer_identity.py`、`tests/integration/test_enum_integer_single_source.py`。

<a id="interfaces"></a>
## 5. 扩展接口与前向引用

### 5.1 Adapter 独立调用统一拒绝（✅ 已实现 DEC-12）

`Adapter`/`SymmetricAdapter`/`Validator`/`AdapterDescriptor` 及用户子类**不支持独立 `parse`/`build`**：直接调用无条件抛 `TypeError`（消息含类型名与嵌入 `StructMixin` 的示例）；唯一受支持用法是嵌入 `StructMixin` 字段：`x: int = field(MyAdapter(Int8ub))`。嵌入 Struct 时走 native 回调路径：`context` 为只读 `MappingProxyType` 快照（`ContextView`，四路径一致、从不为 `None`；写入抛 `TypeError`），普通异常被包成 `GenericConstructError`，`Validator` 的失败也会在回调边界被包装。旧的“独立入口仅当 subcon 有 `.parse`/`.build` 时可用、独立 context 为 `dict(kw)`、独立路径异常直接传播”已不再成立。详见 [macros.md](macros.md#adapter)。

### 5.2 前向引用/延迟编译当前没有生产触发路径

**⚠️ 已知状态（非承诺）**：`UnresolvedReferenceError` 和延迟编译桩是保留机制，但当前公开类体语法不能表达“引用尚未定义的类”（会先得到 Python `NameError`），`compile_schema` 的正常生产路径也不会产生该错误。现有延迟桩测试通过 monkeypatch 伪造该异常。**内部可达路径**：仅持有 `CompiledSchema` 而其类已被 GC 回收时，调用内部 `_parse_raw`/`_build_raw` 或经嵌套 `StructRef` 访问会抛结构化的 `UnresolvedReferenceError`（消息含 `no longer alive`），不是悬空访问（见 §6）。不应依赖前向引用、自引用或“先写名字、稍后补定义”的写法；应先定义被引用的类，再以组合方式嵌套。

<a id="lifecycle"></a>
## 6. 生命周期：动态定义的结构类可被 GC 回收（✅ 已修复，最小 GC 生命周期修复）

`CompiledSchema` 计划对用户类持有弱引用并实现 CPython GC 遍历协议（`gc.is_tracked(schema)` 为真）；未实现 `__clear__`，以保护共享计划。已验收行为：动态定义的 `StructMixin` 类、`AlignedStruct` 生成的类、含 Adapter 字段的类、嵌套/自引用/互相引用的类，以及计划持有任意 Python 对象回指类形成的环，在没有外部强引用时经 `gc.collect()` 可被回收；类仍有实例或子类等引用时不会被提前回收。

**限制**：仅持有 `CompiledSchema`（类已回收）时，内部 `_parse_raw`/`_build_raw` 与嵌套 `StructRef` 抛 `UnresolvedReferenceError`（结构化错误），不会访问悬空对象。不可变 `ExecutionPlan`、唯一 owner 句柄与 `SchemaResolver` 弱解析已落地；发布/重编译写点在成功后发布新计划、失败时恢复旧句柄并重新发布；入口可选类令牌拒绝异类/已重编译旧句柄。GIL 约束下的并发 parse/build、Adapter 重入与共享计划 GC 已有门禁（`tests/unit/test_plan_concurrency.py`、`tests/unit/test_plan_shared_gc.py`）；仅覆盖 GIL 约束，不承诺 free-threaded Python。`_construct_compiled` 是编译器内部属性：直接 `setattr`/删除不属于受支持写点，不保证立即生效（请通过正常类定义或重编译发布计划）。见 [architecture-evidence.md](../architecture-evidence.md)。测试：`tests/unit/test_gc_class_reclamation.py`、`tests/unit/test_plan_owner.py`、`tests/unit/test_plan_token.py`、`tests/unit/test_plan_recompile.py`、`tests/unit/test_plan_concurrency.py`、`tests/unit/test_plan_shared_gc.py`。

<a id="not-bugs"></a>
## 7. 不属于缺陷的已文档化行为

- `Probe` 写 stdout 是其用途，见上文；需要无输出调试时可暂时移除探针。
- 解析成功不要求消费全部输入；需要 EOF 断言时显式 `rfield(Terminated)`。
- `GreedyRange` 在子解析失败或 EOF 时正常结束（这是容器语义）；`RepeatUntil` 的 EOF 才是错误。
- `CString(consume=...)` 当前被忽略、`FlagsEnum(*merge)` 只展开 dict、`Union(parsefrom=表达式)` 被拒绝等，均见 [compatibility.md](compatibility.md) 与对应构造器页。
- `FlagsEnum` build 接受定义 `__bool__` 的对象作为 flag 值（经 Python `to_bool` 归一化），与 bool 语义一致。
- 异常 `args`/`repr` 的路径差异仅是低优先级一致性事项；不应据此编写契约断言。

<a id="input-contract"></a>
## 8. 输入值契约（✅ 当前行为）

- **声明期参数在构造器归一化**：int 型参数接受 `int`、`int` 子类、`IntEnum`、定义 `__index__` 的对象（经 `operator.index`）；bytes 型参数接受 bytes-like（经 `bytes()`）；`Enum`/`Mapping`/`OneOf`/`NoneOf`/`FlagsEnum` 的映射与集合复制为精确 `dict`/`frozenset`（值经 `Int`）；`Const`/`Switch` 的键与值同样归一化。不支持的类型在**构造器**抛出带参数名/期望契约/实际类型/建议的 `TypeError`（不再是编译期 `CompilationError`）；协议内抛出的异常（含 `KeyboardInterrupt`）原样穿出构造器。
- **运行期字段值**：精确内置值直接使用；非精确值经 Python 归一化（`Int`/`Float`/`BytesLike`/`Sequence`/`Mapping`/`EnumValue` 契约，`call_site="value_normalize"`）。`str`/`bytes`/`bytearray`/`memoryview`/`dict` 不是序列值；`__index__` 之外的数值途径（`__int__`/`__trunc__`）不支持。类型不支持 → 节点 DataMismatch（如 `FormatFieldError`/`MappingError`）。
- **`parse(data)`** 接受 bytes-like（`bytearray`/`memoryview`/定义 `__bytes__`/`__buffer__` 的对象）并在入口归一化为精确 `bytes`；`build` 对 `Bytes` 等 bytes 字段同样接受 bytes-like。
- **`Bytes`/`BytesInteger` 是 Python 工厂函数**：`type(Bytes(4)) is BytesDescriptor`，但 `Bytes is BytesDescriptor` 不再成立；调用方式、返回描述符行为与 `__all__` 导出名不变。
- **越界**：`Int64sb` 等固定宽度整数的超范围值报 `FormatFieldError`（不截断/不 clamp）。
- 元类级动态属性（元类 `__getattr__`）对协议探测的影响不在支持范围。公共词汇与规则的规范来源见[接口契约设计](../design/interface-contract.md)。

**常见误区**（均为当前行为，不是缺陷；封闭接受范围见 [input-types.md](input-types.md)）：

- **注解不校验**：`x: str = field(Int8ub)` 可编译、可 parse/build，`parse` 返回 `int`；`Enum` 字段写 Enum 类名注解在类型上不正确（parse 输出是 `str`/`int` 子类）。建议写法见 [struct.md](struct.md#annotations)。
- **`None` 不是可选值**：`field(Int8ub, default=None)` 可编译，但 `build` 时 `None` 报 `FieldValueMissingError`（缺值，不是 Mismatch）；`default=None` 只影响 `__init__` 签名。
- **`Const` 与 `Bytes` 的 bytes-like 差异**：`Bytes` 字段 build 接受 `bytearray`/`memoryview`/`__bytes__` 对象；`Const(b"\x01", …)` 的 build 比较要求精确内置，`bytearray`/`memoryview` → `ConstError`（int 侧接受 `int` 子类/`IntEnum`/`__index__`，float 侧只接受精确 `float`，归一化后比较）。
- **构造器按 ID 分派**：编译器只接受 `Adapter` 子类（或声明 `__constructor_id__` 的描述符）作为 `subcon`；仅带 `_decode/_encode` 的“鸭子”对象 → `CompilationError`。嵌套结构字段只按真实 `StructMixin`/`BitStructMixin` 类型识别；与内置描述符同名的无关类不再被误认。详见 [compatibility.md](compatibility.md)。
- **`Enum` build 的未知整数直通**：只有未知 label 报 `MappingError`，未知整数按 raw 编码；`Mapping` 对两者都报 `MappingError`。
