# neoconstruct 完整示例

> 回 [入口 SKILL](../SKILL.md) · 模式拆解在 [cookbook.md](cookbook.md) · 排错在 [pitfalls.md](pitfalls.md) / [debugging.md](debugging.md)

这些是教学用的可运行协议样例，覆盖固定结构、BitStruct、条件分派、校验和、变长数组、嵌套和记录边界。它们不是完整协议栈：真实协议还要补 padding、全部类型、校验算法与异常处理。每个代码块独立运行，不依赖上一块的定义。**当前已确认的已知问题/限制（表达式透传、异常子类、Context 快照等）见 [docs/api/known-issues.md](../../../docs/api/known-issues.md)；示例不代表任意组合都受支持。**

## 1. 简单：三字节定长 Header

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Int16ub

@dataclass
class Header(StructMixin):
    magic: int = field(Int16ub)
    version: int = field(Int8ub)
    msg_type: int = field(Int8ub)

h = Header(magic=0xCAFE, version=1, msg_type=2)
assert Header.parse(h.build()) == h
```

## 2. IPv4 报文头（BitStruct + 多个子结构 + 中间 checksum）

RFC 791 的最小 20 字节 IPv4 头。Version/IHL、DSCP/ECN、Flags/FragmentOffset 分别是位域；头校验和在 offset 10-11，但它覆盖的是整个 20 字节头（包含后面字段），因此此例保留普通 `Bytes(2)`，由外部函数校验/填充，而不是用 `Checksum(start/end)`（构建 checksum 时未来字节还没写出）。

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, BitStructMixin, field, BitsInteger, Bit,
    Bytes, Int8ub, Int16ub, Int32ub,
)

@dataclass
class VersionIHL(BitStructMixin):
    """4 bit version + 4 bit IHL = 1 字节。"""
    version: int = field(BitsInteger(4))
    ihl: int = field(BitsInteger(4))

@dataclass
class DSCPECN(BitStructMixin):
    """6 bit DSCP + 2 bit ECN = 1 字节。"""
    dscp: int = field(BitsInteger(6))
    ecn: int = field(BitsInteger(2))

@dataclass
class FlagsFragment(BitStructMixin):
    """3 bit flags + 13 bit fragment offset = 2 字节。"""
    reserved: int = field(Bit())
    df: int = field(Bit())    # Don't Fragment
    mf: int = field(Bit())    # More Fragments
    fragment_offset: int = field(BitsInteger(13))

@dataclass
class IPv4Header(StructMixin):
    version_ihl: VersionIHL = field(VersionIHL)
    dscp_ecn: DSCPECN = field(DSCPECN)
    total_length: int = field(Int16ub)
    identification: int = field(Int16ub)
    flags_fragment: FlagsFragment = field(FlagsFragment)
    ttl: int = field(Int8ub)
    protocol: int = field(Int8ub)
    # 校验和在协议中间：保留原始 2 字节，由完整头的 Python 函数计算/验证。
    checksum: bytes = field(Bytes(2))
    source_addr: int = field(Int32ub)
    dest_addr: int = field(Int32ub)

import struct
# Version=4, IHL=5, DSCP=0, ECN=0, total_length=20, id=0, flags=0, frag=0,
# ttl=64, protocol=6, checksum=0, src=10.0.0.1, dst=10.0.0.2
raw = bytes([0x45, 0x00]) + struct.pack(">HH", 20, 0) + b"\x00\x00"
raw += bytes([64, 6, 0, 0]) + struct.pack(">II", 0x0A000001, 0x0A000002)

parsed = IPv4Header.parse(raw)
assert parsed.version_ihl.version == 4
assert parsed.version_ihl.ihl == 5
assert parsed.ttl == 64 and parsed.protocol == 6
assert parsed.build() == raw

def ipv4_header_checksum(header: bytes) -> bytes:
    """对已有16位校验和位的20字节头计算 RFC 1071 反码和。"""
    if len(header) != 20:
        raise ValueError("this helper only handles the minimal 20-byte header")
    words = [int.from_bytes(header[i:i + 2], "big") for i in range(0, 20, 2)]
    words[5] = 0  # 先把 checksum 字段置零
    total = sum(words)
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return (~total & 0xFFFF).to_bytes(2, "big")

checksum = ipv4_header_checksum(raw)
checked_raw = raw[:10] + checksum + raw[12:]
assert checksum != b"\x00\x00"
assert ipv4_header_checksum(checked_raw) == checksum
checked = IPv4Header.parse(checked_raw)
assert checked.checksum == checksum and checked.build() == checked_raw
```

