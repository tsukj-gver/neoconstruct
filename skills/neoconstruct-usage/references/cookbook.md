# neoconstruct 模式 cookbook

> 回 [入口 SKILL](../SKILL.md) · 查签名去 [api-reference.md](api-reference.md) · 排错去 [pitfalls.md](pitfalls.md) · 完整协议在 [examples.md](examples.md)

这里是可以直接改写/运行的模式。每个带完整 import 和断言的代码块都是独立示例；若只复制其中一段，请保留 `@dataclass`、需要的 import 和先声明的依赖类。**描述符对象一般不能独立 `.parse()`/`.build()`**，下面统一放进 `StructMixin` 子类。当前已知问题（包装器丢表达式、VM 深度等）见 [docs/api/known-issues.md](../../../docs/api/known-issues.md)。

## 1. 定义 Struct（嵌套 + 对齐）

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, Int32ub, Int8ub, Int16ub, Bytes, Aligned,
)

@dataclass
class Inner(StructMixin):
    x: int = field(Int16ub)
    y: int = field(Int16ub)

@dataclass
class Packet(StructMixin):
    magic: int = field(Int32ub)
    coord: Inner = field(Inner)              # 嵌套子 Struct：直接放子类
    flag: int = field(Aligned(4, Int8ub))    # 字段结束后补齐到 4 字节边界
    tail: bytes = field(Bytes(2))

p = Packet(magic=1, coord=Inner(x=10, y=20), flag=1, tail=b"\xFF\xFF")
built = p.build()
assert built == (
    b"\x00\x00\x00\x01"      # magic
    b"\x00\x0A\x00\x14"      # coord
    b"\x01\x00\x00\x00"      # flag + 对齐 padding
    b"\xFF\xFF"              # tail
)
assert Packet.parse(built) == p
```

关键点：嵌套结构用 `field(ChildStruct)`；**先定义子类，再定义引用它的父类**。`Aligned(modulus, subcon)` 在字段内容之后补到字节边界；要整个结构每个字段对齐可用 `AlignedStruct`（见 API 参考）。

## 2. BitStruct（bitfield 位域）

```python
from dataclasses import dataclass
from neoconstruct import BitStructMixin, field, Bit, BitsInteger

@dataclass
class Header(BitStructMixin):        # 注意基类是 BitStructMixin
    flag: int = field(Bit())              # 1 bit
    priority: int = field(BitsInteger(2)) # 2 bit
    reserved: int = field(BitsInteger(3)) # 3 bit
    value: int = field(BitsInteger(2))    # 2 bit；总 8 bit = 1 字节

h = Header.parse(b"\xAB")  # 0b10101011
assert (h.flag, h.priority, h.reserved, h.value) == (1, 1, 2, 3)
assert h.build() == b"\xAB"
```

- 默认按 MSB-first（大端 bit 序）读取；总 bit 数必须是 8 的倍数，否则 parse/build 报位域对齐错误（当前映射为 `StreamError`）。
- 不足时用 `field(Padding(n))` 按 **bit** 补；`Padding` 在普通 Struct 中按字节计。
- 普通 Struct 可内嵌 `field(Bitwise(...))` 创建 bit 域，bit 域中可用 `Bytewise(...)` 回到字节级解析。IPv4、CAN 的完整位域见 [examples.md](examples.md)。

## 3. 条件分支与聚焦

### 3.1 Switch 按字段值分派

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Int16ub, Switch

@dataclass
class TypeA(StructMixin):
    a: int = field(Int8ub)

@dataclass
class TypeB(StructMixin):
    b: int = field(Int16ub)

@dataclass
class Frame(StructMixin):
    type_code: int = field(Int8ub)
    payload: object = field(Switch(type_code, {1: TypeA, 2: TypeB}))

f1 = Frame.parse(b"\x01\xAA")
assert isinstance(f1.payload, TypeA) and f1.payload.a == 0xAA
f2 = Frame.parse(b"\x02\x00\xBB")
assert isinstance(f2.payload, TypeB) and f2.payload.b == 0xBB
assert f1.build() == b"\x01\xAA" and f2.build() == b"\x02\x00\xBB"
```

