# 字段引用与表达式

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本文的“表达式”指**由字段引用构造的整数运算树**，不是 Python `lambda`、`eval` 或可调用函数。它用于 `Bytes(n)`、`Array(n, ...)`、`Computed(a + b)`、`If(x > 0, ...)`、`Switch(k, ...)` 等参数。实现将其编译为有符号 64 位整数栈机指令，在解析/构建过程中求值。**当前已确认的表达式透传、32 槽上限等偏差见 [known-issues.md](known-issues.md)；Context 为单一权威的只读快照，候选失败事务回滚。**

<a id="model"></a>
## 1. 表达式的构成

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, Int8ub, Bytes, Computed

@dataclass
class Packet(StructMixin):
    n: int = field(Int8ub)
    data: bytes = field(Bytes(n + 1))       # n 是字段引用；+1 是表达式
    next: int = rfield(Computed(n * 2))     # 求值后存入 next，不写字节
```

`field()` / `rfield()` / `wfield()` 的返回值同时是字段引用。对其执行运算得到表达式对象；表达式对象可继续参与运算。可用运算见下表。**没有公开的 `FieldRef` / `ExprRef` 类可供导入**；普通 Python 函数、lambda、字符串字段名或任意属性不能作为表达式。

表达式只能由以下叶子构成：

- 当前结构类中某个 `field()` / `rfield()` 返回的字段引用（引用 `wfield()` 字段会在编译期被拒绝）；
- 整数常量（`int`，但 **bool 不属于**整数表达式常量）。

`float`、`str`、`bytes`、`None`、容器、任意可调用对象均不是合法叶子，编译期报 `CompilationError`（部分在构造 Python 表达式时直接报 `TypeError`）。

<a id="operators"></a>
## 2. 支持的运算符

记 `x`/`y` 为字段引用或表达式，`c` 为整数常量。

| 类别 | 写法 | 结果 | 说明 |
|---|---|---|---|
| 算术 | `x + y`, `x - y`, `x * y`, `x // y`, `x % y` | 整数表达式 | 有符号 i64 运算；整除/取余按 Python 的向下取整语义（如 `-7 // 2 == -4`，`-7 % 2 == 1`） |
| 反向算术 | `c + x`, `c - x`, `c * x`, `c // x`, `c % x` | 整数表达式 | 支持 `x` 在右侧的写法 |
| 位运算 | `x & y`, `x \| y`, `x ^ y`, `x << y`, `x >> y` | 整数表达式 | 移位量按运行时整数求值；不提供这些运算的反射形式（`1 & x` 等会 `TypeError`） |
| 一元 | `-x`、`~x`、`+x` | 整数表达式 | `+x` 是恒等（返回原字段引用/表达式），`~x` 是位取反，`-x` 是取负 |
| 比较 | `x == y`, `x != y`, `x < y`, `x <= y`, `x > y`, `x >= y` | 整数表达式 | 运行时返回 `0` 或 `1`；结果可以继续参与算术（如 `(x > 3) + 10`）。反向写法 `c < x` 等由 Python 反转为相应比较，结果相同 |

**不支持、且不能以“看似可运行”为依据的写法**：

- `/`（真除法）、`**`（幂）未重载，构造表达式时直接报 `TypeError`。`//` 为整除。
- Python 的 `and`、`or`、`not` 不能重载为表达式树；作用于字段引用时按对象的 Python 真值求值，可能静默得到错误的表达式。`bool(x)` 对字段引用/表达式为真；`if x == 1:` 中的比较结果是表达式对象而非 bool。**不应在类体控制流、`any`/`all` 或普通 Python 布尔运算中使用字段表达式。**
- `1 & x`、`1 | x`、`1 ^ x`、`1 << x`、`1 >> x` 等反射位运算未实现（`TypeError`）。
- `in`、`is`、索引、属性访问、函数/方法调用均不是表达式语言的一部分。
- 表达式不可哈希：字段引用实现了比较运算重载，因此 `hash(x)` 会 `TypeError`，不能放入 `set` 或作为 `dict` 键。

Python 的 `int` 为任意精度，但表达式 VM 为 **i64**：常量或中间结果超出有符号 64 位范围、移位量达到 64、除零/取模零等均不会静默回绕，而是抛出错误（见第 6 节）。常量应位于该范围内。

<a id="consumer-list"></a>
## 3. 接受表达式的参数

