# neoconstruct 调试与验证

> 回 [入口 SKILL](../SKILL.md) · 常见错误对照见 [pitfalls.md](pitfalls.md) · 构造器签名见 [api-reference.md](api-reference.md) · 可运行样例见 [examples.md](examples.md) · 已确认当前偏差见 [docs/api/known-issues.md](../../../docs/api/known-issues.md)

## 1. 先定位是哪一层的问题

把一次失败拆成三段看：

1. **类定义阶段**（`@dataclass` 装饰出类时）失败：通常是 `CompilationError`——字段描述符用错、表达式引用不存在/后序/跨层、`context=`、`Const` 参数错、BitStruct 定义不合法、继承用户 Struct、`InitVar`、带必需参数的 `__post_init__`、`slots=True`、超出 `usize` 的常量长度等。先看错误消息里的字段名与 `path` 后缀。
2. **parse/build 运行阶段**失败：`StreamError`（字节不足、位域未对齐、Length 不符）、`ChecksumError`、`ConstError`、`TerminatedError`、`MappingError`、`UnionError`、`SelectError`、`FieldValueMissingError`、`FormatFieldError` 等。先看 `error.path`（如 `root.payload.value`）定位层级，再看是否构造器/字节长度/字段模式问题。
3. **字节一致但业务字段错**：通常是位序/字节序、长度/count 语义、字段在字节流中的起点、Switch 分支、`Padding` 单位或 `Align` 边界理解错。用已知字节样例逐步缩短结构（二分字段）定位。

先确认基础条件：已 `@dataclass` 且继承 `StructMixin`/`BitStructMixin`；字段声明用 `field(...)` 等；类型/构造器已正确 import；`parse` 的输入是 bytes-like（`bytes`/`bytearray`/`memoryview`）。不要一开始就怀疑 Rust 内核——多数问题是 schema 或表达式作用域。漏写 `@dataclass` 时类定义不报错，但首次 `parse`/`build` 报带原因的 `CompilationError`（嵌套字段在外层编译期报）；`InitVar`/带必需参数的 `__post_init__`/`slots=True` 在类定义期报 `CompilationError`。

## 2. Probe：打印 context/字段/后续字节

`Probe(into=None, lookahead=None)` 是调试探针：parse/build 时打印当前 path 和 context；`into="字段名"` 只打印该字段值；`lookahead=n` 额外打印后续 n 字节的 hex，**不消费流**。不接受 callable；复杂表达式先 `Computed` 成字段再 `into`。

`Probe` 写 stdout 是其文档化用途，不是缺陷。**在 `Sequence`/`Union`/`FocusedSeq` 等包装器子上下文里，按名 `into="外层字段"` 看不到外层 Struct 字段**（会打印 `<field ... missing>`），而表达式经继承槽位可能仍读得到；调试外层字段时把 Probe 放在外层，或先把值放进同层字段。

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, Probe, Int8ub

@dataclass
class P(StructMixin):
    a: int = field(Int8ub)
    _debug: object = rfield(Probe(into="a", lookahead=2))
    b: int = field(Int8ub)

p = P.parse(b"\x01\x02\x03")
assert p.a == 1 and p.b == 2   # Probe 不消费字节；后继字段照常读
```

输出形如 `Probe, path is root._debug`、字段 `a` 的值 `1`、`Stream peek: 0203`。`Probe(into="拼写错误")` 会输出字段缺失提示，这也是检查字段名的好办法。Probe 的 `rfield` 不会进入 `__init__`；`parsed.build()` 不应改变字节。

## 3. Tell：用实际流位置验证偏移

`Tell` 返回当前位置（相对当前流起点），适合验证协议对齐、`Prefixed` 子流边界或 checksum 范围：

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, Tell, Bytes, Int8ub

@dataclass
class P(StructMixin):
    start: int = rfield(Tell())
    magic: int = field(Int8ub)
    data: bytes = field(Bytes(4))
    end: int = rfield(Tell())
    tail: bytes = field(Bytes(1))

p = P.parse(b"\xAA1234Z")
assert (p.start, p.end, p.tail) == (0, 5, b"Z")
```

在 `Prefixed`/`PrefixedArray` 子流中，`Tell` 相对该子流起点；不要拿它和最大流的绝对 offset 比较。checksum 的 `start`/`end` 也必须在对应字段之前用 `rfield(Tell())` 声明。

## 4. 常见编译/运行错误对照