`Switch(keyfunc, cases, default=None)`：`cases` 的 key 是整数常量；未命中时 `default` 为 `None` 等价于 `Pass`（parse 得 None，不写字节）。若子流里还要消费未知分支的剩余字节，可写 `default=GreedyBytes`（前提是该分支的输出就是需要的剩余字节）。

### 3.2 Switch 的 key 直接写表达式

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Bytes, Switch

@dataclass
class Frame(StructMixin):
    x: int = field(Int8ub)
    v: object = field(Switch(x + 1, {2: Int8ub, 3: Bytes(2)}))

assert Frame.parse(b"\x01\x7F") == Frame(x=1, v=0x7F)
assert Frame.parse(b"\x02AB") == Frame(x=2, v=b"AB")
assert Frame(x=1, v=0x7F).build() == b"\x01\x7F"
```

当前 `Switch` 的 key 支持 `x + 1` 这类前序字段表达式（也允许包在 `Prefixed` 等包装器内），不必为了复杂 key 先写 `Computed`。若一个表达式要复用多次或需要让调试输出更清楚，仍可先 `y = rfield(Computed(expr))` 再 `Switch(y, ...)`。`Peek` + `Computed` 的预读分派见 [examples.md](examples.md) 的 IEC 104。

### 3.3 If / IfThenElse

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Int16ub, If, IfThenElse

@dataclass
class P(StructMixin):
    x: int = field(Int8ub)
    v: object = field(IfThenElse(x > 0, Int8ub, Int16ub))
    w: object = field(If(x > 0, Int8ub))

assert P.parse(b"\x01\x05\x06") == P(x=1, v=5, w=6)
p0 = P.parse(b"\x00\x00\x07")
assert p0.v == 7 and p0.w is None
assert p0.build() == b"\x00\x00\x07"
```

条件为假时 `If` 走 `Pass`，不消费也不写字节；`IfThenElse` 则走另一个子构造器。条件可由常量 bool 或前序字段表达式组成。

### 3.4 Select（按顺序尝试）

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Select, Bytes, Byte

@dataclass
class P(StructMixin):
    value: object = field(Select(Bytes(2), Byte))

assert P.parse(b"AB").value == b"AB"   # 首选成功
assert P.parse(b"Z").value == 0x5A     # 首选不足，回退到 Byte
assert P(value=b"AB").build() == b"AB"
assert P(value=0x5A).build() == b"Z"
```

`Select` 按顺序取首个成功者；全部候选以 DataMismatch 失败时抛只含 base message 与 `path` 的 `SelectError`（默认不保留候选链；要定位某个候选为何失败，单独用该候选 parse/build）。`ExplicitError`/`CancelParsing`（含子类）、普通异常、程序错误以及 `KeyboardInterrupt`/`SystemExit` 都不会被当候选项失败吞掉，直接传播。候选失败会回滚流与 Context 副作用；context 只读（写入抛 `TypeError`），不能在候选里传状态。把更具体的候选放前面，避免短候选抢先匹配。见 [known-issues.md](../../../docs/api/known-issues.md#exceptions)。

### 3.5 FocusedSeq 与 Renamed

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, FocusedSeq, Renamed, Pass, Int8ub

@dataclass
class P(StructMixin):
    v: int = field(FocusedSeq("num", Pass, Renamed("num", Int8ub)))

parsed = P.parse(b"\xFF")
assert parsed.v == 0xFF                 # FocusedSeq 返回焦点字段的值
assert P(v=0xFF).build() == b"\xFF"
```

`FocusedSeq(parsebuildfrom, *subcons)` 的焦点字段用 `Renamed("名字", subcon)` 标记；parse 只返回该字段的值，build 也只从单值里取焦点字段，其余子字段不带值（常用 `Pass` 占位）。`parsebuildfrom` 必须是字符串，不支持 callable。若一个 `FocusedSeq` 字段中放了多个带独立长度参数的子构造器，当前可能触发“同名字段表达式参数冲突”；此时拆成父 Struct 的多个字段或减少子构造器。

