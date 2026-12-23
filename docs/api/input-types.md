# 输入类型接受范围

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页给出 neoconstruct 对**输入值**的封闭接受范围：哪些对象能作为运行期字段值（build 输入）/`parse(data)` 输入，哪些能作为构造器参数，以及其它一切如何被拒绝。它是用户可见的入口；规范定义见[接口契约设计](../design/interface-contract.md)，每个构造器的具体签名与特例见 [reference.md](reference.md) 与 [descriptors.md](descriptors.md)，字段声明与注解见 [struct.md](struct.md#annotations)。

**原则**：接受范围是**封闭**的——下表之外的对象一律拒绝（Mismatch，DataMismatch 类），不会因为“Python 能把它转成 int/bytes”而无限扩展。精确内置值走零额外成本的快路径；可转换对象在 Python 侧一次性归一化（`operator.index`/`float()`/`bytes()`/`list()`/`dict()`/`bool()`），协议方法内抛出的异常按 [errors.md](errors.md#special-control-flow) 分类。

图例：**exact** 精确内置直接使用；**conv** 经归一化（一次 Python 调用）；**opaque** 只持有/传递，不解释；**Mismatch** 类型不支持 → 节点 DataMismatch 错误；**拒绝** 构造器 `TypeError` 或入口 `TypeError`。

## 1. 运行期字段值（build 输入）与 parse 输入

| 字段族 / 构造器 | exact | conv（可转换） | opaque | Mismatch / 拒绝 |
|---|---|---|---|---|
| 整数 `Int8ub`…`Int64sl`、`BitsInteger`、`VarInt`、`ZigZag`、`Byte` | `int` | `int` 子类、`IntEnum`、`bool`（→0/1）、定义 `__index__` 的对象（如 numpy 整数） | — | `str`/`float`/`Decimal`/其它对象 → `FormatFieldError`/`IntegerError`；超范围同样拒绝 |
| 浮点 `Float16b`…`Float64l` | `float`、精确 `int` | `int`/`float` 子类、`__float__`、`__index__`（含 `Decimal`）、`bool` | — | `str` → `FormatFieldError`；超出 float 范围的精确 `int` → `FormatFieldError` |
| 字节串 `Bytes(n)`、`GreedyBytes`、`NullStripped`/`NullTerminated` 源 | `bytes` | `bytearray`/`memoryview`（拷贝）、`bytes` 子类、`__bytes__`、`__buffer__` | — | `str`/`list`/生成器 → `GenericConstructError`/`FieldLengthError` |
| `RawCopy(subcon)` | build 必须是 `dict`：含 `"data"`（bytes-like：`bytes`/`bytearray`/`memoryview`/`__bytes__`，优先）或 `"value"`（交给子构造器） | 子构造器对 `"value"` 的归一化规则 | — | `bytes`/`bytearray`/`memoryview` 等非 dict → `GenericConstructError`；两者都无 → `GenericConstructError`；parse 输出为 `dict`（`data`/`value`/`offset1`/`offset2`/`length`） |
| `parse(data)` 入口 | `bytes` | bytes-like（同上），归一化为精确 `bytes` | — | `str`/`None`/非 bytes-like → 入口 `TypeError`（不是 `ConstructError`） |
| 序列 `Array(n, X)`、`GreedyRange`、`Sequence`、`PrefixedArray` 值 | `list`/`tuple`（原样） | `list`/`tuple` 子类、生成器、`range`、`set`、其它定义 `__iter__` 的对象 → `list(v)` | — | `str`/`bytes`/`bytearray`/`memoryview`/`dict` 及其子类 → `GenericConstructError`；`None` → `FieldValueMissingError`（缺值，不是类型错） |
| `Enum(subcon, …)` build | `int`、`str`（label） | `int` 子类、`IntEnum` 成员（`.value` 作为 raw）、`__index__` 对象；普通 `Enum` 成员只有当其 `.value` 是已声明的 label 字符串时可用 | — | `IntEnum` 成员是 int-like，`.value` 作为 raw 直接编码（例如值 5 → `0x05`），不属于本 Enum 类也可；普通（非 `IntEnum`）`Enum` 成员只有 `.value` 为已声明 label 字符串时可用，否则（如 int 值）→ `MappingError`；未知 label → `MappingError`；未知整数**不报错**，按 raw 编码 |
| `Enum` parse 输出 | — | — | — | 命中 label → `EnumIntegerString`（`str` 子类），未命中 → `EnumInteger`（`int` 子类）；**不是** Enum 成员 |
| `FlagsEnum(subcon, **flags)` build | `int`、`str "A\|B"`、`dict` | `IntEnum`/`int` 子类/`__index__`；flag 值经 `bool()`（定义 `__bool__` 的对象） | — | 未知 label → `MappingError` |
| `Const(v, subcon)` build | `None`（补常量）或等于 `v` 的精确值（`int` 与 `float` 均可，如 `Const(1, Int8ub)` 接受 `1.0`） | int 侧：`int` 子类、`IntEnum`、`bool`、`__index__`（归一化后比较）；float 侧：**只接受精确 `float`**（`float` 子类/`Decimal` → `ConstError`） | — | 不等 → `ConstError`；**bytes-like（`bytearray`/`memoryview`/`__bytes__`）不被接受** → `ConstError`（与 `Bytes` 字段不同；声明期 `Const(bytearray(...))` 会被归一化为精确 `bytes` 常量） |
| `Switch(key, cases)` 的 key 值 | `int` | `int` 子类/`IntEnum`/`__index__` | — | 未命中且无 `default` → `Pass`（输出 `None`，不报错） |
| `Mapping(subcon, mapping)` build | 反向查表的精确值 | 查找键经归一化 | — | 未命中 → `MappingError` |
| `If`/`IfThenElse`/`Switch`/`Select`/`Peek`/`Union` 字段值 | 取决于分支/视角子构造器 | 同上各族 | — | 按子构造器；`Select` 只对 DataMismatch 重试，全部不匹配 → `SelectError` |
| `Adapter` 子类字段 | 由用户 `_encode` 自行解释 | — | obj 原样传给回调 | 回调异常 → User/Control/Host 类 |
| `Computed(expr)` | 不读实例值（忽略） | — | — | 实例为 `None`/任意值均 build 成功（只写字段计算结果或无字节） |
| `Tell()` | 不读实例值 | — | — | build 不写字节，实例值无关 |
| `Rebuild(subcon, expr)` | 忽略实例值，重算表达式 | — | — | 不因实例值失败；但表达式求值失败或结果超出子构造器范围仍报错（如 `Rebuild(Int8ub, 300)` → `FormatFieldError`） |
| `Default(subcon, value)` | `None` → 用默认值/表达式；非 `None` 精确值 → 用实例值 | 非 `None` 实例值按子构造器归一化 | — | 缺省（`None`）→ 默认；实例值 `3` → 编码 `3` |
| `Const(v)`/`If(0, …)`/`Pass`/含 `Pass` 候选的 `Select` | `None` 可成功（补常量/走空分支） | — | — | 见上各行 |
| 需要从实例取值的节点（`Int*`/`Bytes`/序列/字符串/嵌套等） | — | — | — | 实例无值或为 `None` → `FieldValueMissingError`（缺值，不是类型错） |
| 嵌套 `StructMixin` 字段 | 实例（属性读取经 `call_user`，property 生效） | — | 实例 | 非 dict/缺字段 → `GenericConstructError` |
| 字段的 `None`/未赋值 | — | — | — | **只对需要从实例取值的节点**（上一行）是 `FieldValueMissingError`：`None` 不是“可选”，`default=None` 不改变这一点；`Pass`/`Const`/`Default`/`Computed`/`Rebuild`/`Tell`/`If(0, …)`/含 `Pass` 候选的 `Select` 在实例为 `None` 时可正常 build |

协议方法内抛出的异常：`KeyboardInterrupt`/`SystemExit` 原样传播；`ExplicitError`/`CancelParsing`（含子类）保真；普通异常 → `GenericConstructError`（`call_site="value_normalize"`，`__cause__` 为原异常）。`__index__` 之外的数值途径（`__int__`/`__trunc__`）与元类级 `__getattr__` 不在支持范围。

## 2. 声明期（构造器参数）

| 参数族 | 接受 | 归一化 | 拒绝 |
|---|---|---|---|
| int 型（`length`/`count`/`at`/`whence`/`offset`/`modulus`/`amount`/`group`/`parsefrom`/`pattern` 等） | `int`、`int` 子类、`IntEnum`、`bool`、`__index__` 对象；字段表达式对象原样透传 | `operator.index` | 构造器 `TypeError`（含参数名/期望契约/实际类型/建议）；`__index__` 抛出的 `KeyboardInterrupt` 原样穿出 |
| bytes 型（`term`/`pad`/`pattern`） | bytes-like | `bytes()` | 构造器 `TypeError` |
| 映射/集合（`Enum`/`FlagsEnum` mapping、`Mapping`、`OneOf`/`NoneOf` 集合、`Switch` cases） | `dict`/dict 子类/`keys`+`__getitem__`；可迭代集合；键值经 `Int`/标量归一化 | 复制为精确 `dict`/`frozenset` | 不可归一的键 → `TypeError` |
| callable（`hashfunc`、factory 等） | 任何 `callable()` | 只校验不调用 | `TypeError` |
| `Const(value)` | 内置标量/容器；Enum/int/bytes/str/float 子类归一化（bytes-like 如 `bytearray`/`memoryview` 归一化为精确 `bytes`）；用户 opaque 对象原样保留 | 归一化 | `complex`/`set`/`range` 等 → `TypeError`；非 bytes 值缺 `subcon` → `CompilationError` |
| 子构造器（subcon） | 描述符、Adapter 实例、`Pass`、嵌套 `StructMixin` 类 | — | 非描述符 → 编译期 `CompilationError` |
| dataclass 字段注解 | 任意对象（类型、字符串、`Any`、未定义名） | 无（只按键与顺序收集字段） | 仅 `InitVar` 被拒绝；注解不参与任何校验/转换（见 [struct.md](struct.md#annotations)） |

## 3. 与 API 参考的关系

本页只定义公共词汇与封闭范围；各构造器的参数名、特例（如 `CString(consume=...)`、`FlagsEnum(*merge)` 只展开 `dict`）与对应错误类以 [descriptors.md](descriptors.md) 和 [reference.md](reference.md) 为准。规范来源：[接口契约设计](../design/interface-contract.md) §7.1（词汇）、§7.2（归属）、§9（兼容与明确拒绝）。
