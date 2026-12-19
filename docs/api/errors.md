# 异常与错误协议

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页说明所有公开异常类、触发场景、`path` / `message` / `str()` 形式，以及 `CancelParsing`、`ExplicitError`、`StopFieldError` 等具有控制流语义的特殊情况。具体构造器的错误说明见 [descriptors.md](descriptors.md)；支持/不支持矩阵见 [compatibility.md](compatibility.md)。

> **⚠️ 已知问题（非承诺）**：本页的“透传/取消”规则**只对精确的 `ExplicitError` / `CancelParsing` 类**成立。它们的中文/英文子类、`KeyboardInterrupt`/`SystemExit`、普通异常、`Select`/`Peek` 吞所有失败且 `SelectError` 无候选错误链、`GenericConstructError.__cause__ is None` 等当前偏差，见 [known-issues.md](known-issues.md#exceptions)。这些是当前实现状态，不是长期承诺。

<a id="protocol"></a>
## 1. 基类协议

```python
ConstructError(message="", path=None)
```

- 所有公开异常类都直接继承 `ConstructError`（它们之间没有更深层继承；都 `isinstance(e, ConstructError)`）。`ConstructError` 继承自 Python `Exception`。
- 实例保存两个公开属性：`err.message`（原始详情，字符串）和 `err.path`（路径字符串或 `None`）。
- `str(err)`：

  ```text
  Error in path root.items[2].b
  expected 1 byte, got 0
  ```

  当 `path is None` 时只返回 `message`；当 `path` 非 `None` 时返回 `"Error in path {path}\n{message}"`。因此测试可同时断言 `err.path` 和 `str(err)`。
- 异常类可手工构造（例如 `raise ExplicitError("stop")`）；从内核传播出来的实例则包含定位路径。错误文案是诊断信息，可能改进且不是逐字稳定的契约；应捕获异常类并检查 `path`。
- `args` / `repr` 不是本文承诺的稳定接口：内核 fast path 产生的实例 `args` 可能只含 `message`，手工构造的实例是拼接 path 后的完整字符串；应使用 `err.message`、`err.path`、`str(err)`（低优先级一致性说明，见 [known-issues.md](known-issues.md#exceptions)）。
- 运行期错误通常不会破坏后续调用：一次 `parse` 失败后，用正确数据再解析成功；失败的 `build` 不影响其他实例；输入 `bytes` 不会被修改。测试见 [test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py)。

<a id="path-format"></a>
## 2. `path` 的形态

- 根是 `root`。
- 结构字段用点号：`root.inner.b`。
- 数组/重复/前缀数组元素用下标：`root.items[2]`；嵌套字段继续点号：`root.items[2].b`。
- 一些子构造器会在自己的段后加内部段，例如 `Prefixed` 的 `lengthfield`；是否出现取决于错误点。
- **编译期**错误可能没有 `path`（`None`，整个类/schema 级失败），也可能在字段级检查时带 `root.<field>`（如非法 `Padding` pattern 的 `PaddingError`）。不应假定所有编译期异常均 `path is None`，也不应以 `path` 是否存在推断异常类。
- `path` 指向“错误发生处/被定位的消费者字段”；不是完整的调用栈，也不是 Python traceback。

## 3. 异常层次与触发场景

<a id="hierarchy"></a>
下表包含 `ConstructError` 本身和 28 个直接子类（共 29 个异常类）。错误文案仅作说明，契约以触发条件为准。

| 异常类 | 主要触发场景 | 说明 / 常见边界 |
|---|---|---|
| `ConstructError` | 所有库错误的基类；部分表达式求值失败直接使用基类 | `Computed(n // 0)`、表达式的 i64 溢出等实测为 `ConstructError`（不是更具体的 `IntegerError`） |
| `StreamError` | 解析时字节不足、流读写定位失败；`Bitwise` 结束时消耗 bit 数非 8 的倍数 | 位域非字节对齐内核变体 `BitField` 映射到此类；`GreedyRange` 会吞掉子错误而不是让 `StreamError` 逃出 |
| `FormatFieldError` | 固定格式整数/浮点的 parse 或 build 失败（类型错、超出位宽、byte 不足时可能是 `StreamError`） | `Int8ub` 等 `FormatField*` 单例；个别条件分支实值节点收到 `None` 也报此类 |
| `FieldLengthError` | `Bytes(length)` 的实际长度与声明不符；`PaddedString` 等长度表达式求值为负 | `Bytes` 解析不足通常是 `StreamError`；build 长度不匹配是 `FieldLengthError`；build 传入非 bytes-like 可能是 `GenericConstructError` |
| `SizeofError` | 保留的 sizeof 失败异常；当前无公开用户 `sizeof` API | 已导出并接入部分内核错误分类，但没有面向普通用户的正触发路径；除手工构造外不应依赖其他用途 |
| `CompilationError` | schema/描述符编译失败：未知描述符、非法字段模式、继承/`__slots__`/`dataclasses.field` 误用、`InitVar`、带必需参数的 `__post_init__`、缺少 `@dataclass`（首次 parse/build）、超出 `usize` 的常量长度、表达式前向/WO 引用、不支持参数形态等 | 通常发生于类创建；字段级错误可带 `path`。`Switch` 的 callable、`RepeatUntil` 的 callable 等可能在描述符构造时就抛出 |
| `UnresolvedReferenceError` | 前向/未解析类型引用的专用错误（保留机制） | **公开语法没有触发路径**（类体不能声明前向引用，`compile_schema` 正常路径不产生它）；**内部可达路径**：仅持有 `CompiledSchema` 而其类已被 GC 回收时，`_parse_raw`/`_build_raw` 或嵌套 `StructRef` 抛出该错误（结构化，不是悬空访问）。延迟桩测试通过 monkeypatch 伪造。见 [known-issues.md](known-issues.md#interfaces) |
| `GenericConstructError` | 未归类的运行时错误；**用户回调普通异常/签名错误**（含当前无法识别的 `ExplicitError`/`CancelParsing` 子类与 BaseException）会被包装成此类；部分包装器/消费者错误（如 `RawCopy` 缺键、`Bytes` 收到非 bytes-like、部分表达式求值包装） | `path` 指向字段；原始异常只在 `message` 文本中，**`__cause__`/`__context__` 为 `None`**；不应将 `GenericConstructError` 视为“仅可能来自 Adapter” |
| `FieldValueMissingError` | build 需要实例值但字段缺失/为 `None`（普通 Instance 来源或表达式派生字段的缺值） | 错误时机是值使用点（build），不是实例化；`path` 指向缺值字段（含 BitStruct 位域路径）。`Const`/`Default`/`Rebuild`/条件分支/控制节点不一定报它 |
| `IntegerError` | `BitsInteger` / `BytesInteger` / `VarInt` / `ZigZag` 的非法类型、越界、负值/溢出、非法 bit 宽度/`swapped` 条件等 | 与固定格式的 `FormatFieldError` 区分；`BytesInteger(0)` parse/build 报此类 |
| `PaddingError` | bit 域 `Padding` pattern 非 0/1；`PaddedString` 编码后超长；`Aligned` 运行期 modulus < 2；空终止符/空 pad 等填充相关约束 | `Aligned` 常量 modulus < 2 在类编译时是 `CompilationError`；`Padding` pattern 校验在类创建时可为 `PaddingError` |
| `RangeError` | `Array` 元素数与 count 不符、负 count（表达式/常量）；`Prefixed*` 负/非法长度/计数等 | 常量负 count 在编译期可能是 `CompilationError`（例如 `Array(-1, ...)`）；运行期表达式负值走 `RangeError` |
| `RepeatError` | `RepeatUntil` build 遍历完列表仍无元素满足终止表达式 | 与 parse 的 EOF 错误（通常是 `StreamError`）不同 |
| `StopFieldError` | `StopIf` 为真时产生的内部早停哨兵 | 正常被外层 `Struct` / `GreedyRange` 捕获，不逃逸；`Array` 内可能作为错误向上传播，属误用。用户不应依赖抛出此哨兵来正常控制流程 |
| `IndexFieldError` | `Index()` 字段用在数组/重复迭代上下文之外（parse） | 当前实现报 `IndexFieldError`（不是返回 `None`）；实测 `path` 含字段名 |
| `StringError` | 字符串编解码失败（非法 UTF-8/ASCII 非 ASCII/非 `str` 输入等）；调用 `StringEncoded` 总是抛它 | 不支持的编码名通常是 `CompilationError`；个别内部路径也会复用它（实现细节） |
| `ExplicitError` | **精确类**由用户代码（如 `Adapter._decode/_encode`、`__post_init__`）主动抛出，表示“立即终止，不得吞掉” | 精确类被 `Select` / `Peek` 透传；`GreedyRange` 仍会吞掉；**用户子类按普通异常处理（字段根变 `GenericConstructError`，在 Select 中会被吞）**；BaseException 也会被包装/吞，见 [known-issues.md](known-issues.md#exceptions) |
| `SelectError` | `Select` 所有候选都失败（包括唯一候选抛普通异常或被吞的 BaseException）；空 `Select` 的 parse/build | 只保证 `SelectError` 类；消息通常只有 `no subconstruct matched`，**没有候选错误列表/原因链**。精确 `ExplicitError` 不参与“失败候选”；`CancelParsing`（精确类及其子类）都被当候选失败 |
| `ConstError` | `Const` parse 结果不等于期望值；build 传入非 `None` 且不等于期望值 | `None` build 由节点补常量，不报错 |
| `CheckError` | `Check` 表达式求值为 0/false（parse 或 build） | 非零通过；`Check` 不写字节 |
| `ChecksumError` | `Checksum` parse 摘要不匹配；流区间越界、取不到/取到非 bytes 源等 | build 总会重算并忽略实例里的校验字段值；哈希回调自身异常可能被包装为其他/通用错误 |
| `TerminatedError` | `Terminated` parse 时当前流仍有未消费字节 | 正好 EOF 通过；空结构 + `rfield(Terminated)` 可验证输入长度 |
| `CancelParsing` | **精确类**用于用户代码主动取消解析（典型来源 `Adapter._decode`/`__post_init__`） | **仅在精确类时**顶层 `parse` 捕获并返回 `None`；其子类会变成 `GenericConstructError` 或按普通失败处理。build 顶层不捕获精确类（会传播） |
| `MappingError` | `Enum` 未知 label（build）；`FlagsEnum` 未知 label；`Mapping` parse/build 无映射；部分 TypeError 转换 | `Enum` parse 未知整数是 `EnumInteger` fallback、不报错；与 `Mapping` 不同 |
| `ValidationError` | `OneOf` / `NoneOf` 校验失败；`Validator` 的 `_decode` 直接调用时 `_validate` 返回假 | 使用 Python 相等语义（bool/int 边界遵循 Python）；`CheckError` 是另一条表达式断言路径。**嵌入 `StructMixin` 字段的 `Validator`** 返回假时，回调边界会把它的 `ValidationError` 包装成 `GenericConstructError`（实测） |
| `UnionError` | `Union` build 无匹配命名视角/对象不是 dict；`parsefrom` 索引越界（运行时）；子解析问题可能先以自身错误出现 | `parsefrom` 为表达式是编译期 `CompilationError`，不是 `UnionError` |
| `RotationError` | `ProcessRotateLeft` 的 `group < 1` 或数据长度不是 group 的倍数 | parse/build 都校验；`amount` 不是错误源（按位数取模） |
| `NamedTupleError` | `NamedTuple` 运行时字段提取失败（字段数/结构不符合）或 Sequence 模式 build 不可迭代 | 非容器 inner 在类创建时即报 `CompilationError`，不是 `NamedTupleError` |
| `TimestampError` | `Timestamp` 宏参数类型/字符串值非法：`unit`/`epoch` 类型、非 `"msdos"` 字符串、`subcon is None` | 仅 Python 宏层使用，不在 Rust 错误枚举里；非 `None` 的非法 subcon 对象可能到类编译才以 `CompilationError` 暴露 |

补充说明：

- `FormatFieldError` / `IntegerError` / `StringError` 的划分与 Python construct 相近，但 `BytesInteger` 的任意长度失败走 `IntegerError`，固定 `Int*` 走 `FormatFieldError`。
- 有些包装器会吞掉内部错误并返回正常值（`GreedyRange`、`Peek`、`Select` 对非精确 Explicit 的候选失败）；未观察到异常不代表内部没有失败。错误捕获应以公开语义为准，而不是推测内部变体。
- `UnresolvedReferenceError`、`SizeofError` 已导出但当前没有普通用户正触发路径；测试 [test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py) 锁定它们的层次。`StopFieldError` 是内部哨兵。

<a id="special-control-flow"></a>
## 4. 特殊控制流：CancelParsing / ExplicitError / StopFieldError

**⚠️ 以下“取消/透传”语义只对精确类成立。** 用户子类不继承控制流语义；`KeyboardInterrupt`/`SystemExit` 等 BaseException 在嵌入回调中也会被包装或吞掉。完整矩阵见 [known-issues.md](known-issues.md#exceptions)。

### `CancelParsing`

表示“解析被用户主动取消”，不是程序错误。典型来源是 `Adapter._decode` 或 `__post_init__` 中 `raise CancelParsing("...")`。`Computed` 表达式中不能抛出该异常（表达式不是 Python 代码）。

| 位置 | 行为 |
|---|---|
| `StructMixin.parse` 顶层（精确类） | 捕获 `CancelParsing`，**返回 `None`**（不是实例，也没有异常）；`path`/消息不向调用方展开；子类不适用 |
| `Adapter.parse` 独立调用 | Adapter 自身不增加捕获层：若取消来自它自己的 `_decode`，直接传播；若来自内层 `StructMixin.parse`，是否已转成 `None` 由内层顶层捕获决定 |
| `StructMixin.build` / 顶层 build | **不捕获**；若回调在 build 阶段抛它，会以 `CancelParsing` 向上传播（实测） |
| 嵌入 Struct 的 `Peek` | 精确类及其子类都被当作普通失败吞掉，返回 `None`，不继续传播 |
| `Select` 候选 | 精确类及其子类都被当作候选失败，回退并尝试下一候选；全部失败则 `SelectError`（不是返回 `None`） |
| `GreedyRange` 内 | 精确类及其子类都被当作子构造器失败，回退并正常结束该数组 |
| `__post_init__` | 仅精确类由顶层 parse 捕获并返回 `None`（不会返回半构造实例）；子类会被包装为 `GenericConstructError` |

测试见 [test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py) 与 [test_struct_post_init_error_classification.py](../../tests/errors/test_struct_post_init_error_classification.py)。

### `ExplicitError`

精确的 `ExplicitError` 表示用户主动声明的“不按候选失败处理”的终止信号：

- 精确类：`Select` / `Peek` **透传**，不会退回/换候选/变成 `None`；`__post_init__` 中抛出时保留原类型和消息。
- `GreedyRange` 是例外：它按容器语义捕获普通子错误，实测也吞掉 `ExplicitError` 并正常终止（返回已收集元素），因此不应在 `GreedyRange` 中依赖它传递控制。
- **用户子类不继承此语义**：`class MyExplicit(ExplicitError)` 在字段根会变成 `GenericConstructError`，在 `Select`/`Peek` 中按普通失败处理。
- 普通 `ValueError`、`TypeError`、`KeyboardInterrupt`、`SystemExit` 或回调签名不匹配不会变成 `ExplicitError`：在 Struct 内会变成 `GenericConstructError`（带 `path`，原始内容仅在消息文本），在 `Select` 中会被吞。

### `Select` / `Peek` 的吞错边界与 `SelectError`

- 除精确 `ExplicitError` 外，`Select` 和 `Peek` 会把**所有**失败当作“不匹配/预读失败”：包括表达式/程序错误、普通 Python 异常、BaseException、精确或子类 `CancelParsing`。
- `Select` 全部失败只留下 `SelectError`，**没有候选索引/错误类型/原因列表**；`Peek` 普通失败返回 `None`，调用方无法区分“没有数据”和“程序错误”。
- 因此不应将 `Select` 用作错误诊断工具，也不应在其中放置必须传播的程序错误。需要诊断时，应在候选之外先行验证/缩小候选，或在 Adapter 中记录日志。

### `StopFieldError` 与 `StopIf`

`StopIf(cond)` 条件为真时产生 `StopFieldError` 内的 `StopField` 哨兵。`Struct` 会捕获它并正常返回已经构造的实例（后续字段不解析），`GreedyRange` 捕获并结束迭代；`Array` 不捕获。它是实现控制流的内部载体，不是供用户捕获并重试的错误类型。

<a id="wrapping"></a>
## 5. 用户回调和普通 Python 异常

在嵌入结构的用户代码（`Adapter._decode`、`_encode`、`__post_init__` 等）中：

- 抛精确的 `ExplicitError` → 类型/消息保真传播（但 `GreedyRange` 会吞掉，如上）。
- 抛精确的 `CancelParsing` → parse 顶层返回 `None`；build 顶层传播。
- 上述两条只适用于**精确类**；它们的子类按下面普通异常处理。
- 抛其他异常（普通 `ValueError`、`TypeError`、回调签名不匹配、`KeyboardInterrupt`、`SystemExit`）→ 包装为 `GenericConstructError`，消息包含回调名与原始异常，`path` 指向字段/结构（例如 `root.x`）。原始异常只在消息文本中，**`__cause__`/`__context__` 为 `None`**。
- 直接独立调用 `Adapter.parse` / `Adapter.build`（不经过 Struct）时，普通 Python 异常按普通 Python 语义直接传播，不会被内核包装；因为这条路径主要在 Python 层执行。该独立入口只适用于 `subcon` 自身有 `.parse/.build` 的情况，见 [macros.md](macros.md#adapter)。

`__post_init__` 的普通异常包装为 `GenericConstructError`；错误 `path` 是结构实例（嵌套结构）的路径；对根结构实例为 `root`。

<a id="manual-use"></a>
## 6. 手工构造与捕获示例

```python
from neoconstruct import ConstructError, ExplicitError, StreamError

try:
    raise StreamError("boom", path="root.payload")
except StreamError as exc:
    assert exc.path == "root.payload"
    assert exc.message == "boom"
    assert str(exc) == "Error in path root.payload\nboom"

try:
    raise ExplicitError("stop now")
except ConstructError as exc:          # 捕获基类
    assert exc.path is None
    assert str(exc) == "stop now"
```

调用方应优先捕获具体类（`StreamError`、`ValidationError`、`ChecksumError` 等），需要兜底时捕获 `ConstructError`。`except Exception` 也会捕获这些异常，但会一起吞掉 `CancelParsing` 等控制信号。

<a id="stringencoded"></a>
## 7. `StringEncoded`（兼容函数，不是异常类）

```python
StringEncoded(subcon=None, encoding=None)  # 总是 raises StringError
```

Python construct 中 `StringEncoded` 是内部 Adapter；neoconstruct 已把编码逻辑放进 `CString` / `GreedyString` / `PaddedString` / `PascalString`，因此保留该名称仅用于迁移期报错。任何参数组合都立即抛 `StringError`，消息引导使用具体字符串构造器或继承 `Adapter`。该函数不存在调用成功的路径。

<a id="acceptance"></a>
## 8. 验收与测试证据

| 契约 | 测试 |
|---|---|
| 异常类型、`message`/`path`/`str()`、继承 | [test_errors.py](../../tests/errors/test_errors.py)、[test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py) |
| 嵌套/数组 `path`、字段级定位 | [test_error_path_quality.py](../../tests/errors/test_error_path_quality.py) |
| 回调普通异常包装、callable 拒绝、Explicit/Cancel | [test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py) |
| `__post_init__` 错误分类 | [test_struct_post_init_error_classification.py](../../tests/errors/test_struct_post_init_error_classification.py) |
| 字符串/时间戳/旋转、整数/填充/范围、映射/联合、校验/选择 | [test_string_timestamp_rotation_errors.py](../../tests/errors/test_string_timestamp_rotation_errors.py)、[test_integer_padding_range_errors.py](../../tests/errors/test_integer_padding_range_errors.py)、[test_mapping_union_errors.py](../../tests/errors/test_mapping_union_errors.py)、[test_check_terminated_selection_errors.py](../../tests/errors/test_check_terminated_selection_errors.py) |
| 错误后恢复不变量 | [test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py) |