## 4. 校验和：Checksum + StreamRange

### 4.1 CRC16 + Python callable

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, rfield, Int8ub, Bytes, Tell, Checksum, ChecksumError,
)

def crc16_modbus(data: bytes) -> bytes:
    """CRC-16/MODBUS（poly 0xA001，init 0xFFFF，低字节在前）。"""
    crc = 0xFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = ((crc >> 1) ^ 0xA001) if (crc & 1) else (crc >> 1)
    return bytes([crc & 0xFF, (crc >> 8) & 0xFF])

@dataclass
class Frame(StructMixin):
    body_start: int = rfield(Tell())       # 标记起始（不写字节）
    address: int = field(Int8ub)
    command: int = field(Int8ub)
    data: bytes = field(Bytes(4))
    body_end: int = rfield(Tell())         # 标记结束
    crc: bytes = rfield(
        Checksum(Bytes(2), crc16_modbus, start=body_start, end=body_end)
    )

payload = b"\x01\x03\x00\x01\x00\x0A"
built = Frame(address=1, command=3, data=b"\x00\x01\x00\x0A").build()
assert built == payload + crc16_modbus(payload)

parsed = Frame.parse(built)
assert parsed.crc == crc16_modbus(payload)
assert parsed.build() == built
# 注意：源实例的 crc 是 None（rfield 不参与 __init__），不要做 Frame(...) == parsed。

tampered = built[:-1] + bytes([built[-1] ^ 0xFF])
try:
    Frame.parse(tampered)
except ChecksumError:
    pass
else:
    raise AssertionError("应抛 ChecksumError")
```

要点：按“Tell 起点 → 被覆盖字段 → Tell 终点 → Checksum”的顺序放字段；`start`/`end` 必须是此前已声明字段的引用（或常量）。当前 `rfield(Checksum(...))` 可用，`field(Checksum(...))` 也可用（实例值不参与编码，build 会重算）。如果使用 `field(Checksum(...))`，同样要在标记之后放；两种模式下解析后的 `crc` 都会是校验值。

### 4.2 内置 HashAlgo

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, rfield, Bytes, Tell, Checksum, HashAlgo,
)
import hashlib

@dataclass
class SignedPacket(StructMixin):
    body_start: int = rfield(Tell())
    data: bytes = field(Bytes(32))
    body_end: int = rfield(Tell())
    sig: bytes = rfield(
        Checksum(Bytes(32), HashAlgo.SHA256, start=body_start, end=body_end)
    )

p = SignedPacket(data=b"x" * 32)
built = p.build()
assert built == b"x" * 32 + hashlib.sha256(b"x" * 32).digest()
assert SignedPacket.parse(built).build() == built
```

`HashAlgo` 包含 `MD5`、`SHA1`、`SHA256`、`SHA512`、`CRC32`、`ADLER32`；内置路径避免 Python 哈希回调。CRC32/ADLER32 输出 4 字节大端，需小端请调整字段/字节序策略（或使用 callable 返回所需字节）。**`Checksum` 的第三位置参数是 `bytesfunc`，不是 start**；请写 `start=...`、`end=...`。

### 4.3 ContextBytes（引用前序 bytes 字段）

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Bytes, Checksum
import hashlib

def md5(data: bytes) -> bytes:
    return hashlib.md5(data).digest()

@dataclass
class Packet(StructMixin):
    body: bytes = field(Bytes(4))
    digest: bytes = field(Checksum(Bytes(16), md5, bytesfunc="body"))