表达式消费者可出现在字段的子树中，包括被 `Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、`Switch` 分支等包装后：

| 构造器参数 | 支持 |
|---|---|
| `Bytes(length)`、`PaddedString(length, ...)` | 整数或表达式；`length` 是字节数 |
| `Array(count, ...)` | 整数或表达式；`count` 是元素数 |
| `If` / `IfThenElse` 的 `condfunc` | 布尔常量（仅作为整个条件参数）或整数表达式 |
| `Switch(keyfunc, ...)` | int/bool 常量或整数表达式；不支持 callable |
| `Computed(expr)`、`Check(func)`、`Rebuild(subcon, func)` | 整数/表达式；不接收 callable |
| `Default(subcon, value)` | 整数常量或整数表达式；不是任意 Python 默认值 |
| `StopIf(condfunc)` | bool 常量或整数表达式 |
| `RepeatUntil(terminator, ...)` | 引用 Element 的整数表达式；不能是 callable 或常量 |
| `Seek(at, ...)`、`Pointer(offset, ...)` | 整数或表达式 |
| `Aligned(modulus, ...)` | 整数或表达式（常量必须 >= 2） |
| `Checksum(..., start=..., end=...)` | 仅 StreamRange 模式；start/end 都提供，可为整数或表达式。`bytesfunc` 是字段名字符串，不是表达式 |
| `ProcessXor(padfunc, ...)`、`ProcessRotateLeft(amount, group, ...)` | 可由表达式提供整数参数；不接受 callable |
| `BitsInteger(length, ...)`、`Padding(length, ...)` | **只接受常量**；表达式在类编译时被拒绝 |
| `Union(parsefrom, ...)` | **只接受 `None` / 非负整数 / 命名 str**；表达式在类编译时被拒绝 |

`Select` 本身不接收表达式参数，但其候选子构造器内部的消费者可使用表达式；同一字段中多个同名站点各自独立（`Select(Bytes(a), Bytes(b))` 的两个 `length`、`Select(Switch(a, ...), Switch(b, ...))` 的两个 `key` 均可用）。`Sequence` / `Union` 分支 / `FocusedSeq` 内部按嵌套规则继承外层表达式；`Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 的 inner 同样可用表达式（如 `Enum(Bytes(n), A=1)`）。站点消歧规则见第 4 节。

<a id="limits"></a>
## 4. 编译期限制与典型失败

### 必须引用当前类的前序字段

- 字段引用的索引必须小于当前字段索引。引用自身或后序字段 → 类创建时 `CompilationError`。以普通类体写法引用后文的名字会先触发 Python `NameError`；即使使用预先创建的描述符绕过该限制，编译器仍报“引用了后序字段”。
- 不能引用 `wfield()` 字段（不进入 context）→ 类创建时 `CompilationError`。若需要引用，应将该字段改为 `field()` / `rfield()`。
- 字段引用按**对象 identity** 解析，拼写字符串、另一个类中的同名变量、从其他结构复制来的字段对象都不属于当前类字段。
- `context=` 显式上下文注入当前不支持；任何非 `None` 的 `field/rfield/wfield(..., context=...)` 在类创建时 `CompilationError`。

### 站点独立与同名参数

表达式程序按**站点**归属：站点由消费者描述符身份与 `site_id`（如 `length`、`count`、`key`、`cond`、`func`、`value`、`at`、`offset`、`modulus`、`start`、`end`、`pad`、`amount`、`group`、`terminator`）确定，而不是只按参数名。因此同一字段内多个同名站点互不冲突：

- `field(Select(Bytes(a), Bytes(b)))`：两个 `length` 站点分别绑定 `a` 与 `b`；build 时按命中的候选取各自的长度。
- `field(Select(Switch(a, ...), Switch(b, ...)))`：两个 `key` 站点各自独立。
- `Enum(Bytes(n), A=1)`、`NamedTuple("T", "a b", Sequence(Bytes(n), Byte))` 等包装器 inner 的表达式站点被保留并正确求值。

缺少站点程序（声明了表达式站点却未提供程序）在类创建时报带 consumer/site/field 的 `CompilationError`。

### 包装器局部名表达式

`field()` 引用若经 `__set_name__` 获得**名字**、但不是本 Struct 的字段，则作为**包装器局部名引用**：指向消费者所在 `Sequence` / `Union` / `FocusedSeq` 等包装器内用 `Renamed("name", subcon)`（或关键字参数）命名的成员。

```python
class Refs:            # 命名空间（非 Struct）：field() 在此获得名字
    n = field(Int8ub)

@dataclass
class P(StructMixin):
    s: object = field(Sequence(Renamed("n", Int8ub), Bytes(Refs.n)))   # 可用：Bytes 长度 = 成员 n 的值
```

可见性规则与 `Probe(into=...)` / `Checksum(bytesfunc=...)` 的按名解析一致：

- 同层只可引用**前序**成员；引用后序成员 → 类创建期 `CompilationError`（`forward local reference`）。
- 未知名字 → `CompilationError`（`unresolved context reference`）。
- 宿主 Struct 存在同名字段 → 歧义 `CompilationError`（`ambiguous context reference`）。
- 在宿主层（包装器之外）使用局部名 → `unresolved context reference`。
- 嵌套 `StructMixin` 的字段不能按名跨层引用（StructRef 隔离）；未命名的 `field()` 引用仍按未知字段报错，不会被隐式当作局部名。

