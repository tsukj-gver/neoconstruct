# 层/职责：L3 描述符族——struct。
"""构造器族 ``struct`` 的公开描述符/工厂定义。"""

from ._params import _int_param, _is_expression


__all__ = [
    "UnionDescriptor",
    "Union",
    "SequenceDescriptor",
    "Sequence",
    "Renamed",
    "NamedTupleDescriptor",
    "NamedTuple",
]

class UnionDescriptor:
    #: 构造器 ID：Rust 注册表 struct.union 的派生视图；分派只按此 ID。。
    __constructor_id__ = "struct.union"
    """``Union(parsefrom, *subcons, **subconskw)`` 描述符。

    联合体：多视角 parse（每 subcon 独立 parse 后回退到 fallback）。对应 Python
    construct ``Union``（core.py L3641）。

    :param parsefrom: None / int / str / 表达式（不支持 callable）。
    :param subcons: 位置 subcons（匿名，按顺序）。
    :param subconskw: 关键字 subcons（命名，写入 obj dict）。
    """

    __slots__ = ("parsefrom", "subcons")

    _expr_params = {}

    def __init__(self, parsefrom, *subcons, **subconskw):
        """初始化 Union 描述符。

        BL-03b：``parsefrom`` 为 None / str / 表达式时原样保留；否则按 int 归一化。
        """
        if isinstance(parsefrom, (str, type(None))) or _is_expression(parsefrom):
            self.parsefrom = parsefrom
        else:
            self.parsefrom = _int_param(parsefrom, "parsefrom", "Union")
        # 合并位置 + 关键字（关键字 subcon 用 Renamed 包装标记）
        merged = list(subcons)
        for name, sc in subconskw.items():
            merged.append(Renamed(name, sc))
        self.subcons = merged

    def __repr__(self):
        return "Union(parsefrom={!r}, subcons={!r})".format(self.parsefrom, self.subcons)

def Union(parsefrom, *subcons, **subconskw):
    """创建一个 Union 描述符。

    使用方式::

        from neoconstruct import Union, Bytes, Int32ub

        d = Union(None, raw=Bytes(8), ints=Int32ub[2])
        d.parse(b"12345678")
        # → dict(raw=b"12345678", ints=[825373492, 892745528])
        # stream 留在 fallback（位置 0）

        d2 = Union(0, raw=Bytes(8))
        d2.parse(b"12345678")  # stream seek 到 forwards[0]=8

    :param parsefrom: None / int / str / 表达式（不支持 callable）。
    :param subcons: 位置 subcons。
    :param subconskw: 命名 subcons（关键字）。
    :return: ``UnionDescriptor`` 实例。
    """
    return UnionDescriptor(parsefrom, *subcons, **subconskw)

class SequenceDescriptor:
    #: 构造器 ID：Rust 注册表 struct.sequence 的派生视图；分派只按此 ID。。
    __constructor_id__ = "struct.sequence"
    """``Sequence(*subcons, **subconskw)`` 描述符。

    位置序字段序列：parse 产出 list（按 subcons 顺序）。对应 Python construct
    ``Sequence``（core.py L2329）。

    :param subcons: 位置 subcons。
    :param subconskw: 命名 subcons（以 Renamed 包装，名字写入 child_ctx）。
    """

    __slots__ = ("subcons",)

    _expr_params = {}

    def __init__(self, *subcons, **subconskw):
        """初始化 Sequence 描述符。"""
        merged = list(subcons)
        for name, sc in subconskw.items():
            merged.append(Renamed(name, sc))
        self.subcons = merged

    def __repr__(self):
        return "Sequence(subcons={!r})".format(self.subcons)

def Sequence(*subcons, **subconskw):
    """创建一个 Sequence 描述符。

    使用方式::

        from neoconstruct import Sequence, Byte, Bytes, GreedyBytes

        d = Sequence(Byte, Bytes(2))
        d.parse(b"\\x01AB")   # → [1, b"AB"]
        d.build([1, b"AB"])   # → b"\\x01AB"

        # 命名字段（写入 child_ctx）
        d2 = Sequence(count=Byte, data=GreedyBytes)
        d2.parse(b"\\x03ABC")   # → [3, b"ABC"]

    **RO 字段 build 输入约定**：含 RO 字段（Check/Computed/Tell 等）的 build，
    RO 字段不从 list 取值（走 ValueKind resolve），list 不含 RO 字段占位。

    :param subcons: 位置 subcons。
    :param subconskw: 命名 subcons。
    :return: ``SequenceDescriptor`` 实例。
    """
    return SequenceDescriptor(*subcons, **subconskw)