built = Packet(body=b"ABCD").build()
assert built == b"ABCD" + hashlib.md5(b"ABCD").digest()
assert Packet.parse(built).body == b"ABCD"
```

`bytesfunc="body"` 引用前序 bytes 字段的当前值。`RawCopy(...)` 的解析值是 dict，不是 bytes-like；不要直接 `bytesfunc="rawcopy_field"`，用普通 bytes 字段或改用 StreamRange。

### 4.4 checksum 在帧中间

`Checksum` 的 `start/end` 需要在该字段 build 时从已写出的流切片取到；若 checksum 位于被覆盖 payload 之前（如 IPv4 header checksum 在 offset 10-11，却要覆盖整个 20 字节头），不能直接用 `Tell` 模式。做法是把校验和当普通 `field(Bytes(2))`，完整组帧后由外部 Python 函数计算/验证；IPv4 的完整可运行示例和辅助函数在 [examples.md](examples.md)。

## 5. 变长数组与长度前缀

### 5.1 Array（按字段计数）与 Bytes（按字节长度）

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Int16ub, Array, Bytes

@dataclass
class Packet(StructMixin):
    count: int = field(Int8ub)
    items: list = field(Array(count, Int16ub))

p = Packet.parse(b"\x03\x00\x01\x00\x02\x00\x03")
assert p.count == 3 and p.items == [1, 2, 3]
assert Packet(count=2, items=[10, 20]).build() == b"\x02\x00\x0A\x00\x14"

@dataclass
class DataFrame(StructMixin):
    dlc: int = field(Int8ub)
    data: bytes = field(Bytes(dlc))

assert DataFrame.parse(b"\x03ABC").data == b"ABC"
assert DataFrame(dlc=2, data=b"XY").build() == b"\x02XY"
```

### 5.2 PrefixedArray（前缀是元素个数）

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, PrefixedArray, Byte, Int32ub

@dataclass
class P(StructMixin):
    items: list = field(PrefixedArray(Byte, Int32ub))

p = P.parse(b"\x02\x00\x00\x00\x01\x00\x00\x00\x02")
assert p.items == [1, 2]
assert P(items=[1, 2]).build() == b"\x02\x00\x00\x00\x01\x00\x00\x00\x02"
```

`PrefixedArray(countfield, subcon)` 先读 `countfield`（元素数），再循环解析。`Prefixed(lengthfield, subcon)` 的 length 是**字节数**，不是元素个数；两者不要互换。

### 5.3 GreedyRange（读到当前流末尾）

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, GreedyRange, Int8ub

@dataclass
class Packet(StructMixin):
    magic: int = field(Int8ub)
    payload: list = field(GreedyRange(Int8ub))

assert Packet.parse(b"\xAA\x01\x02\x03").payload == [1, 2, 3]
assert Packet(magic=0xAA, payload=[1, 2, 3]).build() == b"\xAA\x01\x02\x03"
```

`GreedyRange` 读到当前流结束；若某个元素以数据不匹配（DataMismatch）失败，它会回退到该元素起点并停止（该失败不向上抛），所以数据损坏时也可能得到较短列表；用户回调异常、`ExplicitError`/`CancelParsing` 与 Ctrl-C 则直接传播。它没有“读到某哨兵值停止”的语义；需要哨兵时用 `RepeatUntil(终止式, 元素)`；需要带长度边界的重复记录时用 `GreedyRange(Prefixed(...))` 或 `PrefixedArray(...)`。

### 5.4 Prefixed 的 includelength

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Prefixed, Int16ub, GreedyBytes

payload = b"\xAA\xBB\xCC"

@dataclass
class ChunkA(StructMixin):
    data: bytes = field(Prefixed(Int16ub, GreedyBytes))

@dataclass
class ChunkB(StructMixin):
    data: bytes = field(Prefixed(Int16ub, GreedyBytes, includelength=True))

built_a = ChunkA(data=payload).build()
built_b = ChunkB(data=payload).build()
assert built_a == b"\x00\x03\xAA\xBB\xCC"   # length = payload 字节数
assert built_b == b"\x00\x05\xAA\xBB\xCC"   # length = payload + lengthfield(2)