真实使用时可按需补一个包装函数填/验 checksum，再 `IPv4Header.parse`；不要把 BitStruct 的 `parsed.version_ihl.version` 期望直接放进父 Struct 的表达式（跨层不可用）。

## 3. Modbus RTU：条件分派 + CRC16

`Address(1B) + FunctionCode(1B) + Data(变长) + CRC16(2B LE)`。Switch 按 function_code 选择 payload；`Array(quantity, Int16ub)` 表示寄存器列表；Checksum + Tell 自动计算/校验。

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, rfield, Int8ub, Int16ub, Bytes,
    Array, Switch, Tell, Checksum, ChecksumError,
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
class ReadHoldingReq(StructMixin):
    starting_address: int = field(Int16ub)
    quantity: int = field(Int16ub)

@dataclass
class WriteSingleReq(StructMixin):
    register_address: int = field(Int16ub)
    register_value: int = field(Int16ub)

@dataclass
class WriteMultiReq(StructMixin):
    starting_address: int = field(Int16ub)
    quantity: int = field(Int16ub)
    byte_count: int = field(Int8ub)
    values: list = field(Array(quantity, Int16ub))

@dataclass
class ModbusRTUFrame(StructMixin):
    body_start: int = rfield(Tell())
    address: int = field(Int8ub)
    function_code: int = field(Int8ub)
    payload: object = field(Switch(function_code, {
        0x01: ReadHoldingReq,
        0x03: ReadHoldingReq,
        0x06: WriteSingleReq,
        0x10: WriteMultiReq,
    }))
    body_end: int = rfield(Tell())
    crc: bytes = rfield(
        Checksum(Bytes(2), crc16_modbus, start=body_start, end=body_end)
    )

# 真实 Modbus 示例：slave=0x11, FC=0x03, addr=0x006B, qty=0x0003
spec_data = bytes([0x11, 0x03, 0x00, 0x6B, 0x00, 0x03, 0x76, 0x87])
parsed = ModbusRTUFrame.parse(spec_data)
assert parsed.address == 0x11 and parsed.function_code == 0x03
assert isinstance(parsed.payload, ReadHoldingReq)
assert parsed.payload.starting_address == 0x006B
assert parsed.payload.quantity == 0x0003
assert parsed.crc == bytes([0x76, 0x87])
assert parsed.build() == spec_data

tampered = spec_data[:-1] + bytes([spec_data[-1] ^ 0xFF])
try:
    ModbusRTUFrame.parse(tampered)
except ChecksumError:
    pass
else:
    raise AssertionError("expected ChecksumError")
```

## 4. IEC 60870-5-104 APCI：Peek + Computed + Switch

Start(0x68) + Length(1B) + 4 字节控制域。控制域第一个字节 CF1 的 bit0/bit1 决定 I/S/U 格式：I 格式含跨字节的 15-bit send_seq/recv_seq；S 格式有固定 CF1=0x01 等；U 格式有固定零字节。这里用 `Peek` 预读 CF1（不消费），`Computed` 算 frame_type（0=I, 1=S, 3=U），再 `Switch` 分派到各自的 Struct。

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, field, rfield, Int8ub, Const, Computed, Peek, Switch,
)

@dataclass
class IFormatControl(StructMixin):
    cf1: int = field(Int8ub)
    cf2: int = field(Int8ub)
    cf3: int = field(Int8ub)
    cf4: int = field(Int8ub)
    send_seq: int = rfield(Computed((cf2 << 7) | (cf1 >> 1)))
    recv_seq: int = rfield(Computed((cf4 << 7) | (cf3 >> 1)))

@dataclass
class SFormatControl(StructMixin):
    cf1: int = field(Const(0x01, Int8ub))   # Const(value, subcon)
    cf2: int = field(Const(0x00, Int8ub))
    cf3: int = field(Int8ub)
    cf4: int = field(Int8ub)
    recv_seq: int = rfield(Computed((cf4 << 7) | (cf3 >> 1)))

@dataclass
class UFormatControl(StructMixin):
    cf1: int = field(Int8ub)
    cf2: int = field(Const(0x00, Int8ub))
    cf3: int = field(Const(0x00, Int8ub))
    cf4: int = field(Const(0x00, Int8ub))

@dataclass
class APCI(StructMixin):
    start: bytes = field(Const(b"\x68"))     # bytes 常量自动推断 Bytes(1)
    apdu_length: int = field(Int8ub)
    cf1_peek: int = field(Peek(Int8ub))      # 预读不消费
    frame_type: int = rfield(Computed(
        (cf1_peek & 1) * (1 + 2 * ((cf1_peek >> 1) & 1))
    ))
    control_field: object = field(Switch(frame_type, {
        0: IFormatControl,
        1: SFormatControl,
        3: UFormatControl,
    }))

# U-format: STARTDT act = 68 04 07 00 00 00
u_data = b"\x68\x04\x07\x00\x00\x00"
u = APCI.parse(u_data)
assert u.frame_type == 3 and isinstance(u.control_field, UFormatControl)
assert u.control_field.cf1 == 0x07 and u.build() == u_data

# S-format: 68 04 01 00 00 00
s = APCI.parse(b"\x68\x04\x01\x00\x00\x00")
assert s.frame_type == 1 and isinstance(s.control_field, SFormatControl)

# I-format: 68 04 02 00 04 00 -> send_seq=1, recv_seq=2
i = APCI.parse(b"\x68\x04\x02\x00\x04\x00")
assert i.frame_type == 0 and isinstance(i.control_field, IFormatControl)
assert i.control_field.send_seq == 1 and i.control_field.recv_seq == 2
assert i.build() == b"\x68\x04\x02\x00\x04\x00"
```

