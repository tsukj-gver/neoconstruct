# neoconstruct API 速查

> 回 [入口 SKILL](../SKILL.md) · 要照着写代码看 [cookbook.md](cookbook.md) · 排错看 [pitfalls.md](pitfalls.md) / [debugging.md](debugging.md)

本文按当前仓库的公开 API 整理。用户入口是 `@dataclass` 的 `StructMixin` 子类：`Cls.parse(data)` / `instance.build()`。**多数描述符对象本身没有 `.parse()`/`.build()`**（`Adapter` 只在其 subcon 自身有这两个方法时可独立调用）；请把它们放进 Struct 字段，不要照搬 Python construct 的独立描述符调用。

> **⚠️ 当前已知问题（非承诺）**：表达式在 `Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`/`NamedTuple` 的 inner 丢失、VM 32 槽仅在运行期报错等见仓库 [docs/api/known-issues.md](../../../docs/api/known-issues.md)（已修复项以 ✅ 标注）。这份速查以常规可用路径为主，遇到边界先核对那里。

## 1. 声明结构：字段模式与值语义

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, wfield, Int8ub, Computed

@dataclass
class Packet(StructMixin):
    magic: int = field(Int8ub)                  # RW：parse 存；build 从实例取
    version: int = field(Int8ub, default=1)     # RW + 默认值（kw_only）
    length: int = rfield(Computed(magic + 1))   # RO：init=False，通常自动计算
    reserved: bytes = wfield(Int8ub)            # WO：parse 消费但不保存；build 仍要写
```

| 声明 | 模式 | 行为 |
|------|------|------|
| `field(subcon)` | RW | parse 后存到实例属性；build 从实例取值写入。 |
| `rfield(subcon)` | RO | `init=False`，不出现在 `__init__`；parse 时若节点有值就保存；适合 `Tell`、`Computed` 等自动字段。 |
| `wfield(subcon)` | WO | parse 时消费相应字节但不保存该字段；build 从实例取值（或补值）写入；适合 padding/reserved。 |
| `field(subcon, default=X)` / `wfield(subcon, default=X)` | RW/WO + 默认 | 自动设置 `kw_only=True`；`rfield` 没有 `default` 参数。 |

补充规则：

- 必须同时写 `@dataclass` 和继承 `StructMixin`（位域用 `BitStructMixin`）。缺少 `@dataclass` 时首次 `parse`/`build` 以带原因的 `CompilationError` 拒绝；类没有生成的 `__init__`/`repr`/`eq`。
- 值提供字段的隐式初值不是统一 `None`：`Const` 的不可变标量及常量折叠的 `Default`/`Rebuild`/`Computed` 可带具体默认值；表达式型 `Default`/`Rebuild`/`Computed`、`Padding`、`Peek`、`Tell` 等通常为 `None`；`Bytes(2)` 等常量长度/计数字段是必填；`Bytes(n)` 字段引用字段为 `kw_only=True, default=None`，缺值到 build 才报错。推荐自动/控制字段用 `rfield()`：不进入 `__init__`，也不会在源实例上与 parse 结果产生虚假差异。完整表见仓库 `docs/api/struct.md#value-resolution`。
- **`InitVar` / 带必需参数的 `__post_init__` / `slots=True` 不支持**：parse 在填充后无参调用 `__post_init__()`；这些写法在类定义期报带原因的 `CompilationError`；带默认值参数或 `*args`/`**kwargs` 的 `__post_init__` 可用。
- `rfield()` 的属性在从字节 parse 之前可以是 `None`。例如 `Frame(address=1, ...)` 刚构造时 `crc` 是 `None`，`Frame.parse(built)` 的 `crc` 才是算出的值，二者整个 dataclass 不相等；请比较 `built`/`parsed.build()` 或具体业务字段。
- `field(subcon, context=...)` / `rfield(..., context=...)` / `wfield(..., context=...)` 当前**不支持注入**，类定义时抛 `CompilationError`，不要依赖这个保留参数。
- 不要继承另一个用户定义的 Struct 子类：会抛 `CompilationError`。需要复用结构时用**字段嵌套**（`field(ChildStruct)`）或把公共字段提升到同层。
- `AlignedStruct(modulus, **fields)` 返回动态生成的 dataclass 类（等价于每个字段包 `Aligned`），需在 Python 直接使用；`Aligned(modulus, subcon, pattern=b"\x00")` 的 `modulus` 是 `int >= 2` 或前序字段表达式。