assert ChunkA.parse(built_a).data == payload
assert ChunkB.parse(built_b).data == payload
assert ChunkA.parse(built_a).build() == built_a
assert ChunkB.parse(built_b).build() == built_b
```

| 模式 | length 字段值 | 子流长度 | 判定依据 |
|------|---------------|----------|----------|
| `includelength=False`（默认） | inner 的字节数 | length 值 | 协议说“length 只覆盖后续 payload” |
| `includelength=True` | inner 字节数 + `lengthfield` 自身字节数 | length 值 − `sizeof(lengthfield)` | 协议说“length 覆盖整个 chunk/record，含 length 自身” |

`sizeof(lengthfield)` 取决于实际 length 字段类型（`Int16ub`=2、`Int32ub`=4、`VarInt` 按实际编码长度），不是固定 4。SCTP 的 chunk_length 含 header（含 length 自身，用 `True`）；TLS record/HTTP-2/PNG 常见的 length 只覆盖后续数据（用 `False`），仍需按具体协议规范确认。

### 5.5 长度前缀记录序列

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, Int8ub, Int16ub, GreedyBytes, Prefixed, GreedyRange,
)

@dataclass
class Record(StructMixin):
    kind: int = field(Int8ub)
    body: bytes = field(GreedyBytes)        # 读到这个 Prefixed 子流末尾

@dataclass
class Records(StructMixin):
    items: list = field(GreedyRange(
        Prefixed(Int16ub, Record, includelength=True)
    ))

raw = b"\x00\x05\x01AB\x00\x04\x02X"
parsed = Records.parse(raw)
assert [(x.kind, x.body) for x in parsed.items] == [(1, b"AB"), (2, b"X")]
assert parsed.build() == raw
```

每个 record 的 `GreedyBytes` 只读到自己所在的 `Prefixed` 子流末尾，因此不需要引用外层 `length` 来算 `length − 固定字段`。若 record 的变长字段不适合用 `GreedyBytes`，可用 `Switch` 根据 type 选择不同子结构，并让每个分支刚好消费完子流。更多 SCTP chunk 细节见 [examples.md](examples.md)。

## 6. 字符串

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, CString, GreedyString, PaddedString, PascalString, Int8ub,
)

@dataclass
class Strings(StructMixin):
    name: str = field(CString("utf8"))
    desc: str = field(PaddedString(8, "utf8"))
    label: str = field(PascalString(Int8ub, "utf8"))
    rest: str = field(GreedyString("utf8"))

raw = b"hi\x00" + b"abc\x00\x00\x00\x00\x00" + b"\x03xyz" + b"end"
p = Strings.parse(raw)
assert (p.name, p.desc, p.label, p.rest) == ("hi", "abc", "xyz", "end")
assert p.build() == raw
```

编码必须带明确后缀/规范名：`utf8`/`utf_8`/`u8`、`utf_16_le`、`utf_16_be`、`utf_32_le`、`utf_32_be`、`ascii`；裸 `utf16`/`utf32` 会报错。`PaddedString` 的 `length` 是总字节长度（含填充），parse 右侧剥零；长度超过 `length` 的字符串在 build 时报 `PaddingError`。

## 7. 嵌套访问与跨层边界

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, BitStructMixin, field, Bit, BitsInteger, Int8ub, Bytes

@dataclass
class CANIdentifier(BitStructMixin):
    err: int = field(Bit())
    rtr: int = field(Bit())
    eff: int = field(Bit())
    ext_id_low: int = field(BitsInteger(18))
    std_id: int = field(BitsInteger(11))

@dataclass
class CANFrame(StructMixin):
    can_id: CANIdentifier = field(CANIdentifier)
    dlc: int = field(Int8ub)
    data: bytes = field(Bytes(dlc))

std_data = bytes([0x00, 0x00, 0x01, 0x23, 0x00])
f = CANFrame.parse(std_data)
if f.can_id.eff:
    identifier = (f.can_id.ext_id_low << 11) | f.can_id.std_id
else:
    identifier = f.can_id.std_id
assert identifier == 0x123 and f.data == b""
```

