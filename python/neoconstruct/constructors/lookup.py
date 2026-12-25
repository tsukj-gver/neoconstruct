# 层/职责：L3 描述符族——lookup。
"""构造器族 ``lookup`` 的公开描述符/工厂定义。"""

from .._internals import EnumIntegerString
from .._normalize import Mismatch, to_mapping
from ._params import (
    _frozenset_param,
    _int_param,
    _lookup_key,
    _reject,
)


__all__ = [
    "EnumDescriptor",
    "Enum",
    "FlagsEnumDescriptor",
    "FlagsEnum",
    "MappingDescriptor",
    "Mapping",
    "OneOfDescriptor",
    "OneOf",
    "NoneOfDescriptor",
    "NoneOf",
]

class EnumDescriptor:
    #: 构造器 ID：Rust 注册表 lookup.enum 的派生视图；分派只按此 ID。。
    __constructor_id__ = "lookup.enum"
    """``Enum(subcon, *merge, **mapping)`` 描述符。

    枚举映射：subcon 整数 ↔ label 字符串（int-convertible）。对应 Python construct
    ``Enum``（core.py L1920）。在 neoconstruct 中实现为 Rust Node（非 AdapterCallback）。

    - parse：inner.parse → decmapping 查 label；命中返回 label（EnumIntegerString），
      未命中返回 EnumInteger(obj)（int 子类，**不报错**）
    - build：obj is int → 直接用；否则查 encmapping；命中 inner.build(raw)，
      未命中 MappingError

    ``_expr_params`` 协议返回空 dict：Enum 自身无表达式参数
    （inner subcon 的表达式由递归处理）。

    :param subcon: 子构造器（描述符，通常是 Int*）。
    :param merge: 合并的 enum.IntEnum 实例（展开为 keyword mapping）。
    :param mapping: label=value 关键字参数（如 one=1, two=2）。
    """

    __slots__ = ("subcon", "decmapping", "encmapping")

    _expr_params = {}

    def __init__(self, subcon, *merge, **mapping):
        """初始化 Enum 描述符。

        :param subcon: 子构造器。
        :param merge: 合并的 enum.IntEnum（展开为 name=value 对）。
        :param mapping: label=value 关键字。
        """
        self.subcon = subcon
        # 展开 merge（enum.IntEnum）到 mapping
        for m in merge:
            if isinstance(m, type) and issubclass(m, int) and hasattr(m, "_member_map_"):
                # enum.IntEnum 类
                for name, val in m._member_map_.items():
                    mapping[name] = int(val)
            elif isinstance(m, dict):
                mapping.update(m)
        # 值归一化为精确 int（IntEnum / int-like 经 __index__），表为精确
        # dict。decmapping 键因此是精确 int，Rust 侧可直接 C 级查找。
        # 构造 decmapping（int → EnumIntegerString）+ encmapping（str → int）
        # 预构造 EnumIntegerString 避免 parse 时调 factory
        self.encmapping = {
            k: _int_param(v, "mapping[{!r}]".format(k), "Enum") for k, v in mapping.items()
        }
        self.decmapping = {
            v: EnumIntegerString.new(v, k) for k, v in self.encmapping.items()
        }

    def __repr__(self):
        return "Enum(subcon={!r}, mapping={!r})".format(
            self.subcon, self.encmapping
        )

def Enum(subcon, *merge, **mapping):
    """创建一个 Enum 描述符。

    枚举映射。对应 Python construct 的 ``Enum``（core.py L1920）。

    使用方式::

        from neoconstruct import Enum, Byte

        e = Enum(Byte, one=1, two=2)
        e.parse(b"\\x01")   # → 'one'（EnumIntegerString，int(obj)==1）
        e.parse(b"\\xff")   # → 255（EnumInteger fallback，不报错）
        e.build("one")     # → b"\\x01"
        e.build(99)        # → b"\\x63"（int 直接用）

    :param subcon: 子构造器（如 ``Byte``、``Int32ub``）。
    :param merge: 合并的 enum.IntEnum 类。
    :param mapping: label=value 关键字参数。
    :return: ``EnumDescriptor`` 实例。
    """
    return EnumDescriptor(subcon, *merge, **mapping)

