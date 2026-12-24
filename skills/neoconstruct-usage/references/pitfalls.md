# neoconstruct 易错点与替代方案

> 回 [入口 SKILL](../SKILL.md) · 查签名去 [api-reference.md](api-reference.md) · 看完整模式去 [cookbook.md](cookbook.md) · 调试流程见 [debugging.md](debugging.md)

下面按“症状/触发条件 → 原因 → 当前写法”整理。**首要原则：以当前仓库的代码、测试与 [docs/limitations.md](../../../docs/limitations.md) 为准；`⚠️` 是当前已确认偏差（非承诺），详见 [docs/api/known-issues.md](../../../docs/api/known-issues.md)。**

## 1. 字段模式、自动值与 dataclass 比较

### 1.1 `rfield` 没出现在 `__init__` 是设计行为

`rfield(subcon)` 是 RO（只读）字段，`init=False`。`Tell()`、`Computed(...)` 等常用它；源实例上这类属性在 parse 前是 `None`：

```python
@dataclass
class P(StructMixin):
    x: int = field(Int8ub)
    doubled: int = rfield(Computed(x * 2))

p = P.parse(b"\x05")
assert p.doubled == 10
assert p.build() == b"\x05"        # Computed 不写字节
```

**不要**写 `P(x=5) == P.parse(b"\x05")`：前者的 `doubled` 是 `None`，后者是 `10`。有 checksum/Computed 的 Struct，测试请比较 `parsed.build()` 与原字节，或只比较业务字段。

### 1.2 普通字段缺少实参/自动值

- `field(Subcon)` 在没有表达式程序时通常是实例必填；未给值时 dataclass 实例化可能直接 `TypeError`。要可选，可显式 `field(Subcon, default=...)`（会自动变 `kw_only=True`）。**`field(Bytes(n))` 等字段引用字段走表达式程序：kw_only、默认 `None`，实例化可省，缺值到 build 才报 `FieldValueMissingError`**；`field(Bytes(2))` 等常量长度/计数字段是必填参数，不会自动生成字节。`Default(Byte, 1)` 等常量折叠为默认值 `1`；`If(1, …)`、`Checksum(..., start=0, end=2)` 等 spec 表达式型参数保留站点、默认 `None`。
- 值提供字段的隐式初值不是统一 `None`：`Const` 的不可变常量以及常量折叠的 `Default`/`Rebuild`/`Computed` 可能直接带默认值；表达式型 `Default`/`Rebuild`/`Computed`、`Padding`、`Peek`、`Tell` 等通常为 `None`。**推荐**自动/控制字段用 `rfield()`，这样不会在构建对象上留下与 parse 结果不同的虚拟字段。
- `wfield()` 会消费字节但 parse 不保存属性；拿它做 padding/reserved 时，别期望 parse 后能读到值。

### 1.3 `Checksum`/`Peek` 的字段模式已不是旧限制

当前版本 `rfield(Checksum(...))` 与 `rfield(Peek(...))` 都能 compile/build；`field(Checksum(...))`、`field(Peek(...))` 也可用。推荐自动校验和用 `rfield`，普通“读出来留作属性”可保留 `field`。两者的核心差别是 `__init__` 是否要求属性及源实例上的取值，不是“必须用 field()”。

### 1.4 `field(..., context=...)` 当前会直接拒绝

不要依赖 `context=` 做注入：`field`/`rfield`/`wfield` 带 `context=...` 时在类定义阶段抛 `CompilationError`。跨层需要的数据请提升到同层、用前序字段表达式/预读，或在 parse 后处理。

### 1.5 不要继承另一个用户 Struct 子类

```python
# 错误：会抛 CompilationError
@dataclass
class Child(Base): ...
```

字节排布是字段序列；继承已编译用户结构不可用。请**组合**：`child: Child = field(Child)`（先定义 Child）。只继承框架提供的 `StructMixin`/`BitStructMixin`。

### 1.6 Context 是只读快照，按名引用在编译期解析

