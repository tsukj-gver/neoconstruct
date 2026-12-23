# 结构、字段与声明

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页是 `StructMixin`、`BitStructMixin`、`field`、`rfield`、`wfield`、`Tell`、`Computed` 的契约，也是所有构造器的宿主规则：字段声明方式、`@dataclass` 生成的签名、默认值推导、`parse()` / `build()` 的执行时机与行为，以及编译期拒绝的定义。声明协议校验、常量参数与生命周期的当前状态见 [known-issues.md](known-issues.md#vm-and-declarations)。

<a id="entry-points"></a>
## 1. 调用入口：结构类与 Adapter

```python
@dataclass
class Packet(StructMixin):
    n: int = field(Int8ub)
    payload: bytes = field(Bytes(n))

pkt = Packet.parse(b"\x02ab")   # 类方法；输入为 bytes-like，归一化为精确 bytes
raw = pkt.build()               # 实例方法；返回 bytes
```

| 入口 | 签名 | 返回 | 约束 |
|---|---|---|---|
| `StructMixin.parse` | `Class.parse(data)` | 本类实例 | `data` 接受 bytes-like（`bytes`/`bytearray`/`memoryview`/定义 `__bytes__`/`__buffer__` 的对象），在入口归一化为精确 `bytes`；`str`/`None`/非 bytes-like → `TypeError`；解析失败抛 `ConstructError` 子类 |
| `StructMixin.build` | `instance.build()` | `bytes` | 只读取实例字段；失败抛 `ConstructError` 子类；不调用 `__post_init__` |

`parse` / `build` 不接受 context、stream 或额外 keyword。`StructMixin.parse(data, **kw)` 不是支持的签名。

**描述符不是独立解析器。** `Bytes(1)`、`Array(3, Byte)`、`Union(None, ...)` 等对象只有属性与表示，没有 `.parse()` / `.build()`；直接调用会得到 `AttributeError`。唯一的例外是用户面 [`Adapter`](macros.md#adapter)：它定义了 `.parse()` / `.build()`，且只有其 `subcon` 也支持这两个方法时才可用（见 [macros.md](macros.md#adapter)）。

解析成功不要求消费全部输入；多余字节会被忽略。若需在结构末尾断言 EOF，使用 `rfield(Terminated)`。空结构可 `parse` 任意 `bytes` 并忽略其内容，`build()` 返回 `b""`。

没有公共的 `sizeof`、`parse_stream`、`open` 或 `Container` API。`SizeofError` 等属于预留异常面，见 [errors.md](errors.md)。内部 `sizeof` 在含嵌套 `StructMixin` 时无法求静态大小（影响预分配，不影响 parse/build 正确性），见 [known-issues.md](known-issues.md#vm-and-declarations)。

<a id="declaration"></a>
## 2. 声明与编译生命周期

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, wfield, Int8ub, Bytes

@dataclass
class Msg(StructMixin):
    kind: int = field(Int8ub)
    body: bytes = field(Bytes(2))
    checksum: int = rfield(Int8ub)       # 不在 __init__ 中
    reserved: int = wfield(Int8ub, default=0)
```

强制规则：

1. **必须使用 `@dataclass`**；字段必须是带类型注解的类体赋值，值为本库的 `field()` / `rfield()` / `wfield()` 返回值。仅写注解、仅写赋值或写普通类属性均不构成二进制字段。缺少 `@dataclass` 时类定义仍成功，但首次 `parse`/`build` 以带原因的 `CompilationError` 拒绝，且类没有生成的 `__init__`/`repr`/`eq`；作为嵌套字段时在外层编译期拒绝。
2. 字段顺序是 Python 类体注解的声明顺序；`StructMixin` 只收集**本类自身**类体中的声明，不收集基类字段（继承业务结构类会被拒绝，见下文）。
3. 字段类型注解只供 Python 类型检查/`dataclass` 使用，**不会**在运行时按注解做验证或转换，也不会在类定义期被检查（`InitVar` 除外）。例如 `payload: bytes` 配 `Bytes(n)` 才决定字节格式；`x: str = field(Int8ub)` 不会因注解被拒，`parse` 仍返回 `int`。建议写法见下文[字段注解写什么](#annotations)；接受范围见 [input-types.md](input-types.md)。
4. schema 在 `StructMixin.__init_subclass__` 中编译，发生在 `@dataclass` 装饰器执行之前；编译失败会让类定义本身失败（`CompilationError` 等）。
5. 每个类只编译一次。`_construct_compiled` 是内部的 `CompiledSchema` 对象，不应由用户访问或修改。公开的 `CompiledSchema` 类型不能被直接实例化（`TypeError: No constructor defined`）。

<a id="annotations"></a>
### 字段注解写什么

注解只服务于静态类型检查与 `@dataclass` 的字段识别；运行期接受范围完全由构造器与值契约决定（[input-types.md](input-types.md)）。建议按下表写，使注解与 `parse` 输出/`build` 输入的实际类型一致：

| 字段的子构造器 | 建议注解 | 说明 |
|---|---|---|
| `Int*`/`BitsInteger`/`VarInt`/`ZigZag`/`Byte`/`BytesInteger` | `int` | `bool` 值可 build（→0/1），但 parse 输出是 `int` |
| `Float*` | `float` | 精确 `int` 可 build，parse 输出 `float` |
| `Bytes`/`GreedyBytes`/`NullStripped`/`NullTerminated` | `bytes` | bytes-like 可 build，parse 输出精确 `bytes` |
| `RawCopy(subcon)` | `dict` | build 必须是含 `data` 或 `value` 的 `dict`（bytes-like 直接传入 → `GenericConstructError`）；parse 输出 `dict`（`data`/`value`/`offset1`/`offset2`/`length`） |
| 字符串族 `CString`/`PaddedString`/`PascalString`/`GreedyString` | `str` | — |
| `Array`/`GreedyRange`/`Sequence`/`PrefixedArray` | `list` | 可迭代可 build，parse 输出 `list` |
| `FlagsEnum` | `dict` | parse 输出 `dict[str, bool]` |
| `Enum` | `str \| int` 或 `Any` | parse 命中 label 返回 `str` 子类、未命中返回 `int` 子类，**不是 Enum 成员**；写 Enum 类名在类型上不正确 |
| `Mapping`/`Switch`/`Select`/`Union`/`If`/`IfThenElse`/`Peek`/`NamedTuple`/`Hex`/`HexDump` | `Any`（或 `object`） | 输出类型随分支/映射变化，没有单一 Python 类型 |
| `Const`/`Default`/`Rebuild`/`Computed`/`Tell` | 与其输出值类型一致（通常 `int`） | 值由节点计算或补值；`Const`/`Default` 的非 `None` 实例值会参与比较/编码 |
| `Padding`/`Pass`/`Terminated`/`Probe`/`Check`/`StopIf`/`Index`/`Element` | `None` 或 `Any` | parse 输出 `None` |
| `Adapter` 子类 | 回调的领域类型（如 `HexAdapter(Int8ub)` → `str`） | 值由 `_encode`/`_decode` 解释，注解完全由用户定义 |
| 嵌套 `StructMixin` 子类 | 该类名 | — |
| `AlignedStruct`/`Timestamp` 宏生成字段 | `Any` | 宏固定写入 `Any` |

三条常见误区：

1. **注解不是契约**：`x: str = field(Int8ub)` 在类定义、`parse`、`build` 三处都不会因注解报错；`parse` 返回 `int`，静态检查器可能标红但运行期不拦。
2. **`default=None` 不等于可选**：`x: int | None = field(Int8ub, default=None)` 可编译，但 `None` 不是整数字段的合法值，`build` 时报 `FieldValueMissingError`。需要“可省且自动补值”用 `Default(Int8ub, 0)`/`Const`/`Rebuild`，或让 `Select`/`If` 的另一分支为 `Pass`。
3. **`Enum` 字段的 parse 输出不是 Enum 成员**：`e: Kind = field(Enum(Int8ub, Kind))` 的注解在类型上是错的；`parse` 得到 `'a'`（`str` 子类）或 `1`（`int` 子类），`isinstance(v, Kind)` 为假。

需要运行期精确类型检查时，在无参 `__post_init__`（parse 后调用）或 `Adapter._encode` 中自行断言；库不提供按注解的运行期校验，也没有为此的警告机制。

### 普通（非二进制）dataclass 字段

可将普通 `dataclasses.field(default=...)` 或带默认值的普通注解字段与二进制字段混用。普通字段**不写字节、不消费字节**，但：

- `parse` 不是通过生成的 `__init__` 构造实例，而是创建实例并直接填充二进制字段；普通字段有默认值时可从类属性读到默认值，**没有默认值的普通字段在解析结果上可能不存在**，访问即 `AttributeError`。
- `__post_init__` 在解析填充完成后无参调用，可用于计算普通派生字段（见第 6 节）。**不支持 `InitVar` 或带必需参数的 `__post_init__`**：parse 不通过生成的 `__init__` 传值；这两者在类定义期以带原因的 `CompilationError` 拒绝（带默认值参数、`*args`/`**kwargs` 的 `__post_init__` 可用）。
- 如果整个类只使用 `dataclasses.field` 且没有任何本库字段，类创建被误用防护拒绝；将协议描述符放入 `dataclasses.field(default=...)` 也会被拒绝（`CompilationError`）。
- 类不能显式声明 `__slots__` 或使用 `@dataclass(slots=True)`：当前实现需要实例的 `__dict__`，类创建时报 `CompilationError`。

### 继承与组合

- 允许：`@dataclass class C(StructMixin)`、`@dataclass class C(BitStructMixin)`，以及搭配不属于 `StructMixin` 的普通 mixin。
- **不支持**：继承一个已经定义过的业务结构类（无论直接还是多级、是否空类）。类创建时报 `CompilationError`；字节排布的位置语义不能通过继承表达。应将基类作为字段嵌套（组合）。
- 嵌套结构作为字段值：`inner: Inner = field(Inner)`；`Inner` 必须是已经完成定义（已编译）的 `StructMixin` 子类。不支持在同一个类体中引用尚未定义的类名；字符串/未解析名字也不是受支持的公开写法。
- 互相递归的类结构当前没有公开语法的验收；延迟编译桩的存在不意味着“两个结构互相嵌套”的声明方式可被依赖。

<a id="modes"></a>
## 3. 三种字段模式

| 声明 | 是否进入 `__init__` | `parse` 后是否写入实例 | `build` 的取值 | 表达式能否引用 |
|---|---|---|---|---|
| `field(subcon, *, default=…)` | 默认进入；有 `default` 或被推导为可省 → keyword-only（`kw_only=True`） | 写入 | 按字段节点来源解析（见第 5 节）；普通值字段从实例取，`Const` / `Default` / `Rebuild` 等由节点补值或重算 | 能；须位于消费者字段之前，且读取的是已写入 context 的值 |
| `rfield(subcon, *, context=None)` | **不进入**（`init=False`，类属性初值 `None`） | 写入 | **并非“总是忽略”**：若节点是 Instance 来源且实例无值，会报 `FieldValueMissingError`；`Tell` / `Computed` / `Rebuild` / `Checksum` 等由节点计算。`rfield(Int8ub)` 仅使用实例上已解析的值。 | 能（通常用于 `Tell` / `Computed` / `Rebuild` / `Checksum` 或已解析的 RO 值） |
| `wfield(subcon, *, default=…)` | 默认进入；规则同 `field` | **不写入实例**（也不写入表达式 context）；只是消费字节 | 按节点规则；`Padding` 忽略实例值写 pattern，`Int8ub` 则需要实参或已生成的默认值 | **不能**；引用 WO 字段会在类创建时报 `CompilationError` |

补充规则：

- `rfield()` 不接受 `default=`，传入时触发普通 Python `TypeError`。手工构造实例时不能为 `rfield(Int8ub)` 字段传值；若 `build` 时实例上没有该值则报 `FieldValueMissingError`；`parse` 返回的实例持有该值，可直接 `build`。
- `wfield()` 的“不写入”指解析器不把值保存到实例 `__dict__`。如果它有 dataclass 默认值，读取属性仍可能看到类默认值；这**不代表**该值已被解析。
- `field(..., context=...)` / `rfield(..., context=...)` / `wfield(..., context=...)` 的 `context` 是保留参数：任何非 `None` 值都会在类创建时抛 `CompilationError`。跨层引用当前只能通过同一层的前序字段引用或 `Computed` 预计算实现。

<a id="dataclass"></a>
## 4. dataclass 签名、默认值与 `kw_only`

`__init_subclass__` 在 `@dataclass` 之前把字段声明替换为 `dataclasses.field(...)` 配置。由此得到的生成签名规则：

| 字段情况 | 生成的参数 | 说明 |
|---|---|---|
| 用户显式写 `field(..., default=v)` / `wfield(..., default=v)` | keyword-only，默认 `v` | 显式默认值优先于框架推导；`v` 可为 `None` 或任意对象，`@dataclass` 的通常限制仍适用 |
| 推导为“值”字段（见第 5 节） | keyword-only，默认推导值 | 例如 `field(Const(5, Int8ub))` → `msg = Msg()` 后 `msg.c == 5` |
| 推导为“可省”字段 | keyword-only，默认 `None` | 例如 `field(Padding(2))`、`field(Peek(Int8ub))`；**不等于 build 总能成功** |
| 普通必需字段 | positional-or-keyword，无默认值 | `Msg()` 触发 `TypeError`；实例化时必须提供值 |
| `rfield(...)` | 不出现 | 优先级最高：即使子构造器本身是“值提供型”，也不进入 `__init__` |

非直觉规则：

- **显式 `default` / 推导出的 `None` 只影响构造函数与实例初值，不保证 `build` 能无参成功。** 例如 `field(Bytes(n))` 和 `field(Default(Byte, x + 1))` 在实例化时可省（默认 `None`），但 `build` 时若仍需要具体字节串/值，可能报 `FieldValueMissingError` 或由分支节点报错。
- 常量长度/计数是静态参数：`field(Bytes(2))`、`field(Array(2, X))`、`field(BitsInteger(8))` 与 `field(GreedyBytes)` 一样是必需 positional，不自动生成零字节。字段引用形式 `field(Bytes(n))` 则登记表达式程序，为 keyword-only、默认 `None`；仅有该字段的类 `P().build()` 不会自动补值，缺少 `payload` 时报 `FieldValueMissingError`。
- spec 声明的表达式型参数上的常量保留站点：`field(Default(Byte, 1))` 默认值为 `1`，`field(If(1, Byte))` 默认 `None`（均为 keyword-only）；`rfield(Checksum(..., start=0, end=2))` 仍为 `None`。
- 普通 `rfield` 的 `init=False` 同样适用于解析结果：解析后可读，手工实例化时不能传值。
- `dataclass(frozen=True)` 受支持：解析器直接写实例 `__dict__`，绕过 frozen 的 `__setattr__`；`build` 只读实例。测试见 [test_edge_cases.py](../../tests/integration/test_edge_cases.py)。
- 有多个字段时，带默认值的字段自动是 keyword-only，因此不会因“默认值之后不能跟必填 positional 参数”的规则导致签名无效。

<a id="value-resolution"></a>
## 5. 构建时取值（默认值/值提供节点）

`build()` 按**字段子树的根节点**决定取值来源。下表是规范行为；`None` 的具体含义取决于根节点，而不仅是 dataclass 的默认值。

| 根节点（或子类根） | 实例值为 `None` / 未设时 | 实例化默认值（未写显式 `default`） |
|---|---|---|
| `Const` | 用构造器常量；显式非 `None` 且不等于常量 → `ConstError` | 不可变标量（int/bytes/str/float/bool）→ 该常量；可变对象 → `None` |
| `Default` | 求值 `value` 表达式；显式非 `None` 优先 | 表达式是一个常量 → 该常量；否则 `None` |
| `Rebuild` | 忽略传入值，重算 `func` 表达式 | 常量表达式 → 常量；否则 `None` |
| `Computed` | 不写字节、不校验；parse 时计算 | 常量表达式 → 常量；否则 `None` |
| `Tell` | build 不写字节；parse 返回当前位置 | `None`（`rfield(Tell())` 则不进 `__init__`） |
| `Padding` / `Pass`（`Void`） | `Padding` 忽略实例值写 pattern；`Pass` 不写字节 | `None` |
| `StopIf` / `Check` / `Terminated` / `Element` / `Peek` / `Seek` / `Checksum` / `Probe`（`Control`） | 节点自行处理；实例值不决定编码，`Peek`/`Seek`/`Checksum` 等按各自语义执行或重算 | `None` |
| `If` / `IfThenElse` / `Switch` / `Select`（`Conditional`） | **原样传给被选分支，包括 `None`**：`Pass` 不写字节；`Padding` 写 pattern；`Byte` 收到 `None` 则报 `FormatFieldError` | `None`；分支自治 |
| `Index` | 取循环当前下标 | `None`（通常写 `rfield(Index())`） |
| 其他根节点（如 `Bytes`、`Sequence`、`Union`、`Array`、字符串、枚举、`Prefixed`、`NamedTuple`、`Hex` 等） | 普通 Instance 来源：实例值必须存在且非 `None`，否则 `FieldValueMissingError`；具体节点仍可能报自己的类型错误 | 若该字段子树登记了任何表达式程序（字段引用或 spec 表达式型参数，如 `Bytes(n)`、`Default(Byte, 1)`）→ 常量折叠值或 `None`；常量长度/计数（`Bytes(2)`）为静态参数 → 必需 positional |

“子树登记了表达式程序”是编译期事实，不等于“非恒定表达式”：`Default(Byte, 1)` 的常量 `1` 也登记站点（折叠为默认值 `1`）。`Bytes(n)`、`PaddedString(n, "utf8")`、内含 `Bytes(n)` 的 `Sequence`/`Union`/`Prefixed` 表现为可省 `None`；缺值时错误推迟到 build 的值使用点（通常 `FieldValueMissingError`）。`Bytes(2)`、`PaddedString(4, "utf8")` 等常量长度/计数不登记程序，字段保持必需。测试 [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py) 固化了各组合的行为。

补充规则：

- `Const` 的显式实例值若等于常量可用；若不等于常量，不静默覆盖，报 `ConstError`。显式 `None` 视作缺省、由节点补常量。
- `Default` 的显式 `None` 也会重新求值默认表达式；显式非 `None` 才覆盖默认。
- `Rebuild` 无论实例值如何均重算；`field()`（RW）与 `rfield()`（RO）均如此，区别仅在于 RW 可传值且 parse 会存值。
- 显式 `field(..., default=...)` 永远优先决定 dataclass 初值；但节点在 build 时仍可拒绝/忽略该值（`Rebuild` 重算、`Const` 校验、`Padding` 写 pattern）。

<a id="parse-build"></a>
## 6. parse / build 的完整行为

### `parse(data)`

1. 把 bytes-like 输入归一化为精确 `bytes`（精确 `bytes` 不复制、不修改输入），建立内存流。
2. 按字段顺序执行；每个字段的路径段压入错误路径。
3. `RW` / `RO` 字段写入实例；`WO` 字段丢弃结果；普通 dataclass 字段不走二进制。
4. 若类定义了 `__post_init__`，**在全部字段填充后**调用一次无参 `__post_init__()`。
5. 返回本类实例。多余输入字节不报错；没有返回流对象。
6. 解析失败或取消后不留下可观察的全局状态：随后对同类正确数据 `parse` 仍成功；输入 `bytes` 不变。测试见 [test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py)。

解析通过 `create_class` + 实例 `__dict__` 填充，不调用 `@dataclass` 生成的 `__init__`。因此 `parse` 不会执行放置在 `__init__` 中的验证/归一化逻辑；此类逻辑应放在无参 `__post_init__` 中。`InitVar` / 带必需参数的 `__post_init__` 在类定义期被拒绝。

### `build()`

1. 读取实例字段并按第 5 节解析当前有效值。
2. 按字段顺序写字节；需要时由前面的有效值更新表达式 context（`Const` 补值、`Default` 有效值、`Rebuild` 计算值都可供后续表达式读取）。
3. 返回 `bytes`；不写回实例（节点不修改实例，build 也不调用 `__post_init__`）。
4. 错误立即向上传播；失败的 build 不影响其他实例或后续 build。

`parse` 的 `path` 示例：嵌套字段 `root.inner.b`，数组元素 `root.items[2].b`；`path` 的完整约定见 [errors.md](errors.md#path-format)。

<a id="post-init"></a>
## 7. `__post_init__`

- 当前只在 **parse** 后由内核调用（**无参**）；正常 `__init__` 也会按 dataclass 规则调用它。带 `InitVar` 或必需参数的 `__post_init__`（含 `staticmethod`/`classmethod`）在类定义期以带原因的 `CompilationError` 拒绝；带默认值参数或 `*args`/`**kwargs` 的形式可用。当前没有 `InitVar` 传参的公开路径。
- 此时字段已全部写入实例（RW/RO 值，不含 WO）。可读取这些字段计算普通派生字段。
- `CancelParsing` / `ExplicitError`（含用户子类）遵循控制流语义：`CancelParsing` 在顶层 `parse` 返回 `None`（不是实例）；`ExplicitError` 类型和消息保留并向上传播。`KeyboardInterrupt`/`SystemExit` 等非 `Exception` 的 `BaseException` 原样传播；普通异常包成带 `__cause__`/`call_site="post_init"` 的 `GenericConstructError`。见 [errors.md](errors.md#special-control-flow)。
- `__post_init__` 抛普通异常（如 `ValueError`）：包装成 `GenericConstructError`（`__cause__` 为原异常，`call_site="post_init"`），消息包含 `__post_init__ raised: ...`，`path` 指向当前结构实例（根结构为 `root`）。
- `build()` 不重新调用该方法；直接修改实例后再 `build` 不会自动重新校验派生字段。

测试：[test_edge_cases.py](../../tests/integration/test_edge_cases.py)、[test_struct_post_init_error_classification.py](../../tests/errors/test_struct_post_init_error_classification.py)。

<a id="nested"></a>
## 8. 嵌套结构与表达式边界

- `field(Inner)` 解析时递归构造 `Inner` 实例；`build` 读取实例的 `inner` 属性（或者是嵌套结构自身的 `build` 路径）。
- 错误路径跨嵌套累积（`root.inner.b`）。
- 每个 `StructMixin` 子类的表达式只能引用**自身类体**中位于消费者之前的字段。嵌套 `Inner` 不能直接读取 `Outer` 的字段名；`Outer` 也不能直接读取 `Inner` 的字段名。
- 大部分包装器/容器（如 `Sequence`、`Union` 分支、`FocusedSeq`、`Prefixed`）内部出现的表达式消费者可以读取宿主结构的前序字段，这是同一字段子树内的表达式继承，不等于“跨嵌套结构引用”。`Union` 的 `parsefrom` 是例外；另外 `Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 的 inner 当前会丢失表达式程序，见 [expressions.md](expressions.md#limits) 与 [known-issues.md](known-issues.md#expr-forwarding)。
- 若需要跨层派生值，应先在当前层用 `Computed(...)` / 普通 Python 属性或 `__post_init__` 计算，再将结果作为独立字段传递；`context=` 注入未实现。

<a id="compile-errors"></a>
## 9. 声明期错误（fail fast）

以下情况在类定义时抛 `CompilationError`（部分字段级校验的异常类和 `path` 以具体构造器为准；无 `path` 时表示整个 schema/schema 级错误）：

- 未知描述符类型、缺失字段描述符、非法字段模式（实现层面的 `modes`）。
- `InitVar` 伪字段；带必需参数的 `__post_init__`；业务结构类继承；`__slots__` / `slots=True`；整个类仅使用 `dataclasses.field`，或将描述符放入 `dataclasses.field(default=...)`。
- 非 `None` 的 `context=` 参数。
- 表达式引用后序字段、自身或 WO 字段；不支持的表达式节点/常量类型；`/` 本身在 Python 层即报 `TypeError`，不属于编译期错误。
- `Union(parsefrom=表达式)`；`BitsInteger` / `Padding` 的表达式 `length`；`Pointer(stream=非 None)` 等具体构造器的保留/不支持形态；完整清单见 [compatibility.md](compatibility.md)。
- lambda/callable 用于只接受字段表达式的参数（如 `If`、`IfThenElse`、`Switch`、`RepeatUntil`、`Rebuild`、`Default`、`Check`、`Computed`）时，按各构造器在构造期或类编译期报错。

缺少 `@dataclass` 不在类定义期拒绝，而是在首次 `parse`/`build` 以带原因的 `CompilationError` 拒绝（嵌套字段在外层编译期拒绝）。字段级校验可能在 `path` 中带 `root.<field>`（例如位域 `Padding(4, pattern=2)` 的 `PaddingError`）；不应假定所有编译期错误均 `path is None`。

<a id="acceptance"></a>
## 10. 验收与测试对应

| 契约 | 测试证据 |
|---|---|
| 声明、dataclass 签名、默认值/kw-only | [test_field_types_integration.py](../../tests/integration/test_field_types_integration.py)、[test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_field_value_regressions.py](../../tests/integration/test_field_value_regressions.py) |
| dataclass 集成、frozen、`__post_init__`、空结构、嵌套 | [test_edge_cases.py](../../tests/integration/test_edge_cases.py)、[test_struct_post_init_error_classification.py](../../tests/errors/test_struct_post_init_error_classification.py) |
| 继承/`dataclasses.field` 误用拒绝 | [test_compile_rejections.py](../../tests/unit/test_compile_rejections.py) |
| 缺少 `@dataclass`、`InitVar`、带必需参数 `__post_init__`、`slots=True` 的拒绝 | [test_declaration_protocol.py](../../tests/unit/test_declaration_protocol.py) |
| 常量长度/计数必填、字段引用 Optional、spec 表达式型参数保留站点 | [test_constant_int_params.py](../../tests/integration/test_constant_int_params.py) |
| Context 只读快照/候选事务回滚/编译期按名解析 | [test_context_view.py](../../tests/unit/test_context_view.py)、[test_context_transactions.py](../../tests/unit/test_context_transactions.py)、[test_context_by_name_resolution.py](../../tests/unit/test_context_by_name_resolution.py) |
| 预定义值节点、默认值优先级、有效值进入 context | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py) |
| 表达式只有前序字段、不能引用 WO | [test_compile_errors.py](../../tests/unit/test_compile_errors.py)、[test_bytes_expr.py](../../tests/unit/test_bytes_expr.py) |
| `parse`/`build` 错误路径、恢复不变量 | [test_error_path_quality.py](../../tests/errors/test_error_path_quality.py)、[test_error_recovery_invariants.py](../../tests/errors/test_error_recovery_invariants.py) |
