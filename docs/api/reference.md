# API 完整索引

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页按类别列出 `neoconstruct.__all__` 的全部 **195** 个公开名字，给出调用形态、返回/取值和关键约束，并链接到详细说明。标签含义见 [README.md](README.md#stability)；未特别标注的构造器/字段 API 属于**公开**面，`*Descriptor` 类型属于**高级/实验**导出面，兼容别名和预留异常名在行内标明。

示例和完整边界以各页为准；表中“描述符”均指传给字段声明函数的蓝图对象，**不能直接 `.parse()` / `.build()`**（`Adapter` 独立调用同样抛 `TypeError`）。**带 ⚠️ 的当前缺陷/限制见 [known-issues.md](known-issues.md)；行内“支持”不应外推为任意组合承诺。**

<a id="core"></a>
## 1. 声明、结构与运行时

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `StructMixin` | `class X(StructMixin)`；`X.parse(data)`、`instance.build()` | `parse` → 实例；`build` → `bytes` | 必须配 `@dataclass`（缺少装饰器时首次 `parse`/`build` 以带原因 `CompilationError` 拒绝）；`data` 接受 bytes-like（`bytes`/`bytearray`/`memoryview`/定义 `__bytes__`/`__buffer__` 的对象，归一化为精确 `bytes`；`str`/`None`/非 bytes-like → `TypeError`）；不支持继承业务结构类；多余输入被忽略 | [结构与字段](struct.md#entry-points) |
| `BitStructMixin` | 同上，根自动包入 bit 域 | 同上 | 字段是 bit 级；总消耗 bit 必须是 8 的倍数，否则 parse/build `StreamError` | [结构与字段](struct.md#entry-points) |
| `field` | `field(subcon, *, default=<省略>, context=None)` | 字段描述符（RW） | 进入 `__init__`；显式 `default` → keyword-only；`context` 非 `None` → 编译期 `CompilationError` | [模式](struct.md#modes) |
| `rfield` | `rfield(subcon, *, context=None)` | 字段描述符（RO） | `init=False`；parse 写入；build 不总是自动计算，普通值字段仍需已解析值 | [模式](struct.md#modes) |
| `wfield` | `wfield(subcon, *, default=<省略>, context=None)` | 字段描述符（WO） | parse 消费但不存入实例/不进入表达式 context；表达式不能引用 | [模式](struct.md#modes) |
| `Tell` | `Tell()` | `TellDescriptor`；parse → 当前位置 int | 通常 `rfield(Tell())`；build 不写字节 | [结构与字段](struct.md#value-resolution) |
| `Computed` | `Computed(expr)` | `ComputedDescriptor`；parse → 求值 int | 只接受整数表达式/整数，不接受 callable；build 不写字节；可作 RO | [表达式](expressions.md#model) |
| `ContextView` | `type(context)`；`types.MappingProxyType` 的公开别名 | Adapter 回调收到的只读上下文快照类型 | 四路径形态一致、从不为 `None`；写入抛 `TypeError`（User）；不是稳定可写接口 | [上下文](expressions.md#context) |
| `CompiledSchema` | 编译产物类型，不能直接调用构造 | `_construct_compiled` 的内部类型 | **高级/实验**；无公共构造函数；用户不应直接使用 `_parse_raw`/`_build_raw`（仅持有 schema 而类已回收时抛 `UnresolvedReferenceError`） | [结构与字段](struct.md#declaration) |

<a id="numbers"></a>
## 2. 数值、字节与整数

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Bytes` / `BytesDescriptor` | `Bytes(length)`（Python 工厂函数）；`BytesDescriptor` 是返回的描述符类型 | 描述符；parse → `bytes` | `length` 为 int/`IntEnum`/`__index__` 对象（构造时归一化，不支持 → `TypeError`）或表达式；不足 → `StreamError`；build 长度不等 → `FieldLengthError`；build 接受 bytes-like（str → DataMismatch） | [数值与字节](descriptors.md#primitives) |
| `GreedyBytes` / `GreedyBytesDescriptor` | 单例 `GreedyBytes`；类 `GreedyBytesDescriptor()` | 描述符；parse → 剩余 `bytes` | **单例不可调用**；build 接受 bytes-like；无静态长度，读到当前流末尾 | [数值与字节](descriptors.md#primitives) |
| `FormatFieldDescriptor` | 类型；没有用户构造器 | 固定格式整数/浮点单例的类型 | **高级/实验**；使用下方预定义单例，不能 `FormatFieldDescriptor(...)` | [数值与字节](descriptors.md#primitives) |
| `Int8ub`, `Int8ul`, `Int8sb`, `Int8sl`, `Int16ub`, `Int16ul`, `Int16sb`, `Int16sl`, `Int32ub`, `Int32ul`, `Int32sb`, `Int32sl`, `Int64ub`, `Int64ul`, `Int64sb`, `Int64sl` | 16 个无参数单例；`ub/ul` 无符号，`sb/sl` 有符号，`b/l` 大小端 | 描述符；parse → int | **不可加括号调用**；build 超范围/类型错 → `FormatFieldError`；读不足 → `StreamError` | [数值与字节](descriptors.md#primitives) |
| `Float16b`, `Float16l`, `Float32b`, `Float32l`, `Float64b`, `Float64l` | 6 个浮点单例 | 描述符；parse → float | **不可加括号调用**；格式/范围错误 → `FormatFieldError` | [数值与字节](descriptors.md#primitives) |
| `Byte`, `Short`, `Int`, `Long`, `Half`, `Single`, `Double` | 单例别名 | **兼容**：分别是 `Int8ub`, `Int16ub`, `Int32ub`, `Int64ub`, `Float16b`, `Float32b`, `Float64b` | 与目标为同一对象；新代码应优先使用规范名 | [数值与字节](descriptors.md#primitives) |
| `Int24ub`, `Int24ul`, `Int24sb`, `Int24sl` | 3 字节整数预定义实例 | 描述符；parse → int | 对应 `BytesInteger(3, signed=…, swapped=…)`；越界 → `IntegerError` | [数值与字节](descriptors.md#primitives) |
| `BytesInteger` / `BytesIntegerDescriptor` | `BytesInteger(length, signed=False, swapped=False)`（Python 工厂函数；`BytesIntegerDescriptor` 为返回类型） | 描述符；parse → int | 正字节长度；`0` 在 parse/build → `IntegerError`；范围/类型错误 → `IntegerError`；`swapped` 为小端字节序 | [数值与字节](descriptors.md#primitives) |
| `VarInt` / `VarIntDescriptor` | 单例 `VarInt`；类 `VarIntDescriptor()` | 描述符；parse → 非负 int | **单例不可调用**；LEB128；parse 上限 u64（超出 → `IntegerError`），build 接受任意非负 Python int；负数/非整数 → `IntegerError` | [数值与字节](descriptors.md#primitives) |
| `ZigZag` / `ZigZagDescriptor` | 单例 `ZigZag`；类 `ZigZagDescriptor()` | 描述符；parse → 有符号 int | **单例不可调用**；ZigZag + LEB128，当前限 i64；错误 → `IntegerError` | [数值与字节](descriptors.md#primitives) |

<a id="strings"></a>
## 3. 字符串

支持的编码名见 [descriptors.md](descriptors.md#strings)；裸 `utf16`/`utf32` 等由编译期 `CompilationError` 拒绝。

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `CString` / `CStringDescriptor` | `CString(encoding, **kw)`；`CStringDescriptor(encoding, term=None, include=False, consume=True, require=True)` | 描述符；parse → `str` | 扫描到终止符；`consume` 参数当前被忽略（始终消费）；`include`/`require` 生效；编码失败 → `StringError` | [字符串](descriptors.md#strings) |
| `GreedyString` / `GreedyStringDescriptor` | `GreedyString(encoding)` / `GreedyStringDescriptor(encoding)` | 描述符；parse → `str` | 读到当前流末尾；不写终止符 | [字符串](descriptors.md#strings) |
| `PaddedString` / `PaddedStringDescriptor` | `PaddedString(length, encoding)` / `PaddedStringDescriptor(length, encoding)` | 描述符；parse → `str` | `length` 是总字节数（int 或表达式）；限制总长；过长 → `PaddingError`，负长度 → `FieldLengthError` | [字符串](descriptors.md#strings) |
| `PascalString` / `PascalStringDescriptor` | `PascalString(lengthfield, encoding)` / `PascalStringDescriptor(lengthfield, encoding)` | 描述符；parse → `str` | 前缀是编码后的**字节数**；`lengthfield` 必须是整数描述符 | [字符串](descriptors.md#strings) |
| `NullTerminated` / `NullTerminatedDescriptor` | `NullTerminated(subcon, term=b"\x00", include=False, consume=True, require=True)` 及类型形式 | 描述符；parse → `subcon` 的结果 | 扫描终止符后把数据交给 `subcon`；`consume=False` 留终止符给后续字段；`require=False` 可在 EOF 截止 | [字符串](descriptors.md#strings) |
| `NullStripped` / `NullStrippedDescriptor` | `NullStripped(subcon, pad=b"\x00")` / `NullStrippedDescriptor(subcon, pad=b"\x00")` | 描述符；parse → `subcon` 的结果 | 读当前流剩余全部，右剥 `pad`；build 不自动补 pad；`pad` 非空 bytes | [字符串](descriptors.md#strings) |

<a id="bit"></a>
## 4. 位域与位变换

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `BitsInteger` / `BitsIntegerDescriptor` | `BitsInteger(length, signed=False, swapped=False)`；类型同名构造 | 描述符；parse → int | 1–64 bit；表达式长度不支持；`swapped` 要求 8 的倍数；`IntegerError`；bit 域总长度须 8 倍数（`StreamError`） | [位域](descriptors.md#bit) |
| `Bit` / `Nibble` / `Octet` | 无参工厂函数 `Bit()`、`Nibble()`、`Octet()` | `BitsIntegerDescriptor(1/4/8)` | 必须调用括号；常用在 bit 域 | [位域](descriptors.md#bit) |
| `Bitwise` / `BitwiseDescriptor` | `Bitwise(subcon)` / `BitwiseDescriptor(subcon)` | 描述符；parse → 内部结果 | 在子构造器边界切 bit 流；结束 bit 数非 8 倍数 → `StreamError` | [位域](descriptors.md#bit) |
| `Padding` / `PaddingDescriptor` | `Padding(length, pattern=b"\x00")` / `PaddingDescriptor(length, pattern=b"\x00")` | 描述符；parse → `None` | 长度单位由上下文定；只接受常量长度；bit 域 pattern 只能是 0/1，否则类创建 `PaddingError` | [位域](descriptors.md#bit) |
| `Bytewise` / `BytewiseDescriptor` | `Bytewise(subcon)` / `BytewiseDescriptor(subcon)` | 描述符；parse → 内部结果 | 在 bit 域中为内部重建字节流；内部在字节域编译 | [位域](descriptors.md#bit) |
| `BitsSwapped` / `BitsSwappedDescriptor` | `BitsSwapped(subcon)` / `BitsSwappedDescriptor(subcon)` | 描述符；parse → 内部结果 | 每个字节的 8 位反转；要求可静态定长的子构造器；变长 parse 会 `GenericConstructError`（build 不保证） | [位域](descriptors.md#bit) |
| `ByteSwapped` / `ByteSwappedDescriptor` | `ByteSwapped(subcon)` / `ByteSwappedDescriptor(subcon)` | 描述符；parse → 内部结果 | 整个子结果的字节反序；要求可静态定长子构造器；变长 parse 会 `GenericConstructError`（build 不保证） | [位域](descriptors.md#bit) |

<a id="arrays"></a>
## 5. 数组、重复与迭代

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Array` / `ArrayDescriptor` | `Array(count, subcon, discard=False)` / `ArrayDescriptor(...)` | 描述符；parse → list | count 为 int 或表达式；负 count → `RangeError`（常量可能 `CompilationError`）；build 长度不符 → `RangeError`；`discard=True` 仅 parse 返回 `[]` | [数组](descriptors.md#arrays) |
| `GreedyRange` / `GreedyRangeDescriptor` | `GreedyRange(subcon, discard=False)` / `GreedyRangeDescriptor(...)` | 描述符；parse → list | 读到 DataMismatch 失败/`StopIf` 为止并回退；仅以 DataMismatch 失败的元素触发回退终止；`ExplicitError`/`CancelParsing`（含子类）、`KeyboardInterrupt`/`SystemExit`、User/Program 类错误直接传播；build 逐元素失败即抛；`discard` 仅 parse 生效 | [数组](descriptors.md#arrays) |
| `PrefixedArray` / `PrefixedArrayDescriptor` | `PrefixedArray(countfield, subcon)` / `PrefixedArrayDescriptor(...)` | 描述符；parse → list | 前缀是**元素数**；负计数 → `RangeError`，元素不足 → `StreamError`；build 用列表长度写前缀 | [数组](descriptors.md#arrays) |
| `Index` / `IndexDescriptor` | `Index()` / `IndexDescriptor()` | 描述符；parse（迭代中）→ 下标 int | 迭代之外 → `IndexFieldError`；规范写法为声明 `rfield(Index())` 后在表达式中引用 | [数组](descriptors.md#arrays) |
| `StopIf` / `StopIfDescriptor` | `StopIf(condfunc)` / `StopIfDescriptor(condfunc)` | 描述符；parse → `None`；真时早停 | cond 为 bool 常量/整数表达式，不接受 callable；`Struct`/`GreedyRange` 捕获，`Array` 不捕获；通常 `rfield` | [数组](descriptors.md#arrays) |
| `RepeatUntil` / `RepeatUntilDescriptor` | `RepeatUntil(terminator, subcon, discard=False)` / `RepeatUntilDescriptor(...)` | 描述符；parse → list | terminator 必须引用前面的 `Element` 字段且首个引用非它不可；callable 拒绝；无终止符 EOF → `StreamError`，build 无满足 → `RepeatError` | [数组](descriptors.md#arrays) |
| `Element` / `ElementDescriptor` | `Element()` / `ElementDescriptor()` | 描述符；parse → `None` | 规范写法为 `rfield(Element())` 且位于 RepeatUntil 之前；循环中临时持有当前元素；不进入普通结果 | [数组](descriptors.md#arrays) |

<a id="streams"></a>
## 6. 流定位与前缀

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Seek` / `SeekDescriptor` | `Seek(at, whence=0)` / `SeekDescriptor(at, whence=0)` | 描述符；parse → 新位置 int | `whence` 只 0/1/2；`at` 可表达式；build 执行定位，超前位置以零补齐 | [流](descriptors.md#streams) |
| `Pointer` / `PointerDescriptor` | `Pointer(offset, subcon, stream=None, relativeOffset=False)` 及类型形式 | 描述符；parse → `subcon` 结果 | 主流位置不变；负 offset 从 EOF；相对/绝对；`stream` 非 `None` → `CompilationError`；bit 域内未定义 | [流](descriptors.md#streams) |
| `Prefixed` / `PrefixedDescriptor` | `Prefixed(lengthfield, subcon, includelength=False)` 及类型形式 | 描述符；parse → `subcon` 结果 | 前缀是**字节数**并构造子流；`includelength=True` 把长度字段自身算入；越界 → `StreamError`，负/非法长度 → `RangeError` | [流](descriptors.md#streams) |

<a id="wrappers"></a>
## 7. 值提供、校验、控制、调试与对齐包装

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Subconstruct` / `SubconstructDescriptor` | `Subconstruct(subcon)` / `SubconstructDescriptor(subcon)` | 描述符；parse → 内部结果 | 纯透传包装；无转换 | [包装器](descriptors.md#value-control) |
| `Peek` / `PeekDescriptor` | `Peek(subcon)` / `PeekDescriptor(subcon)` | 描述符；parse → 子结果或 `None` | 恢复流位置与 Context 副作用（成功亦回滚）；DataMismatch 失败返回 `None`；不吞 `StopField`；Explicit/Cancel（含子类）、User/Program/Host 类透传；build 无字节 | [包装器](descriptors.md#value-control) |
| `RawCopy` / `RawCopyDescriptor` | `RawCopy(subcon)` / `RawCopyDescriptor(subcon)` | 描述符；parse → `{"data","value","offset1","offset2","length"}` | build 接受含 `data`（优先）或 `value` 的 dict；都没有 → `GenericConstructError`；不回填 dict | [包装器](descriptors.md#value-control) |
| `Rebuild` / `RebuildDescriptor` | `Rebuild(subcon, func)` / `RebuildDescriptor(subcon, func)` | 描述符；parse → 内部结果 | build 忽略实例值并重算 `func`；只接受整数表达式/常量，不接受 callable | [包装器](descriptors.md#value-control) |
| `Pass` / `PassDescriptor` | 单例 `Pass`；可构造类 `PassDescriptor()` | 描述符；parse → `None` | **单例不可调用**；build 不写字节 | [包装器](descriptors.md#value-control) |
| `Const` / `ConstDescriptor` | `Const(value, subcon=None)` / `ConstDescriptor(value, subcon=None)` | 描述符；parse → 常量 | bytes 常量可省略 subcon（自动 `Bytes(len)`）；其他类型必须给 subcon，否则 `CompilationError`；不符 → `ConstError` | [包装器](descriptors.md#value-control) |
| `Default` / `DefaultDescriptor` | `Default(subcon, value)` / `DefaultDescriptor(subcon, value)` | 描述符；parse → 内部结果 | build 在值 `None` 时求值；`value` 必须是整数常量或表达式，不接受 bytes/str/callable | [包装器](descriptors.md#value-control) |
| `Check` / `CheckDescriptor` | `Check(func)` / `CheckDescriptor(func)` | 描述符；parse → `None` | 零字节；整数表达式为 0 → `CheckError`；不接受 callable；bool 常量不是表达式；推荐 `rfield` | [包装器](descriptors.md#value-control) |
| `Terminated` / `TerminatedDescriptor` | 单例 `Terminated`；可构造类 `TerminatedDescriptor()` | 描述符；parse → `None` | **单例不可调用**；有剩余字节 → `TerminatedError`；build 不写字节 | [包装器](descriptors.md#value-control) |
| `Probe` / `ProbeDescriptor` | `Probe(into=None, lookahead=None)` / `ProbeDescriptor(...)` | 描述符；parse → `None` | 打印调试信息，不移动流；`into` 只接受字段名字符串或 `None`（编译期解析：缺失/歧义/前向/WO → `CompilationError`），不支持 callable；无 `into` 时打印只读上下文快照；通常 `rfield` | [包装器](descriptors.md#value-control) |
| `Aligned` / `AlignedDescriptor` | `Aligned(modulus, subcon, pattern=b"\x00")` / `AlignedDescriptor(...)` | 描述符；parse → 内部结果 | modulus 为 int/表达式、>=2；pattern 必须 1-byte bytes；parse 不校验填充值；build 写 pattern | [包装器](descriptors.md#value-control) |

<a id="display"></a>
## 8. 显示、校验和与哈希

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Hex` / `HexDescriptor` | `Hex(subcon)` / `HexDescriptor(subcon)` | 描述符；parse → 显示子类 | int/bytes/dict 的显示包装；build 透明转发；显示类不导出 | [显示包装](descriptors.md#display) |
| `HexDump` / `HexDumpDescriptor` | `HexDump(subcon)` / `HexDumpDescriptor(subcon)` | 描述符；parse → 显示子类（仅 bytes/dict） | int 不包装直接透传；build 透明转发 | [显示包装](descriptors.md#display) |
| `Checksum` / `ChecksumDescriptor` | `Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)` 及类型形式 | 描述符；parse → 校验字段值 | `bytesfunc` 与 `start+end` 严格二选一；`hashfunc` 为 `HashAlgo` 或 callable；`bytesfunc` 是字段名字符串（编译期解析，缺失/歧义 → `CompilationError`），字段值须为 bytes-like（归一化为精确 bytes），`RawCopy` 的 dict 不是 bytes 源；不匹配 → `ChecksumError` | [校验和](descriptors.md#checksum) |
| `HashAlgo` | `HashAlgo.MD5/SHA1/SHA256/SHA512/CRC32/ADLER32` | 枚举成员 | 只用于 `Checksum.hashfunc`；CRC32/ADLER32 为 4 字节 big-endian | [HashAlgo](macros.md#hashalgo) |

<a id="mapping"></a>
## 9. 映射、枚举与集合校验

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Enum` / `EnumDescriptor` | `Enum(subcon, *merge, **mapping)` / `EnumDescriptor(...)` | 描述符；parse → label(str 子类) 或未知 int 子类 | merge 支持 IntEnum 类/dict；命中 label 有 `.intvalue`/`int()`；未知 parse 不报错；未知 build label → `MappingError`；inner 可含表达式（如 `Enum(Bytes(n), A=1)`） | [映射](descriptors.md#mapping) |
| `FlagsEnum` / `FlagsEnumDescriptor` | `FlagsEnum(subcon, *merge, **flags)` / `FlagsEnumDescriptor(...)` | 描述符；parse → 全键 bool dict | **IntEnum merge 不展开（当前限制）**；build 接受部分 dict、int、`"A\|B"`；未知 label → `MappingError`；⚠️ inner 表达式程序会丢失 | [映射](descriptors.md#mapping) |
| `Mapping` / `MappingDescriptor` | `Mapping(subcon, mapping)` / `MappingDescriptor(subcon, mapping)` | 描述符；parse → 映射对象 | raw→object 双向；无映射 → `MappingError`（不是 Enum fallback）；同一性保持；⚠️ inner 表达式程序会丢失 | [映射](descriptors.md#mapping) |
| `OneOf` / `OneOfDescriptor` | `OneOf(subcon, valids)` / `OneOfDescriptor(subcon, valids)` | 描述符；parse/build 校验 | 值须在 `frozenset(valids)` 中；否则 `ValidationError`；Python 相等语义；⚠️ inner 表达式程序会丢失 | [映射](descriptors.md#mapping) |
| `NoneOf` / `NoneOfDescriptor` | `NoneOf(subcon, invalids)` / `NoneOfDescriptor(subcon, invalids)` | 描述符；parse/build 校验 | 值不得在 `frozenset(invalids)` 中；否则 `ValidationError`；⚠️ inner 表达式程序会丢失 | [映射](descriptors.md#mapping) |

<a id="containers"></a>
## 10. 容器、变换与命名元组

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Union` / `UnionDescriptor` | `Union(parsefrom, *subcons, **subconskw)` / `UnionDescriptor(...)` | 描述符；parse → 仅命名视角的 dict | parsefrom 只支持 `None`/非负 int/命名 str；**表达式不支持**；build 按声明顺序取首个命中命名视角；匿名视角不入 dict/不能 build | [容器](descriptors.md#containers) |
| `Sequence` / `SequenceDescriptor` | `Sequence(*subcons, **subconskw)` / `SequenceDescriptor(*subcons, **subconskw)` | 描述符；parse → 按位置 list | 关键字命名不改变列表形状；build 按位置；可补内层默认值 | [容器](descriptors.md#containers) |
| `ProcessXor` / `ProcessXorDescriptor` | `ProcessXor(padfunc, subcon)` / `ProcessXorDescriptor(padfunc, subcon)` | 描述符；parse → 内部结果 | 读当前流全部；pad int/bytes/表达式；不接受 callable；放进有边界的子流 | [容器](descriptors.md#containers) |
| `ProcessRotateLeft` / `ProcessRotateLeftDescriptor` | `ProcessRotateLeft(amount, group, subcon)` / `ProcessRotateLeftDescriptor(...)` | 描述符；parse → 内部结果 | 读当前流全部；group>=1 且数据长度为 group 倍数，否则 `RotationError`；amount/group 可用表达式 | [容器](descriptors.md#containers) |
| `NamedTuple` / `NamedTupleDescriptor` | `NamedTuple(tuplename, tuplefields, subcon)` / `NamedTupleDescriptor(...)` | 描述符；parse → `collections.namedtuple` 实例 | `tuplefields` 为空格分隔 str 或 list；inner 只允许 Struct/Sequence/Array/GreedyRange，否则编译期 `CompilationError`；运行期提取失败 → `NamedTupleError`；inner 可含表达式 | [容器](descriptors.md#containers) |

<a id="conditional"></a>
## 11. 条件分支与焦点序列

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `If` | `If(condfunc, subcon)` | 返回 `IfThenElseDescriptor(cond, subcon, Pass)` | 宏；cond 为 bool 常量或整数表达式；不接受 callable；无 `IfDescriptor` 类型 | [条件](descriptors.md#conditional) |
| `IfThenElse` / `IfThenElseDescriptor` | `IfThenElse(condfunc, thensubcon, elsesubcon)`；类型同名构造 | 描述符；parse → 所选分支结果 | 条件只接受 bool 常量/整数表达式；另一分支不消费 | [条件](descriptors.md#conditional) |
| `Switch` / `SwitchDescriptor` | `Switch(keyfunc, cases, default=None)` / `SwitchDescriptor(keyfunc, cases, default=None)` | 描述符；parse → 所选分支结果 | `keyfunc` 为 int/bool/str/bytes/Enum/自定义常量、字段引用（int 字段 → 整数匹配；对象字段 → 对象比较）或整数表达式；callable 在类型构造时 `CompilationError`；`cases` 键保留原始对象身份（`IntEnum` 成员与 `int` 相等可命中）；`default=None` 变 `Pass` | [条件](descriptors.md#conditional) |
| `Select` / `SelectDescriptor` | `Select(*subcons)`；类型版 `SelectDescriptor(subcons)`（列表参数） | 描述符；parse → 首个成功候选结果 | DataMismatch 失败回退；全部候选 DataMismatch → `SelectError`（base message/path/类别，无候选链）；Explicit/Cancel（含子类）、User/Program/Host 类透传；失败候选回滚流与 Context 副作用 | [条件](descriptors.md#conditional) |
| `FocusedSeq` / `FocusedSeqDescriptor` | `FocusedSeq(parsebuildfrom, *subcons)`；类型版 `FocusedSeqDescriptor(parsebuildfrom, subcons)` | 描述符；parse → 焦点字段单值 | `parsebuildfrom` 必须是匹配的 `Renamed` 名字（str）；build 只取焦点值，其余字段收到 `None` 后按自身语义处理 | [条件](descriptors.md#conditional) |
| `Renamed` | `Renamed(name, subcon)` | 命名包装器 | 供 Union/Sequence/FocusedSeq 标记命名；不是通用 Adapter | [条件](descriptors.md#conditional) |

<a id="adapters"></a>
## 12. 用户 Adapter 与宏

| 名称 | 签名 / 形态 | 返回 / 取值 | 关键约束 | 详述 |
|---|---|---|---|---|
| `Adapter` | `Adapter(subcon)`；继承并实现 `_decode`/`_encode` | Adapter 实例；嵌入字段可用 | `subcon=None` → `TypeError`；回调普通异常嵌入 Struct 时 → `GenericConstructError`；独立 `.parse/.build` 一律 `TypeError` | [Adapter](macros.md#adapter) |
| `AdapterDescriptor` | `AdapterDescriptor(subcon)` | `Adapter` 子类 | **高级/实验**；类型标识；未实现回调，嵌入字段的 parse/build 会 `GenericConstructError`；普通 Adapter 子类无需它 | [Adapter](macros.md#adapterdescriptor) |
| `SymmetricAdapter` | `SymmetricAdapter(subcon)`；实现 `_decode` | Adapter 子类 | `_encode` 复用 `_decode`；只适合自反转换 | [Adapter](macros.md#adapter) |
| `Validator` | `Validator(subcon)`；实现 `_validate` | Adapter 子类；parse → 原 obj | `_decode` 直接调用返回假 → `ValidationError`；嵌入 Struct 时该错被包成 `GenericConstructError`；未实现 `_validate` → `NotImplementedError` | [Adapter](macros.md#adapter) |
| `AlignedStruct` | `AlignedStruct(modulus, **subconskw)` | 动态 `StructMixin` 类 | 每字段各自 `Aligned(modulus, subcon)`；不支持位置参数/自定义类名；modulus 常量 >=2 | [宏](macros.md#alignedstruct) |
| `Timestamp` | `Timestamp(subcon, unit, epoch)` | `Adapter` 实例 | `unit` 为每 tick 秒数或 `"msdos"`；`epoch` 为 int 年/Arrow/`"msdos"`；arrow 可选依赖；**msdos build 当前失败**；非法参数 → `TimestampError` | [宏](macros.md#timestamp) |

<a id="errors"></a>
## 13. 异常与兼容函数

29 个异常类包含 `ConstructError` 本身和 28 个直接子类；`StringEncoded` 是函数而非异常类。下表给出主触发点，完整错误语义见 [errors.md](errors.md)。

| 名称 | 签名 / 形态 | 主要触发点 | 约束 / 备注 | 详述 |
|---|---|---|---|---|
| `ConstructError` | `ConstructError(message="", path=None)` | 所有库错误基类；部分表达式求值直用基类 | 属性 `message`/`path`；`str` 带 path 时两行 | [错误协议](errors.md#protocol) |
| `StreamError` | 异常类，继承 `ConstructError` | 字节不足、流错误、bit 流非 8 倍数 | `GreedyRange` 只把 DataMismatch 当正常终止 | [异常表](errors.md#hierarchy) |
| `FormatFieldError` | 同上 | 固定格式整数/浮点类型、范围错误；分支实值收到 `None` | 与 `IntegerError` 区分 | [异常表](errors.md#hierarchy) |
| `FieldLengthError` | 同上 | `Bytes` 长度不符/负长度；`PaddedString` 负长度 | 非 bytes-like 可能是 `GenericConstructError` | [异常表](errors.md#hierarchy) |
| `SizeofError` | 同上 | **预留**；无公开 sizeof API | 当前没有面向普通用户的正触发路径 | [异常表](errors.md#hierarchy) |
| `CompilationError` | 同上 | 编译期 schema/描述符/表达式拒绝 | 可无 path 或带字段 path | [异常表](errors.md#hierarchy) |
| `UnresolvedReferenceError` | 同上 | **预留**：未解析类型引用/延迟桩分支 | 内部可达路径：仅持 `CompiledSchema` 且类已被 GC 回收时 `_parse_raw`/嵌套 StructRef 抛出；公开语法不能声明前向引用（DEC-11 待决） | [异常表](errors.md#hierarchy) |
| `GenericConstructError` | 同上 | 用户代码普通异常/签名错（回调或值归一化协议内；User 类）、RawCopy 缺键、部分消费者包装 | 不等于“仅回调”；`__cause__` 为原异常，`call_site` 标识调用点 | [异常表](errors.md#hierarchy) |
| `FieldValueMissingError` | 同上 | build 时实例字段缺值/为 `None` | 错误时机=build 值使用点 | [异常表](errors.md#hierarchy) |
| `IntegerError` | 同上 | BitsInteger/BytesInteger/VarInt/ZigZag 类型/范围/溢出错误 | 固定位宽整数不使用该类 | [异常表](errors.md#hierarchy) |
| `PaddingError` | 同上 | bit 域非法 Padding pattern、PaddedString 过长、Aligned 运行期 modulus | `Aligned` 常量 <2 是 `CompilationError` | [异常表](errors.md#hierarchy) |
| `RangeError` | 同上 | Array 计数不符/负计数，Prefixed/PrefixedArray 非法长度/计数 | 常量负 Array count 可提前为 `CompilationError` | [异常表](errors.md#hierarchy) |
| `RepeatError` | 同上 | RepeatUntil build 无满足终止表达式的元素 | 与 parse EOF 的 `StreamError` 不同 | [异常表](errors.md#hierarchy) |
| `StopFieldError` | 同上 | StopIf 的内部早停哨兵 | 正常被 Struct/GreedyRange 捕获；不应作为普通控制流使用 | [异常表](errors.md#hierarchy) |
| `IndexFieldError` | 同上 | Index 在迭代上下文之外 | 当前实现显式报错，不返回 None | [异常表](errors.md#hierarchy) |
| `StringError` | 同上 | 字符串编解码失败；`StringEncoded` 总是抛它 | 不支持编码名 → `CompilationError` | [异常表](errors.md#hierarchy) |
| `ExplicitError` | 同上 | 用户回调显式抛出（含用户子类） | Select/Peek/GreedyRange 透传、不重试；类型/消息保留 | [控制流](errors.md#special-control-flow) |
| `SelectError` | 同上 | Select 全部候选以 DataMismatch 失败/空 Select | base `message`（`no subconstruct matched`；build 为 `no subconstruct matched: <obj>`）、`path`、DataMismatch 类别；默认无 `candidates` 属性；Control/Host/User/Program 不作为候选失败 | [异常表](errors.md#hierarchy) |
| `StringEncoded` | `StringEncoded(subcon=None, encoding=None)`（函数，非异常类） | **总是** raise `StringError` | **兼容/已弃用**；改用具体字符串构造器或 Adapter | [StringEncoded](errors.md#stringencoded) |
| `ConstError` | 异常类 | Const parse 不等；build 非 None 且不等 | `None` 构建由节点补常量 | [异常表](errors.md#hierarchy) |
| `CheckError` | 同上 | Check 表达式为 0（parse/build） | 非零通过；无字节 | [异常表](errors.md#hierarchy) |
| `ChecksumError` | 同上 | Checksum 不匹配、区间越界、源非 bytes 等 | build 重算并忽略实例校验值 | [异常表](errors.md#hierarchy) |
| `TerminatedError` | 同上 | Terminated parse 有剩余字节 | EOF 正好通过 | [异常表](errors.md#hierarchy) |
| `CancelParsing` | 同上 | 用户代码主动取消解析（含用户子类） | parse 顶层返回 `None`；build 顶层传播；Select/Peek/GreedyRange 透传不重试 | [控制流](errors.md#special-control-flow) |
| `MappingError` | 同上 | Enum/FlagsEnum 未知 label、Mapping 无映射 | Enum parse 未知 int 不抛 | [异常表](errors.md#hierarchy) |
| `ValidationError` | 同上 | OneOf/NoneOf 失败；Validator 的 `_decode` 直接调用返回假 | 嵌入 Struct 的 Validator 错会被包成 `GenericConstructError`；CheckError 是另一条断言路径 | [异常表](errors.md#hierarchy) |
| `UnionError` | 同上 | Union build 无匹配/非 dict；parsefrom 下标越界 | parsefrom 表达式是 `CompilationError` | [异常表](errors.md#hierarchy) |
| `RotationError` | 同上 | ProcessRotateLeft group<1 或长度不对齐 | parse/build 都校验 | [异常表](errors.md#hierarchy) |
| `NamedTupleError` | 同上 | NamedTuple 运行期字段提取/不可迭代 | 非容器 inner 在编译期 `CompilationError` | [异常表](errors.md#hierarchy) |
| `TimestampError` | 同上 | Timestamp 参数类型/字符串值非法、subcon None | 仅 Python 宏层；非 None 非法 subcon 可能类编译才报 | [异常表](errors.md#hierarchy) |
