---
name: neoconstruct-usage
description: 使用 neoconstruct 的 @dataclass 声明式 API 定义、解析和构建二进制协议或文件格式；在编写或修改 Struct、BitStruct、字段表达式、条件分支、长度前缀、数组、校验和，或排查 parse/build 失败时使用。
---

# neoconstruct 二进制协议实用指南

## 何时使用

- 用 Python 定义网络报文、文件格式、嵌入式/工控帧，并需要 parse 与 build 对称。
- 已有 `@dataclass` 结构描述，想使用 `StructMixin`、`field()`、字节/位域/变长构造器。
- 排查 `CompilationError`、`StreamError`、`ChecksumError` 或 build 字节不符。

本技能讲**用户 API**。性能数据与开发流程以仓库的 [README](../../README.md)、[功能说明](../../docs/features.md)、[已知限制](../../docs/limitations.md) 为准；它们与本文冲突时以当前代码和这些文档为准。**当前行为边界与已知限制（如 `Union(parsefrom=表达式)` 不支持、嵌套 Struct 字段不可跨层引用；VM 深度在类创建期检查、表达式透传与同名站点已支持）集中在 [docs/api/known-issues.md](../../docs/api/known-issues.md)，使用前先扫一眼。**

## 安装与版本

- 支持 CPython 3.10–3.13。通常用 `pip install neoconstruct` 安装；只需使用 `Timestamp` 时才需要可选依赖 `arrow`，可安装 `pip install 'neoconstruct[timestamp]'`。
- 本文依据仓库当前的公开 API 与测试整理。遇到与旧教程不同的写法（字段模式、Switch 表达式、Union/checksum 边界），先按本文和当前源码核对。
- 本技能不是性能基准：不要从它推断固定加速倍数或回调次数；需要数据时看 [docs/performance.md](../../docs/performance.md)。

## 30 秒概览

neoconstruct 用 `@dataclass` 声明二进制结构：`parse()` 把 `bytes` 变对象，`build()` 把对象变回 `bytes`，两者由同一份定义驱动。结构在定义类时编译；Rust 内核执行主要流程，但自定义 Python 回调（如 `Adapter`、`Timestamp`、Python 哈希函数）仍会回到 Python。

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Int16ub, Bytes

@dataclass
class Header(StructMixin):
    magic: int = field(Int16ub)        # 2 字节大端无符号整数
    version: int = field(Int8ub)       # 1 字节
    payload: bytes = field(Bytes(4))   # 定长 4 字节