| 症状/消息关键词 | 先检查什么 | 修法 |
|-----------------|------------|------|
| 字段引用找不到、未解析引用 | 字段名拼写；是否前序声明；是否在嵌套子 Struct 中引用外层字段 | 改成同层先声明字段；跨层在 parse 后计算；不要用 `this.` 字符串 |
| 表达式引用了后序字段 | 表达式引用的字段必须在前面的注解里先出现 | 调整字段顺序，或先 `Peek`/预读再用显式字段；不要依赖前向引用 |
| 不支持的表达式运算符/浮点 | 用了 `/`、`and`/`or` 或 float 常量 | 用 `//`、按位与/或、整数缩放；复杂逻辑改 Python 后处理 |
| `Checksum requires either bytesfunc or both start and end` | `Checksum` 参数没给全或把 start 位置传成 bytesfunc | 用 `start=...`, `end=...` 关键字；或 `bytesfunc="bytes字段名"`，二者互斥 |
| `context=...` 被拒绝 | 使用了保留的 context 注入 | 去掉 `context=`；用同层字段/预读/parse 后处理 |
| 字符串编码错误 | 使用裸 `utf16`/`utf32` 或错误编码名 | 换 `utf_16_le`/`utf_16_be`/`utf_32_le`/`utf_32_be`/`utf8`/`ascii` |
| 位流未字节对齐 / `StreamError` | BitStruct 字段总 bit 不是 8 的倍数；`BitsInteger.swapped` 长度不对 | 用 `Padding(n)` 按 bit 补；调整位宽；检查字节序 |
| `Const` 参数/值错误 | 是否写成 `Const(Int8ub, 0x01)`；显式 build 值不等 | 改成 `Const(0x01, Int8ub)`；bytes 可不写 subcon；需要动态值用 `Rebuild`/`Default`/`Computed` |
| `FieldValueMissingError` / dataclass 少参数 | 普通 `field()` 必填但实例化未传；`rfield` 被误当普通字段传/读 | 提供值；要缺省用 `field(..., default=...)`；自动字段用 `rfield`，不要传入 `__init__` |
| parse 后 build 与原字节不同 | 源对象含 `rfield` 自动字段（值为 None）；多写/漏写字段；checksum 未重算 | 比较 `parsed.build()` 与原字节，而不是源对象 dataclass 相等；检查是否有 `Computed`/`Peek`/`Tell` 没写字节 |
| `MappingError` / `UnionError` | Enum 未知标签、Mapping 无映射、Union build dict 没有命中命名视角，或 parsefrom 越界 | 提供已知标签/对象；Union 用关键字命名视角并用返回的 dict；检查 `parsefrom` |
| `SelectError` | 所有候选都以 DataMismatch 失败或顺序不对；`exc.message` 为 `no subconstruct matched`（build 为 `no subconstruct matched: <obj>`）、`exc.path` 指向 Select 字段；默认不保留候选链（无 `candidates`）；非 DataMismatch 错误不会被重试，直接传播 | 用单个候选分别 parse/build 定位失败原因；调整候选顺序或修正数据 |
| `StreamError: expected ... actual ...` / length 错误 | `Bytes(n)`/`Prefixed`/`PaddedString` 长度字段是否符合协议 | 对照 spec；区分字节数与元素数；检查 `includelength` |
| `RepeatError`/EOF 的 `StreamError` | `RepeatUntil` 没有满足终止式的元素，或用了 lambda/没引用 `Element()` | 按 `rfield(Element())` 写终止式；若只想读尽用 `GreedyRange` |
| `GenericConstructError` 消息里出现 `ValidationError`/用户异常 | 自定义 `Adapter`/`Validator` 回调里抛错（嵌入字段时普通异常被包装；`Validator` 的 `ValidationError` 也会被包装） | 捕获 `ConstructError` 基类并打印 `exc.__cause__` 与 `exc.call_site`；检查回调参数签名和返回值。`ExplicitError`/`CancelParsing`（含子类）保控制流语义，KBI/SystemExit 原样传播 |