### 包装器内的上下文继承

当前实现中，包装器与容器（包括 `Sequence`、`Union`、`FocusedSeq`、`Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、条件分支等）里的表达式消费者可以读取宿主结构的前序字段；嵌套容器的子上下文继承外层表达式槽位，因此仍可读取。测试覆盖了 `Sequence` / `Union` / `FocusedSeq`、嵌套 `Prefixed`、`Switch` 分支和 18 字段场景。

上述机制不等同于“任意跨层引用”：

- `field(Inner)` 的**嵌套 `StructMixin` 类**有自己独立的编译上下文。`Inner` 内部的表达式只能看到 `Inner` 自己的前序字段，不能看到外层字段；外层也不能直接引用 `Inner` 的字段。
- `Union(parsefrom=...)` 不支持表达式（见下）；`Union` 分支里的 `Bytes(n)` 则可以作为普通消费者读取外层 `n`（当前测试固化）。
- 包装器内的按名引用（`Probe(into=...)`、`Checksum(bytesfunc=...)`）在编译期解析，可读取宿主 Struct 的前序字段与当前包装器的局部字段；缺失/歧义/前向/WO 在编译期报 `CompilationError`。见 [known-issues.md](known-issues.md#context)。
- 不应使用字符串或闭包捕获跨层字段作为绕过手段；没有受支持的 context 注入 API。

### 明确不支持的表达式入口

```python
@dataclass
class Bad(StructMixin):
    n: int = field(Byte)
    u: Any = field(Union(n, raw=Bytes(2)))  # 不支持：parsefrom 表达式