- `Adapter` 的 `context` 是只读 `MappingProxyType` 快照（`neoconstruct.ContextView`），所有路径形态一致、从不为 `None`；写入抛 `TypeError`。Adapter 不支持独立 `parse`/`build`（无条件 `TypeError`）。
- Adapter 收到的 `context` 是只读 `MappingProxyType` 快照（`ContextView`，四路径一致、从不为 `None`；写入抛 `TypeError`），内容即表达式读取的权威值；`context["x"] = 99` 直接抛 `TypeError`（经回调边界分类为 User）。`Select`/`Peek`/`GreedyRange` 候选失败会回滚 Context 副作用。与 Python construct 的可写共享 dict 是有意差异。
- `Select`/`Peek`/`GreedyRange` 候选失败会回滚流与 Context 副作用（事务语义）；context 本身只读，不能作为事务状态载体。
- `Probe(into=...)`、`Checksum(bytesfunc=...)` 的字段名在**编译期**解析：可引用宿主 Struct 的前序字段与当前 `Sequence`/`Union`/`FocusedSeq` 的局部字段；缺失、宿主与局部同名歧义、前向或 WO 字段在类定义时报 `CompilationError`；嵌套 Struct 的字段不能跨层按名引用。

当前 Context 契约与按名解析规则见 [docs/api/known-issues.md](../../../docs/api/known-issues.md#context)。

### 1.7 声明协议错误会被明确拒绝

- 漏写 `@dataclass`：类定义仍成功，但首次 `parse`/`build` 报带原因的 `CompilationError`（消息含 `缺少 @dataclass`）；作为嵌套字段时在外层类编译期拒绝。类没有生成的 `__init__`/`repr`/`eq`。始终加 `@dataclass`。
- `@dataclass` 里用 `InitVar`（含字符串注解）、写带必需参数的 `__post_init__(self, arg)`（含 `staticmethod`/`classmethod`），或 `slots=True`/手写 `__slots__`：类定义期报带原因的 `CompilationError`。parse 直接填字段后**无参**调用 `__post_init__()`；带默认值参数、`*args`/`**kwargs` 的写法可用。请用无参 `__post_init__` 或 `rfield(Computed(...))`。
- 没有公共 `sizeof`；内部静态大小已支持静态嵌套 `StructMixin`（外层缓存不随内层重编译刷新），不影响 parse/build 正确性。详见 [known-issues.md](../../../docs/api/known-issues.md#vm-and-declarations)。

## 2. 表达式与作用域

### 2.1 只能引用同层前序字段

字段名表达式必须引用当前 Struct 中**先声明**的兄弟 int 字段；引用后声明的字段会编译失败。`Computed` 等前序字段可以再被后面的表达式引用，但前向引用不是可依赖的机制。

**不要**写 `Computed(can_id.eff)` 之类的跨层访问（`can_id` 是子 Struct/BitStruct）：子 Struct 有独立 context，类体内引用外层字段也会遇到 Python 作用域 `NameError`。替代：

1. 把 `eff` 等字段提升到父层；
2. 同一层用 `Peek` 预读 + `Computed` 再 `Switch`；
3. parse 后在 Python 层读 `f.can_id.eff` 做运算（例如重建 CAN 标识符）；若要再 build，保留原始字段即可。

### 2.2 表达式运算不支持这些

- `/` 不支持（结果可能浮点）→ 用 `//`；
- `and` / `or` 不支持（短路求值无法重载）→ 用 `&` / `|` 位运算，或拆成比较；
- 浮点常量/浮点运算不支持（VM 以整数求值）→ 对整数缩放后用 `Computed` 再在 Python 层换算。

支持常用算术、比较、位运算与一元运算，详见 [api-reference.md](api-reference.md#2-表达式系统)。除零、负数移位等是运行期显式错误；不要把表达式当作任意 Python 代码。

### 2.3 `Switch` 的 key 支持直接表达式

当前 `Switch(x + 1, {2: Byte})` 可用（也可嵌套在 `Prefixed` 等包装器内）；**不再需要**“复杂 key 必须先用 `Computed`”。若为了可读性/复用，仍建议把复杂表达式存成 `rfield(Computed(...))` 再 `Switch(该字段, ...)`。

不接受 Python lambda/callable 作为 key：`Switch(lambda c: ..., ...)` 会抛 `CompilationError`。同理，`If`/`IfThenElse` 条件、`RepeatUntil` 终止式、`ProcessXor` pad 等表达式位置也不要传 callable。

### 2.4 嵌套包装器与 `Union` 的边界

常规表达式消费者可以放在 `Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、`Sequence`、`Union` 分支、`FocusedSeq` 等内部，引用仍指向外层 Struct 前序字段；`Union` **分支内部**的 `Bytes(n)` 当前可以读外层字段（旧说法“Union 内隔离、不能用”已过时），不支持的只是 `Union(parsefrom=表达式)`。

**⚠️ 当前例外/缺口**：

- `Enum`、`FlagsEnum`、`Mapping`、`OneOf`、`NoneOf`、`NamedTuple` 编译 inner 时丢弃表达式程序；`Enum(Bytes(n))` 会报误导性的“Bytes field has non-constant length but no expression program was provided”。只有常量 inner（如 `Bytes(2)`）可用。见 [known-issues.md](../../../docs/api/known-issues.md#expr-forwarding)。
- `Select` 能透传表达式，但同一字段树里两个同名不同 ops 的参数仍会冲突：`Select(Bytes(a), Bytes(b))` 报两个 `length`；`Select(Bytes(a), Byte)` 可用。这是通用的扁平参数限制。
- 不要把“可以嵌套在包装器中”推广成任意深度/任意组合都可用；`Union(parsefrom=...)` 仍只收 `None`/非负 int/命名 str。

### 2.5 ⚠️ 表达式 VM 的 32 槽上限只在运行期检查

表达式 VM 固定 32 个槽位，但编译器不在类创建时拒绝超限程序。很深的右结合表达式（例如 40 层 `1 + (1 + (... + x))` 交给 `Bytes(...)`）会**类定义成功**，首次 parse 才报 `GenericConstructError`，消息含 `max_stack ... exceeds VM_STACK_SLOTS 32`。不要写不必要的深层嵌套；需要复杂计算时拆成多个 `Computed` 字段或先确认深度。见 [known-issues.md](../../../docs/api/known-issues.md#vm-and-declarations)。

## 3. 校验和、常量与默认值

### 3.1 Checksum 的字段顺序与参数

推荐顺序：`rfield(Tell())` 起点 → 被覆盖字段 → `rfield(Tell())` 终点 → `rfield(Checksum(...))`。`start`/`end` 必须引用这里已存在的字段（或常量），Checksum 不能引用之后才出现的字段。

```python
body_start: int = rfield(Tell())
address: int = field(Int8ub)
data: bytes = field(Bytes(4))
body_end: int = rfield(Tell())
crc: bytes = rfield(Checksum(Bytes(2), fn, start=body_start, end=body_end))
```

**签名陷阱**：`Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)` 的第三位置参数是 `bytesfunc`。写 `Checksum(Bytes(2), fn, body_start, body_end)` 会把 `body_start` 当 `bytesfunc`，而不是起始偏移；务必写 `start=...`、`end=...`。`bytesfunc` 与 `start/end` 互斥，缺一个会得到 `Checksum requires either bytesfunc ... or both start and end` 一类 `CompilationError`。

### 3.2 中间位置/覆盖未来字节的 checksum

内建 `Checksum` 的 StreamRange 需要在该字段 build 时就能从已写出的流切片取到范围。IPv4 header checksum（offset 10-11）在 payload 之前却覆盖整个头，不能直接套 Tell 模式。当前做法是把 checksum 当 `field(Bytes(2))`，完整组帧后由外部 Python 函数计算/验证，见 [examples.md](examples.md) 的 IPv4。不要为了用 `Checksum` 而把字段顺序硬改成和线格式不同。

### 3.3 `Checksum` 的 `bytesfunc` 别指向 `RawCopy` dict

`bytesfunc="body"` 取的是前序 bytes-like 字段；`RawCopy(...)` parse 结果是 dict（含 `data` 等键），不是 bytes，直接引用会得到 `ChecksumError` / “bytes field ... is not bytes-like”。请改存普通 `field(Bytes(n))`，或用 `Tell` + `start/end` 的 StreamRange。

### 3.4 `HashAlgo` 的字节序

`HashAlgo.CRC32` / `HashAlgo.ADLER32` 返回 **4 字节 big-endian**；需要小端校验字段时，要么在字段中存等价的字节表示，要么传返回所需字节序的 Python callable。其他内置算法返回常规 digest。`HashAlgo` 是枚举，不是字符串；`hashfunc` 也可以传 Python 函数（接收 `bytes`）。

### 3.5 `Const` 参数顺序是 `(value, subcon)`

正确：`Const(0x01, Int8ub)`、`Const(b"SIG")`、`Const(b"\x68")`。错误：`Const(Int8ub, 0x01)`。bytes 值可省略 subcon，等价于 `Bytes(len(value))`；int 值必须显式给 subcon，否则编译期拒绝。`Const(0x01, Int8ub)` 的 build 若显式给不同值可能抛 `ConstError`，需要自动选择值时应结合 `Default`/`Computed` 设计。

### 3.6 Default / Rebuild / Computed 不要混

| 构造器 | parse 结果 | build 行为 |
|---------|------------|-----------|
| `Const(value, subcon)` | 校验并返回常量 | 写常量；显式不等值通常 `ConstError` |
| `Default(subcon, value)` | inner 解析值 | 值缺省/None 时用 `value`，显式非 None 覆盖 |
| `Rebuild(subcon, expr)` | inner 解析值（不校验表达式） | 按表达式重算并写回 |
| `Computed(expr)` | 按表达式求值 | 不写字节、不校验，仅求值 |

`Computed` 不用于“把值写到线上”；要写计算值用 `Rebuild`。`Checksum` 是专门的校验和写/验节点。`field(Computed(常量))` 可能常量折叠为默认值；别把它当作会输出字节的字段。

### 3.7 Peek 的 from-scratch build

`Peek(Byte)` 本身不消费流。若后面有 `rfield(Computed(peek + 1))` 之类从 `Peek` 值派生的字段，parse→build 可以（parse 实例里已有 `peek` 值），但从零构造 `PK()` 后 build 时 `peek` 缺省为 `None`，表达式会失败。要支持从零 build，显式传入被预读字段的值，或把该值设计成纯普通字段/重新组织 schema；不要假设 Peek 能自动读未来字节来填表达式。

## 4. BitStruct 与动态位域

### 4.1 总 bit 数必须 8 的倍数

`BitStructMixin` 的字段总消耗 bit 数必须是 8 的倍数。否则类定义可能能通过，但 parse/build 会报位域未字节对齐（当前异常是 `StreamError`，消息类似 `bit stream not byte-aligned ...`）；`sizeof` 也会报错。用 `field(Padding(n))` 按 **bit** 补齐；普通字节 Struct 中的 `Padding(n)` 按字节计。

### 4.2 位含义依赖上下文时，保留原始字节

同一字节在不同类型下意义不同（例如 SCTP DATA 的 U/B/E 与 ABORT 的 T 位）时，不要试图在同一个 schema 中让一个 BitStruct 字段按运行时类型动态变形状。做法是：外层保留 `flags_raw: int = field(Int8ub)`，parse 后按 `chunk_type` 选择对应的 `BitStructMixin.parse(bytes([flags_raw]))` 解码；build 时用相应 BitStruct 编回整数或直接保留 raw 值。静态位段（IPv4 version/IHL、CAN 标识符等）才适合直接放进 BitStruct。

## 5. 长度、前缀、循环与终止

### 5.1 几种“长度”别混

| 构造器 | 数值含义 |
|---------|----------|
| `Bytes(n)` | 字节数 |
| `Array(count, item)` | 元素次数 |
| `PrefixedArray(countfield, item)` | 前缀字段是**元素个数** |
| `Prefixed(lengthfield, inner, includelength=False)` | 前缀字段是**子流字节数**；`True` 时含 `lengthfield` 自身 |
| `PascalString(lengthfield, enc)` | 前缀字段是后续字符串字节数 |

`Prefixed` 的 `includelength=True` 扣除的是 `sizeof(lengthfield)`（按 `Int16ub`=2、`Int32ub`=4、`VarInt` 实际编码长度等），不是固定扣 4。SCTP chunk_length 含自身（通常 `True`）；TLS/HTTP-2/PNG 的常见 length 只覆盖后续数据（`False`），必须对照协议 spec。

### 5.2 `RepeatUntil` 不是 `GreedyRange`

`RepeatUntil(expr, subcon)` 必须读到满足终止表达式的**元素**才停（最后元素包含），且 terminator 必须引用 `rfield(Element())` 字段。终止表达式不接受 lambda/callable；若流到 EOF 都没出现满足者，parse 抛 `StreamError`（错误路径带元素下标），build 列表没有满足者则抛 `RepeatError`。**只想读到 EOF**就停时用 `GreedyRange`，不要用 `RepeatUntil`。终止式还可引用前序字段（`e == stop`）或 `Index()`。

### 5.3 `StopIf` 的适用范围

`StopIf(x == 0xFF)` 是提前结束信号，由外层 Struct / `GreedyRange` 捕获；`Array` 是固定次数，**不把 StopIf 当作合法提前退出**（错误会向上传播）。用 `GreedyRange(Item)` 想按哨兵结束时要确认哨兵项本身被消费/包含的语义；普通 `Array` 要固定个数。

### 5.4 `Switch(default=Pass)` 在 Prefixed 子流内可能留下字节

`Switch(key, cases)` 的 `default=None` 内部等价于 `Pass`：未命中时不解析、不消费剩余字节、结果为 None。如果该 Switch 不是子流最后一个字段，后续字段会从原位置继续读；放在 `Prefixed`/`GreedyRange` 里时可能使子流未消费完或循环边界异常。按需要选择：

- 未知 key 合法但需保留剩余数据：`default=GreedyBytes`，让它消费子流剩余部分并得到 bytes；
- 未知 key 是协议错误：保留 `default=Pass` 但确保 Switch 是子流最后字段/没有后续读取；
- 若未命中必须报错：显式设 `default=Check(False)` 等能触发错误的节点（注意 `Check` 的表达式语义），或在使用方校验结果。

不要依赖 `Pass` 自动“跳过剩余字节”；它是什么都不做的空节点。

### 5.5 `GreedyRange` 与子流边界

`GreedyBytes`/`GreedyRange` 读的是当前流的末尾；在 `Prefixed` 内它们只会读到这个子流末尾，不会越过 record 边界。这正是 `GreedyRange(Prefixed(...))` 能解析重复变长记录的原因。若 record 的变长部分不应无限读到子流尾，需在 record 内用明确的 `Bytes(n)`/条件结构约束。

### 5.6 一个字段内不要堆叠同名的嵌套表达式参数

当前编译期不支持同一字段树中出现两个同名表达式参数（例如某个字段里同时放多个带 `length` 参数的子构造器，或两个 `Switch` 的 `key` 都嵌套在同一字段），会报“多个同名表达式参数 'length'/'key'”。把子构造器拆成父 Struct 的多个字段，或提升其中一个表达式到顶层字段，通常可解决。`FocusedSeq` 里同时放 `Const(b"SIG")` 与 `Bytes(...)` 就是容易触发这类问题的一例。

## 6. 字符串与编码

必须写明确编码：`utf8` / `utf_8` / `u8`、`utf_16_le`、`utf_16_be`、`utf_32_le`、`utf_32_be`、`ascii`。裸 `utf16`/`utf32` 等无后缀名称会被拒绝（与 Python construct 的差异），请改成对应字节序；UTF-16/32 的零终止符按编码单元（2/4 字节）处理。`CString.consume` 当前仅兼容保留，不要依赖其改变扫描行为；需要保留 term 可用 `include=True` 或 `NullTerminated` 的相应参数。`PaddedString` 的长度是字节总长，超出时会报 `PaddingError`。

## 7. Enum / Mapping / Union / Select

- **Enum**：未知整数 parse 返回整数 fallback（不报错），未知标签 build 抛 `MappingError`；**Mapping** 无 fallback，未知值/对象都抛 `MappingError`。**⚠️ `Enum`/`Mapping`（以及 `FlagsEnum`/`OneOf`/`NoneOf`/`NamedTuple`）的 inner 当前不能携带表达式**：`Enum(Bytes(n))` 会报误导性的“no expression program”；只能放常量 inner。内部 `EnumInteger*` 未导出，不要依赖。
- **FlagsEnum**：parse 返回全键 bool dict；build 支持部分键 dict、整数或 `"A\|B"` 字符串；未知标签抛 `MappingError`。`*merge` 只展开 dict，传 IntEnum 类不会得到 flags（当前限制）；inner 表达式会丢失。
- **Union**：parse 从回退点（fallback）对每个视角都尝试解析并把**所有命名视角**写入 dict；`parsefrom=None` 时流停在回退点（后续字段会从同一点继续读），`parsefrom=int`（视角索引）或 `str`（视角名）时流前进到该视角消费后的位置；越界/未知视角会 `UnionError`。build 接收 dict，按 dict 中第一个命中的命名 subcon 写出；没有命中名 `UnionError`。为让 parse→build 可预测，使用**关键字命名视角**（如 `Union(None, raw=Bytes(4), num=Int32ub)`）；匿名位置视角不会自动成为可寻址的名字。`Union` **分支内部**的表达式可以读外层字段；只有 `parsefrom` 不接受表达式。
- **Select**：候选按顺序尝试，首个成功即返回；全部候选以 DataMismatch 失败时 `SelectError`（只含 base message 与 `path`，默认不保留候选链）。`ExplicitError`/`CancelParsing`（含子类）、普通异常、程序错误、`KeyboardInterrupt`/`SystemExit` 都透传，不会被当作候选失败吞掉。失败候选会回滚流与 Context 副作用；多个不同同名表达式消费者（如 `Select(Bytes(a), Bytes(b))`）会编译失败。要避免短候选（如单字节 `Byte`）抢先匹配，把更具体/更长的候选放前面。见 [known-issues.md](../../../docs/api/known-issues.md#exceptions)。
- **FocusedSeq**：parse 只返回焦点字段，build 只接收焦点值；非焦点字段没有值，常用 `Pass`；`parsebuildfrom` 是 str，不是 lambda。

## 8. 当前版本不要照搬的旧结论（速记）

| 旧说法 | 当前实现 |
|--------|----------|
| `Checksum`、`Peek` 必须用 `field()`，不能用 `rfield()` | 两者当前都支持；`rfield` 常用于自动字段。 |
| `Switch` 的 key 只能是简单字段/int，复杂 key 必须先 `Computed` | key 可直接写前序字段表达式；callable 仍被拒绝。 |
| 表达式只能位于顶层；包装器内不生效 | `Prefixed`/`PrefixedArray`/`Bitwise`/`Hex`/`Sequence`/`Union` 分支/`FocusedSeq`，以及单消费者 `Select` 可继承外层字段；⚠️ `Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`/`NamedTuple` 的 inner 当前丢表达式；`Union(parsefrom=表达式)` 不支持。 |
| `field(..., context=...)` 只是保留参数、会被忽略 | 当前编译期明确抛 `CompilationError`。 |
| BitStruct 未对齐会抛 `BitFieldError` | 当前映射/抛出 `StreamError`（消息说明 bit stream not byte-aligned）。 |
| 描述符对象可直接 `d.parse(...)`/`d.build(...)` | 不行，包括 `Adapter`（独立调用无条件 `TypeError`）；请放进 `StructMixin` 子类的字段。 |
| `ExplicitError` / `CancelParsing` 的任意子类都保持控制流语义 | 成立：按 `isinstance` 识别；`KeyboardInterrupt`/`SystemExit` 原样传播。 |
| `SelectError` 会保留每个候选的错误 | 不会：默认只含 base message/`path`/类别，无 `candidates` 属性；非 DataMismatch 错误直接传播。要定位候选失败原因，单独运行该候选。 |
| `GenericConstructError` 的 `__cause__` 可拿原异常 | 成立：用户代码异常的 `__cause__` 为原异常，`call_site` 标识调用点。 |
| 字段注解能拦住类型不对的值 | 不能：注解不参与运行期校验；`x: str = field(Int8ub)` 正常工作，`Enum` 字段写 Enum 类名注解是错的（parse 输出是 `str`/`int` 子类）；`default=None` 不等于可选，`None` 仍报 `FieldValueMissingError`。接受范围见 `docs/api/input-types.md`。 |
| 自定义对象只要实现 `_decode/_encode` 就能当 Adapter | 不行：字段 `subcon` 只接受 `Adapter` 子类（继承即可，无需改类名）或声明 `__constructor_id__` 的描述符；其它对象在类定义时报 `CompilationError`（未知描述符）。与内置描述符同名的无关类也不会再被误认。 |
| `Bytes is BytesDescriptor` / 任意对象都能当长度参数 | `Bytes`/`BytesInteger` 是 Python 工厂函数（`type(Bytes(4)) is BytesDescriptor`）；长度参数接受 int/`IntEnum`/`__index__` 对象，其它在构造器抛 `TypeError`。 |
| 只能靠旧资料中的固定性能倍数/FFI 次数判断实现 | 以当前 [README](../../../README.md)、[docs/features.md](../../../docs/features.md)、[docs/limitations.md](../../../docs/limitations.md) 与基准说明为准，不在使用指南里作性能保证。 |