class Renamed:
    """命名包装器：为匿名 subcon 添加字段名（用于 Union / Sequence / FocusedSeq）。

    对应 Python construct 的 ``Renamed``（core.py L2014），但 neoconstruct 中
    仅用于 Union / Sequence / FocusedSeq 的字段命名（不作为通用 Adapter）。

    通过 ``Renamed(name, subcon)`` 直接创建（Sequence 也可用关键字参数
    ``Sequence(name=subcon)``，内部等价包装为 Renamed）。

    :param name: 字段名（str）。
    :param subcon: 被包装的子构造器。
    """
    #: 构造器 ID：Rust 注册表 struct.renamed 的派生视图；分派只按此 ID。。
    __constructor_id__ = "struct.renamed"

    __slots__ = ("name", "subcon")

    def __init__(self, name, subcon):
        """初始化 Renamed 包装器。

        :param name: 字段名（str）。
        :param subcon: 被包装的子构造器。
        """
        self.name = name
        self.subcon = subcon

    def __repr__(self):
        return "{!r} / {!r}".format(self.name, self.subcon)

class NamedTupleDescriptor:
    #: 构造器 ID：Rust 注册表 struct.named_tuple 的派生视图；分派只按此 ID。。
    __constructor_id__ = "struct.named_tuple"
    """``NamedTuple(tuplename, tuplefields, subcon)`` 描述符。

    NamedTuple 包装：把 inner（Struct/Sequence/Array/GreedyRange）结果转为
    collections.namedtuple 实例。对应 Python construct ``NamedTuple``（core.py L3381）。

    **inner 容器校验（编译期 fail-fast）**：inner 非 Struct/Sequence/Array/
    GreedyRange 类容器时，类创建（``__init_subclass__``）阶段即抛
    ``CompilationError``——非容器 inner 无法按名/按位提取字段，属静态可
    判定的误用，不延迟到 parse 期。

    :param tuplename: namedtuple 名称（str）。
    :param tuplefields: 字段名（str 空格分隔 或 list）。
    :param subcon: 子构造器（必须是 Struct/Sequence/Array/GreedyRange）。
    """

    __slots__ = ("tuplename", "tuplefields", "subcon")

    _expr_params = {}

    def __init__(self, tuplename, tuplefields, subcon):
        """初始化 NamedTuple 描述符。"""
        self.tuplename = tuplename
        self.tuplefields = tuplefields
        self.subcon = subcon

    def __repr__(self):
        return "NamedTuple(tuplename={!r}, tuplefields={!r}, subcon={!r})".format(
            self.tuplename, self.tuplefields, self.subcon
        )

def NamedTuple(tuplename, tuplefields, subcon):
    """创建一个 NamedTuple 描述符。

    使用方式（原版 construct 写法，Struct 作 subcon）::

        from construct import NamedTuple, Struct, Int8ub

        coord = NamedTuple("coord", "x y", Struct(x=Int8ub, y=Int8ub))
        coord.parse(b"\\x01\\x02")   # → coord(x=1, y=2)
        coord.build(coord_nt)       # → b"\\x01\\x02"

    **已知 parity 差异**：NamedTuple over Struct 时，neoconstruct 只传
    tuplefields 命名的字段（忽略实例 __dict__ 中其他字段）；Python ``factory(**obj)``
    传 Container 所有字段，多余字段报 TypeError。neoconstruct 更宽松。

    :param tuplename: namedtuple 名称。
    :param tuplefields: 字段名（str 空格分隔或 list）。
    :param subcon: 子构造器（Struct/Sequence/Array/GreedyRange）。
    :return: ``NamedTupleDescriptor`` 实例。
    """
    return NamedTupleDescriptor(tuplename, tuplefields, subcon)


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
UnionDescriptor.__module__ = "neoconstruct._descriptors"
Union.__module__ = "neoconstruct._descriptors"
SequenceDescriptor.__module__ = "neoconstruct._descriptors"
Sequence.__module__ = "neoconstruct._descriptors"
Renamed.__module__ = "neoconstruct._descriptors"
NamedTupleDescriptor.__module__ = "neoconstruct._descriptors"
NamedTuple.__module__ = "neoconstruct._descriptors"