`Peek` 不消费，因此 control_field 解析时仍会从 CF1 开始读。这里 `Peek` 是 `field()` 的写法；当前 `rfield(Peek(...))` 也可用。若该帧类型由实际消费的前序字段决定，可直接 `Switch(cf, ...)`，无需 Peek。

## 5. CAN 2.0：BitStruct + 变长数据

CAN 标识符的 32 位布局（本例与 SocketCAN `can_id_t` 位段一致：1 err + 1 rtr + 1 eff + 18 ext_id_low + 11 std_id）。DLC 后数据长度 `Bytes(dlc)`。标准/扩展帧的完整 29-bit 标识符在 Python 层按 `eff` 重组，因为表达式不能跨层引用 `can_id.eff`。

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, BitStructMixin, field, Bit, BitsInteger, Bytes, Int8ub,
)

@dataclass
class CANIdentifier(BitStructMixin):
    err: int = field(Bit())                    # bit 31
    rtr: int = field(Bit())                    # bit 30
    eff: int = field(Bit())                    # bit 29（1=扩展帧）
    ext_id_low: int = field(BitsInteger(18))   # 扩展 ID 中段
    std_id: int = field(BitsInteger(11))       # 标准 ID 或扩展 ID 低位

@dataclass
class CANFrame(StructMixin):
    can_id: CANIdentifier = field(CANIdentifier)
    dlc: int = field(Int8ub)
    data: bytes = field(Bytes(dlc))

# 标准帧：ID=0x123, DLC=0
std_data = bytes([0x00, 0x00, 0x01, 0x23, 0x00])
parsed = CANFrame.parse(std_data)
assert parsed.can_id.eff == 0
assert parsed.can_id.std_id == 0x123
assert parsed.dlc == 0 and parsed.data == b""
assert parsed.build() == std_data

def decode_identifier(can_id: CANIdentifier) -> int:
    if can_id.eff:
        return (can_id.ext_id_low << 11) | can_id.std_id
    return can_id.std_id

def encode_identifier(identifier: int, eff: bool) -> int:
    if eff:
        std_part = identifier & 0x7FF
        ext_part = (identifier >> 11) & 0x3FFFF
    else:
        std_part = identifier
        ext_part = 0
    return ((1 if eff else 0) << 29) | (ext_part << 11) | std_part

assert decode_identifier(parsed.can_id) == 0x123

# 扩展帧：29-bit ID=0x1234567, DLC=8, data=AA*8
raw_id = encode_identifier(0x1234567, eff=True)
ext_data = raw_id.to_bytes(4, "big") + b"\x08" + b"\xAA" * 8
ext = CANFrame.parse(ext_data)
assert ext.can_id.eff == 1 and ext.dlc == 8 and ext.data == b"\xAA" * 8
assert decode_identifier(ext.can_id) == 0x1234567
assert ext.build() == ext_data
```

不要把 `Computed(can_id.eff)` 放进 `CANFrame`；表达式只读同层前序字段。若需要 `eff` 参与后续结构长度/分支，可把该位作为父层字段或 `Peek` 预读后计算，或 parse 后处理。

## 6. SCTP：GreedyRange + Prefixed + Switch + 变长字段 + 手算校验和位置

SCTP Common Header 为 12 字节：src_port、dst_port、verify_tag、checksum、chunks。每个 chunk 是 `Int16ub length` 后跟 `type(1B)+flags(1B)+value`，`length` **包含自身 2 字节**（`includelength=True`）。DATA chunk 的 flags 低位是 U/B/E；ABORT 的 flags 位含义不同，所以这里把 `flags_raw` 保留为 Int8ub，parse 后再用对应 BitStruct 解码。

注意：SCTP 的 CRC32c checksum 在 common header 中间（offset 8-11），且覆盖整个包；下面先放 `Bytes(4)` 占位，由外部 CRC32c 函数在完整组帧后填/验（真实代码请用正确的 CRC32c 算法和字节序；这里不假装已实现校验）。

```python
from dataclasses import dataclass
from neoconstruct import (
    StructMixin, BitStructMixin, field,
    Int8ub, Int16ub, Int32ub, Bytes, GreedyBytes,
    Bit, BitsInteger,
    Prefixed, GreedyRange, Switch,
)

