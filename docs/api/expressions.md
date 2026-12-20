# 字段引用与表达式

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本文的“表达式”指**由字段引用构造的整数运算树**，不是 Python `lambda`、`eval` 或可调用函数。它用于 `Bytes(n)`、`Array(n, ...)`、`Computed(a + b)`、`If(x > 0, ...)`、`Switch(k, ...)` 等参数。实现将其编译为有符号 64 位整数栈机指令，在解析/构建过程中求值。**当前已确认的表达式透传、32 槽上限、Context 快照等偏差见 [known-issues.md](known-issues.md)。**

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

`Select` 本身不接收表达式参数，但其候选子构造器内部**单个**消费者可使用表达式（如 `Select(Bytes(a), Byte)`）；同一字段中出现多个同名但不同 ops 的消费者仍会冲突（如 `Select(Bytes(a), Bytes(b))` 的两个 `length`）。`Sequence` / `Union` 分支 / `FocusedSeq` 内部按嵌套规则继承外层表达式。**例外**：`Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `NamedTuple` 编译 inner 时会丢弃表达式程序，`Enum(Bytes(n))` 等会被误报为“没有 expression program”；只有常量 inner（如 `Bytes(2)`）可用。详见 [known-issues.md](known-issues.md#expr-forwarding)。

<a id="limits"></a>
## 4. 编译期限制与典型失败

### 必须引用当前类的前序字段

- 字段引用的索引必须小于当前字段索引。引用自身或后序字段 → 类创建时 `CompilationError`。以普通类体写法引用后文的名字会先触发 Python `NameError`；即使使用预先创建的描述符绕过该限制，编译器仍报“引用了后序字段”。
- 不能引用 `wfield()` 字段（不进入 context）→ 类创建时 `CompilationError`。若需要引用，应将该字段改为 `field()` / `rfield()`。
- 字段引用按**对象 identity** 解析，拼写字符串、另一个类中的同名变量、从其他结构复制来的字段对象都不属于当前类字段。
- `context=` 显式上下文注入当前不支持；任何非 `None` 的 `field/rfield/wfield(..., context=...)` 在类创建时 `CompilationError`。

### 同一字段内同名表达式参数冲突

Python 侧按宿主字段把嵌套子构造器的表达式参数扁平收集到一个字典，键只有参数名（`length`、`count`、`key`、`cond`、`func`、`value`、`at`、`offset`、`modulus`、`start`、`end`、`pad`、`amount`、`group`、`terminator` 等）。

- 同一个 `(参数名, ops)` 重复出现会去重（例如同一表达式在两个分支里）；
- 同一个参数名出现不同 ops 时，类创建时报 `CompilationError`，错误信息含“多个同名表达式参数”及字段名。

示例：`field(Select(Switch(a, ...), Switch(b, ...)))` 中两个 `Switch` 都收集 `key`，若 `a`、`b` 不是同一个编译后的表达式，就冲突。同字段里 `Bytes(a)` 与 `Bytes(b)` 也都叫 `length`，同理。`Bytes(a)` 与 `Bytes(a)`（同一 ops）则去重后可用。**规避方式：拆分为多个字段，或先用 `Computed` 将派生长度/键计算为一个字段，再仅引用一次。**

### 包装器内的上下文继承

当前实现中，包装器与容器（包括 `Sequence`、`Union`、`FocusedSeq`、`Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、条件分支等）里的表达式消费者可以读取宿主结构的前序字段；嵌套容器的子上下文继承外层表达式槽位，因此仍可读取。测试覆盖了 `Sequence` / `Union` / `FocusedSeq`、嵌套 `Prefixed`、`Switch` 分支和 18 字段场景。

上述机制不等同于“任意跨层引用”：