嵌套 Struct 的字段可以在 **parse 之后的 Python 代码**里正常访问（`f.can_id...`），但不要让父类字段表达式引用子字段：`Computed(can_id.eff)` 等跨层写法不可用。`field(..., context=...)` 也已明确为编译期错误。另注意：Adapter 回调里的 `context` 是只读 `MappingProxyType` 快照（写入抛 `TypeError`；`Select`/`Peek` 候选失败会回滚），详见 [known-issues.md](../../../docs/api/known-issues.md#context)。处理办法：

- 把需要参与条件/长度的字段提升到同一层（协议允许时直接定义成父字段）；
- 在父类用 `Peek`/同层字段预读、预计算后分派，或对子层使用 `Switch` 选择不同结构；
- 在 parse 后做 Python 层运算（如组合标准/扩展 CAN 标识符、派生展示值），不要强行塞进 schema。

## 8. Enum / FlagsEnum / Mapping

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, Enum, FlagsEnum, Mapping, Int8ub, Bytes, MappingError,
)

@dataclass
class OpPacket(StructMixin):
    op: object = field(Enum(Int8ub, READ=1, WRITE=2))

assert OpPacket.parse(b"\x01").op == "READ"
assert int(OpPacket.parse(b"\x01").op) == 1
assert OpPacket.parse(b"\xFF").op == 255       # 未映射整数按整数 fallback
assert OpPacket(op="READ").build() == b"\x01"
assert OpPacket(op=99).build() == b"\x63"

@dataclass
class FlagsPacket(StructMixin):
    flags: object = field(FlagsEnum(Int8ub, READ=1, WRITE=2, EXEC=4))

fp = FlagsPacket.parse(b"\x03")
assert fp.flags == {"READ": True, "WRITE": True, "EXEC": False}
assert fp.build() == b"\x03"
assert FlagsPacket(flags=dict(READ=True)).build() == b"\x01"
assert FlagsPacket(flags="READ|WRITE").build() == b"\x03"

zero, one = object(), object()

@dataclass
class MapPacket(StructMixin):
    value: object = field(Mapping(Int8ub, {0: zero, 1: one}))

assert MapPacket.parse(b"\x00").value is zero
assert MapPacket(value=one).build() == b"\x01"
try:
    MapPacket.parse(b"\x02")
except MappingError:
    pass
else:
    raise AssertionError("Mapping 未命中应抛 MappingError")
```

- `Enum` parse 命中返回带整数信息的标签字符串（`str(x)`、`x == "READ"`、`int(x) == 1` 都成立）；未命中返回整数 fallback，build 接受标签或整数，未知标签抛 `MappingError`。**⚠️ `Enum`/`FlagsEnum`/`Mapping`/`OneOf`/`NoneOf`/`NamedTuple` 的 inner 当前会丢失表达式程序**：`Enum(Bytes(n))` 会报误导性的“no expression program”；只能放常量 inner（如 `Int8ub`、`Bytes(2)`）。
- `FlagsEnum` parse 返回全部 flag 键的 bool dict；build 接受全量/部分键 dict、int 或 `"A|B"` 字符串；未知标签抛 `MappingError`。`*merge` 当前只展开 dict，IntEnum 类不会得到 flags。
- `Mapping` 支持任意映射对象，parse 保持对象同一性，反向 build 用映射表查找；未知对象 `MappingError`。`Enum`/`FlagsEnum`/`Mapping` 的 `field()` 通常是必填实参（除非另给 default；`Bytes(2)` 这类常量长度字段为必填，需要显式传值）。

## 9. 表达式进阶：跨字节位重组（IEC 104 序列号）

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, Int8ub, Computed

@dataclass
class IFormatControl(StructMixin):
    cf1: int = field(Int8ub)
    cf2: int = field(Int8ub)
    cf3: int = field(Int8ub)
    cf4: int = field(Int8ub)
    send_seq: int = rfield(Computed((cf2 << 7) | (cf1 >> 1)))
    recv_seq: int = rfield(Computed((cf4 << 7) | (cf3 >> 1)))

p = IFormatControl.parse(b"\x02\x00\x04\x00")
assert (p.send_seq, p.recv_seq) == (1, 2)
assert p.build() == b"\x02\x00\x04\x00"
```