@dataclass
class DataChunkFlags(BitStructMixin):
    """DATA flags：5 reserved + U + B + E。"""
    reserved: int = field(BitsInteger(5))
    u: int = field(Bit())
    b: int = field(Bit())
    e: int = field(Bit())

@dataclass
class DataChunkValue(StructMixin):
    tsn: int = field(Int32ub)
    stream_id: int = field(Int16ub)
    stream_seq: int = field(Int16ub)
    ppid: int = field(Int32ub)
    user_data: bytes = field(GreedyBytes)    # 读到 Prefixed 子流末尾

@dataclass
class AbortChunkValue(StructMixin):
    error_causes: bytes = field(GreedyBytes)

@dataclass
class ChunkInner(StructMixin):
    chunk_type: int = field(Int8ub)
    flags_raw: int = field(Int8ub)   # 动态位域：保留 raw
    value: object = field(Switch(chunk_type, {
        0: DataChunkValue,
        6: AbortChunkValue,
    }))

@dataclass
class SCTPPacket(StructMixin):
    src_port: int = field(Int16ub)
    dst_port: int = field(Int16ub)
    verify_tag: int = field(Int32ub)
    checksum: bytes = field(Bytes(4))         # CRC32c 占位，外部填写/验证
    chunks: list = field(GreedyRange(
        Prefixed(Int16ub, ChunkInner, includelength=True)
    ))

# DATA chunk：type=0, flags B|E=0x03；value=4+2+2+4+5=17 字节；再加 type/flags(2) 和 length(2) -> 21
data_chunk = ChunkInner(
    chunk_type=0,
    flags_raw=0x03,
    value=DataChunkValue(
        tsn=1, stream_id=0, stream_seq=0, ppid=0, user_data=b"hello",
    ),
)
packet = SCTPPacket(
    src_port=1234, dst_port=5678, verify_tag=0,
    checksum=b"\x00\x00\x00\x00",
    chunks=[data_chunk],
)
built = packet.build()
assert built.startswith(
    b"\x04\xD2\x16\x2E\x00\x00\x00\x00\x00\x00\x00\x00\x00\x15\x00\x03"
)
parsed = SCTPPacket.parse(built)
assert len(parsed.chunks) == 1
assert isinstance(parsed.chunks[0].value, DataChunkValue)
assert parsed.chunks[0].value.tsn == 1
assert parsed.chunks[0].value.user_data == b"hello"
assert parsed.build() == built

# parse 后按上下文解码动态 flags
flags = DataChunkFlags.parse(bytes([parsed.chunks[0].flags_raw]))
assert flags.b == 1 and flags.e == 1
```

这里的关键组合：

- `GreedyRange(Prefixed(Int16ub, ChunkInner, includelength=True))`：一条 record 自带长度，循环到流末尾；`Prefixed` 会隔离子流，内部 `GreedyBytes` 不会越界。
- `Switch(chunk_type, {...})`：按 chunk type 分派不同 value 结构；若想允许未知类型继续读，可在 `Switch` 加 `default=GreedyBytes`（并确保它消费剩余子流）。
- `includelength=True`：SCTP chunk length 包含 `lengthfield` 自身（以及 type/flags/value）；计算出的子流长度是 `length - 2`。
- 动态 flags：静态 `BitStructMixin` 不能按运行时 type 切换形状。保留 `flags_raw`，parse 后 `DataChunkFlags.parse(bytes([raw]))`；build 时保留 raw 或由对应 BitStruct 编回。
- 中间 checksum：`Checksum` 的 `start/end` 模式要求切片在写 checksum 时已存在；这里先放 `Bytes(4)`，由外层完整组帧后填写/校验。真实实现应加上 CRC32c 计算与验证。
