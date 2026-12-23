"""BL-06b U-1（有意变化）：包装器内嵌静态 StructRef 的运行期 sizeof 由失败变可算。

`Array.parse`（容量预估）、`Prefixed.parse`、`ByteSwapped` parse/build、
`Hex.parse`（无 fmtstr 时生成格式串）在运行期调用 `inner.sizeof(py, ctx)`；06b 前 `StructRefNode::sizeof` 恒 Err，
06b 后读类**当前** schema 的编译期 `static_size`。本文件用真实 compile + parse/build 验证
结果与字节长度（不仅 sizeof 数值）。

缓存边界（recompile 场景由 Rust 单测覆盖，Python 侧不可观测）：
- 外层 `CompiledSchema.static_size` 是外层编译期缓存，内层重编译后不刷新（既有语义）；
- `StructRefNode::sizeof` 每次读当前 schema，运行期路径立即反映。
- 真实 recompile 的数值断言见 `src/nodes/struct_ref.rs`
  `sizeof_reflects_recompile_while_outer_static_size_stays_cached`；Python 无公共
  `sizeof`/`static_size` 访问器（DEC-15），本文件不做 recompile 断言。
"""

from dataclasses import dataclass
from typing import Any

from neoconstruct import Array, Byte, ByteSwapped, Hex, Int8ub, Prefixed, StructMixin, field


@dataclass
class Inner(StructMixin):
    a: int = field(Byte)
    b: int = field(Byte)


@dataclass
class Outer(StructMixin):
    pre: Any = field(Prefixed(Int8ub, Inner))
    arr: Any = field(Array(3, Inner))


DATA = bytes([2, 1, 2, 3, 4, 5, 6, 7, 8])


def test_u1_prefixed_and_array_over_static_structref_roundtrip():
    pkt = Outer.parse(DATA)
    assert pkt.pre == Inner(a=1, b=2)
    assert pkt.arr == [Inner(3, 4), Inner(5, 6), Inner(7, 8)]
    assert pkt.build() == DATA


def test_u1_byteswapped_over_static_structref_roundtrip():
    """ByteSwapped 包装：运行期 parse/build 依赖 inner.sizeof（2 字节 → 整体字节翻转）。"""

    @dataclass
    class Sw(StructMixin):
        v: Any = field(ByteSwapped(Inner))

    # Inner 为 little-endian 单字节字段：[a, b] 翻转后 a 读到原第二字节。
    pkt = Sw.parse(bytes([1, 2]))
    assert pkt.v == Inner(a=2, b=1)
    assert pkt.build() == bytes([1, 2])
    # 对照：同样数据不经 ByteSwapped。
    assert Inner.parse(bytes([1, 2])) == Inner(a=1, b=2)


def test_u1_hex_over_static_structref_parse_uses_inner_sizeof():
    """Hex(StructRef)：编译期 `inner_node.sizeof(placeholder)` 可算 → 生成 fmtstr；若未提供
    fmtstr，HexNode::parse 运行期调 inner.sizeof(py, ctx)。嵌套静态 StructRef 现可算
    （06b 前两处均 Err）；int/bytes 之外的 inner 透传返回实例。"""

    @dataclass
    class H(StructMixin):
        v: Any = field(Hex(Inner))

    pkt = H.parse(bytes([1, 2]))
    assert pkt.v == Inner(a=1, b=2)
    assert pkt.build() == bytes([1, 2])


def test_u1_array_layout_follows_inner_descriptor_sizes():
    """Array(Const 3, Inner3) 运行期按内层声明布局解析（StructRef 读当前 schema）。"""

    @dataclass
    class Inner3(StructMixin):
        a: int = field(Byte)
        b: int = field(Byte)
        c: int = field(Byte)

    @dataclass
    class Outer3(StructMixin):
        arr: Any = field(Array(3, Inner3))

    data3 = bytes(range(1, 10))
    pkt = Outer3.parse(data3)
    assert pkt.arr == [Inner3(1, 2, 3), Inner3(4, 5, 6), Inner3(7, 8, 9)]
    assert pkt.build() == data3