查看异常时打印 `type(exc).__name__`、`str(exc)`，必要时看 `exc.path`、`exc.__cause__`（用户代码异常）与 `exc.call_site`；不要只断言 `Exception`。库异常的公共基类是 `ConstructError`（见 [api-reference.md](api-reference.md#6-完整-import-速查) 的异常 import 列表）。`Select`/`Peek` 只把 DataMismatch 当候选失败；`SelectError` 只含 base message 与 `path`（默认无候选链）。

## 5. round-trip 与边界测试清单

一个协议实现的可靠测试至少包含：

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Bytes, StreamError

@dataclass
class Demo(StructMixin):
    n: int = field(Int8ub)
    data: bytes = field(Bytes(n))

raw = b"\x03abc"
parsed = Demo.parse(raw)
assert parsed.n == 3 and parsed.data == b"abc"
assert parsed.build() == raw                  # parse -> build 字节稳定
assert Demo.parse(parsed.build()).build() == raw

for bad in (b"", b"\x03ab", b"\x05abc"):
    try:
        Demo.parse(bad)
    except StreamError:
        pass
    else:
        raise AssertionError(f"应拒绝错误长度: {bad!r}")
```

按风险补充：

- **典型正常帧**：至少一个真实/协议样例，断言每个业务字段与 `parsed.build() == raw`。
- **边界值**：整数字段最小/最大值、0 长度、最大长度、空数组、单元素、哨兵在首/尾。
- **长度异常**：长度声明不足/超出实际字节、`Prefixed` 子流不足、`PaddedString` 超长、数组 count 与列表不符（对异常类型或 `RangeError` 做断言）。
- **错误路径**：校验和/CRC 篡改、`Const`/`Check`/`Terminated` 失败、`RepeatUntil` 无哨兵、位域不对齐；检查 `path` 是否包含目标字段。
- **分支覆盖**：`Switch` 的每个 case、默认分支、`IfThenElse` 两边、`Union` 的 `parsefrom=None`/索引/名称（若用到）。
- **from-scratch build 与 parse→build**：两者都要测；自动字段（Tell/Computed/Checksum/Peek）在源实例上可能是 `None`，应构造合适输入或比较字节。
- **嵌套/子流**：至少一个嵌套 `Prefixed` 或 `GreedyRange` 样例，确保内部 `GreedyBytes` 不越界。

## 6. 与 Python construct 对照时的注意点

做 parity/迁移测试时（对照 `construct==2.10.70`）：

- Python construct 的 `Container` 会带 `_io` 等私有状态键；JSON/字典比较前过滤 `_*` 键，例如 `{k: v for k, v in dict(obj).items() if not str(k).startswith("_")}`。
- neoconstruct 的 `Struct` 结果是 dataclass 实例，不是 `Container`；字段直接属性访问。`Sequence` parse 产出 `list`，且在含 RO 字段的 build 中**不要求** list 放 RO 占位（Python 原版有时需要 `None` 占位，按你的对照版本验证）。
- 字段引用语法不同：neoconstruct 用同层字段名直接写表达式（如 `Bytes(n)`、`Switch(x + 1, ...)`）；Python 原版常用 `this.n`/lambda/容器表达式。两边不是源码级兼容。
- neoconstruct 明确拒绝若干 construct 的 callable 入口（如 `RepeatUntil(lambda ...)`、`Switch(lambda ...)`、`ProcessXor(lambda ...)`、`switch` 的 context lambda）。对照时把任意 Python 逻辑放进 `Adapter`，把纯字段逻辑改写为表达式。
- 错误类别与消息是 neoconstruct 的 `ConstructError` 家族，不是原版的 `ConstructError` 类；不要只按字符串完全匹配写测试。
- 比较性能时会受机器、构造器组合和 Python 回调影响；使用指南不内嵌固定的 benchmark 数字，发布数据与测量方法以 [docs/performance.md](../../../docs/performance.md) 和 [bench/README.md](../../../bench/README.md) 为准。

## 7. 实现一份新协议的建议顺序

1. 列出字段偏移、bit 宽、类型、端序、长度/计数来源，以及哪些是 checksum/const/padding。
2. 先定义叶层（BitStruct、子 Struct、子枚举），再定义父 Struct；同一层字段表达式只引用先声明的兄弟字段。
3. 区分四类结构：固定字段 → `field(primitive)`；长度/计数 → `Bytes(n)` / `Array(n, ...)` / `Prefixed...`；条件 → `Switch`/`IfThenElse`；哨兵或读尽 → `RepeatUntil` / `GreedyRange`。
4. 校验和：能被 `Tell(start)`/`Tell(end)` 截取的放在被校验数据之后；中间位置或覆盖未来字节的保留 `Bytes` 在外部 helper 处理。
5. 先写最小可 parse 的类并跑已知字节；再补各分支、build、错误边界。
6. 卡住时缩减到最小 schema：一次只留一个字段，再逐层加回；配合 `Probe`、`Tell`、异常 `path` 定位。不要用“加更多 Padding 直到不报错”代替理解长度/位宽。
7. 修改 API 用法后同步更新本技能和对应测试样例；不要保留已经修复的旧限制或过期性能陈述。