表达式里 `cf1`…`cf4` 都是前序字段；`<<`、`>>`、`|`、`&` 等可按需组合。`Computed` 不写字节，只把求值存到 `send_seq`/`recv_seq`（`rfield` 使其不进入 `__init__`）。要构建这个对象时，`IFormatControl(cf1=...)` 即可，`send_seq`、`recv_seq` 由 parse 或表达式求值得到。

## 10. 早停、哨兵数组与索引

### 10.1 StopIf：在重复 struct 项上停止

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, GreedyRange, StopIf, Int8ub

@dataclass
class Item(StructMixin):
    x: int = field(Int8ub)
    stop: object = rfield(StopIf(x == 0xFF))  # x==0xFF 时不再读后续字段/项

@dataclass
class Items(StructMixin):
    items: list = field(GreedyRange(Item))

p = Items.parse(b"\x01\x02\xFF")
assert [i.x for i in p.items] == [1, 2, 255]
assert p.build() == b"\x01\x02\xFF"
```

`StopIf` 抛出的早停信号由外层 Struct/GreedyRange 捕获；它不是固定次数 `Array` 的提前退出机制。触发条件之后同一项中剩下的字段不解析（属性为 None），因此 `Item` 中若还有必填字段，要用条件表达式处理。

### 10.2 RepeatUntil：读到哨兵元素

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, rfield, RepeatUntil, Element, Int8ub, StreamError,
)

@dataclass
class Packet(StructMixin):
    e: object = rfield(Element())              # 当前元素引用；实例中为 None
    payload: list = field(RepeatUntil(e > 5, Int8ub))

p = Packet.parse(b"\x01\x02\x06\xAA")
assert p.payload == [1, 2, 6]                 # 最后元素 6 被包含，后面的 AA 不属于本字段
assert p.build() == b"\x01\x02\x06"

try:
    Packet.parse(b"\x01\x02")                 # EOF 仍未出现满足哨兵的元素
except StreamError:
    pass
else:
    raise AssertionError("RepeatUntil 无哨兵应抛 StreamError")
```

`RepeatUntil` 终止式必须是字段表达式（不接受 lambda），并且必须引用 `rfield(Element())` 声明的字段；终止式还可以引用前序字段（如 `e == stop`）或 `Index()`。终止式非零即停，最后元素包含在结果中；build 列表没有任何元素满足终止式时抛 `RepeatError`。想“读到 EOF 就停”应使用 `GreedyRange`。

### 10.3 Index：数组迭代下标

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, Array, Index, Int8ub

@dataclass
class Indexed(StructMixin):
    idx: int = rfield(Index())
    value: int = field(Int8ub)

@dataclass
class IndexedArray(StructMixin):
    items: list = field(Array(3, Indexed))

p = IndexedArray.parse(b"\x0A\x0B\x0C")
assert [item.idx for item in p.items] == [0, 1, 2]
assert p.build() == b"\x0A\x0B\x0C"
```

`Index()` 在 `Array`/`GreedyRange`/`RepeatUntil`/`PrefixedArray` 的迭代上下文中有值；在迭代外使用会抛 `IndexFieldError`。它通过 `rfield(Index())` 声明成字段后参与表达式，例如 `Bytes(i + 1)`。

## 11. Rebuild 与 Default

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, rfield, Rebuild, Default, Int8ub

@dataclass
class P(StructMixin):
    x: int = field(Int8ub)
    y: int = rfield(Rebuild(Int8ub, x + 1))  # build 时写 x+1
    z: int = field(Default(Int8ub, 0))       # build 缺省/None 时写 0

assert P(x=5).build() == b"\x05\x06\x00"
assert P.parse(b"\x05\x06\x07").z == 7
```

`Rebuild(subcon, func)` 在 build 时按表达式重算并写入；parse 不校验旧值，只存 inner 值。`Default(subcon, value)` 在 build 缺省/None 时使用 `value`，显式值优先。`Computed(expr)` 只求值不写字节（§9）；`Const(value, subcon)` 则是 parse 校验、build 写常量。它们的参数顺序和对显式值的处理不同，见 [pitfalls.md](pitfalls.md)。