- `field(Inner)` 的**嵌套 `StructMixin` 类**有自己独立的编译上下文。`Inner` 内部的表达式只能看到 `Inner` 自己的前序字段，不能看到外层字段；外层也不能直接引用 `Inner` 的字段。
- `Union(parsefrom=...)` 不支持表达式（见下）；`Union` 分支里的 `Bytes(n)` 则可以作为普通消费者读取外层 `n`（当前测试固化）。
- 表达式经继承的**槽位**读取外层字段，不代表所有按名读取的接口都能看到外层字段：在 `Sequence` 等子上下文里，`Probe(into="外层字段")` 会报 `<field ... missing>`，`Checksum(bytesfunc="外层字段")` 会报 `bytes field ... missing in context`。见 [known-issues.md](known-issues.md#context)。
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
- **Adapter 收到的 context 有三种形态**（当前实现，不是稳定可写接口）：
  - 无表达式程序的 Struct：`None`（parse/build 都可能）；
  - 有表达式程序的 Struct，parse：正在构造的实例 `__dict__` 本身；
  - 有表达式程序的 Struct，build：独立 `dict`（不是实例 `__dict__`）。
  独立调用 `Adapter.parse/build` 时为 `dict(kw)`。不应假定 `context` 总是 dict 或总是可修改。
- **快照语义**：表达式（`GetInt`）读 owned 槽位；Adapter 回调直接修改 `context["x"]=99` 不会更新这些槽位，因此后续 `Bytes(x)`/`Switch(x, ...)`/`Computed(x+1)` 仍读旧值。这与 Python `construct` 的共享 dict 行为不同；当 parse 的 context 即实例 `__dict__` 时，还会出现“实例 x=99，但表达式按旧 x 计算长度/分支”的自相矛盾对象。不应依赖“修改 context 即可影响表达式”，见 [known-issues.md](known-issues.md#context)。
- **Select 失败不回滚 context**：候选失败只回退流位置，候选回调对 context/实例 dict 的修改会留下；见 [known-issues.md](known-issues.md#context)。
- **失败候选、回调和 `__post_init__` 不是公开 context 写 API**：`__post_init__` 中直接修改实例属性是可行的，但 parse 已使用的表达式槽位不会重新计算；跨层需要的数据应显式声明为字段或 parse 后重算。
- **子上下文按名读取有限**：`Probe(into=...)`、`Checksum(bytesfunc=...)` 等按名字查当前 dict，看不到外层字段；表达式则能经继承槽位读取外层字段。见 [known-issues.md](known-issues.md#context)。

<a id="errors"></a>
## 6. 求值错误与异常

| 情况 | 出现的时机 / 异常 |
|---|---|
| `float` / `bool` / 不支持的对象作为表达式叶子 | 类编译时 `CompilationError`（导致字段表达式问题的节点名/字段名在消息中） |
| `/` / `**` / 反射位运算 | 构造表达式时 Python `TypeError`（还没有进入类编译） |
| 未知字段、引用后序/自身/WO 字段、同名参数冲突、`context=` 注入、`Union(parsefrom=表达式)` | 类创建时 `CompilationError`；普通类体里引用尚未绑定的名字可能是 Python `NameError` |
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
| 前序/WO 字段检查、同名参数冲突、嵌套收集 | [test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_bytes_expr.py](../../tests/unit/test_bytes_expr.py) |
| ≥18 字段、Sequence/Union/FocusedSeq 继承外层表达式 | [test_expression_context_limits.py](../../tests/unit/test_expression_context_limits.py) |
| 溢出、除零、移位边界、负长度 | [test_expression_arithmetic.py](../../tests/unit/test_expression_arithmetic.py) |
| 条件/校验/重建/默认值及嵌套包装器 | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py)、[test_field_value_regressions.py](../../tests/integration/test_field_value_regressions.py) |
| 当前已知偏差（六类 wrapper 丢表达式、32 槽只运行期报错、Context 快照） | [known-issues.md](known-issues.md#expr-forwarding)（当前多数无专门回归测试，以独立探针/源码为准） |
