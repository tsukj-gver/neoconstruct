# 构造器与描述符

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页按族说明构造器的签名、支持的参数形态、解析/构建结果和失败行为。完整逐名索引在 [reference.md](reference.md)；字段声明、默认值与 `parse()`/`build()` 的宿主规则见 [struct.md](struct.md)。**当前已确认的表达式透传、异常、Context 等偏差见 [known-issues.md](known-issues.md)。**

<a id="overview"></a>
## 0. 通用调用规则

### 描述符不是可单独执行的解析器

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Bytes

@dataclass
class P(StructMixin):
    data: bytes = field(Bytes(2))

P.parse(b"ab")                 # 支持
Bytes(2).parse(b"ab")          # AttributeError：没有 .parse
```

工厂函数返回的是**字段描述符**，只能传给 `field()` / `rfield()` / `wfield()`，或作为子构造器传给另一个构造器。包括 `Adapter` 在内，描述符对象都不支持独立 `.parse()` / `.build()` / `.sizeof()`（直接调用为 `AttributeError` 或 `TypeError`）。

### 工厂、类型与单例的区分

| 形态 | 示例 | 调用方式 |
|---|---|---|
| 工厂函数 | `Bytes(2)`、`Array(3, Byte)`、`If(cond, sub)`、`Bit()` | 必须调用，返回描述符；int/bytes/集合参数在调用时归一化（见下文“表达式参数的通用规则”） |
| 可实例化类型 | `BytesDescriptor`、`ArrayDescriptor`、`BitsIntegerDescriptor` | 可调用，参数与工厂相同；仍推荐使用工厂名 |
| 预定义描述符单例 | `Int8ub`、`GreedyBytes`、`Pass`、`Terminated`、`VarInt`、`ZigZag` | **不可加括号调用**；它们已是描述符，调用会 `TypeError` |
| 无构造器的类型 | `FormatFieldDescriptor`、`CompiledSchema` | 不能由用户构造；前者使用预定义整数/浮点单例，后者由 schema 编译产生 |

`Bytes`、`BytesInteger` 是 Python 工厂函数（用于声明期参数归一化）：`type(Bytes(4)) is BytesDescriptor`，但 `Bytes is BytesDescriptor` 不成立；调用方式与返回描述符行为不变。整数和浮点单例是 `FormatFieldDescriptor` 或 `BytesIntegerDescriptor` 的实例，不是类。`Byte` 等是单例别名（见下文）。

### 表达式参数的通用规则

- int 型参数（长度、计数、键、条件、pattern 等）在构造时归一化为精确 `int`：接受 `int`、`int` 子类、`IntEnum`、定义 `__index__` 的对象（经 `operator.index`）；bytes 型参数接受 bytes-like（经 `bytes()`）；映射/集合参数复制为精确 `dict`/`frozenset`；不支持的类型在构造器抛出带参数名/期望契约/实际类型/建议的 `TypeError`（不是编译期 `CompilationError`），协议方法内抛出的异常（含 `KeyboardInterrupt`）原样穿出。
- 整数长度、计数、键、条件等参数可接收整数常量或[字段表达式](expressions.md)。表达式只能引用**同一宿主 Struct 中、位于当前字段之前**的整数字段。
- 除 `Checksum(hashfunc=...)` 的哈希函数和用户面 `Adapter` 的 `_decode`/`_encode`/`_validate` 外，不使用 Python `lambda` / 可调用对象充当“字段表达式”。各构造器对 callable 的拒绝时机可能在构造时或类编译时，均视为不支持。
- 同一字段内嵌套的表达式消费者共用一个扁平的参数命名空间（`length`、`count`、`key`、`cond` 等）；同名但指令不同的参数会在类编译时 `CompilationError`。见 [expressions.md](expressions.md#limits)。
- 并非所有包装器都会把表达式程序传给 inner：`Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 当前会丢失 inner 的表达式程序，只有常量参数可用；`Enum(Bytes(n))` 等会报误导性的“no expression program”。见 [known-issues.md](known-issues.md#expr-forwarding)。
- 表达式 VM 固定 32 槽且只在运行期检查；更深的嵌套表达式可能类编译成功、首次求值才 `GenericConstructError`。见 [known-issues.md](known-issues.md#vm-and-declarations)。

### 消费至当前流末尾的构造器

`GreedyBytes`、`GreedyString`、`GreedyRange`、`NullStripped`、`ProcessXor`、`ProcessRotateLeft` 会消费当前流的剩余部分（或读到失败为止）。它们适合位于结构末尾，或置于 `Prefixed` 等具有独立子流边界的包装器内；其后同一层再声明字段时通常读不到预期的后续数据。

<a id="primitives"></a>
## 1. 基础数值、字节与变长整数

### 固定格式整数与浮点

以下均为无参数单例（不可调用），直接作为描述符使用：

| 族 | 名字 | 字节序/符号 |
|---|---|---|
| 大端无符号 | `Int8ub`, `Int16ub`, `Int32ub`, `Int64ub` | big-endian，无符号 |
| 小端无符号 | `Int8ul`, `Int16ul`, `Int32ul`, `Int64ul` | little-endian，无符号 |
| 大端有符号 | `Int8sb`, `Int16sb`, `Int32sb`, `Int64sb` | big-endian，二补码 |
| 小端有符号 | `Int8sl`, `Int16sl`, `Int32sl`, `Int64sl` | little-endian，二补码 |
| 浮点 | `Float16b`, `Float16l`, `Float32b`, `Float32l`, `Float64b`, `Float64l` | IEEE 16/32/64 位，大小端 |

`parse` 返回 `int` / `float`；`build` 接收对应数值。宽度/范围/类型不符是 `FormatFieldError`；输入不足是 `StreamError`。`FormatFieldDescriptor` 是这些单例的公开类型；没有公开构造器。

兼容别名（与目标单例是同一对象）：

| 别名 | 等价于 | 别名 | 等价于 |
|---|---|---|---|
| `Byte` | `Int8ub` | `Half` | `Float16b` |
| `Short` | `Int16ub` | `Single` | `Float32b` |
| `Int` | `Int32ub` | `Double` | `Float64b` |
| `Long` | `Int64ub` | | |

`Int24ub` / `Int24ul` / `Int24sb` / `Int24sl` 是 3 字节整数的预定义实例，分别对应 `BytesInteger(3, …)` 的四种符号/字节序组合。

### 任意字节长度整数

```python
BytesInteger(length, signed=False, swapped=False)
BytesIntegerDescriptor(length, signed=False, swapped=False)  # `BytesInteger(...)` 返回的描述符类型
```

- `length` 是字节数，必须为正整数；`0` 可在构造时使用，但 parse/build 报 `IntegerError`。任意大长度走 Python 大整数路径。
- `signed=True` 使用二补码；`swapped=True` 按小端（字节反序）处理。`swapped` 与 `signed` 可独立组合。
- parse 返回 `int`，build 接收整数；类型错误、超范围、长度为 0 等是 `IntegerError`；读取字节不足是 `StreamError`。
- 固定整数单例失败用 `FormatFieldError`，本族和变长整数失败用 `IntegerError`；这是两套不同的异常面。

### 变长整数

- `VarInt`（单例；也可构造 `VarIntDescriptor()`）：无符号 LEB128。小整数占 1 字节；每字节最高位为继续标记。build 接受任意非负 Python int（超过 u64 时走慢路径）；parse 解码上限为 u64，超过即 `IntegerError`；负数、非整数同样报 `IntegerError`。
- `ZigZag`（单例；也可构造 `ZigZagDescriptor()`）：先 ZigZag 映射（`0→0, -1→1, 1→2, …`）再做 LEB128。接受有符号整数，但当前实现限制在 i64 范围；非整数或超 i64 → `IntegerError`。

两者没有静态尺寸，不能用于要求静态长度的自定义扩展。

### 字节串

```python
Bytes(length)          # BytesDescriptor(length)
GreedyBytes            # GreedyBytesDescriptor 单例（不是函数）
```

- `Bytes(length)`：`length` 是整数常量或整数表达式，单位字节。常量长度在构造时经 `operator.index` 归一化（`Bytes(object())` → 构造器 `TypeError`）；常量长度是静态参数（字段保持必需 positional）；超出 `usize` 的常量（如 `2**100`）在类编译时报 `CompilationError`，负常量可编译但在 parse/build 时报 `FieldLengthError`。parse 读恰好 `length` 字节并返回 `bytes`；不足 → `StreamError`。build 接受 bytes-like（`bytes`/`bytearray`/`memoryview`/定义 `__bytes__`/`__buffer__` 的对象，经 Python 归一化）；转换后的长度必须恰好相等，否则 `FieldLengthError`；非 bytes-like → DataMismatch 类错误（`FormatFieldError`/`GenericConstructError`，协议内异常按 `call_site="value_normalize"` 分类）；长度表达式求值为负 → `FieldLengthError`。
- `GreedyBytes`：读取当前流剩余全部字节并返回 `bytes`；build 写入给定字节串。它没有表达式参数，通常需要实例提供值。
- `BytesDescriptor` 可显式构造，等价于 `Bytes`；`GreedyBytesDescriptor()` 可显式构造一个无参数的 greedy 描述符，但推荐使用单例。

<a id="strings"></a>
## 2. 字符串

支持的编码名：`ascii`、`utf8` / `utf_8` / `u8`、`utf_16_le`、`utf_16_be`、`utf_32_le`、`utf_32_be`。比较前会把 `-` 规范化为 `_` 并转小写；**无后缀编码 `utf16` / `utf_16` / `u16` / `utf32` / `utf_32` / `u32` 不支持**，会在 schema 编译时报 `CompilationError`。UTF-16/32 显式 `_le` / `_be` 不自动读写 BOM。

```python
CString(encoding, **kwargs)
CStringDescriptor(encoding, term=None, include=False, consume=True, require=True)
GreedyString(encoding)       # GreedyStringDescriptor(encoding)
PaddedString(length, encoding)  # PaddedStringDescriptor(length, encoding)
PascalString(lengthfield, encoding)  # PascalStringDescriptor(lengthfield, encoding)
NullTerminated(subcon, term=b"\x00", include=False, consume=True, require=True)
NullTerminatedDescriptor(subcon, term=b"\x00", include=False, consume=True, require=True)
NullStripped(subcon, pad=b"\x00")
NullStrippedDescriptor(subcon, pad=b"\x00")
```

| 构造器 | parse → 值 | build 输入 | 关键边界 |
|---|---|---|---|
| `CString` | 扫描到终止符前，解码为 `str` | `str`；编码后写数据再写终止符 | `term=None` 时默认是编码单元的全零串（UTF-8/NUL 为 `b"\x00"`，UTF-16 为两字节 0）。`include=True` 把终止符包含在待解码数据中；`require=False` 在 EOF 仍未找到终止符时使用已读数据。**`consume` 被接受但当前实现忽略（始终消费终止符）**。自定义 `term` 必须是非空 `bytes`。 |
| `GreedyString` | 读取剩余字节并解码 | `str` | 读到当前流末尾；不写终止符。 |
| `PaddedString` | 读固定 `length` 字节，右剥编码单元的全零 pad，再解码 | `str`；超出长度 → `PaddingError`，不足补零字节 | `length` 可为整数或表达式（引用前序字段）。`length` 是**总字节数**，不是字符数；表达式结果为负 → `FieldLengthError`。 |
| `PascalString` | 先解析 `lengthfield` 得到字节数 N，再读 N 字节解码 | `str`；按编码后的字节数写前缀 N | `lengthfield` 是产生整数的描述符（如 `Byte`、`VarInt`）；N 是字节数，不是字符数。 |
| `NullTerminated` | 扫描终止符（不包含，默认）后，把所得字节交给 `subcon.parse` | 先 `subcon.build`，再写 `term` | `subcon` 不必是 `GreedyBytes`，只需能处理扫描到的字节。`include` / `consume` / `require` 都生效；`consume=False` 会把终止符留在流中供后继字段读取。 |
| `NullStripped` | 读取当前流剩余字节，右剥 `pad`，再交给 `subcon.parse` | 仅转发 `subcon.build`，不自动补 pad | `pad` 必须是非空 `bytes`；多字节 pad 按完整单元剥离。通常与固定长度外层配合使用。 |

错误：

- 非法编码字节、UTF-8/ASCII 解码失败、ASCII 输入非 ASCII、build 传入非 `str` → `StringError`。
- 不支持的编码名/裸 `utf16` / `utf32` → schema 编译时 `CompilationError`；不是运行期 `StringError`。
- `PaddedString` 编码后过长 → `PaddingError`；源数据不足 → `StreamError`。

`StringEncoded(subcon=None, encoding=None)` 是保留的兼容函数，**任何调用都立即抛 `StringError`**，不执行转换。迁移方式见 [errors.md](errors.md#stringencoded)。

<a id="bit"></a>
## 3. 位域、字节域与位变换

```python
BitsInteger(length, signed=False, swapped=False)  # BitsIntegerDescriptor
Bit()      # BitsIntegerDescriptor(1, False, False)
Nibble()   # BitsIntegerDescriptor(4, False, False)
Octet()    # BitsIntegerDescriptor(8, False, False)
Bitwise(subcon)       # BitwiseDescriptor(subcon)
Bytewise(subcon)      # BytewiseDescriptor(subcon)
Padding(length, pattern=b"\x00")  # PaddingDescriptor(length, pattern)
BitsSwapped(subcon)   # BitsSwappedDescriptor(subcon)
ByteSwapped(subcon)   # ByteSwappedDescriptor(subcon)
```

### `BitsInteger` 与 bit 域

- `length` 表示 bit 数：规范范围是 1–64。负数和大于 64 的常量在类编译时 `CompilationError`；0 允许构造/编译，但 parse/build 报 `IntegerError`。**表达式 `length` 不支持**（编译期 `CompilationError`）。
- 按 MSB-first 读取/写入。`signed=True` 使用二补码；`swapped=True` 反序字节，要求 `length % 8 == 0`，否则运行期 `IntegerError`。
- 解析结果/build 输入是整数；越界/非整数/宽度非法 → `IntegerError`。
- 规范用法是在 `BitStructMixin` 类中，或放进 `Bitwise(subcon)`。`Bitwise` 在边界处把字节流切换为 bit 游标；若内部消耗的 bit 总数不是 8 的倍数，**parse/build 结束会报 `StreamError`**（`BitField` 内核变体映射到 `StreamError`），不是静默截断。`BitStructMixin` 仅是自动将根结构包入 `Bitwise` 的语法糖。
- 当前编译器不在普通 `StructMixin` 顶层禁止 `BitsInteger(8)`，实测可用；但这不属于推荐的 bit 域契约，不应在普通结构中依赖跨字段的半字节/bit 游标。
- `BitwiseDescriptor(subcon)` / `Bitwise(subcon)` 可以嵌套；`BytewiseDescriptor(subcon)` / `Bytewise(subcon)` 在 bit 域内为内部子构造器重建字节流，使内部在字节域处理（例如在 `BitStructMixin` 内声明一个完整的 `Int32ub`）。

### `Padding`

- 长度单位由编译上下文决定：普通/`Bytewise` 字节域按字节；`Bitwise` / `BitStructMixin` 按 bit。
- `length` 必须是整数常量（表达式 `length` 不支持，编译期 `CompilationError`）；负长度编译期拒绝。
- 字节域的 `pattern` 接受 `bytes`/`bytearray`（取首字节；空 bytes 视为 0）或 0–255 的 int；bit 域只接受 0 或 1（`b"\x00"` / `b"\x01"` 或等值 int），其他 pattern 在类创建时报 `PaddingError`，`path` 指向该字段。
- parse 消费填充字节/位（bit 域的填充位不当作数据）；build 写 pattern。`Padding` 是值提供型/Void 节点，`rfield` 或 `field` 均可，实例值不驱动结果。

### 位/字节变换

- `BitsSwapped(subcon)`：对子构造器编码的每个字节做 8 位 bit 反转（例如 `0xF0 → 0x0F`）。
- `ByteSwapped(subcon)`：反转整个子构造器结果的字节顺序。
- 实现按子构造器的静态尺寸工作；**变长/动态尺寸子构造器不在此契约支持范围内**。例如 `BitsSwapped(GreedyBytes)` 的 parse 会在 transform 处报 `GenericConstructError`（原因含 inner sizeof failed/GreedyBytes size undefined）；其 build 可能按给定 data 长度工作，但不可依赖。`BitsSwapped`/`ByteSwapped` 内部按字节域编译，不是 bit 域包装器。
- `Int24ul` ↔ `ByteSwapped(Int24ub)` ↔ `BytesInteger(3, swapped=True)` 是等价的字节序视角。

<a id="arrays"></a>
## 4. 数组、循环与迭代状态

```python
Array(count, subcon, discard=False)            # ArrayDescriptor(...)
GreedyRange(subcon, discard=False)            # GreedyRangeDescriptor(...)
PrefixedArray(countfield, subcon)             # PrefixedArrayDescriptor(...)
Index()                                       # IndexDescriptor()
StopIf(condfunc)                              # StopIfDescriptor(condfunc)
RepeatUntil(terminator, subcon, discard=False) # RepeatUntilDescriptor(...)
Element()                                     # ElementDescriptor()
```

### `Array`

- `count` 是整数常量或整数表达式（引用前序字段）。parse 返回 Python `list`；build 从可迭代对象取元素。元素不足的读取 → `StreamError`（`path` 带 `[index]`）；build 元素数不等于 count → `RangeError`；负数 count：常量在类编译时 `CompilationError`，表达式求值为负 → `RangeError`。
- `discard=True` **只影响 parse 收集**：仍逐个消费元素但返回空列表 `[]`；build 仍要求列表长度等于 count。
- 元素子构造器内部可以再含表达式（如 `Array(n, Bytes(m))`），但同一字段的扁平参数名冲突规则适用（见 [expressions.md](expressions.md#limits)）。

### `GreedyRange`

- 反复解析 `subcon`，直到元素以 DataMismatch 失败或遇到 `StopIf` 哨兵；失败时把流回退到最近一次成功位置，返回已收集列表。**仅以 DataMismatch 失败的元素触发回退终止；`ExplicitError`/`CancelParsing`（含子类）、`KeyboardInterrupt`/`SystemExit`、User/Program 类错误直接传播**（例如 Adapter 内的普通异常会被包装为带 `__cause__` 的 `GenericConstructError` 向上抛出，而不是终止列表）。`discard=True` 仍消费到终止但只返回 `[]`。
- build 遍历给定列表并逐个写；任一元素 build 失败即向上传播，不存在与“读不到即停止”对等的回退。
- 已知反例：`GreedyRange(GreedyRange(...))` 可能停在 EOF 而不前进，不应如此嵌套；应使用 `GreedyRange(Array(N, ...))` 或明确的边界。

### `PrefixedArray`

- `countfield` 先给出**元素数量**（不是字节数）：parse 得 N 后循环 N 次 `subcon`；build 用 `len(list)` 写 countfield，再写元素。
- 计数为负 → `RangeError`；数据不足 → `StreamError`，`path` 带失败元素索引；`countfield` 自身错误带 `lengthfield` 路径段。
- 与 `Prefixed` 的区别：`Prefixed` 的前缀是字节数并构造子流；`PrefixedArray` 的前缀是元素个数。

### `Index`、`StopIf`、`Element`、`RepeatUntil`

- **`Index()`** 读取当前数组/重复迭代下标。规范用法是元素结构的 RO 字段：`i: int = rfield(Index())`，随后可在后续字段表达式中引用 `i`。在迭代之外使用会在 parse 时抛 `IndexFieldError`（不是返回 `None`）；build 时由循环写入当前下标。
- **`StopIf(condfunc)`**：`condfunc` 是 `True`/`False` 常量或引用前序字段的整数表达式；真时发出内部 `StopFieldError` 哨兵。外层 `Struct` 捕获后停止后续字段（返回已经构造的实例）；`GreedyRange` 捕获后结束迭代并回退；**`Array` 不捕获**，不应将 `StopIf` 用作定长数组的提前退出机制。正常用法为 `rfield(StopIf(...))`。用户不应捕获或依赖该内部哨兵。
- **`Element()`**：`RepeatUntil` 终止表达式中的“当前元素”入口。规范用法是 `rfield(Element())`，声明在 `RepeatUntil` 字段之前；解析结果中的该字段恒为 `None`（循环期间按元素临时更新）。终止表达式中**第一个被引用的字段必须是这个 Element 字段**；还可引用 `Index()` 字段（每次迭代同步下标）和普通前序字段（保持固定值）。
- **`RepeatUntil(terminator, subcon, discard=False)`**：
  - parse 逐个解析元素（包含最后满足终止条件的元素），直到 terminator 求值非零；若先到 EOF 仍未命中 → `StreamError`，`path` 定位到失败元素下标。不是 GreedyRange 的“EOF 正常结束”。
  - build 逐个写列表元素，直到某个元素满足 terminator；整个列表都不满足 → `RepeatError`。
  - terminator 必须是引用 Element 字段的整数表达式；不能是 callable（构造时 `CompilationError`），也不能是纯常量/不引用任何字段（类编译时 `CompilationError`）。
  - `discard=True` 只影响 parse 收集（返回空列表，但仍求值终止条件）；build 仍消费列表。`Array` 与 `RepeatUntil` 内层子构造器里的表达式支持规则同上。

<a id="streams"></a>
## 5. 流定位与前缀

```python
Seek(at, whence=0)                 # SeekDescriptor(at, whence)
Pointer(offset, subcon, stream=None, relativeOffset=False)
PointerDescriptor(offset, subcon, stream=None, relativeOffset=False)
Prefixed(lengthfield, subcon, includelength=False)
PrefixedDescriptor(lengthfield, subcon, includelength=False)
```

- **`Seek(at, whence=0)`**：`whence` 是 0=Start、1=Current、2=End，其他值/非整数在类编译时报 `CompilationError`。`at` 是整数或引用前序字段的表达式。parse 返回定位后的位置（`int`）并移动流；build 执行定位（其后写入可从新位置继续；超前位置以零字节补洞，实测）。`Seek` 不应用于长度计算之外的用途；没有公开的流对象。
- **`Pointer(offset, subcon, stream=None, relativeOffset=False)`**：
  - `offset >= 0` 绝对定位（默认）；`offset < 0` 从 EOF 向前；`relativeOffset=True` 时相对当前位置。`offset` 可为字段表达式。parse 读取后恢复主流位置（Pointer 不占主流位置）；build 先定位写入再恢复当前位置，目标超出现有长度时零填充间隙，落入已写区域时覆盖该处字节。
  - **`stream` 非 `None` 不支持**（换流），在类编译时报 `CompilationError`。`Bitwise` 域内未定义 `Pointer` 的行为，应避免使用。
- **`Prefixed(lengthfield, subcon, includelength=False)`**：
  - 前缀给出**字节数**：parse 先取长度，创建该长度的子流，再在子流上执行 `subcon`；build 先把 `subcon` 构建到缓冲，再写“数据长度（若 `includelength=True` 则再加 lengthfield 自身静态大小）”，最后写数据。
  - 长度必须是非负整数；负数/非整数 → `RangeError`；声明的子流长度超过剩余流 → `StreamError`；长度短于 `lengthfield` 自身大小（`includelength=True`）→ `RangeError`。`subcon` 在子流中消费少于声明长度时，剩余子流被忽略但主流仍跨过整个声明长度；消费超过子流长度则子流 EOF → `StreamError`。
  - `includelength=True` 需要 lengthfield 有静态大小；动态长度字段无法用于该模式（属静态大小限制，无公共 sizeof 入口）。
  - 前缀字段可以是 `Byte`、`Int16ub`、`VarInt` 等整数描述符；前缀长度不是元素个数（后者为 `PrefixedArray`）。
- `Seek` 是 `Control` 节点：实例化默认 `None`，但 build 仍会执行流操作，实例值不决定字节；`Seek` 位于 `rfield` 或 `field` 都不改变其流副作用。`Pointer` / `Prefixed` 是普通包装器（Instance 来源）：它们需要子构造器的值，字段是否可省按子树是否含表达式程序判断；例如 `Pointer(0, Int8ub)` 与 `Pointer(0, Bytes(1))` 都是必需 positional，而 `Pointer(0, Bytes(n))` 因 `Bytes` 的表达式程序默认为 `None`。

<a id="value-control"></a>
## 6. 值提供、校验、控制与调试包装器

```python
Subconstruct(subcon)                     # SubconstructDescriptor(subcon)
Peek(subcon)                             # PeekDescriptor(subcon)
RawCopy(subcon)                          # RawCopyDescriptor(subcon)
Rebuild(subcon, func)                    # RebuildDescriptor(subcon, func)
Pass                                     # PassDescriptor 单例（不是调用）
Const(value, subcon=None)                # ConstDescriptor(value, subcon=None)
Default(subcon, value)                   # DefaultDescriptor(subcon, value)
Check(func)                              # CheckDescriptor(func)
Terminated                               # TerminatedDescriptor 单例（不是调用）
Probe(into=None, lookahead=None)         # ProbeDescriptor(into=None, lookahead=None)
Aligned(modulus, subcon, pattern=b"\x00")# AlignedDescriptor(...)
```

### 透传、预读与原始字节

- **`Subconstruct(subcon)`**：完全转发 parse/build 的透传包装器（Python construct 中它是 Adapter 基类；本库中已具体化）。没有额外转换或值语义。
- **`Peek(subcon)`**：parse 从当前位置尝试子构造器，无论成功/失败都恢复流位置；成功返回子结果，DataMismatch 失败返回 `None`。`ExplicitError`/`CancelParsing`（含子类）、User/Program/Host 类错误透传（不返回 `None`）。build 是 no-op（不校验对象），节点不写字节；通常作为 `rfield(Peek(...))`。见 [known-issues.md](known-issues.md#exceptions)。
- **`RawCopy(subcon)`**：parse 记录 `offset1`，执行子解析，记录 `offset2`，重读并返回普通 `dict`：
  `{"data": 原始bytes, "value": 子解析值, "offset1": int, "offset2": int, "length": int}`。
  build 需要 `dict`：有 `"data"` 键时直接写该 bytes（优先）；否则有 `"value"` 键时调用子构造器；两者都没有 → `GenericConstructError`。build 不会把生成的原始字节回填到该 dict，也不存在 construct 的返回容器。

### 构建期求值与零字节节点

- **`Rebuild(subcon, func)`**：parse 转发子构造器；build **忽略传入实例值**，求值 `func`（整数表达式）后用结果构建。`func` 不接收 callable/lambda；字段可为 RW 或 RO。
- **`Pass`**：无参单例，parse 返回 `None`，build 不写任何字节。`PassDescriptor()` 是同一语义的类型形式；`Switch(..., default=None)` / `If` 把它用作空分支。
- **`Const(value, subcon=None)`**：`value` 在构造时归一化（int 子类/`IntEnum`/`__index__` 对象 → 精确 `int`）；parse 校验子解析结果 `== value`，不等 → `ConstError`；build 在输入为 `None` 或等于 value 时使用 value，否则 `ConstError`。`subcon=None` 仅在 `value` 为 `bytes`/`bytearray` 时自动取 `Bytes(len(value))`；其他类型必须显式给 `subcon`，否则在 `Const(...)` 调用时 `CompilationError`。
- **`Default(subcon, value)`**：parse 转发；build 收到 `None` 时求值 `value`，否则使用实例值。`value` 必须是整数常量或引用前序字段的整数表达式；不支持 bytes/str 等任意 Python 默认值或 callable。
- **`Check(func)`**：零字节校验节点。parse 和 build 都求值整数表达式；0 为假 → `CheckError`，非零通过。`func` 不是 callable 的布尔回调；例如 `Check(1)` 可通过，`Check(True)` 会因表达式 bool 不受支持而无法编译。推荐用 `rfield(Check(...))`。
- **`Terminated`**：无参单例。parse 断言当前流已到 EOF，仍有剩余字节 → `TerminatedError`；空流通过。build 不写字节。放在结构末尾用 `rfield(Terminated)`。
- **`Probe(into=None, lookahead=None)`**：调试探针。parse/build 时向 stdout 打印带 `Probe, path is ...` 的横幅、上下文（`into` 为字段名时只显示该字段；字段名在编译期解析，缺失/歧义/前向/WO 报 `CompilationError`）以及 `lookahead` 指定的后续字节 hex；不消费/不推进流。`into` 只接受字段名字符串或 `None`，`lookahead` 只接受整数或 `None`；不支持 `Probe(lambda ctx: ...)`。通常写作 `rfield(Probe())`；不带 `into` 时打印当前只读上下文快照。**stdout 输出是文档化用途，不是缺陷**。按名可见性：宿主 Struct 前序字段 + 当前包装器（`Sequence`/`Union`/`FocusedSeq`）局部字段；宿主与局部同名或多层局部同名 → 歧义 `CompilationError`；嵌套 `StructMixin` 字段不可按名跨层引用。见 [known-issues.md](known-issues.md#context)。

### 对齐

- **`Aligned(modulus, subcon, pattern=b"\x00")`**：inner 完成后按已经消耗的字节数补齐到 `modulus` 的整数倍。`modulus` 是整数常量或引用前序字段的表达式；常量 < 2 在类编译时 `CompilationError`，运行期表达式 < 2 → `PaddingError`。`pattern` 必须是恰好 1 字节的 `bytes`（int 形状不支持），否则编译期 `PaddingError`。
- parse **消费**补齐字节但不校验其内容；build 写 `pattern` 的重复。实例化默认值随 inner 的根分类（例如 `Aligned(4, Int16ub)` 与 `Aligned(4, Bytes(2))` 都是必需值；`Aligned(4, Bytes(n))` 因 `Bytes` 的表达式程序而为 `None`）。

<a id="display"></a>
## 7. 显示包装器

```python
Hex(subcon)       # HexDescriptor(subcon)
HexDump(subcon)   # HexDumpDescriptor(subcon)
```

- `Hex(subcon)`：parse 后按子结果类型包装显示类：整数 → 带 `0x` 定宽字符串形式的 int 子类；`bytes` → bytes 子类（`str()` 形如 `unhexlify('...')`）；`dict` → dict 显示子类；其他类型透传。`build` 完全转发子构造器，接受普通值。
- `HexDump(subcon)`：只包装 `bytes`（`str()` 为含行偏移的 `hexundump(...)` 风格）和 `dict`；整数等不包装，原样返回。`build` 同样转发。
- 显示类是**返回值类型**的细节（未被 `__all__` 导出）；不应导入。显示包装不改变字节语义，字段是否必需/可省跟随 inner 的根节点（`HexDump(Int32ub)` 仍必需）。

<a id="checksum"></a>
## 8. 校验和

```python
Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)
ChecksumDescriptor(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)
```

两种严格互斥的数据源，构造时校验，违反即 `CompilationError`：

1. **`bytesfunc`（ContextBytes）**：`bytesfunc` 是**字段名字符串**，引用已经存在于 context 中的直接 `bytes` 字段。它不能是 callable、表达式或 `RawCopy` 的 `dict["data"]`。
2. **`start` + `end`（StreamRange）**：两个都必须提供；是整数或引用前序字段的表达式，表示当前流中的半开区间 `[start, end)`。两者缺一/只给一个都不合法；与 `bytesfunc` 混用也不合法。区间越界 → `ChecksumError`。

`hashfunc` 接受：

- `HashAlgo` 枚举成员（Rust 内置、零 Python 回调）：`MD5`、`SHA1`、`SHA256`、`SHA512`、`CRC32`、`ADLER32`。摘要长度分别是 16/20/32/64/4/4 字节；`CRC32` 和 `ADLER32` 按 **4 字节 big-endian** 输出（与 `zlib.crc32(data).to_bytes(4, "big")` 一致）。`HashAlgo` 定义见 [macros.md](macros.md#hashalgo)。
- Python callable：接收 `bytes`，返回摘要 `bytes`。这是明确的 FFI 回调慢路径，构造器接受它；它不属于需要字段表达式的参数。

parse：先解析 `checksumfield`，再计算源数据的摘要，不相等 → `ChecksumError`；相等则返回已解析的校验字段值。build：重新计算摘要并写 `checksumfield`，**忽略实例中提供的校验字段值**（即使给了错误值也会重算；测试锁定）。parse/build 的摘要源必须是 bytes-like 字段值（`bytes`/`bytearray`/`memoryview`/`__bytes__`/`__buffer__` 对象，归一化为精确 `bytes`；ContextBytes 模式下 `RawCopy` 的 `dict` 值不算 bytes）。

`bytesfunc` 是字段名字符串（不是 callable），在编译期解析：可引用宿主 Struct 的前序字段与当前包装器的局部字段；缺失/歧义/前向/WO → `CompilationError`；嵌套 `StructMixin` 字段不可跨层引用。运行期只校验该字段值为 bytes-like。见 [known-issues.md](known-issues.md#context)。

<a id="mapping"></a>
## 9. 映射、枚举与集合校验

```python
Enum(subcon, *merge, **mapping)       # EnumDescriptor(subcon, *merge, **mapping)
FlagsEnum(subcon, *merge, **flags)    # FlagsEnumDescriptor(subcon, *merge, **flags)
Mapping(subcon, mapping)              # MappingDescriptor(subcon, mapping)
OneOf(subcon, valids)                 # OneOfDescriptor(subcon, valids)
NoneOf(subcon, invalids)              # NoneOfDescriptor(subcon, invalids)
```

- **⚠️ inner 表达式限制**：以下 `Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` 编译 inner 时会丢弃表达式程序；`Enum(Bytes(n), A=1)` 等写法在类编译时失败并给出误导性的“no expression program”错误。仅不依赖表达式的 inner（如 `Int8ub`、`Bytes(2)`）可用；见 [known-issues.md](known-issues.md#expr-forwarding)。

- **`Enum`**：`*merge` 支持 `enum.IntEnum` 类或 `dict`，`**mapping` 是 label→int；映射表在构造时复制为精确 `dict`，查找键/值经 `Int` 归一化（`int` 子类、`IntEnum` 可用；非精确键不触发用户的 `__hash__`/`__eq__`，类型不支持为 DataMismatch）。parse 命中 label → `str` 子类 `EnumIntegerString`（`== label`、`str()` 是 label、`int(obj)` 是 raw、`.intvalue` 是 raw）；未命中 → `int` 子类 `EnumInteger`，**不报错**。这两个内部类型由 `_internals` 单一定义、`_descriptors` 重导出，未从 `__all__` 导出。build：`int`（含 bool/int 子类/`IntEnum`，经归一化）直接作为 raw 值；字符串 label 查映射；未知 label → `MappingError`。未知整数 build 也直接通过（由子整数节点决定范围）。
- **`FlagsEnum`**：`**flags` 定义 `name=mask`；build 的 flag 值接受 bool 及定义 `__bool__` 的对象（经 Python 归一化）；`*merge` 当前**只识别 `dict`**，传入 `enum.IntEnum` 类会被接受但不会展开 flags（实测得到空映射），因此不应使用 IntEnum merge，应改用 `**flags` 或 dict。parse → 普通 `dict`，为每个声明的 flag 生成 `bool`（无内部键）；build 接受部分键 dict（缺省为 False）、整数、或 `"A|B"` 竖线字符串；未知 label → `MappingError`。未声明的位不产生额外输出键。
- **`Mapping`**：`mapping` 是 raw→对象；build 用反向映射。parse 未命中 → `MappingError`；build 未命中 → `MappingError`（不是 Enum 的 int fallback）。映射表在构造时复制为精确 `dict`，查找键在运行期经 `Int`/标量归一化（`int` 子类/`IntEnum` 可用）；非精确键与查找不派发用户的 `__hash__`/`__eq__`，类型不支持为 DataMismatch 类的 `MappingError`（不是用户异常）。反向映射若多个 raw 映射到相同对象，以最后一项为准。
- **`OneOf` / `NoneOf`**：`valids`/`invalids` 接受任意可转成 `frozenset` 的可迭代对象（推荐 set/frozenset）。parse 与 build 都校验：不属于 `valids` / 属于 `invalids` → `ValidationError`。校验使用 Python 相等语义（例如 `True == 1`）。

<a id="containers"></a>
## 10. 联合、序列、变换与命名元组

```python
Union(parsefrom, *subcons, **subconskw)  # UnionDescriptor(parsefrom, *subcons, **subconskw)
Sequence(*subcons, **subconskw)         # SequenceDescriptor(*subcons, **subconskw)
ProcessXor(padfunc, subcon)             # ProcessXorDescriptor(padfunc, subcon)
ProcessRotateLeft(amount, group, subcon) # ProcessRotateLeftDescriptor(amount, group, subcon)
NamedTuple(tuplename, tuplefields, subcon) # NamedTupleDescriptor(tuplename, tuplefields, subcon)
```

### `Union`

- `parsefrom` **只支持** `None`、整数下标（非负）或命名子构造器的名字字符串；`str` 必须匹配某个关键字子构造器名。**不支持字段引用/算术表达式**（类编译时 `CompilationError`，提示 `use None/int/str`），也不支持 callable。
- parse：从同一回退位置依次解析所有子构造器，每个都尝试后 seek 回 fallback；返回只包含且全部为**命名**子构造器的结果的普通 `dict`。位置参数（匿名）会被解析参与 forward 记录，但不进入结果 dict，也不能作为 build 目标。
- `parsefrom=None`：留在回退位置（后一个字段重新读同一段）；`parsefrom=int`：前进到该位置 subcon 解析结束处（索引按所有 subcons 计，包括匿名）；`parsefrom=str`：按名找命名子构造器。索引越界 → `UnionError`。
- build：`obj` 必须是 `dict`（否则 `UnionError`）；按子构造器声明顺序查找第一个**名字存在于 dict**的命名子构造器并构建该值；无命中 → `UnionError`。关键字子构造器按参数顺序追加在位置参数之后。
- `Union` 分支内部的长度/计数表达式可以引用宿主 Struct 的前序字段（例如 `Union(0, raw=Bytes(n), num=Byte)`）；这不是 `parsefrom` 表达式支持。

### `Sequence`

- `*subcons` 按位置解析；`**subconskw` 只是把这些子构造器命名为关键字形式（追加在后面），**解析结果仍是按位置的 `list`**，不是 dict。
- build 按位置取 list 元素；元素级值提供节点可在 list 缺尾部元素时补值（例如 `Sequence(Byte, Default(Byte, 0)).build([7])` 可写第二字节 0）；必需元素不足最终由元素节点报错。
- 命名子构造器把名字写入子上下文（可供调试等使用），不会改变返回列表的形状；它不会生成可在后续表达式中使用的 Python 字段引用。

### `NamedTuple`

- `tuplename` 是字符串；`tuplefields` 是空白分隔的字符串或字符串列表。其他类型 → `CompilationError`。
- `subcon` 在编译后必须是 `Struct` / `StructRef`、`Sequence`、`Array` 或 `GreedyRange` 之一；其他根节点（如单独的 `Byte`、被 `Prefixed` 包装的结构）在类编译时 `CompilationError`，不会推迟到 parse 才失败。
- **⚠️ inner 表达式限制**：编译 `NamedTuple` 的 inner 时当前丢弃表达式程序；`NamedTuple("T", "a b", Sequence(Bytes(n), Byte))` 会在类编译时报 `Bytes field has non-constant length but no expression program was provided`。见 [known-issues.md](known-issues.md#expr-forwarding)。
- Struct 模式：parse 按字段名取值构造 namedtuple；实例中额外的字段被忽略（与 Python construct 的差异）。Sequence 模式：parse 按位置传入；元素不足/过多或无法提取字段时 `NamedTupleError`。
- build：Struct 模式接受带相应属性的 namedtuple 等；Sequence 模式接受 namedtuple 或可迭代对象；不可迭代 → `NamedTupleError`。实例字段仍是必需值（`Instance` 来源）。

### 字节变换

- **`ProcessXor(padfunc, subcon)`**：先从当前流读到末尾，对每个字节按 pad 循环 XOR，再在子流上执行子构造器。`padfunc` 可为 0–255 的 int（单字节）、非空 `bytes`（循环使用），或求值为整数的前序字段表达式；**不接受 callable**。`pad=0` 是恒等快速路径。parse/build 用同一变换（XOR 自反）。
- **`ProcessRotateLeft(amount, group, subcon)`**：读到末尾后按 `group` 字节为一组左旋 `amount` 位，再执行子构造器；build 反向旋转（负 amount）。`group >= 1` 且数据长度必须是 `group` 的倍数，否则 `RotationError`；非正 `group` 在 parse/build 都 → `RotationError`。`amount` / `group` 都支持整数或表达式；不接受 callable。`group=1` 是单字节旋转，其他组走通用旋转。
- 两者均读到当前流末尾，其后同层字段通常读不到数据；应置于 `Prefixed` 内以限定边界。

<a id="conditional"></a>
## 11. 条件分支与焦点序列

```python
If(condfunc, subcon)                       # 返回 IfThenElseDescriptor(cond, subcon, Pass)
IfThenElse(condfunc, thensubcon, elsesubcon)
IfThenElseDescriptor(condfunc, thensubcon, elsesubcon)
Switch(keyfunc, cases, default=None)       # SwitchDescriptor(keyfunc, cases, default=None)
Select(*subcons)                           # SelectDescriptor(subcons)  # 注意类型版接收列表
FocusedSeq(parsebuildfrom, *subcons)       # FocusedSeqDescriptor(parsebuildfrom, subcons)
Renamed(name, subcon)
```

- 条件（`condfunc` / `keyfunc`）：可以是 `True`/`False` 常量（对 `IfThenElse` 与 `StopIf`；`Switch` 也接受 bool/int）或引用前序字段的整数表达式。**不接受 Python callable**；`SwitchDescriptor` 在构造时就拒绝 callable，其他写入类编译时失败。字段表达式内仍不允许 bool 常量（应使用 0/1）；整个条件参数是特例。
- `If` 是宏，不是单独的节点类型，返回 `IfThenElseDescriptor`；没有公开的 `IfDescriptor`。选择真/假分支时，另一个分支不消费任何字节。
- `Switch(keyfunc, cases, default=None)`：`cases` 的键在构造时归一化为精确 `int`（`int` 子类/`IntEnum`/`__index__` 对象可用；不支持的类型 → 构造器 `TypeError`）；`cases` 是 `{int: subcon}`；未命中用 `default`；`default=None` 会转成 `Pass`（不是 Python `None` 值）。不应传入 callable 作为 key；`Switch` 的 `keyfunc` 支持单字段引用和算术表达式（实测 `typ + 1`）。`cases` 缺失/非 dict 会报错。
- **`Select(*subcons)`**：按顺序尝试候选；第一个成功者返回，每次以 DataMismatch 失败时回退流位置。全部候选以 DataMismatch 失败 → `SelectError`（只含 base message/`path`/类别，默认不保留候选链，无 `candidates` 属性）。`ExplicitError`/`CancelParsing`（含子类）、普通用户异常（User）、程序错误（Program）与 `KeyboardInterrupt`/`SystemExit`（Host）不是候选失败，立即向上传播（传播前回滚本候选的 Context 副作用）。以 DataMismatch 失败的候选回滚流位置与 Context 副作用后再试下一候选。build 在临时缓冲上逐一尝试，成功后才提交到主流；全部失败 → `SelectError`（`no subconstruct matched: <obj>`）。空 `Select()` 在 parse/build 时 `SelectError`。见 [known-issues.md](known-issues.md#exceptions)。
- `FocusedSeq(parsebuildfrom, *subcons)`：解析结果只返回焦点字段的值（不是整个序列/类实例）；build 也只接收一个焦点值，其余元素收到的输入为 `None`，必须由它们自己的节点语义处理（`Pass`/`Padding`/常量值节点可写，普通值节点会报错）。`parsebuildfrom` 必须是字符串并匹配一个用 `Renamed("name", subcon)` 声明的名字；否则在构造/编译时失败。`FocusedSeqDescriptor` 的类型版接收 `subcons` 列表；工厂版接收可变参数。
- `Renamed(name, subcon)`：为 `Union` / `Sequence` / `FocusedSeq` 中的子构造器命名（通常通过字典关键字参数或别名参数使用）；不是通用字段 Adapter 或值转换器。
- **表达式上下文**：这些条件/容器内部的表达式可读取宿主结构的前序字段，`Sequence` / `Union` / `FocusedSeq` 的子上下文也会继承外层表达式槽位（当前实现与测试锁定）；不应将整个条件容器视为对跨嵌套 `StructMixin` 字段的访问。详见 [expressions.md](expressions.md#context)。

<a id="unsupported"></a>
## 12. 明确不支持或不可依赖的形态

以下均为非推荐用法或已被明确拒绝的形态；更完整的错误与测试证据见 [compatibility.md](compatibility.md)。

- 单独调用任意描述符的 `.parse()` / `.build()`；`FormatFieldDescriptor` / `CompiledSchema` 的用户构造。
- `BitsInteger(length=表达式)`、`Padding(length=表达式)`：只有常量长度支持。
- `Union` 的 `parsefrom` 是字段引用/算术表达式（`None`/非负 int/命名 str 之外都拒绝）；`Pointer(stream=非 None)`。
- `Switch` / `If` / `IfThenElse` / `RepeatUntil` / `Rebuild` / `Default` / `Check` 等接受 lambda/callable，或接受布尔/浮点常量当表达式；在字段表达式中使用 `/`、`**`、位反射运算、Python `and/or/not`。
- 用 `dataclasses.field` 代替 `neoconstruct.field`；继承业务结构类；`__slots__`/`slots=True`；`context=` 非 None。
- 期望 `GreedyRange` 吞掉 `ExplicitError`/用户异常/`KeyboardInterrupt`（它只对 DataMismatch 回退终止，其它类别传播）；在普通 `Array` 中依赖 `StopIf` 提前退出。
- `Checksum` 的 `bytesfunc` 接收 callable/表达式/dict 路径；同时传 `bytesfunc` 和 `start/end`；`start`/`end` 只传一个。
- `FlagsEnum` 的 IntEnum `*merge`（当前不展开）；`Timestamp(..., "msdos", "msdos")` 的 build（当前缺陷，见 [macros.md](macros.md#timestamp)）；缺 `arrow` 时的 `Timestamp`。