class FlagsEnumDescriptor:
    #: 构造器 ID：Rust 注册表 lookup.flags_enum 的派生视图；分派只按此 ID。。
    __constructor_id__ = "lookup.flags_enum"
    """``FlagsEnum(subcon, *merge, **flags)`` 描述符。

    标志位枚举：subcon 整数 → dict（每 flag 一 bool）。对应 Python construct
    ``FlagsEnum``（core.py L2018）。

    ``_expr_params`` 协议返回空 dict。

    :param subcon: 子构造器。
    :param merge: 合并的 enum.IntEnum（展开）。
    :param flags: name=value 关键字参数（如 one=1, two=2, four=4）。
    """

    __slots__ = ("subcon", "flags", "encmapping")

    _expr_params = {}

    def __init__(self, subcon, *merge, **flags):
        """初始化 FlagsEnum 描述符。"""
        self.subcon = subcon
        for m in merge:
            if isinstance(m, dict):
                flags.update(m)
        # 值归一化为精确 int，表为精确 dict。
        self.flags = {
            k: _int_param(v, "flags[{!r}]".format(k), "FlagsEnum") for k, v in flags.items()
        }
        self.encmapping = dict(self.flags)

    def __repr__(self):
        return "FlagsEnum(subcon={!r}, flags={!r})".format(self.subcon, self.flags)

def FlagsEnum(subcon, *merge, **flags):
    """创建一个 FlagsEnum 描述符。

    使用方式::

        from neoconstruct import FlagsEnum, Byte

        fe = FlagsEnum(Byte, one=1, two=2, four=4, eight=8)
        fe.parse(b"\\x03")
        # → dict(one=True, two=True, four=False, eight=False)
        #   （全键形态，无内部标记键——与 build 接受的部分键 dict 形态对称）
        fe.build(dict(one=True, two=True))   # → b"\\x03"
        fe.build("one|two")                  # → b"\\x03"
        fe.build(3)                          # → b"\\x03"

    :param subcon: 子构造器。
    :param merge: 合并的 enum.IntEnum。
    :param flags: name=value 关键字。
    :return: ``FlagsEnumDescriptor`` 实例。
    """
    return FlagsEnumDescriptor(subcon, *merge, **flags)

class MappingDescriptor:
    #: 构造器 ID：Rust 注册表 lookup.mapping 的派生视图；分派只按此 ID。。
    __constructor_id__ = "lookup.mapping"
    """``Mapping(subcon, mapping)`` 描述符。

    通用对象映射：subcon 对象 ↔ 任意对象（key/value 任意 hashable）。对应 Python
    construct ``Mapping``（core.py L2112）。与 EnumDescriptor 结构同，但 key/value
    任意，且**无映射时报错**（与 Enum 的"返回 EnumInteger"不同）。

    :param subcon: 子构造器。
    :param mapping: dict（key→value 双向；decmapping 用正向，encmapping 用反向）。
    """

    __slots__ = ("subcon", "decmapping", "encmapping")

    _expr_params = {}

    def __init__(self, subcon, mapping):
        """初始化 Mapping 描述符。

        :param subcon: 子构造器。
        :param mapping: dict（key 是 raw value，value 是 mapped object）。
        """
        self.subcon = subcon
        # 复制为精确 dict（dict 子类 / Mapping 协议 → dict()），
        # 查找键归一化（Enum 成员 → value、int-like → int、str 子类 → str）。
        try:
            mapping = to_mapping(mapping)
        except Mismatch as exc:
            _reject(
                "Mapping", "mapping", "a dict (or a Mapping)", mapping, exc,
                "Pass a dict, e.g. {0: 'a'}.",
            )
        self.decmapping = {_lookup_key(k): v for k, v in mapping.items()}
        # encmapping 反向（mapped object → raw value）
        self.encmapping = {v: _lookup_key(k) for k, v in mapping.items()}

    def __repr__(self):
        return "Mapping(subcon={!r}, decmapping={!r})".format(
            self.subcon, self.decmapping
        )