```

上述类在创建时报 `CompilationError`（`Union parsefrom as expression not yet supported (use None/int/str)`）。应使用 `Union(None, ...)`、整数下标或命名视角。此外，向 `bytesfunc`、`RepeatUntil` 的 terminator 等只接受字段表达式/字段名的参数传入 callable，同样不在支持范围内。

<a id="context"></a>
## 5. 上下文可见值、快照与失效边界

- **parse**：按字段顺序解析；消费者只会看到此前已经写入 context 的字段有效值。`wfield` 字段不写入 context；`field` / `rfield` 在解析成功并存储后可见。`Index` / `Element` 在循环中特殊更新。
- **build**：按字段顺序解析/补全当前字段的有效值，再写入 context 供后面的消费者使用。`Const` 会补常量、`Default` 会求默认、`Rebuild` 会求重算值、`Computed` 会计算；`Padding` 等无值节点写 `None`，条件根把值（可能为 `None`）交给所选分支。因此“`None` 表示缺省”不意味着表达式会读到旧值或 0。
- **当前字段自身**不在上下文里；引用自身会被前序检查拒绝。
- **循环**：`Index()` 读取当前迭代下标；`RepeatUntil` 的 `Element` 字段按当前元素临时更新。支持并验证的写法是声明为 `rfield(Index())` / `rfield(Element())` 的字段，且必须在消费者之前声明；编译器当前检查描述符类型与前序位置，不把 RO 模式作为额外拒绝条件，但不应依赖非规范模式。`RepeatUntil` 终止表达式第一个字段引用必须是 Element 字段。
- **Adapter 收到的 context 是只读快照**：Adapter 回调收到的 `context` 在所有路径（无/有表达式、parse/build）都是同一种只读 `MappingProxyType` 快照（公开别名 `ContextView`；从不为 `None`），内容为当前已可见字段的权威值；写入 `context[...]` 抛 `TypeError`（经回调边界分类为 User）；Adapter 只在嵌入字段时生效（独立调用抛 `TypeError`）。表达式读 owned 槽位，与快照内容一致；不存在“修改 context 影响表达式”的途径。见 [known-issues.md](known-issues.md#context)。
- **候选事务**：`Select`/`Peek`/`GreedyRange` 的候选/迭代失败时回滚流位置与该候选的 Context 副作用（DataMismatch 重试、其它类别传播前也回滚；`Peek` 成功亦回滚）。
- **按名引用编译期解析**：`Probe(into=...)`、`Checksum(bytesfunc=...)` 的字段名在**编译期**解析为宿主字段槽位（`ResolvedRef::Frame`）或包装器局部字段（`ResolvedRef::Local`）；`Switch` 的键是表达式程序（`SwitchKey::IntExpr`/`ConstInt`），不走按名解析：可见性为宿主 Struct 的前序字段加 `Sequence`/`Union`/`FocusedSeq` 等当前包装器的局部字段；名字缺失、宿主与局部同名（或多层局部同名）产生歧义、引用前向字段或 WO 字段 → `CompilationError`；嵌套 `StructMixin` 的字段不能按名跨层引用（StructRef 隔离）。见 [known-issues.md](known-issues.md#context)。
- **失败候选、回调和 `__post_init__` 不是公开 context 写 API**：`__post_init__` 中直接修改实例属性是可行的，但 parse 已使用的表达式槽位不会重新计算；跨层需要的数据应显式声明为字段或 parse 后重算。

<a id="errors"></a>
## 6. 求值错误与异常

| 情况 | 出现的时机 / 异常 |
|---|---|
| `float` / `bool` / 不支持的对象作为表达式叶子 | 类编译时 `CompilationError`（导致字段表达式问题的节点名/字段名在消息中） |
| `/` / `**` / 反射位运算 | 构造表达式时 Python `TypeError`（还没有进入类编译） |
| 未知字段、引用后序/自身/WO 字段、`context=` 注入、`Union(parsefrom=表达式)`；局部名的前向/未知/歧义引用；bytes/对象字段（或局部名）用于整数站点或参与算术 | 类创建时 `CompilationError`（局部名与类型错误同样在类创建期报告，不再推迟到运行期）；普通类体里引用尚未绑定的名字可能是 Python `NameError` |
| `Computed`（或条件/校验节点直接求值）除零 / 溢出 / 栈/类型错误 | `ConstructError` 族；`Computed(n // 0)`、溢出测试中直接得到基类 `ConstructError`，`path` 指向该字段 |
| `Bytes(n // 0)`、`Array(...)` 等消费者求值失败 | 基类 `ConstructError`（Program 类，`path` 指向站点如 `root.b.length`，消息含 `expression division by zero`）；不参与 `Select`/`Peek` 候选重试；见 [test_expression_arithmetic.py](../../tests/unit/test_expression_arithmetic.py)、[test_error_boundary_taxonomy.py](../../tests/errors/test_error_boundary_taxonomy.py) |
| 表达式结果为负的 `Bytes` 长度 | `FieldLengthError`（不是表达式栈异常） |
| 表达式结果为负的 `Array` count | `RangeError` |
| 表达式结果为负的 `Aligned` modulus | `PaddingError`（常量 `< 2` 则在类编译时报 `CompilationError`） |
| 表达式结果超出 `i64` / 移位量过大 / 负移位 | 显式 `ConstructError` 族；不静默回绕。具体类取决于消费者（`Computed` 与 `Bytes` 的测试断言不同） |
| 表达式程序需要超过 VM 的 32 个槽位 | 类创建时**不**报错；首次求值才 `GenericConstructError`（如 `max_stack 41 exceeds VM_STACK_SLOTS 32`），见 [known-issues.md](known-issues.md#vm-and-declarations) |
| Adapter 回调中抛普通异常 / `ExplicitError`/`CancelParsing` 子类 / `KeyboardInterrupt` | 普通异常在字段根被包成 `GenericConstructError`（`__cause__`/`call_site` 保留）；Control/Host 类原样传播；`Select`/`Peek` 只重试 DataMismatch，见 [errors.md](errors.md#special-control-flow) |

`path` 会定位到触发表达式的字段（例如 `root.c`、`root.data` 或 `root.items[1].n`）。表达式错误文案是诊断信息，不应逐字匹配；应捕获异常类并读取 `path`。

<a id="acceptance"></a>
## 7. 验收与测试证据

| 契约 | 测试 |
|---|---|
| 运算符全集、反向算术、比较返回 0/1、整除/取余语义 | [test_field_types.py](../../tests/unit/test_field_types.py)、[test_expression_arithmetic.py](../../tests/unit/test_expression_arithmetic.py) |
| 不支持节点（float/bool/未知 op）的编译期拒绝 | [test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_compile_errors.py](../../tests/unit/test_compile_errors.py) |
| 前序/WO 字段检查、嵌套收集 | [test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_bytes_expr.py](../../tests/unit/test_bytes_expr.py) |
| 同名字段站点各自独立、包装器 inner 表达式、Switch 对象/常量键、局部名表达式与前向/歧义拒绝、类型错误类创建期报告 | [test_bl08_sites.py](../../tests/unit/test_bl08_sites.py) |
| ≥18 字段、Sequence/Union/FocusedSeq 继承外层表达式 | [test_expression_context_limits.py](../../tests/unit/test_expression_context_limits.py) |
| 溢出、除零、移位边界、负长度 | [test_expression_arithmetic.py](../../tests/unit/test_expression_arithmetic.py) |
| 条件/校验/重建/默认值及嵌套包装器 | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_field_value_regressions.py](../../tests/integration/test_field_value_regressions.py) |
| 当前已知偏差（32 槽只运行期报错） | [known-issues.md](known-issues.md#expr-forwarding)（无专门回归测试，以独立探针/源码为准） |
