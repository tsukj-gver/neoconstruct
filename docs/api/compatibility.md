# 兼容性、支持边界与验收矩阵

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页将支持范围、不支持边界、对应错误与测试证据汇总于同一张表，供实现评审、文档维护和迁移判断使用。具体参数和行为仍以 [struct.md](struct.md)、[descriptors.md](descriptors.md)、[expressions.md](expressions.md)、[errors.md](errors.md) 为准。**⚠️ 标记的是当前已确认偏差/缺陷（非承诺），完整证据见 [known-issues.md](known-issues.md)。**

## 1. 支持 / 不支持契约矩阵

“不支持”表示明确拒绝、被忽略或不属于公开契约；即使某个实现细节当前可运行，也不应作为依赖。

| 能力域 | 支持 | 不支持 / 明确边界 | 错误类型与行为 | 测试证据 |
|---|---|---|---|---|
| 结构声明 | `@dataclass` + 本类类体的 `field`/`rfield`/`wfield`；空结构；`frozen=True`；嵌套 `StructMixin` 类作为字段；无参 `__post_init__` | 继承已定义业务结构类；`__slots__` / `slots=True`；只写普通字段（没有二进制声明）或混用 `dataclasses.field` 包裹描述符；前向未解析类名/互递归结构没有公开语法；缺少 `@dataclass`（首次 parse/build 拒绝）；`InitVar` / 带必需参数的 `__post_init__` / `slots=True`（类定义期拒绝） | 类创建 `CompilationError`（继承/遮蔽/`slots`/context 等）；普通必填字段解析后可能 `AttributeError`；`__post_init__` 普通异常 → `GenericConstructError`（带 `__cause__`/`call_site`）；`CancelParsing`（含子类）→ `None`；KBI/SystemExit 原样传播 | [test_compile_rejections.py](../../tests/unit/test_compile_rejections.py)、[test_edge_cases.py](../../tests/integration/test_edge_cases.py)、[test_struct_post_init_error_classification.py](../../tests/errors/test_struct_post_init_error_classification.py) |
| 字段声明与默认 | `field`（RW）、`rfield`（RO）、`wfield`（WO）；显式 `default=` → keyword-only；`Const`/`Default`/`Rebuild`/`Computed`/`Tell`/`Padding`/`Peek` 等的隐式默认；空值的值使用点错误；`Bytes(count)` 这类字段引用字段的 `None` 初值；`Default(Byte, 1)` 等 spec 表达式型参数的常量初值 | `rfield(default=...)`；非 `None` 的 `context=`；要求 `wfield` 在 parse 后被存储或进入表达式 context；把隐式默认 `None` 当成 build 自动补值 | `context=` → 编译期 `CompilationError`；缺值 → `FieldValueMissingError`（普通 Instance 根）或分支节点错误；`rfield` 传 `default` → `TypeError` | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_field_types_integration.py](../../tests/integration/test_field_types_integration.py)、[test_field_value_regressions.py](../../tests/integration/test_field_value_regressions.py) |
| 顶层入口 | `Cls.parse(data)`（bytes-like：`bytes`/`bytearray`/`memoryview`/`__bytes__`/`__buffer__` 对象，归一化为精确 `bytes`）、`instance.build()`；输入不足/额外输入/失败后重试 | 描述符独立 `.parse()`/`.build()`（`AttributeError`）；`str`/`None`/非 bytes-like 输入；parse/build 的 stream/context/额外参数；公共 `sizeof` / stream API；用户构造 `CompiledSchema`；⚠️ 无公共 `sizeof`，含嵌套 `StructMixin` 时内部静态大小不可用 | 非 bytes-like → `TypeError`；解析/构建失败 → `ConstructError` 族；`CompiledSchema()` → `TypeError`；独立描述符 → `AttributeError` | [test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py)、[test_edge_cases.py](../../tests/integration/test_edge_cases.py)、[test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py) |
| 表达式运算符与值域 | `+ - * // % & \| ^ << >>`、一元 `- ~ +`、比较 `== != < <= > >=`；Python floor 整除/取余；比较返回 0/1；变量和常量都可在两侧的算术/比较（反射位运算除外） | `/`、`**`；`and/or/not` 与 Python 真值；`1 & x` 等反射位运算；`float`、`bool`、`str`/`bytes` 叶子；callable/lambda；作为 dict/set 键 | `/`/`**`/反射位运算 → 表达式构造时 `TypeError`；不支持的叶子/运算符组合 → 类编译 `CompilationError`；溢出/除零 → `ConstructError` 族，消费者可包成 `GenericConstructError` | [test_field_types.py](../../tests/unit/test_field_types.py)、[test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_expression_arithmetic.py](../../tests/unit/test_expression_arithmetic.py) |
| 表达式作用域 | 同宿主结构的前序字段；消费者在 `Prefixed`/`PrefixedArray`/`Bitwise`/`Hex`/`Select`（单个同名消费者）/`Sequence`/`Union` 分支/`FocusedSeq` 等中可继承外层表达式槽位（见 [known-issues.md](known-issues.md)）；`RepeatUntil` 的 Element/Index；`Index` 字段 | 引用自身/后序字段；引用 WO 字段；嵌套 `StructMixin` 之间的字段引用；`context=` 注入；`Union(parsefrom=表达式)`；同一字段多个同名不同 ops 参数（⚠️ `Select(Bytes(a), Bytes(b))` 即失败）；`BitsInteger`/`Padding` 表达式长度；⚠️ `Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`/`NamedTuple` 的 inner 丢表达式；⚠️ 超过 VM 32 槽的深度运行期才报 | 大多数是类创建 `CompilationError`；普通类体先引用未绑定名字可能先 `NameError`；`Union(parsefrom=expr)` 明确 `CompilationError`；VM 超限则首次求值 `GenericConstructError`（不是 `CompilationError`） | [test_compile_errors.py](../../tests/unit/test_compile_errors.py)、[test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_expression_context_limits.py](../../tests/unit/test_expression_context_limits.py)、[test_bytes_expr.py](../../tests/unit/test_bytes_expr.py) |
| 整数/字节 | 固定 8/16/32/64 位大小端有/无符号；浮点；`Bytes(n)`；`GreedyBytes`；`BytesInteger` 任意正长度；`Int24*`；`VarInt` / `ZigZag`；`Bytes` build 接受 bytes-like | `Int8ub()` 等把单例当函数；`FormatFieldDescriptor(...)` 构造；`BytesInteger(0)`；表达式长度用于 `BitsInteger`/`Padding`；将固定宽度错误与任意长度错误混用异常类 | 固定格式 → `FormatFieldError`；任意长度/变长 → `IntegerError`；`Bytes` 长度不符/负长度 → `FieldLengthError`；非 bytes-like → `GenericConstructError`；读不足 → `StreamError` | [test_primitives_parity.py](../../tests/parity/test_primitives_parity.py)、[test_errors.py](../../tests/errors/test_errors.py)、[test_integer_padding_range_errors.py](../../tests/errors/test_integer_padding_range_errors.py) |
| 字符串 | `ascii`、`utf8`/`utf_8`/`u8`、显式 `utf_16_le/be`、`utf_32_le/be`；`CString`/`GreedyString`/`PaddedString`/`PascalString`/`NullTerminated`/`NullStripped`；`include`/`require`（CString）、`include`/`consume`/`require`（NullTerminated）；`PaddedString` 表达式长度 | 裸 `utf16`/`utf_16`/`u16`/`utf32`/`utf_32`/`u32`；BOM 自动检测；`CString(consume=False)` 的反向行为（参数被忽略）；`StringEncoded` 转换；任意未知编码名 | 编码名不支持/裸 utf → 编译期 `CompilationError`；非法序列/非 `str`/ASCII 越界 → `StringError`；`PaddedString` 过长 → `PaddingError`；`StringEncoded()` 总是 `StringError` | [test_strings_parity.py](../../tests/parity/test_strings_parity.py)、[test_string_timestamp_rotation_errors.py](../../tests/errors/test_string_timestamp_rotation_errors.py) |
| 位域 | `BitsInteger` 1–64 bit（有/无符号、swapped 要求 8 倍数）；`Bit/Nibble/Octet`；`Bitwise`/`BitStructMixin`/`Bytewise`；常量长度 bit `Padding`；`BitsSwapped`/`ByteSwapped` | bit 域 `Padding` 表达式长度；bit pattern 非 0/1；总 bit 非 8 倍数；`BitsInteger` 表达式长度、宽度 0 或 >64；把 `BitsInteger` 顶层用法当正式契约；变长 `BitsSwapped`/`ByteSwapped` | 表达式长度、oversize → `CompilationError`；0 宽度/`swapped` 不合法 → `IntegerError`；非法 `Padding` pattern → `PaddingError`；流非字节对齐 → `StreamError` | [test_bitstream_parity.py](../../tests/parity/test_bitstream_parity.py)、[test_can_frame.py](../../tests/system/test_can_frame.py)、[test_ipv4.py](../../tests/system/test_ipv4.py)、[test_integer_padding_range_errors.py](../../tests/errors/test_integer_padding_range_errors.py) |
| 数组 / 循环 | `Array` 常量/表达式 count；`GreedyRange` 读到失败/`StopIf` 为止；`PrefixedArray`；`Index`；`StopIf`；`RepeatUntil` + `Element` 的 parse/build 终止；`discard=True` 仅影响 parse | `RepeatUntil` callable/纯常量 terminator；没有 Element 或首引用不是 Element；`StopIf` 当作定长 `Array` 的提前退出；嵌套 `GreedyRange` 前进问题；`discard=True` 后期望直接以空列表 round-trip；greedy 变长没有静态尺寸 | 计数不符/负数 → `RangeError`（常量负 count 可提前 `CompilationError`）；读不足 → `StreamError`；RepeatUntil 无满足 → `RepeatError`；Index 越出迭代 → `IndexFieldError` | [test_array_parity.py](../../tests/parity/test_array_parity.py)、[test_repeat_until_behavior.py](../../tests/unit/test_repeat_until_behavior.py)、[test_repeat_until_descriptor.py](../../tests/unit/test_repeat_until_descriptor.py)、[test_integer_padding_range_errors.py](../../tests/errors/test_integer_padding_range_errors.py) |
| 流 / 指针 | `Seek`（whence 0/1/2、表达式 at）；`Pointer`（绝对/负/相对 offset、表达式 offset、零填充/覆盖、恢复位置）；`Prefixed` 字节长度子流、`includelength` | `Pointer(stream=非 None)`；`Pointer` 在 bit 域内；`Seek` 无效 whence；`Prefixed` 使用动态长度字段做 `includelength`；把 `Prefixed` 当元素计数（应用 `PrefixedArray`） | `stream` 非 `None`/无效 whence → 类编译 `CompilationError`；长度越界 → `StreamError`；非法长度 → `RangeError` | [test_stream_pointer.py](../../tests/integration/test_stream_pointer.py)、[test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py) |
| 值包装 / 显示 | `Subconstruct`、`Peek`、`RawCopy`、`Rebuild`、`Pass`、`Const`、`Default`、`Check`、`Terminated`、`Probe`、`Aligned`、`Hex`、`HexDump`；用户面 `Adapter`/`SymmetricAdapter`/`Validator` 嵌入字段 | `RawCopy` build 回填 dict / 返回原始 bytes；`Peek` 只把 `DataMismatch` 当作候选失败并返回 `None`；其它失败（含 `CancelParsing`、用户异常）传播；`Probe` lambda；`Aligned` 校验 parse 填充 pattern；`Adapter` 独立对原子描述符 parse/build；`AdapterDescriptor` 直接解析；⚠️ context 三种形态、快照/失败不回滚、子上下文按名看不到外层 | `RawCopy` 缺 data/value → `GenericConstructError`；`Check`/`Terminated`/`Aligned`/`Padded` 等见各异常；`ExplicitError`/`CancelParsing` 及其用户子类按 `isinstance` 保真；`KeyboardInterrupt`/`SystemExit` 等非 `Exception` 的 `BaseException` 原样传播（不包装、不吞、不参与候选重试）；普通用户异常包装为带 `__cause__`、`call_site`、`path` 的构造错误 | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_display_semantics.py](../../tests/integration/test_display_semantics.py)、[test_alignment_semantics.py](../../tests/integration/test_alignment_semantics.py)、[test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py) |
| 校验和 | `Checksum(checksumfield, HashAlgo, start=expr, end=expr)`；`Checksum(checksumfield, callable, bytesfunc="bytes字段名")`；摘要不一致检测；build 重算并忽略实例校验值 | `bytesfunc` 为 callable/表达式或引用 `RawCopy` dict 的 `.data`；`bytesfunc` 与 `start/end` 混用；`start`/`end` 只提供一个；把校验字段实例值当权威 | 模式不合法 → 构造时 `CompilationError`；摘要不符/区间越界/源不可取 → `ChecksumError` | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_ipv4.py](../../tests/system/test_ipv4.py)、[test_checksum_bench.py](../../tests/integration/test_checksum_bench.py) |
| 映射 / 校验 / 容器 / 条件 | `Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`（常量 inner）；`Union`（None/int/str parsefrom）；`Sequence`；`NamedTuple`（Struct/Sequence/Array/GreedyRange）；`ProcessXor`/`ProcessRotateLeft`；`If`/`IfThenElse`/`Switch`/`Select`/`FocusedSeq`/`Renamed` | `Union(parsefrom=表达式)`；匿名 Union 视角入 dict/build；把 `Sequence` 当命名容器；`FocusedSeq` 无对应 focal 名或非 str；`NamedTuple` 非容器 inner；`FlagsEnum` IntEnum merge；⚠️ 六个映射/枚举/命名元组包装器的 inner 丢表达式（含 `Enum(Bytes(n))`）；⚠️ `Select(Bytes(a), Bytes(b))` 同名冲突；把 `Switch` key 当 callable | 编译期 `CompilationError`（含误导性的 “no expression program”）；Union 运行期无匹配/越界 → `UnionError`；Enum label/Mapping 缺失 → `MappingError`；OneOf/NoneOf → `ValidationError`；NamedTuple 运行期 → `NamedTupleError`；Rotation 参数 → `RotationError`；Select 全部候选 DataMismatch → `SelectError`（base message/path/类别，默认无候选链）；Control/Host/User/Program 直接传播 | [test_enum_mapping_semantics.py](../../tests/integration/test_enum_mapping_semantics.py)、[test_union_semantics.py](../../tests/integration/test_union_semantics.py)、[test_sequence_semantics.py](../../tests/integration/test_sequence_semantics.py)、[test_conditional.py](../../tests/unit/test_conditional.py)、[test_conditional_roundtrip_semantics.py](../../tests/integration/test_conditional_roundtrip_semantics.py)、[test_transform_semantics.py](../../tests/integration/test_transform_semantics.py) |
| 宏 / 可选依赖 | `AlignedStruct` 逐字段对齐；`Timestamp` 的秒/毫秒/epoch 年/Arrow epoch；`arrow` 延迟导入（源码确认；缺依赖路径未实测）；`HashAlgo` 枚举 | `Timestamp` 的 msdos **build**（当前缺陷，parse 可）；非 `None` 非法 `subcon` 作为 `TimestampError` 的保证；没有 arrow 时的调用路径；`AlignedStruct` 自定类名/位置字段/字段默认值参数 | `Timestamp` 非法 unit/epoch/None subcon → `TimestampError`；msdos build → `FieldValueMissingError`（指向 `.year`）；非 `None` 非法 subcon → 类编译 `CompilationError`；缺 arrow 预期 `ImportError`/`ModuleNotFoundError`（未在当前环境实测） | [test_alignment_semantics.py](../../tests/integration/test_alignment_semantics.py)、[test_transform_semantics.py](../../tests/integration/test_transform_semantics.py)、[test_string_timestamp_rotation_errors.py](../../tests/errors/test_string_timestamp_rotation_errors.py) |
| 错误协议 | `ConstructError` 基类 + 28 个直接子类（共 29 个异常类）；`message`/`path`；`str` 两行格式；解析失败后无残留状态；`ExplicitError`/`CancelParsing`（含子类）在 Select/Peek/GreedyRange 透传；`CancelParsing` parse 顶层 `None`、build 传播；KBI/SystemExit 原样传播；User 类错误带 `__cause__`/`call_site`；`SelectError` 仅 base message/path/类别 | 逐字依赖错误文案；认为所有错误都是 `GenericConstructError`；在 `Array` 中捕获 `StopFieldError` 作为正常流程；对 `args` 做精确断言；依赖 `SelectError.candidates`（默认不提供） | 见 [errors.md](errors.md#hierarchy)；`args` fast/slow 仅低优先一致性 | [test_errors.py](../../tests/errors/test_errors.py)、[test_error_path_quality.py](../../tests/errors/test_error_path_quality.py)、[test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py)、[test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py) |

> 表中的表达式透传、Context 快照/回滚、VM 32 槽、`sizeof` 等偏差，现有测试多数没有专门覆盖；它们是当前源码与独立探针的实测结果，详见 [known-issues.md](known-issues.md)。修复后应将其转为回归测试并更新矩阵。已修复并带回归测试的项：声明协议（[test_declaration_protocol.py](../../tests/unit/test_declaration_protocol.py)）、常量参数（[test_constant_int_params.py](../../tests/integration/test_constant_int_params.py)）、`EnumInteger*` 单源（[test_enum_integer_identity.py](../../tests/unit/test_enum_integer_identity.py)）、GC 回收（[test_gc_class_reclamation.py](../../tests/unit/test_gc_class_reclamation.py)）、错误边界（[test_error_boundary_taxonomy.py](../../tests/errors/test_error_boundary_taxonomy.py)）、`SelectError` 默认契约（[test_select_error_contract.py](../../tests/errors/test_select_error_contract.py)）、值契约/归一化（[test_boundary_value_gate_regressions.py](../../tests/errors/test_boundary_value_gate_regressions.py)、[test_normalize_contract.py](../../tests/errors/test_normalize_contract.py)）。

## 2. 常见兼容性边界与说明

### `None`、默认值和 build 的边界

- `field()` 的默认值是 **dataclass 初值**，不是“build 一定会补值”的承诺。`Bytes(2)`、`Bytes(n)` 等可省字段如果初值为 `None` 且没有显式值，通常到 build 才报 `FieldValueMissingError`；`Default(..., expr)` 则由节点在 build 时求值，不应与“缺 bytes”的字段混为一类。
- 条件根（`If`/`IfThenElse`/`Switch`/`Select`）把 `None` 交给所选分支：选到 `Pass` 不写字节，选到 `Padding` 仍写 pattern，选到 `Byte` 则以分支节点错误（`FormatFieldError`）结束。不是统一的“缺值字段”异常。
- `Const` 的 `None` 是“用常量”；`Default` 的 `None` 是“求默认”；`Rebuild` 不管传什么都会重算；`Padding` 忽略值写 pattern。
- 显式 `field(..., default=...)` 优先于框架推导的默认，但不会强制节点在 build 时接受这个值。

### “读到末尾”的构造器与 `discard`

- `GreedyBytes`、`GreedyString`、`GreedyRange`、`NullStripped`、`ProcessXor`、`ProcessRotateLeft` 不是有界字段：它们读当前流剩余，直到失败/EOF。在 `Prefixed` 子流内使用时只看到子流边界；放到结构中间或普通 Struct 之后，后续字段可能没有数据可读。
- `Array` / `GreedyRange` / `RepeatUntil` 的 `discard=True` 只影响 parse 方向的结果列表；build 仍需实际列表内容。解析到空列表的丢弃结果直接 `build()` 通常会失败或写入空数据，不会还原原字节。
- `GreedyRange` 的子解析以 DataMismatch 失败时回退并正常结束；`Select`/`Peek` 也只把 DataMismatch 当候选失败。`ExplicitError`/`CancelParsing`（含子类）、KBI/SystemExit 与 User/Program 类错误在三个容器中均透传。

### 易被误传的细节（以当前实测为准）

以下几点易被旧资料或源码中的过时注释误导；本文以当前运行时与测试为准：

- `Union` **分支内部**的表达式（如 `Union(0, raw=Bytes(n), num=Byte)`）可以引用外层前序字段；不支持的只是 `Union(parsefrom=表达式)`。
- 常规包装器（`Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、`Sequence`、`Union` 分支、`FocusedSeq`，以及单消费者的 `Select`）可以传递 inner 表达式；**`Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 当前会丢弃 inner 表达式程序**。`Enum(Bytes(n))` 的“no expression program”报错是当前实现归因错误，不是用户漏写，见 [known-issues.md](known-issues.md#expr-forwarding)。
- 同一字段两个同名但不同 ops 的消费者会编译失败，例如 `Select(Bytes(a), Bytes(b))` 报“多个同名表达式参数 'length'”。`Select(Bytes(a), Byte)` 可用；这是扁平参数限制，不是 `Select` 不支持表达式。
- `FlagsEnum` 的 `*merge` 当前只展开 `dict`；传 `enum.IntEnum` 类会被接受但不会得到 flags（实测 `flags == {}`），不是支持形态。
- `CString(consume=False)` 被接受但**不会**阻止终止符被消费（当前实现忽略该参数）；需要“不消费终止符”时应使用 `NullTerminated(..., consume=False)`。
- 普通 `Adapter` 子类可直接作为 `field(...)` 的 `subcon`，不需要改 `__name__` 或改用 `AdapterDescriptor`。
- `Timestamp(..., "msdos", "msdos")` 的 parse 可得到 Arrow；build 当前失败（`FieldValueMissingError`，指向 `.year`），未有自动化测试覆盖。不应将其表述为“msdos 已完整支持”。
- `Index()` 在迭代之外是 `IndexFieldError`，不是 `None`。

### 异常、Context 与声明协议（⚠️ 当前已确认偏差）

- **错误边界按 isinstance 分类**：`ExplicitError`/`CancelParsing` 及其用户子类按 `isinstance` 保真；`KeyboardInterrupt`/`SystemExit` 等非 `Exception` 的 `BaseException` 原样传播（不包装、不吞、不参与候选重试）；普通用户异常包装为带 `__cause__`、`call_site`、`path` 的构造错误；`Select`/`Peek`/`GreedyRange` 只重试 DataMismatch；`SelectError` 只含 base message/path/类别，默认不保留候选链。详见 [errors.md](errors.md#special-control-flow)。
- **输入值契约**：声明期参数在构造器归一化（不支持 → 构造器 `TypeError`，不再留到编译期）；运行期非精确值经 Python 归一化（`call_site="value_normalize"`），类型不支持为 DataMismatch；`parse` 接受 bytes-like 并归一化为精确 `bytes`；`Bytes`/`BytesInteger` 为 Python 工厂函数（`Bytes is BytesDescriptor` 不再成立，`type(Bytes(4)) is BytesDescriptor`）。详见 [known-issues.md](known-issues.md#input-contract)。
- **Context 不是可直接修改的字段视图**：回调可能收到 `None`（无表达式 Struct）、parse 时的实例 `__dict__`、build 时的独立 dict；回调改 dict 不更新表达式槽位（与 construct 不同）；`Select` 失败不回滚 context 修改；子上下文按名查找（`Probe(into=...)`、`Checksum(bytesfunc=...)`）看不到外层字段，而表达式槽位可以。详见 [known-issues.md](known-issues.md#context)。
- **VM 深度、声明协议与静态大小**：表达式超过 32 槽只在首次求值时报 `GenericConstructError`（⚠️ 未修复）；声明协议已校验——缺少 `@dataclass` 在首次 parse/build 拒绝，`InitVar`/带必需参数的 `__post_init__`/`slots=True` 在类定义期拒绝；没有公共 `sizeof`，含嵌套 `StructMixin` 时内部静态大小不可用（⚠️ 未修复）。详见 [known-issues.md](known-issues.md#vm-and-declarations)。
- **常量参数与 spec 表达式型参数**：`Bytes(2)`、`Array(2, X)` 等静态长度/计数是静态参数（字段 Required、无表达式路径）；`Bytes(count)` 字段引用与 `Default(…, 1)`、`If(1, …)`、`Checksum(start=…, end=…)` 等 spec 表达式型参数保留 `Const` 站点（kw_only；`Default` 折叠为常量默认值，其余为 `None`）；`Bytes(-1)` 运行期 `FieldLengthError`，`Bytes(±2**100)` 编译期 `CompilationError`。见 [known-issues.md](known-issues.md#vm-and-declarations)。
- **内部类型与生命周期**：`EnumInteger` / `EnumIntegerString` 已单一定义（`_internals` 定义、`_descriptors` 重导出；未导出）；动态生成/嵌套/含 Adapter 的 `StructMixin` 类在无外部强引用时可被 GC 回收（已验收的最小 GC 生命周期修复），仅持有 `CompiledSchema` 而类已回收时抛 `UnresolvedReferenceError`，长期 `ExecutionPlan`/`SchemaResolver` 工作与 CI 门禁仍在进行；公开前向引用仍无语法。见 [known-issues.md](known-issues.md#interfaces) 与 [known-issues.md](known-issues.md#lifecycle)。

## 3. 验收标准与测试对应

### 可执行验收门槛

在仓库根目录，使用目标 Python 环境且不生成字节码：

```powershell
# 1. 公开导出数量：当前为 194
.venv\Scripts\python.exe -B -c "import neoconstruct as n; assert len(n.__all__) == 194; print(len(n.__all__))"

# 2. 核心契约与错误行为（API 文档对应的定向回归）
.venv\Scripts\python.exe -B -m pytest -q tests/unit/test_compile_errors.py tests/unit/test_compile_rejections.py tests/unit/test_expression_arithmetic.py tests/unit/test_expression_context_limits.py tests/unit/test_repeat_until_descriptor.py tests/unit/test_repeat_until_behavior.py tests/unit/test_field_types.py tests/unit/test_conditional.py tests/errors tests/integration/test_value_semantics_matrix.py tests/integration/test_union_semantics.py tests/integration/test_stream_pointer.py tests/integration/test_conditional_roundtrip_semantics.py tests/integration/test_edge_cases.py tests/integration/test_field_types_integration.py tests/integration/test_field_value_regressions.py tests/integration/test_alignment_semantics.py tests/integration/test_display_semantics.py tests/integration/test_transform_semantics.py tests/integration/test_enum_mapping_semantics.py tests/integration/test_sequence_semantics.py tests/integration/test_validation_semantics.py

# 3. 更大范围回归（包含 parity/system；需要环境里安装基线依赖）
.venv\Scripts\python.exe -B -m pytest -q tests
```

验收至少要求：

1. `neoconstruct.__all__` 的每一个名字都有文档覆盖；`docs/api` 内所有相对 Markdown 链接指向存在的文件（锚点若是显式 `<a id=...>` 也应存在）。
2. 上表每行的测试文件存在且对应契约通过；改动异常映射、字段默认、表达式作用域或构造器参数时必须同步改表和测试。
3. 不将“未验证/已知缺陷”表述为支持：尤其是 `Timestamp` msdos build、`FlagsEnum` IntEnum merge、`Union parsefrom` 表达式、`AdapterDescriptor` 直接使用、`StringEncoded`，以及 [known-issues.md](known-issues.md) 中的表达式透传、Context 快照/回滚、VM 深度、`sizeof` 等（错误边界、GC 回收、声明协议、常量参数、内部类型单源已修复并带回归测试）。
4. 错误断言优先检查异常类和 `path`；完整错误文案不是稳定 API。新增/修复已知问题时，把当前探针场景转成回归测试。

### 测试文件地图

| 主题 | 文件 |
|---|---|
| 结构与 dataclass、默认值、空结构/frozen/post_init | [test_edge_cases.py](../../tests/integration/test_edge_cases.py)、[test_field_types_integration.py](../../tests/integration/test_field_types_integration.py)、[test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_field_value_regressions.py](../../tests/integration/test_field_value_regressions.py) |
| 编译拒绝（继承、dataclasses.field、slots） | [test_compile_rejections.py](../../tests/unit/test_compile_rejections.py) |
| 表达式、编译检查、作用域/上下文 | [test_field_types.py](../../tests/unit/test_field_types.py)、[test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_compile_errors.py](../../tests/unit/test_compile_errors.py)、[test_bytes_expr.py](../../tests/unit/test_bytes_expr.py)、[test_expression_context_limits.py](../../tests/unit/test_expression_context_limits.py)、[test_expression_arithmetic.py](../../tests/unit/test_expression_arithmetic.py) |
| 错误层次、路径、回调/控制流、恢复 | [tests/errors/](../../tests/errors/)（全部）、[test_errors.py](../../tests/errors/test_errors.py)、[test_error_path_quality.py](../../tests/errors/test_error_path_quality.py)、[test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py) |
| 条件、字段值节点、对齐、显示、变换、映射、容器 | [test_conditional.py](../../tests/unit/test_conditional.py)、[test_conditional_roundtrip_semantics.py](../../tests/integration/test_conditional_roundtrip_semantics.py)、[test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_alignment_semantics.py](../../tests/integration/test_alignment_semantics.py)、[test_display_semantics.py](../../tests/integration/test_display_semantics.py)、[test_transform_semantics.py](../../tests/integration/test_transform_semantics.py)、[test_enum_mapping_semantics.py](../../tests/integration/test_enum_mapping_semantics.py)、[test_union_semantics.py](../../tests/integration/test_union_semantics.py)、[test_sequence_semantics.py](../../tests/integration/test_sequence_semantics.py)、[test_validation_semantics.py](../../tests/integration/test_validation_semantics.py) |
| 数组、重复、位流、字符串、原始类型 parity | [test_array_parity.py](../../tests/parity/test_array_parity.py)、[test_bitstream_parity.py](../../tests/parity/test_bitstream_parity.py)、[test_strings_parity.py](../../tests/parity/test_strings_parity.py)、[test_primitives_parity.py](../../tests/parity/test_primitives_parity.py)、[test_repeat_until_behavior.py](../../tests/unit/test_repeat_until_behavior.py)、[test_repeat_until_descriptor.py](../../tests/unit/test_repeat_until_descriptor.py) |
| 系统协议（CAN/IEC104/IPv4/Modbus） | [test_can_frame.py](../../tests/system/test_can_frame.py)、[test_iec104.py](../../tests/system/test_iec104.py)、[test_ipv4.py](../../tests/system/test_ipv4.py)、[test_modbus_rtu.py](../../tests/system/test_modbus_rtu.py) |

## 4. 已知未验证 / 待补测试

**已确认但多数没有专门自动化回归的当前偏差**：表达式在六类包装器中丢失、`Select(Bytes(a), Bytes(b))` 冲突、Context 快照/失败不回滚、子上下文按名查找、VM 32 槽等。它们是当前源码/独立探针的实测结果，不是未验证猜测；见 [known-issues.md](known-issues.md)，建议优先补充回归测试。

| 项 | 现状 | 处理 |
|---|---|---|
| `Timestamp` msdos build | 直接实测失败（`FieldValueMissingError`，`path` 形如 `root.ts.year`）；msdos parse 可用；没有测试文件覆盖 msdos | 不列为支持；修复后补 parse/build 往返与月末/闰年边界测试 |
| `Timestamp` 缺 `arrow` | 当前环境已装 `arrow`，无法在本环境不改变依赖地执行；源码为函数内延迟导入 | 在无 arrow 的干净环境验证 `import neoconstruct` 与 `Timestamp()` 分别失败/可用 |
| 互递归 `StructMixin` 结构 | 当前测试只有顺序嵌套和 monkeypatch 的延迟桩测试；没有公开的互递归声明验收 | 不写为支持；若产品确认支持，补真实两类循环引用、跨类字段表达式和错误路径测试 |
| `SymmetricAdapter` / `Validator` / `AdapterDescriptor` 直接调用 | 源码有实现，但当前 `tests/` 没有专门测试；验证主要来自源码检查和少量直接实测 | 本次只记录可确认的签名/行为；新增 API 修改时补测试 |
| `BitsSwapped` / `ByteSwapped` 变长/动态子构造器 | 直接实测 `BitsSwapped(GreedyBytes).parse`/`ByteSwapped(GreedyBytes).parse` 为 `GenericConstructError`（inner sizeof failed）；build 可成功但不可依赖；当前专项测试没有覆盖 | 不承诺动态支持；若需要支持动态长度，应先实现并补测试 |
| `AlignedStruct` 与字段默认/表达式 modulus 的组合 | 已测常量 modulus、简单字段；未专门测默认值覆盖或字段表达式 modulus | 不写为支持路径；按 `Aligned` 和 `field` 的组合规则记录 |
| `Timestamp` 非 `None` 非法 `subcon` | 已直接实测是在类编译时报 `CompilationError`，不是 `TimestampError`；无专门测试 | 文档已按实测写；若要统一为 `TimestampError`，属于行为变更 |