def Mapping(subcon, mapping):
    """创建一个 Mapping 描述符。

    使用方式::

        from neoconstruct import Mapping, Byte

        x = object()
        m = Mapping(Byte, {0: x})
        m.parse(b"\\x00")     # → x
        m.parse(b"\\xff")     # → MappingError（无映射，与 Enum 不同）
        m.build(x)           # → b"\\x00"

    :param subcon: 子构造器。
    :param mapping: dict（key=raw value，value=mapped object，任意 hashable）。
    :return: ``MappingDescriptor`` 实例。
    """
    return MappingDescriptor(subcon, mapping)

class OneOfDescriptor:
    #: 构造器 ID：Rust 注册表 lookup.one_of 的派生视图；分派只按此 ID。。
    __constructor_id__ = "lookup.one_of"
    """``OneOf(subcon, valids)`` 描述符。

    单值校验：parse/build 校验 inner 结果 ∈ valids。对应 Python construct
    ``OneOf``（core.py L6320）。

    ``_expr_params`` 协议返回空 dict。

    :param subcon: 子构造器。
    :param valids: 合法值集合（list/set/frozenset）。编译期统一转 frozenset 物化。
    """

    __slots__ = ("subcon", "valids")

    _expr_params = {}

    def __init__(self, subcon, valids):
        """初始化 OneOf 描述符。"""
        self.subcon = subcon
        # 编译期统一物化为精确 frozenset（元素归一化），compile.rs
        # 直接复用；原值不再保留（Rust 侧只接受精确集合）。
        self.valids = _frozenset_param(valids, "valids", "OneOf")

    def __repr__(self):
        return "OneOf(subcon={!r}, valids={!r})".format(self.subcon, self.valids)

def OneOf(subcon, valids):
    """创建一个 OneOf 描述符。

    使用方式::

        from neoconstruct import OneOf, Byte

        v = OneOf(Byte, [1, 2, 3])
        v.parse(b"\\x01")   # → 1
        v.parse(b"\\xff")   # → ValidationError

    :param subcon: 子构造器。
    :param valids: 合法值集合（推荐 set/frozenset 以获得最佳性能）。
    :return: ``OneOfDescriptor`` 实例。
    """
    return OneOfDescriptor(subcon, valids)

class NoneOfDescriptor:
    #: 构造器 ID：Rust 注册表 lookup.none_of 的派生视图；分派只按此 ID。。
    __constructor_id__ = "lookup.none_of"
    """``NoneOf(subcon, invalids)`` 描述符。

    排除值校验：parse/build 校验 inner 结果 ∉ invalids。对应 Python construct
    ``NoneOf``（core.py L6342）。

    :param subcon: 子构造器。
    :param invalids: 非法值集合。
    """

    __slots__ = ("subcon", "invalids")

    _expr_params = {}

    def __init__(self, subcon, invalids):
        """初始化 NoneOf 描述符。"""
        self.subcon = subcon
        self.invalids = _frozenset_param(invalids, "invalids", "NoneOf")

    def __repr__(self):
        return "NoneOf(subcon={!r}, invalids={!r})".format(self.subcon, self.invalids)

def NoneOf(subcon, invalids):
    """创建一个 NoneOf 描述符。

    使用方式::

        from neoconstruct import NoneOf, Byte

        v = NoneOf(Byte, [1, 2, 3])
        v.parse(b"\\xff")   # → 255（不在 invalids）
        v.parse(b"\\x01")   # → ValidationError

    :param subcon: 子构造器。
    :param invalids: 非法值集合。
    :return: ``NoneOfDescriptor`` 实例。
    """
    return NoneOfDescriptor(subcon, invalids)


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
EnumDescriptor.__module__ = "neoconstruct._descriptors"
Enum.__module__ = "neoconstruct._descriptors"
FlagsEnumDescriptor.__module__ = "neoconstruct._descriptors"
FlagsEnum.__module__ = "neoconstruct._descriptors"
MappingDescriptor.__module__ = "neoconstruct._descriptors"
Mapping.__module__ = "neoconstruct._descriptors"
OneOfDescriptor.__module__ = "neoconstruct._descriptors"
OneOf.__module__ = "neoconstruct._descriptors"
NoneOfDescriptor.__module__ = "neoconstruct._descriptors"
NoneOf.__module__ = "neoconstruct._descriptors"