h = Header(magic=0xCAFE, version=1, payload=b"ABCD")
assert h.build() == b"\xCA\xFE\x01ABCD"
assert Header.parse(b"\xCA\xFE\x01ABCD") == h  # parse 结果与源对象相等
```

四条关键规则：

1. 用 `@dataclass` 装饰 `StructMixin` 子类，字段用 `field(subcon)` 赋默认值；不要继承另一个用户定义的结构类，改用**字段嵌套**（组合）。
2. `field(subcon)` 是读写字段；`rfield(subcon)` 是只读字段（`init=False`，常用于自动计算/控制字段）；`wfield(subcon)` 是只写字段（parse 消费但不保存）。
3. `Cls.parse(data)` 是类方法，返回实例；`instance.build()` 是实例方法，返回 `bytes`。**大多数描述符对象本身没有 `.parse()`/`.build()`**，要通过 `StructMixin` 子类调用。
4. 字段名表达式只能引用同一 Struct 中**先声明的兄弟字段**；长度和类型按下方约束推导。

## 建议工作流

1. 先写协议字段表（偏移、宽度、端序、长度/计数依据），再拆出 BitStruct/子 Struct。
2. 先定义叶子类，再定义父类；同层表达式只引用前面的字段。
3. 用最少字段跑一个已知字节的 `parse`，再补 `build` 与 `parsed.build()` 的字节比对。
4. 补上分支、校验和、长度与截断/未知类型等错误用例；最后让读者按上方参考索引查细节。

## 核心概念

- **字段引用**：`Bytes(n)`、`Array(count, ...)`、`Switch(kind, ...)` 中的 `n`/`count`/`kind` 直接写字段名。支持 `+ - * // %`、位运算 `& | ^ << >>`、一元 `- ~`、比较 `== != < <= > >=`；不支持 `/`、`and`/`or`、浮点常量。值按整数求值。
- **作用域**：不引用后声明的字段，也不跨层读取子 Struct 字段（如 `can_id.eff`）；`field(..., context=...)` 会在类定义阶段被拒绝。嵌套子类先定义再被父类引用；跨层派生在 `.parse()` 后用 Python 属性运算，或把字段提升到同层。**Adapter 的 `context` 是只读快照**（`MappingProxyType`，所有路径一致、从不为 `None`；写入抛 `TypeError`）；`Select`/`Peek` 候选失败会回滚；`Probe(into=...)`/`Checksum(bytesfunc=...)` 的字段名在编译期解析（缺失/歧义 → `CompilationError`，嵌套 Struct 字段不可跨层引用）。
- **包装器内的表达式**：`Switch`/`If`/`IfThenElse`/`Computed`/`Bytes(len)`/`Array(count)` 等可以放在 `Prefixed`、`PrefixedArray`、`Bitwise`、`Hex`、`Sequence`、`Union` 分支、`FocusedSeq`、多候选 `Select`（各候选独立）内；`Switch` 的 key 可直接写 `x + 1`。`Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`/`NamedTuple` 的 inner 表达式站点同样保留（如 `Enum(Bytes(n), A=1)`）；`Select(Bytes(a), Bytes(b))` 的同名站点可独立使用；包装器局部名表达式可引用已命名成员（如 `Sequence(Renamed("n", Int8ub), Bytes(Refs.n))`）。`Union(parsefrom=表达式)` 仍不支持；表达式程序最大栈深超过 VM 32 槽在**类定义期**抛 `CompilationError`（32 操作数可编译，33/40 拒绝）。详见 [pitfalls.md](references/pitfalls.md)。
- **位域**：`BitStructMixin` 的字段总 bit 数必须是 8 的倍数；`Padding(n)` 在 bit 域以 bit 计数。位含义随上下文变化时，保留原始整数字节并在 parse 后用对应 BitStruct 解码。
- **长度前缀**：`Bytes(n)` 是字节数；`Array(n, ...)` 是元素数；`PrefixedArray(countfield, ...)` 的 `countfield` 是元素数；`Prefixed(lengthfield, ...)` 的 `lengthfield` 是子流字节数，`includelength=True` 时长度包含 `lengthfield` 自身。
- **循环与终止**：`GreedyRange` 读到流结束，或某元素解析失败时回退并停止；`RepeatUntil(e > 5, ...)` 需要先声明 `e = rfield(Element())`，读到满足终止表达式的元素才停（不是 EOF 就优雅停止），且不接受 lambda。`StopIf(cond)` 用于提前停止当前 Struct/GreedyRange，不用于固定次数的 `Array`。
- **自动值**：`Tell()`、`Computed(expr)`、`Checksum(...)` 等通常放 `rfield()`；当前版本 `rfield(Checksum(...))`、`rfield(Peek(...))` 也可用，`field()` 写法同样常见。`rfield` 字段不会出现在 `__init__` 中，源实例上未赋值，因此不要拿刚构造的源对象和 parse 出的对象比较含自动字段的整个 dataclass；比较字节或显式比较业务字段。`field(Bytes(2))` 等常量长度/计数字段是必填参数，不会自动产生零字节；`field(Bytes(n))` 等字段引用字段是 keyword-only、默认 `None`，缺值到 build 才报错。缺少 `@dataclass` 在首次 parse/build 以 `CompilationError` 拒绝；`InitVar`、带必需参数的 `__post_init__`、`slots=True` 在类定义期拒绝。详见 [pitfalls.md](references/pitfalls.md)。

## 常用 API 摘要

| 目标 | 常用构造器 |
|------|------------|
| 整数/浮点 | `Int8ub`…`Int64sl`、`Int24ub`…`Int24sl`、`Float16b`…`Float64l`；`Byte`=`Int8ub`、`Short`=`Int16ub`、`Int`=`Int32ub`、`Long`=`Int64ub` |
| 字节/变长整数 | `Bytes(n)`、`GreedyBytes`、`BytesInteger(n, signed=False, swapped=False)`、`VarInt`、`ZigZag` |
| 字符串 | `CString("utf8")`、`GreedyString("utf8")`、`PaddedString(n, "utf8")`、`PascalString(Int8ub, "utf8")`、`NullTerminated(...)`、`NullStripped(...)` |
| 位域 | `Bit()`、`Nibble()`、`Octet()`、`BitsInteger(n)`、`Bitwise(...)`、`Bytewise(...)`、`BitsSwapped(...)`、`ByteSwapped(...)`；在 `BitStructMixin` 内直接用位构造器 |
| 数组/循环 | `Array(count, item)`、`PrefixedArray(countfield, item)`、`GreedyRange(item)`、`RepeatUntil(expr, item)`、`Index()`、`Element()` |
| 条件 | `Switch(key, {值: 构造器}, default=...)`、`If(cond, 构造器)`、`IfThenElse(cond, 真, 假)`、`Select(...)`、`FocusedSeq(焦点名, ...)`、`StopIf(cond)` |
| 包装/值 | `Const(value, subcon)`、`Default(subcon, value)`、`Computed(expr)`、`Rebuild(subcon, expr)`、`Peek(subcon)`、`RawCopy(subcon)`、`Hex(...)`、`HexDump(...)`、`Probe(...)`、`Pass` |
| 校验和 | `rfield(Tell())` 标出范围 → `Checksum(Bytes(n), hashfunc, start=..., end=...)`；标准算法可用 `HashAlgo.SHA256` 等 |
| 结构/流 | `field(ChildStruct)` 嵌套、`Aligned(modulus, subcon)`、`Sequence(...)`、`Union(...)`、`Seek(...)`、`Pointer(...)`、`Prefixed(...)` |
| 映射/变换 | `Enum(subcon, NAME=值)`、`FlagsEnum(subcon, A=1, B=2)`、`Mapping(subcon, {值: 对象})`、`ProcessXor(pad, subcon)`、`ProcessRotateLeft(amount, group, subcon)` |
| 自定义代码 | 继承 `Adapter` 实现 `_decode`/`_encode`；对称时继承 `SymmetricAdapter`；校验可继承 `Validator` |

