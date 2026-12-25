# 已知限制与当前行为偏差

本页汇总使用者当前必须知道的限制。带 **⚠️** 的条目是已确认的当前实现偏差/已知问题，**不是长期 API 承诺**；详细现象、证据、规避方式与尚未覆盖的测试见 [API 已知问题页](api/known-issues.md)。功能范围见[功能覆盖](features.md)，接口契约见 [API 参考](api/README.md)；与 Python construct 的已知差异（有意/非有意）统一登记在 [parity-divergences.md](api/parity-divergences.md)。

## 作用域、表达式与字段值

- **跨层引用**：嵌套 `StructMixin` 子类的类体在 Python 类体作用域求值，无法引用外层字段名（报 `NameError`）。变通：把所需字段提升到同一层，或在外层用 `Computed(...)` 预计算，或 parse 后在 Python 层做属性运算。`field(..., context=...)` 未实现，传入会在类定义时触发 `CompilationError`。
- **表达式作用域**：包装器与容器（`Prefixed`、`Bitwise`、`Sequence`、`Union` 分支、`FocusedSeq`、`Enum`/`Mapping`/`NamedTuple` 等 inner）可读取宿主结构的前序字段；包装器内已命名成员可被表达式按局部名引用（同层只可引用前序成员，前向/未知/歧义在类创建期拒绝；嵌套 `StructMixin` 隔离）。`Union(parsefrom=...)` 只接受 `None` / 非负整数 / 命名字符串，不接受表达式。
- **表达式类型约束**：bytes/str/Enum 等对象字段（或局部名）只能用于对象/Any 站点（如 `Switch` 键）；用于整数站点或参与算术在类创建期报 `CompilationError`。局部名值为 Object 时只能作为 Any 站点终值或用于 `ToBool`；`Union` 多成员与 `FocusedSeq` 表达式侧的局部名语义未扩展；`Sequence` 成员 `Seek` 的 build 当前失败。
- **VM 深度**：表达式 VM 固定 32 槽；`load_site_program` 在**类创建期**检查 `max_stack`，超过 `VM_STACK_SLOTS` 抛带字段/站点的 `CompilationError`（如右结合 40 层）；32 操作数可编译运行，33/40 操作数拒绝，左嵌套 64 操作数栈深浅仍通过。历史基线为可编译成功、首次 parse 才报 `GenericConstructError`；回归见 `tests/unit/test_bl08_sites.py`。
- **Context 是只读快照，不可写**：Adapter 回调收到的 `context` 在所有路径（无/有表达式、parse/build）都是同一种只读 `MappingProxyType` 快照（公开别名 `ContextView`；从不为 `None`），内容为当前已可见字段的权威值；写入 `context[...]` 抛 `TypeError`（经回调边界分类为 User）。这是与 Python construct 的有意差异：回调不能通过 context 影响表达式或实例；`Select`/`Peek`/`GreedyRange` 候选失败会回滚 Context 副作用。按名引用（`Probe(into=...)`/`Checksum(bytesfunc=...)`）在编译期解析：缺失/歧义/前向/WO → `CompilationError`，嵌套 `StructMixin` 字段不可跨层引用；`GreedyRange` 迭代内的 `Index()` 表达式当前不可用。详见 [known-issues.md](api/known-issues.md#context)。
- **常量长度/计数字段必填，字段引用字段可省**：`Bytes(2)`、`Array(2, X)` 等静态长度/计数不生成表达式程序，字段是必需 positional；`Bytes(count)` 等字段引用字段为 keyword-only、默认 `None`，缺值到 build 才报 `FieldValueMissingError`。`Const`/`Default`/`Rebuild`/`Computed`/`Padding` 等值提供字段的隐式初值不统一为 `None`：常量折叠出值的字段（如 `Default(Byte, 1)`）直接带该常量，表达式值字段为 `None` 并在 build 求值，具体见 [struct.md](api/struct.md#value-resolution)。

## 异常、控制流与调试

- **错误边界按 isinstance 分类**：`ExplicitError`/`CancelParsing`（含用户子类）在 `Select`/`Peek`/`GreedyRange` 透传，`CancelParsing` 让顶层 `parse` 返回 `None`；`KeyboardInterrupt`/`SystemExit` 原样传播；普通用户异常包装为带 `__cause__`/`call_site`/`path` 的 `GenericConstructError`。
- **`Select` / `Peek` / `GreedyRange` 只重试 DataMismatch**：数据/类型不匹配（含输入类型不支持的 Mismatch）是候选失败——`Select` 回退重试、全部失败抛只含 base message/`path`/类别的 `SelectError`（默认不保留候选链，无 `candidates` 属性），`Peek` 返回 `None`，`GreedyRange` 回退终止；Control/Host/User/Program 类错误直接传播。
- **输入值契约**：声明期参数在构造器归一化（不支持 → 构造器 `TypeError`）；运行期非精确值经 Python 归一化（`call_site="value_normalize"`），`str`/`bytes`/`dict` 不是序列值，`__int__`/`__trunc__` 不作为数值途径；`parse` 接受 bytes-like 并归一化为精确 `bytes`；`Bytes`/`BytesInteger` 是 Python 工厂函数（`Bytes is BytesDescriptor` 不再成立）；元类级动态属性（元类 `__getattr__`）对协议探测的影响不支持；**接受范围是封闭的**，表外一律 Mismatch/`TypeError`（矩阵见 [input-types.md](api/input-types.md)）。dataclass 字段注解不参与运行期校验或转换（`x: str = field(Int8ub)` 不会被拒；`default=None` 不等于可选；`Enum` 字段 parse 输出不是 Enum 成员），见 [struct.md](api/struct.md#annotations)。
- `Select`/`If`/`Switch` 选择到 `Pass`（`Switch(default=None)` 也等价 `Pass`）时返回 `None` 且不写/不消费字节；这不是某项失败。
- `Probe` 向 stdout 输出是其文档化用途，不是未声明副作用；目前没有注入输出流的参数。
- 异常 `message`/`path`/`str(e)` 是公开契约面；`args`/`repr` 可能因内核 fast path 与手工构造不同，不作为稳定契约。

## 声明协议、静态大小与生命周期

- **必须使用 `@dataclass`**：缺少装饰器时类定义仍成功，但首次 `parse`/`build` 以带原因的 `CompilationError` 拒绝；作为嵌套字段时在外层编译期拒绝。类没有生成的 `__init__`/`repr`/`eq`。
- **`InitVar` / 带必需参数的 `__post_init__` / `slots=True` 不支持**：parse 在字段填充后无参调用 `__post_init__()`；这些写法在类定义期以带原因的 `CompilationError` 拒绝（`InitVar` 含字符串注解；带默认值参数、`*args`/`**kwargs`、无必需参数的 `staticmethod`/`classmethod` 可用）。需要解析派生字段用无参 `__post_init__` 或 `rfield(Computed(...))`。
- **没有公共 `sizeof`**：`SizeofError` 是预留异常；内部 `sizeof` 已改为 `Construct::sizeof(py, ctx)`（可访问 Python 上下文）：**静态嵌套** `StructMixin`（`StructRef` 读取对方当前 schema）的静态大小可算，`Bytewise(StructRef)`（如 16 bit）、`Array(Const 3, StructRef)`（= 6 字节）等原先失败的组合现在可算（有意变化）；未知/动态长度/表达式驱动/递归引用仍返回 `Sizeof` 错误。外层类的 `static_size` 是**编译期缓存**，不会因内层类重新编译而刷新。这只影响内部预分配能力，不影响 parse/build 正确性；需要尺寸请按协议自行计算或记录 `Tell`。
- **生命周期（`ExecutionPlan`/`SchemaResolver` 已落地）**：动态定义的 `StructMixin`/`AlignedStruct`/含 Adapter/嵌套/自引用/互引用类，以及计划持有任意 Python 对象回指类形成的环，在无外部强引用时经 `gc.collect()` 回收；`CompiledSchema` 仅持 `WeakClass` 与不可变 `Arc<ExecutionPlan>`，参与 GC 跟踪，未实现 `__clear__`（保护共享计划）。限制：仅持有 `CompiledSchema` 而类已回收时，内部 `_parse_raw`/嵌套 `StructRef` 抛 `UnresolvedReferenceError`；`StructRef` 通过解析器弱解析，不再使用 `OnceLock` 强/弱缓存。内部 `_construct_compiled` 是编译器写点：请通过正常类定义/重编译更新计划；直接 `setattr`/删除该属性不属于受支持写点，不保证立即生效。发布/重编译写点在成功后发布新计划、失败时恢复旧句柄并重新发布；入口可选类令牌拒绝异类或已重编译旧句柄。GIL 约束下的并发 parse/build、Adapter 重入与共享计划 GC 已有门禁（`tests/unit/test_plan_concurrency.py`、`tests/unit/test_plan_shared_gc.py`）；不承诺 free-threaded Python。
- **公开前向引用 / 延迟编译没有语法**：公开类体不能引用尚未定义的类（会得到 `NameError`），`compile_schema` 正常路径不会产生 `UnresolvedReferenceError`（DEC-11 待决）；该错误当前只在内部路径可达——仅持有 `CompiledSchema` 而其类已被 GC 回收时。应先定义被引用的类，再用字段嵌套组合。

## Adapter、宏与类型细节

- **Adapter 不支持独立调用**：`Adapter`/`SymmetricAdapter`/`Validator`/`AdapterDescriptor` 及子类的独立 `parse`/`build` 无条件抛 `TypeError`（与 construct 的独立 Adapter 调用不兼容）；只能嵌入字段，嵌入时走 native 回调路径，context 为只读 `MappingProxyType` 快照、普通异常被包装、Validator 失败也可能被包装。详表见 [known-issues.md](api/known-issues.md#interfaces)。目标设计中的 [DEC-12](architecture.md) 将独立描述符 `parse`/`build` 划出支持面，只保留 `StructMixin` 入口与嵌入式 Adapter 回调；该限制是基线决定，不是过渡行为。
- **`FlagsEnum(*merge)`** 当前只展开 `dict`；传入 `IntEnum` 类不会报错但不会得到 flags，请用 `**flags` 或 dict。
- **`EnumInteger` / `EnumIntegerString`** 是内部类型（`_internals` 单一定义、`_descriptors` 重导出，同一类对象；不在 `__all__` 中导出）；不应导入内部类型或对它们做 `isinstance` 判断；按公开的字符串/整数比较行为使用。
- **⚠️ `Timestamp(..., "msdos", "msdos")`** 的 parse 可用，但 build 当前报 `FieldValueMissingError`（如 `root.ts.year`）；该模式没有自动化测试。其他 `Timestamp` 限制与 `arrow` 可选依赖见 [macros.md](api/macros.md#timestamp)。