## 12. 自定义 Adapter / SymmetricAdapter / Validator

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, Adapter, SymmetricAdapter, Validator, Int8ub,
    GreedyBytes, ConstructError,
)

class HexByte(Adapter):
    def _decode(self, obj, context, path):
        return f"{obj:02x}"
    def _encode(self, obj, context, path):
        return int(obj, 16)

@dataclass
class HexPacket(StructMixin):
    value: str = field(HexByte(Int8ub))

assert HexPacket.parse(b"\x10").value == "10"
assert HexPacket(value="ff").build() == b"\xFF"

class Upper(SymmetricAdapter):
    def _decode(self, obj, context, path):
        return obj.upper()

@dataclass
class TextPacket(StructMixin):
    text: bytes = field(Upper(GreedyBytes))

assert TextPacket.parse(b"abc").text == b"ABC"
assert TextPacket(text=b"abc").build() == b"ABC"

class Positive(Validator):
    def _validate(self, obj, context, path):
        return obj > 0

@dataclass
class PositivePacket(StructMixin):
    value: int = field(Positive(Int8ub))

assert PositivePacket.parse(b"\x05").value == 5
try:
    PositivePacket.parse(b"\x00")
except ConstructError:
    pass
else:
    raise AssertionError("Validator 应拒绝 0")
```

- 继承 `Adapter` 实现 `_decode(self, obj, context, path)` 与 `_encode(self, obj, context, path)`；输入/输出类型可任意。嵌入 Struct 时经 Python 回调执行，适合表达 VM 表达式不支持的逻辑。**嵌入字段与独立 `Adapter.parse/build` 是两套语义**：嵌入时 context 是只读 `MappingProxyType` 快照（写入抛 `TypeError`，经回调边界分类为 User），普通异常被包成 `GenericConstructError`（`__cause__` 为原异常、`call_site` 标识调用点），`ExplicitError`/`CancelParsing`（含子类）保控制流语义；`KeyboardInterrupt`、`SystemExit` 原样传播。context 只读，无法影响表达式；规则见 [known-issues.md](../../../docs/api/known-issues.md#context)。
- `SymmetricAdapter` 只需实现 `_decode`，`_encode` 直接复用，适合恒等/对称变换（大小写、归一化等，需保证反向也成立）。
- `Validator` 继承对称 Adapter，实现 `_validate(...)->bool`；False 时 `_decode` 直接抛 `ValidationError`，但在 Struct 字段中该异常会被回调边界稳定地包装成 `GenericConstructError`（都继承 `ConstructError`）；要纯字段表达式校验可用 `Check`。
- `Adapter.parse/build` 独立调用只支持 subcon 自身有 `.parse`/`.build` 的情况（如另一个 Adapter 或 Struct 类）；`Int8ub` 等原子描述符请像上面一样嵌入 Struct。

## 13. 字节变换与 Timestamp 说明

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, Int8ub, Int16ub, ProcessXor, ProcessRotateLeft,
)

@dataclass
class XorPacket(StructMixin):
    pad: int = field(Int8ub)
    data: int = field(ProcessXor(pad, Int16ub))  # pad 为前序字段

xp = XorPacket.parse(b"\xF0\x00\xFF")
assert xp.data == 0xF00F
assert xp.build() == b"\xF0\x00\xFF"

@dataclass
class RotPacket(StructMixin):
    data: int = field(ProcessRotateLeft(1, 1, Int16ub))

rp = RotPacket(data=0x1234)
assert RotPacket.parse(rp.build()).build() == rp.build()
```

`ProcessXor` 的 pad 可为 int、bytes 或前序字段表达式，不接受 callable；XOR 是自反变换，parse/build 同操作。`ProcessRotateLeft` 的 `amount`/`group` 不符约束时抛 `RotationError`。`Timestamp` 依赖可选 `arrow`（安装 `pip install 'neoconstruct[timestamp]'`），适合把整数时间戳转为 Arrow 对象，用法见 [api-reference.md](api-reference.md) 与当前测试；未安装时仅 `Timestamp` 不可用。