## 按需参考

| 文件 | 什么时候打开 |
|------|--------------|
| [api-reference.md](references/api-reference.md) | 查字段模式、表达式规则、按类别排列的构造器签名、速查表、实现流程、完整 import 清单 |
| [cookbook.md](references/cookbook.md) | 要照模式写代码：嵌套、BitStruct、Switch、CRC、变长数组、字符串、Enum、Rebuild、RepeatUntil、Adapter |
| [examples.md](references/examples.md) | 需要完整端到端样例：IPv4、Modbus RTU、IEC 104、CAN、SCTP |
| [pitfalls.md](references/pitfalls.md) | 遇到编译/校验失败，或要确认长度、位域、表达式、Union/Peek 等边界 |
| [debugging.md](references/debugging.md) | 用 Probe/Tell 定位、看异常路径、做 round-trip 与错误用例验证、对照 Python construct |

## 最容易踩的 5 个点

1. **确认字段模式和自动字段**：普通读写字段用 `field()`；不想在 `__init__` 里传、build 时自动产生的字段用 `rfield()`。`Tell`、`Computed`、`Checksum` 等通常属于后者（当前也可用 `field()`）。`field(..., default=...)`/`wfield(..., default=...)` 会改成关键字专用。完整规则见 [api-reference.md](references/api-reference.md#1-声明结构字段模式与值语义)。
2. **表达式只认前序同层字段**：不能跨层读 `child.field`，不能用 `/`、`and`/`or` 或浮点常量，不能在嵌套类体里引用外层字段名。`Switch` 的 key 当前支持直接写算术表达式（如 `Switch(x + 1, ...)`）；不要照搬旧版“必须改用 Computed”的规则。详见 [pitfalls.md](references/pitfalls.md)。
3. **校验和依赖位置与顺序**：先用 `rfield(Tell())` 记录起始，再写被覆盖字段，再记录结束，最后才放 checksum 字段；中间位置、覆盖后续字节的 checksum（如 IPv4 头校验和）需保留 `Bytes(2)` 在外部计算/校验。`Checksum` 的 `start=`/`end=` 请用关键字参数，避免把位置参数误当成 `bytesfunc`。
4. **长度和终止语义别混**：`Prefixed` 的 length 是**字节**数（`includelength=True` 含长度字段自身），`PrefixedArray` 的 count 是**元素**数；`RepeatUntil` 的哨兵必须在元素上满足，否则 parse 抛 `StreamError`。位域总位数不是 8 的倍数会在 parse/build 报错；不足时用 `Padding(n)` 按 bit 补齐。
5. **`Const` 的参数顺序是 `(value, subcon)`**，如 `Const(0x01, Int8ub)`；bytes 值可省略 subcon（自动推断 `Bytes(len(value))`），int 值必须显式给 subcon。更多症状与替代方案见 [pitfalls.md](references/pitfalls.md)。

**当前行为边界（非承诺）**：`Union(parsefrom=表达式)` 不接受表达式；嵌套 `StructMixin` 字段不能跨层引用；公开语法没有前向引用；除此之外请以 [docs/api/known-issues.md](../../docs/api/known-issues.md) 的 ⚠️ 条目为准。VM 32 槽上限已在类创建期拒绝（`test_bl08_sites.py` 回归），映射/枚举/命名元组包装器 inner 表达式与 `Select(Bytes(a), Bytes(b))` 同名站点已支持。Context 为单一权威：Adapter 收到只读 `MappingProxyType` 快照（写入 `TypeError`），`Select`/`Peek`/`GreedyRange` 候选失败回滚，`Probe(into=...)`/`Checksum(bytesfunc=...)` 字段名编译期解析（缺失/歧义 → `CompilationError`）。错误边界：`ExplicitError`/`CancelParsing` 子类保真、KBI/SystemExit 原样传播、普通异常带 `__cause__`/`call_site`、`Select` 只重试 DataMismatch（`SelectError` 默认只含 base message/path，无候选链）；输入值在构造器/运行期归一化（不支持 → 构造器 `TypeError`）。

## 维护提示

- 这是精简入口，目标约 100–180 行；新增细节放进 `references/`，并在上方索引中可发现。
- API 变更后先核对 `neoconstruct.__all__`、源码/docstring 与测试，再更新参考；当前口径以 [README](../../README.md)、[docs/features.md](../../docs/features.md)、[docs/limitations.md](../../docs/limitations.md) 和代码为准。
- 不要加入过时的性能倍数、FFI 次数结论、本地 harness 配置或内部过程路径；示例中保留完整 import 的代码块应可运行。
- 修改文件后检查相对链接目标存在，尤其是本文件、各参考与入口之间的回链。