## 2. 表达式系统

表达式直接使用同 Struct 中**先声明**的字段名（`count`、`x` 等），不写字符串、`this` 或 lambda：

```python
@dataclass
class P(StructMixin):
    count: int = field(Int8ub)
    items: list = field(Array(count, Int16ub))
    derived: int = rfield(Computed(count + 1))
```

支持的运算（当前实现）：算术 `+ - * // %`；位运算 `& | ^ << >>`；一元 `-`、`~`；比较 `== != < <= > >=`（结果为 0/1）。**不支持** `/`（结果可能是浮点）、`and`/`or`（短路语义）、`**`、反射位运算和浮点/bool 常量；值按整数计算，除零等运行期错误走显式异常。

作用域与可放位置：

- 只能引用**同一 Struct** 中已声明的兄弟字段；后声明的字段不能前向引用。`Computed` 等前序只读字段可继续被后面的表达式引用。
- 嵌套 `StructMixin` 子类有独立上下文：不能在子类字段表达式里引用外层字段，也不能在外层写 `Computed(child.field)`。变通：把字段提升到同层、在外层做可表达的计算，或 parse 后再用 Python 属性访问（跨层重建标识符等）。
- 常规表达式消费者可以嵌套在 `Prefixed` / `PrefixedArray` / `Bitwise` / `Hex` / `Sequence` / `Union` 分支 / `FocusedSeq` 内；`Select` 只有单个同名消费者时可用，`Select(Bytes(a), Bytes(b))` 因两个 `length` 冲突而编译失败。**⚠️ `Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 的 inner 当前会丢失表达式程序**（`Enum(Bytes(n))` 会报误导性的“no expression program”）。`Union(parsefrom=...)` 只接受 `None`/非负 int/命名 str，不接受表达式。详见 [docs/api/known-issues.md](../../../docs/api/known-issues.md#expr-forwarding)。
- **⚠️ 深度限制**：表达式 VM 固定 32 槽且只在运行期检查；很深的嵌套表达式可能类创建成功、首次求值才 `GenericConstructError`。
- **Context 是只读快照**：Adapter 在所有路径收到同一形态的只读 `MappingProxyType`（`neoconstruct.ContextView`，从不为 `None`）；`context["x"] = ...` 抛 `TypeError`（不要用它传状态）。`Select`/`Peek`/`GreedyRange` 候选失败会回滚 Context 副作用。`Probe(into=...)` / `Checksum(bytesfunc=...)` 的字段名在编译期解析：缺失、歧义、前向、WO → `CompilationError`；嵌套 Struct 字段不能跨层按名引用。详见 [docs/api/known-issues.md](../../../docs/api/known-issues.md#context)。
- 接受字段表达式的参数通常拒绝 Python lambda/callable：`Switch` key、`If`/`IfThenElse` 条件、`RepeatUntil` 终止式、`ProcessXor` pad 等。需要任意 Python 逻辑时使用 `Adapter`、`Validator` 或（Checksum 的）Python `hashfunc`；它们会走 Python 回调。
- `Switch` 的 key 可以直接是 `x + 1` 这样的表达式；`Computed` 预计算仍可复用结果或提高可读性，但不再是复杂 key 的硬性要求。
- `field(..., context=...)` 的 context 注入当前会被编译期明确拒绝，不属于可用的跨层机制。

## 3. 构造器分类清单

以下签名中，`subcon` 表示子构造器（描述符、嵌套 Struct 类、另一个包装器等）。未特别说明时，*长度/计数/条件等表达式位置*支持同层前序字段表达式；Python 整数常量也可用。**但包装器对 inner 表达式的透传并不完全**：六个列出的映射/枚举/命名元组包装器是例外，见 §2；本清单不保证任意嵌套组合。

### 基类、字段与结构

| 名称 | 说明 |
|------|------|
| `StructMixin` | 普通字节结构基类；`@dataclass class X(StructMixin)`。 |
| `BitStructMixin` | 位域结构基类；字段总 bit 数必须为 8 的倍数；在 bit 域中工作。 |
| `field(subcon)`、`rfield(subcon)`、`wfield(subcon)` | RW / RO / WO 字段声明，见 §1。 |
| `Sequence(*subcons, **named)` | 位置序列，parse 产出 `list`；关键字子构造器经 `Renamed` 命名，名字只供内部 context 使用，产出仍按位置。含 RO 字段时 list 不包含 RO 占位。 |
| `Renamed(name, subcon)` | 给匿名子构造器命名，用于 `Union` / `Sequence` / `FocusedSeq`。 |
| `Aligned(modulus, subcon, pattern=b"\x00")` | 每个字段对齐到 `modulus` 字节边界；补 `pattern`（1 字节）。 |
| `AlignedStruct(modulus, **fields)` | 每字段自动包 `Aligned(modulus, ...)` 的动态 dataclass 类。 |
| `NamedTuple(tuplename, tuplefields, subcon)` | 将支持的子结构结果包装为 namedtuple；字段参数与 inner 类型需符合实现约定。**⚠️ inner 的表达式程序当前会丢失**，inner 只能用常量长度/无表达式消费者。 |
| `CompiledSchema` | 编译产物对象，通常无需手工构造；定义类时生成；参与 GC 跟踪，类被回收后仅持 schema 调用内部方法会抛 `UnresolvedReferenceError`。 |

### Primitives（整数、浮点、字节、变长整数）

| 名称 | 说明 |
|------|------|
| `Int8ub` `Int8ul` `Int8sb` `Int8sl` | 8-bit 无/有符号，大/小端（`u/s`、`b/l`）。 |
| `Int16ub` `Int16ul` `Int16sb` `Int16sl` | 16-bit 整数。 |
| `Int24ub` `Int24ul` `Int24sb` `Int24sl` | 24-bit（3 字节）整数。 |
| `Int32ub` `Int32ul` `Int32sb` `Int32sl` | 32-bit 整数。 |
| `Int64ub` `Int64ul` `Int64sb` `Int64sl` | 64-bit 整数。 |
| `Float16b` `Float16l` | 16-bit half 浮点。 |
| `Float32b` `Float32l` | 32-bit single 浮点。 |
| `Float64b` `Float64l` | 64-bit double 浮点。 |
| `Byte` `Short` `Int` `Long` | 大端无符号别名：`Int8ub` / `Int16ub` / `Int32ub` / `Int64ub`。 |
| `Half` `Single` `Double` | 大端浮点别名：`Float16b` / `Float32b` / `Float64b`。 |
| `Bytes(length)` | 定长或变长字节串；`length` 为整数或前序字段表达式。 |
| `GreedyBytes` | singleton，读取到当前流/子流 EOF 的全部字节。 |
| `BytesInteger(length, signed=False, swapped=False)` | 任意正整数长度的多字节整数；`swapped=True` 表示小端（需长度适配）。 |
| `VarInt` | LEB128 无符号变长整数 singleton。 |
| `ZigZag` | 带 ZigZag 映射的有符号变长整数 singleton。 |

### Strings

| 名称 | 说明 |
|------|------|
| `CString(encoding, **kwargs)` | C 风格零终止字符串；可选 `term`、`include=False`、`require=True`。`consume` 为兼容保留，当前实现忽略。 |
| `GreedyString(encoding)` | 读取到 EOF 并解码。 |
| `PaddedString(length, encoding)` | 固定总长度（字节）填充字符串，parse 右剥离零 pad；长度可为前序字段表达式。 |
| `PascalString(lengthfield, encoding)` | 先解析 `lengthfield` 得到字节数，再读该长度字节并解码（长度字段本身描述符，不存在独立表达式参数）。 |
| `NullTerminated(subcon, term=b"\x00", include=False, consume=True, require=True)` | 读到终止符的包装器；内部可为 `GreedyBytes`、`Byte`、`Bytes(n)` 等。 |
| `NullStripped(subcon, pad=b"\x00")` | 对 inner 的结果右剥离 pad。 |

编码必须显式：`ascii`、`utf8`/`utf_8`/`u8`、`utf_16_le`、`utf_16_be`、`utf_32_le`、`utf_32_be`。裸 `utf16`/`utf32` 会被拒绝。UTF-16/32 的零终止符按编码单元对齐（默认自动选择对应全零字节串）。

### Bit / Bitfield

| 名称 | 说明 |
|------|------|
| `Bit()` | 1 bit 整数，等价 `BitsInteger(1)`。 |
| `Nibble()` / `Octet()` | 4 / 8 bit 整数。 |
| `BitsInteger(length, signed=False, swapped=False)` | 任意 bit 宽整数（长度是 int）；`swapped=True` 要求长度是 8 的倍数（按字节序交换），否则报错。 |
| `Bitwise(subcon)` | 普通 Struct 内嵌 bit 域的包装器；也可直接包 `BitsInteger`。 |
| `Bytewise(subcon)` | bit 域内重建字节级子流，再解析字节级子构造器。 |
| `BitsSwapped(subcon)` / `ByteSwapped(subcon)` | 字节内 bit 顺序翻转 / 字节序整体翻转。 |
| `Padding(length, pattern=b"\x00")` | 填充；在字节域单位是字节，在 bit 域单位是 bit，bit 域 pattern 仅接受 0x00/0x01。 |

位级字段必须处于 `BitStructMixin` 或 `Bitwise(...)` 中；字段总消耗 bit 不满足字节对齐时，parse/build 抛 `StreamError`（位域对齐错误），`sizeof` 也可能报错。

### 数组、循环与迭代控制

| 名称 | 说明 |
|------|------|
| `Array(count, subcon, discard=False)` | 固定次数数组；`count` 为整数或前序字段表达式；`discard=True` 只消费不收集。 |
| `PrefixedArray(countfield, subcon)` | 先解析 `countfield`，它表示**元素个数**，再重复解析该数量的元素。 |
| `GreedyRange(subcon, discard=False)` | 反复解析直到当前流结束或某元素以 DataMismatch 失败；失败项回退到元素起点并停止；`ExplicitError`/`CancelParsing`（含子类）、KBI/SystemExit、用户/程序错误直接传播。没有哨兵语义（需要哨兵用 `RepeatUntil`）。 |
| `RepeatUntil(terminator, subcon, discard=False)` | 解析元素直到 `terminator` 表达式非零（最后元素包含）；终止式必须引用 `rfield(Element())` 字段。不接受 callable。若 EOF 前没有满足终止式的元素，parse 抛 `StreamError`；build 的列表若没有满足元素则 `RepeatError`。 |
| `Index()` | 当前数组迭代下标；放在元素 Struct 内用 `rfield(Index())`。 |
| `StopIf(condfunc)` | 条件为真时早停当前 Struct/GreedyRange；不是 `Array` 的早停工具。通常 `rfield(StopIf(...))`。 |

### Adapters、值与调试包装器

| 名称 | 说明 |
|------|------|
| `Const(value, subcon=None)` | parse 校验并返回常量，build 写常量（显式不等值可能报 `ConstError`）。**value 在前**；bytes 值可省略 subcon 自动推断 `Bytes(len(value))`，int 值需显式 subcon（如 `Const(1, Int8ub)`）。 |
| `Default(subcon, value)` | build 缺省/None 时用 `value`；parse 按 inner 解析。 |
| `Check(func)` | 表达式断言，假则 `CheckError`；`func` 是字段表达式而非 callable。 |
| `Rebuild(subcon, func)` | build 时按表达式重算并写入；parse 保留 inner 结果。 |
| `Computed(expr)` | 表达式求值（不写字节）；通常 `rfield(Computed(...))`。 |
| `Peek(subcon)` | 预读但不消费流；当前 `field()`/`rfield()` 皆可，`rfield(Peek(...))` 也能 build（no-op）。后继表达式若要读预读值，注意从零 build 时该值是 `None`。DataMismatch 失败返回 `None`；`ExplicitError`/`CancelParsing`（含子类）、User/Program/Host 类错误透传。 |
| `RawCopy(subcon)` | parse 返回记录原始字节的 dict（包含 `data`）；不要当普通 bytes 字段用。 |
| `Subconstruct(subcon)` | 纯转发包装。 |
| `Hex(subcon)` / `HexDump(subcon)` | 解析结果的 Hex / HexDump 显示包装（分别面向数值/字节等，具体显示类型见当前实现）。 |
| `Probe(into=None, lookahead=None)` | 调试探针：向 stdout 打印 path/context（这是文档化行为）；`into` 是字段名（不是 callable），`lookahead=n` 额外打印后 n 字节；不消费流。`into` 字段名在编译期解析（可引用宿主前序字段与当前包装器局部字段；缺失/歧义/前向/WO → `CompilationError`）；不带 `into` 时打印只读上下文快照。 |
| `Pass` | singleton；不写字节、parse 结果 None（数组/条件中的空分支）。 |
| `Terminated` | singleton；断言当前流已到 EOF，否则 `TerminatedError`。 |
| `Tell()` | 当前流位置；用 `rfield(Tell())` 记录。 |

### 映射、枚举与联合

| 名称 | 说明 |
|------|------|
| `Enum(subcon, *merge, **mapping)` | 整数与标签字符串互映。parse 命中返回标签字符串（`EnumIntegerString`，`int(x)` 可取原值），未命中整数返回 `EnumInteger` fallback；build 接受标签或整数，未知标签 `MappingError`。**⚠️ inner 表达式程序会丢失**（如 `Enum(Bytes(n))` 报误导错误）；仅常量 inner 可靠。内部类型未导出，不要依赖。 |
| `FlagsEnum(subcon, *merge, **flags)` | 按位 flags。parse 返回含全部 flag 键的 bool dict；build 接受全量/部分键 dict、int，或用竖线连接多个 flag 名的字符串（如 READ 与 WRITE 的竖线串）；未知标签 `MappingError`。`*merge` 只展开 dict，IntEnum 类不展开。**⚠️ inner 表达式程序会丢失**。 |
| `Mapping(subcon, mapping)` | 通用 `{整数值: 任意对象}` 双向映射；parse 保持对象同一性，build 用反向映射；没有 Enum 的整数 fallback，两侧未命中都 `MappingError`。**⚠️ inner 表达式程序会丢失**。 |
| `OneOf(subcon, valids)` | parse/build 都要求 inner 结果属于 `valids`，否则 `ValidationError`；通过时原值转发。**⚠️ inner 表达式程序会丢失**。 |
| `NoneOf(subcon, invalids)` | parse/build 都要求 inner 结果不在 `invalids`，否则 `ValidationError`；通过时原值转发。**⚠️ inner 表达式程序会丢失**。 |
| `Union(parsefrom, *subcons, **named)` | 多视角联合体：parse 从回退点解析**全部命名视角**并返回 dict；`parsefrom=None` 流停在回退点，`parsefrom=int`（视角索引）或 `str`（视角名）时流前进到该视角消费后的位置。build 接收 dict，按首个命中的命名视角写出；没有命中或越界/未知视角抛 `UnionError`。实际使用请给视角取关键字名（`raw=..., num=...`），匿名位置视角不作为可寻址名字。 |

### 条件、聚焦与命名

| 名称 | 说明 |
|------|------|
| `If(condfunc, subcon)` | macro：`IfThenElse(condfunc, subcon, Pass)`；条件假时字段值为 None。 |
| `IfThenElse(condfunc, thensubcon, elsesubcon)` | 双分支；`condfunc` 可为常量 bool 或前序字段表达式。 |
| `Switch(keyfunc, cases, default=None)` | 多分支；`keyfunc` 可为 int/bool 常量或前序字段表达式，**不接受 callable**。`cases` 是 `{int: subcon}`。`default=None` 表示内部用 `Pass`；可显式传 `default=GreedyBytes` 等。未命中的 Pass 分支 parse 得 None、不消费字节，放在 `Prefixed` 等子流内时要确保剩余字节可处理。 |
| `Select(*subcons)` | 按顺序尝试，首个成功者胜出；全部候选以 DataMismatch 失败时抛只含 base message（`no subconstruct matched`）与 `path` 的 `SelectError`（默认不保留候选链，无 `candidates` 属性）。`ExplicitError`/`CancelParsing`（含子类）、普通异常、程序错误、BaseException 都透传，不被当作候选失败吞掉。失败候选回滚流与 Context 副作用。多个不同同名表达式参数会编译失败（如 `Select(Bytes(a), Bytes(b))`）。 |
| `FocusedSeq(parsebuildfrom, *subcons)` | 聚焦字段序列：parse 返回焦点字段值（不是整个 dict/对象），build 接受单个焦点值。焦点字段用 `Renamed("焦点名", subcon)`；非焦点字段 build 时不带值（常用 `Pass` 占位）。`parsebuildfrom` 必须是 str，不接受 lambda。 |

### 流、长度前缀与地址

| 名称 | 说明 |
|------|------|
| `Seek(at, whence=0)` | 移动流位置；`whence`: 0=Start、1=Current、2=End。当前也可用 `field()`/`rfield()`。 |
| `Pointer(offset, subcon, stream=None, relativeOffset=False)` | 在指定偏移处读/写，不把主流的当前位置当作这个子流位置；`offset` 可为表达式。 |
| `Prefixed(lengthfield, subcon, includelength=False)` | 先解析 `lengthfield`（子流字节数），再在该长度子流中解析 inner。`includelength=True` 时 length 值包含 `lengthfield` 自身大小（按实际类型大小，不是固定 4 字节）。 |

### 校验和与哈希

| 名称 | 说明 |
|------|------|
| `Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)` | 校验和字段。`bytesfunc`（ContextBytes，字段名）与 `start`/`end`（StreamRange）二选一；`start`/`end` 应引用前序 `Tell` 字段或常量，推荐用关键字。 |
| `HashAlgo` | 内置枚举：`MD5`、`SHA1`、`SHA256`、`SHA512`、`CRC32`、`ADLER32`。可作 `hashfunc`；CRC32/ADLER32 产出 4 字节 **big-endian**（相当于 `to_bytes(4, "big")`）。 |
| `hashfunc` callable | 兼容 Python 路径：接收 `bytes`，返回 digest `bytes`；调用会回到 Python。 |
| `bytesfunc` | 引用前序字段名（str），该字段须是 bytes-like；不能把 `RawCopy(...)` 产生的 dict 字段直接当 bytes。 |

StreamRange 的起止必须在该 checksum 字段构建之前已写入流；位于帧中间且覆盖后续字节的 checksum（如 IPv4 header checksum）通常保留为普通 `Bytes(n)`，由外部 Python 函数在完整组帧后计算/校验。不要把 `Checksum(...)` 的位置参数写成 `(hashfunc, start, end)`：第三参数是 `bytesfunc`；需要时用 `start=...`、`end=...`。

### 变换、时间与自定义 Adapter

| 名称 | 说明 |
|------|------|
| `ProcessXor(padfunc, subcon)` | 读取 inner 字节后 XOR（对合，parse/build 同变换）；`padfunc` 可为 int、bytes 或前序字段表达式，不接受 callable。bytes pad 会循环使用。 |
| `ProcessRotateLeft(amount, group, subcon)` | 按 `amount` 位、`group` 字节组旋转；`amount` 可为表达式；group/amount 非法或长度不对齐时 `RotationError`。 |
| `Timestamp(subcon, unit, epoch)` | 时间戳宏。`unit` 是每 tick 秒数（如 `1.0` 秒、`0.001` 毫秒）或 `"msdos"`；`epoch` 是年份 int、Arrow 实例或 `"msdos"`。需要可选依赖 `arrow`（`pip install 'neoconstruct[timestamp]'`）。**⚠️ msdos 模式当前只可 parse，build 会报 `FieldValueMissingError`**，未见自动化覆盖。 |
| `Adapter(subcon)` | 用户继承并实现 `_decode(self, obj, context, path)` / `_encode(...)`；嵌入字段时走 Python 回调，适合任意自定义转换。独立 `adapter.parse/build` 要求 subcon 自身有 `.parse`/`.build`，原子描述符请放进 Struct 使用。**两条路径语义不同**：嵌入时 context 为只读 `MappingProxyType` 快照（写入抛 `TypeError`），普通异常被包成 `GenericConstructError`（`__cause__` 为原异常，`call_site` 为 `adapter_decode`/`adapter_encode`）；`ExplicitError`/`CancelParsing`（含子类）保控制流语义，KBI/SystemExit 原样传播。 |
| `SymmetricAdapter(subcon)` | 只实现 `_decode`，`_encode` 复用同一变换（用于对合/对称转换）。 |
| `Validator(subcon)` | 继承 `SymmetricAdapter`，实现 `_validate(...)->bool`；返回假时 `_decode` 直接抛 `ValidationError`，但**嵌入 Struct 字段时该异常会被回调边界包成 `GenericConstructError`**（捕获时可用 `ConstructError` 基类）。要纯表达式校验用 `Check`。 |

### 对齐与其它

- `Aligned` / `AlignedStruct`、`Sequence`、`NamedTuple` 已在结构与流表中；`ByteSwapped`/`BitsSwapped` 在位域表中。
- `RawCopy` 返回 dict，不是 bytes；`Hex`/`HexDump` 是显示包装，不影响底层字节语义。
- `Probe` 仅调试，不消费流；`Probe(into="字段名")` 和 `Probe(lookahead=n)` 可叠加。
- `CompiledSchema` 以及带 `Descriptor` 后缀的导出类主要供内省/低层实现，普通用户无需手动实例化。

## 4. 最常用模式速查

| 我要做… | 写法 |
|---------|------|
| 定长整数 | `field(Int8ub)` / `field(Int16ub)` / … |
| 定长字节 | `field(Bytes(N))` |
| 读到 EOF 的字节 | `field(GreedyBytes)` |
| 长度引用前序字段 | `field(Bytes(n))` / `field(Array(count, item))` |
| 自动字段（build 时产生） | `rfield(Tell())` / `rfield(Computed(expr))` |
| 常量 | `field(Const(b"SIG"))` / `field(Const(0x01, Int8ub))` |
| padding | `wfield(Bytes(N))` / `wfield(Padding(N))` |
| 嵌套子 Struct | `field(ChildStruct)`（先定义 ChildStruct） |
| 位域 | 继承 `BitStructMixin`，字段用 `Bit()` / `BitsInteger(N)` |
| 多分支 | `field(Switch(key, {1: A, 2: B}))`；复杂 key 可直接表达式 `Switch(x + 1, ...)` |
| 双分支 | `field(IfThenElse(cond, A, B))` / `field(If(cond, A))` |
| 校验和 | `rfield(Tell())` + body + `rfield(Tell())` + `rfield(Checksum(Bytes(n), hashfunc, start=..., end=...))`（`field(Checksum(...))` 也可） |
| 变长数组 | `field(Array(count_field, subcon))` / `field(PrefixedArray(countfield, subcon))` |
| 字符串 | `field(CString("utf8"))` / `field(PaddedString(n, "utf8"))` / `field(PascalString(Int8ub, "utf8"))` |
| 枚举 | `field(Enum(Int8ub, READ=1, WRITE=2))` |
| 映射 | `field(Mapping(Int8ub, {0: 对象0, 1: 对象1}))` |
| 预读不消费 | `rfield(Peek(Int8ub))`（`field(Peek(...))` 也可） |
| 长度前缀子流 | `field(Prefixed(Int16ub, Sub, includelength=True))`（先确认是否含 length 自身） |
| 长度前缀记录序列 | `field(GreedyRange(Prefixed(Int16ub, Record, includelength=True)))` |
| 哨兵终止数组 | `e = rfield(Element())`，再 `field(RepeatUntil(e > 5, Int8ub))` |
| 枚举式多视角 | `field(Union(None, raw=Bytes(4), num=Int32ub))` → dict；parse/build 语义见 §3/§5 |

## 5. 推荐实现流程

1. **画字段表**：逐字段列偏移、bit 宽、类型、端序、长度/计数依据；标出可选/条件字段。
2. **拆出可复用叶子**：把位域抽成 `BitStructMixin` 子类；先定义所有被引用的子 Struct，再定义父 Struct（Python 名称需先存在）。
3. **定分支键**：找出决定后续结构的 type/key；普通字段直接作 `Switch` key，直接写表达式亦可；需要预读时用 `rfield(Peek(...))` + 可选 `Computed`。
4. **定长度与终止**：区分字节前缀（`Prefixed`）、元素计数（`PrefixedArray`/`Array`）、哨兵终止（`RepeatUntil`）和读尽（`GreedyBytes`/`GreedyRange`）。
5. **定校验和**：当 checksum 位于被覆盖数据之后时，用 `rfield(Tell())` 标起止；中间 checksum 或覆盖未来字节时，保留 `Bytes` + 外部辅助函数。
6. **从内到外写 dataclass**：先声明同层前序字段，再声明依赖它们的表达式字段；只读/自动字段优先 `rfield()`；在定义类时观察 `CompilationError`。
7. **测 round-trip**：对典型样例 `parsed = Cls.parse(raw)`，断言业务字段与 `parsed.build() == raw`；有校验和/Computed 时不要拿新构造的源对象和 parsed 做 dataclass 整体相等。
8. **测边界**：长度不足/过长、校验和/Const 篡改、未知 `Switch` key、`RepeatUntil` 无哨兵、BitStruct 非字节对齐、数组数量与内容不符；断言异常类型与 `path`，别只测 happy path。

## 6. 完整 import 速查

```python
from dataclasses import dataclass
from neoconstruct import (
    # 基类与字段声明
    StructMixin, BitStructMixin, field, rfield, wfield,
    # 整数与浮点
    Int8ub, Int8ul, Int8sb, Int8sl,
    Int16ub, Int16ul, Int16sb, Int16sl,
    Int24ub, Int24ul, Int24sb, Int24sl,
    Int32ub, Int32ul, Int32sb, Int32sl,
    Int64ub, Int64ul, Int64sb, Int64sl,
    Float16b, Float16l, Float32b, Float32l, Float64b, Float64l,
    Byte, Short, Int, Long, Half, Single, Double,
    # 字节、变长整数
    Bytes, GreedyBytes, BytesInteger, VarInt, ZigZag,
    # 字符串
    CString, GreedyString, PaddedString, PascalString,
    NullTerminated, NullStripped,
    # bit / bitfield
    Bit, Nibble, Octet, BitsInteger, Bitwise, Padding,
    Bytewise, BitsSwapped, ByteSwapped,
    # 数组、循环、迭代
    Array, GreedyRange, PrefixedArray, RepeatUntil, Index, StopIf, Element,
    # 值与包装
    Const, Default, Check, Rebuild, Computed, Peek, RawCopy, Subconstruct,
    Hex, HexDump, Enum, FlagsEnum, Mapping, OneOf, NoneOf, Union, Checksum,
    Tell, Terminated, Probe, Pass,
    # 条件
    If, IfThenElse, Switch, Select, FocusedSeq, StopIf, Renamed,
    # 流与对齐
    Seek, Pointer, Prefixed, Aligned, AlignedStruct, Sequence, NamedTuple,
    # 变换、时间与自定义 Adapter
    ProcessXor, ProcessRotateLeft, Timestamp,
    Adapter, SymmetricAdapter, Validator, HashAlgo,
    # 异常
    ConstructError, StreamError, FormatFieldError, FieldLengthError,
    SizeofError, CompilationError, UnresolvedReferenceError,
    GenericConstructError, FieldValueMissingError, IntegerError, PaddingError,
    RangeError, RepeatError, StopFieldError, IndexFieldError, StringError,
    ExplicitError, SelectError, StringEncoded, ConstError, CheckError,
    ChecksumError, TerminatedError, CancelParsing, MappingError,
    ValidationError, UnionError, RotationError, NamedTupleError, TimestampError,
)
```

`StopIf` 同时出现在循环与条件两组中，这里仅为便于按用途查找；实际 import 去重即可。`FormatFieldDescriptor`、`*Descriptor` 和 `CompiledSchema` 属于低层/内省导出，不在上面的日常 import 清单里。

## 7. 异常与排查入口

- 所有库异常继承 `ConstructError`；带 `path` 的错误可用于定位嵌套字段。常见基类：`CompilationError`（类定义/表达式编译）、`StreamError`（字节不足、位域不对齐等）、`ChecksumError`、`ConstError`、`CheckError`、`MappingError`、`UnionError`、`ValidationError`。
- **控制流**：`ExplicitError`/`CancelParsing`（含子类）在 Select/Peek/GreedyRange 透传，`CancelParsing` 在顶层 parse 返回 `None`；KBI/SystemExit 原样传播；普通异常包成带 `__cause__`/`call_site` 的 `GenericConstructError`。`Select`/`Peek` 只重试 DataMismatch，`SelectError` 只含 base message/`path`（无候选链）。`Bytes`/`BytesInteger` 是 Python 工厂函数（`type(Bytes(4)) is BytesDescriptor`，但 `Bytes is BytesDescriptor` 不成立）；int/bytes/集合参数在构造时归一化，不支持 → 构造器 `TypeError`。详见仓库 `docs/api/errors.md`。
- 先看错误 `path`，再对照 [debugging.md](debugging.md) 的排查顺序与 [pitfalls.md](pitfalls.md) 的症状表。
