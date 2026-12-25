# 层/职责：L3 描述符族——readonly。
"""构造器族 ``readonly`` 的公开描述符/工厂定义。"""

from .._errors import CompilationError
from .primitive import Bytes
from .._hashalgo import HashAlgo
from .._normalize import (
    Mismatch,
    to_bytes,
    to_float,
    to_int,
)
from ._params import (
    _callable_param,
    _opt_int_param,
    _reject,
)


__all__ = [
    "ConstDescriptor",
    "Const",
    "DefaultDescriptor",
    "Default",
    "CheckDescriptor",
    "Check",
    "TerminatedDescriptor",
    "Terminated",
    "ProbeDescriptor",
    "Probe",
    "ChecksumDescriptor",
    "Checksum",
    "TellDescriptor",
    "Tell",
    "ComputedDescriptor",
    "Computed",
]

def _defines_protocol(cls, name):
    for klass in cls.__mro__:
        if name in klass.__dict__:
            return True
    return False

def _const_value(value):
    """``Const`` 期望值的声明期归一化（R2 MF-1）。

    Enum 成员 → ``.value``；int-like → 精确 int；bytes-like（含 ``__bytes__`` /
    buffer）→ 精确 bytes；float-like → 精确 float；str 子类 → 精确 str；
    精确内置标量/容器与用户自定义 opaque 对象原样保留。无法归一的**内置**
    类型（complex / set / frozenset / range …）→ ``TypeError``。
    """
    import enum

    # 基于真实类型判定，不读实例 __class__（伪装 Enum 的对象不能冒充成员）。
    while issubclass(type(value), enum.Enum):
        value = value.value
    cls = type(value)
    if cls in (int, float, str, bytes, bool, type(None), list, tuple, dict):
        return value
    if issubclass(cls, str):
        return str(value)
    try:
        if issubclass(cls, (int, bytes, bytearray)) or cls is memoryview:
            return to_int(value) if issubclass(cls, int) else to_bytes(value)
        if _defines_protocol(cls, "__index__"):
            return to_int(value)
        if _defines_protocol(cls, "__bytes__") or _defines_protocol(cls, "__buffer__"):
            return to_bytes(value)
        if _defines_protocol(cls, "__float__"):
            return to_float(value)
    except Mismatch as exc:
        _reject("Const", "value", "a str/int/bytes/float scalar, Enum member or opaque object",
                value, exc, "Convert explicitly, e.g. Const(int(x), subcon).")
    if cls.__module__ == "builtins" and cls is not object:
        _reject("Const", "value", "a str/int/bytes/float scalar, Enum member or opaque object",
                value, Mismatch(value, "Const", "unsupported builtin type"),
                "Use a scalar value or a custom object compared by identity/equality.")
    return value

class ConstDescriptor:
    #: 构造器 ID：Rust 注册表 readonly.const 的派生视图；分派只按此 ID。。
    __constructor_id__ = "readonly.const"
    """``Const(value, subcon=None)`` 描述符。

    常量字段：parse 校验子解析结果 == value；build 用 value（忽略 obj）。

    对应 Python construct 的 ``Const``（core.py L2808）。Python 中
    ``Const(b"IHDR")`` 会自动用 ``Bytes(4)`` 作为 subcon（针对 bytes value）。

    - parse：inner.parse → ``obj == value`` 检查 → 不等抛 ``ConstError``
    - build：obj is None 或 obj == value → inner.build(value)；否则 ``ConstError``
    - sizeof：转发 inner.sizeof

    ``_expr_params`` 协议返回空 dict：Const 自身无表达式参数
    （value 是常量对象，subcon 由递归处理）。

    :param value: 期望值（int / bytes / str 等任意 Python 对象）。
    :param subcon: 子构造器（描述符）。None 时根据 value 类型推断。
    """

    __slots__ = ("value", "subcon")

    _expr_params = {}

    def __init__(self, value, subcon=None):
        """初始化 Const 描述符。

        :param value: 期望值。
        :param subcon: 子构造器。None 时根据 value 推断（bytes → Bytes(len)）。
        """
        value = _const_value(value)
        if subcon is None:
            # value 是 bytes 但 subcon 缺省 → Bytes(len(value))
            if isinstance(value, bytes):
                subcon = Bytes(len(value))
            else:
                # value 非 bytes 且 subcon 缺省 → 编译期错误
                raise CompilationError(
                    "Const requires explicit subcon when value is not bytes, "
                    "e.g. Const(255, Int32ub)"
                )
        self.value = value
        self.subcon = subcon

    def __repr__(self):
        return "Const({!r}, subcon={!r})".format(self.value, self.subcon)

def Const(value, subcon=None):
    """创建一个 Const 描述符。

    常量字段。对应 Python construct 的 ``Const``（core.py L2808）。

    使用方式（bytes value，subcon 自动推断）::

        from neoconstruct import Const

        # 等价于 Const(b"IHDR", Bytes(4))
        c = Const(b"IHDR")
        c.parse(b"IHDR")   # → b"IHDR"
        c.parse(b"JPEG")   # → ConstError

    使用方式（int value，显式 subcon）::

        from neoconstruct import Const, Int32ub

        c = Const(255, Int32ub)
        c.build(None)      # → b'\\xff\\x00\\x00\\x00'
        c.build(255)       # → b'\\xff\\x00\\x00\\x00'
        c.build(256)       # → ConstError

    使用方式（Struct 内 magic header）::

        @dataclass
        class PNG(StructMixin):
            magic: bytes = field(Const(b"\\x89PNG\\r\\n\\x1a\\n"))

    :param value: 期望值（任意 Python 对象）。
    :param subcon: 子构造器（None 时根据 value 类型推断）。
    :return: ``ConstDescriptor`` 实例。
    """
    return ConstDescriptor(value, subcon=subcon)

class DefaultDescriptor:
    #: 构造器 ID：Rust 注册表 readonly.default 的派生视图；分派只按此 ID。。
    __constructor_id__ = "readonly.default"
    """``Default(subcon, value)`` 描述符。

    默认值字段：build 时 obj 为 None 则用 value 表达式求值；parse 转发 inner。

    对应 Python construct 的 ``Default``（core.py L3030）。

    - parse：转发 inner.parse
    - build：obj is None → 求值 value ExprProgram → inner.build；否则 inner.build(obj)
    - sizeof：转发 inner.sizeof

    ``_expr_params`` 协议返回 ``{"value": self.value}``：编译期将 value 翻译为
    ExprOp 列表（int 常量也包装为单条 Const，与 Rebuild func 同模式）。

    限制：value 必须是字段表达式
    （FieldRef/ExprRef/int 组合），**不接收 Python callable/lambda**
    （与 Rebuild 同约束）。

    :param subcon: 子构造器（描述符）。
    :param value: 默认值（int 常量或 FieldRef/ExprRef 表达式，**不接受 callable**）。
    """

    __slots__ = ("subcon", "value")

    def __init__(self, subcon, value):
        """初始化 Default 描述符。

        :param subcon: 子构造器。
        :param value: 默认值（int 或 FieldRef/ExprRef）。
        """
        self.subcon = subcon
        self.value = value

    @property
    def _expr_params(self):
        """表达式参数协议（与 RebuildDescriptor._expr_params 同模式）。

        返回 ``{"value": self.value}``。int 常量也走表达式路径（包装为 Const）。
        """
        return {"value": self.value}

    def __repr__(self):
        return "Default({!r}, {!r})".format(self.subcon, self.value)

def Default(subcon, value):
    """创建一个 Default 描述符。

    默认值字段。对应 Python construct 的 ``Default``（core.py L3030）。

    使用方式（常量默认值）::

        from neoconstruct import Default, Byte

        d = Default(Byte, 0)
        d.build(None)    # → b'\\x00'（用默认值 0）
        d.build(5)       # → b'\\x05'（用 obj）

    使用方式（字段引用表达式）::

        @dataclass
        class P(StructMixin):
            count: int = field(Byte)
            padded: int = field(Default(Byte, count))   # padded 默认 = count

        P(count=5).build()         # → b'\\x05\\x05'（padded 用 count）
        P(count=5, padded=9).build()  # → b'\\x05\\x09'（padded 用 obj）

    限制：

    - **不接收 Python callable / lambda**（同 Rebuild）。如传入 callable，
      编译期无法转换为 ExprOp，会报 CompilationError。

    :param subcon: 子构造器。
    :param value: 默认值（int 或 FieldRef/ExprRef 表达式）。
    :return: ``DefaultDescriptor`` 实例。
    """
    return DefaultDescriptor(subcon, value)

class CheckDescriptor:
    #: 构造器 ID：Rust 注册表 readonly.check 的派生视图；分派只按此 ID。。
    __constructor_id__ = "readonly.check"
    """``Check(func)`` 描述符。

    断言检查：parse/build 求值表达式，非真抛 ``CheckError``。sizeof 恒为 0。

    对应 Python construct 的 ``Check``（core.py L3081）。

    **必须作为 RO 字段使用**（``rfield(Check(...))``，与 Computed 同类）。

    ``_expr_params`` 协议返回 ``{"func": self.func}``：编译期将 func 翻译为 ExprOp 列表
    （与 ComputedDescriptor / RebuildDescriptor 同模式）。

    限制：func 必须是字段表达式
    （FieldRef/ExprRef/int 组合），**不接收 Python callable/lambda**
    （与 Rebuild 同约束）。

    :param func: 断言表达式（int 或 FieldRef/ExprRef 组合，**不接受 callable**）。
    """

    __slots__ = ("func",)

    def __init__(self, func):
        """初始化 Check 描述符。

        :param func: 断言表达式（int 或 FieldRef/ExprRef）。
        """
        self.func = func

    @property
    def _expr_params(self):
        """表达式参数协议（与 ComputedDescriptor._expr_params 同模式）。"""
        return {"func": self.func}

    def __repr__(self):
        return "Check({!r})".format(self.func)

def Check(func):
    """创建一个 Check 描述符。

    断言检查。对应 Python construct 的 ``Check``（core.py L3081）。

    使用方式（必须作为 RO 字段，用 ``rfield`` 包装；func 是字段表达式）::

        @dataclass
        class P(StructMixin):
            width: int = field(Byte)
            height: int = field(Byte)
            _check: None = rfield(Check(width * height > 0))

        P.parse(b"\\x02\\x03")   # → P(width=2, height=3)
        # Check(width == 0) 表达式不满足 → CheckError

    限制：

    - **不接收 Python callable / lambda**（同 Computed）。如传入 callable，
      编译期无法转换为 ExprOp，会报 CompilationError。
    - 必须作为 RO 字段使用（``rfield(Check(...))``）。

    :param func: 断言表达式（int 或 FieldRef/ExprRef 组合）。
    :return: ``CheckDescriptor`` 实例。
    """
    return CheckDescriptor(func)

class TerminatedDescriptor:
    #: 构造器 ID：Rust 注册表 readonly.terminated 的派生视图；分派只按此 ID。。
    __constructor_id__ = "readonly.terminated"
    """``Terminated`` 描述符（singleton）。

    EOF 断言：parse 时若 stream 未到 EOF 抛 ``TerminatedError``。
    对应 Python construct 的 ``Terminated``（core.py L4727）。

    主要用于 Struct 末尾校验已消费所有字节（防止解析漏字节）。

    ``_expr_params`` 协议返回空 dict。
    """

    __slots__ = ()

    _expr_params = {}

    def __repr__(self):
        return "Terminated()"

Terminated = TerminatedDescriptor()

class ProbeDescriptor:
    #: 构造器 ID：Rust 注册表 readonly.probe 的派生视图；分派只按此 ID。。
    __constructor_id__ = "readonly.probe"
    """``Probe(into=None, lookahead=None)`` 描述符。

    调试探针：parse/build/sizeof 时打印 path + 可选 stream peek + 可选 context dump。
    对应 Python construct 的 ``Probe``（debug.py L6）。

    ``_expr_params`` 协议返回空 dict：Probe 无表达式参数
    （into 是字段名引用而非 FieldRef/ExprRef 表达式）。

    :param into: 可选字段名（任意类型字段），None 表示打印整个 context。
    :param lookahead: 可选 peek 字节数（int），None 表示不 peek。
    """

    __slots__ = ("into", "lookahead")

    _expr_params = {}

    def __init__(self, into=None, lookahead=None):
        """初始化 Probe 描述符。

        :param into: 可选字段名（str）。
        :param lookahead: 可选 peek 字节数（int）。
        """
        self.into = into
        self.lookahead = _opt_int_param(lookahead, "lookahead", "Probe")

    def __repr__(self):
        return "Probe(into={!r}, lookahead={!r})".format(self.into, self.lookahead)

def Probe(into=None, lookahead=None):
    """创建一个 Probe 描述符。

    调试探针。对应 Python construct 的 ``Probe``（debug.py L6）。

    使用方式（无参数，打印整个 context）::

        @dataclass
        class P(StructMixin):
            a: int = field(Byte)
            _probe: None = rfield(Probe())     # parse 时打印 {a: ...}
            b: int = field(Byte)

    使用方式（指定字段名，打印该字段值）::

        Probe(into="a")    # parse 时打印 P.a 的值

    使用方式（peek stream）::

        Probe(lookahead=4)    # parse 时额外 hex 打印下 4 字节

    与 Python construct 的差异：

    - Python ``Probe(lambda ctx: expr)`` 支持任意 callable。neoconstruct 仅支持
      字段名（``Probe(into="field_name")``），不支持 callable。
    - 用户需要打印复杂表达式结果时，应先用 ``Computed(expr)`` 字段，再 ``Probe(into=...)``。

    :param into: 可选字段名（str），None 表示打印整个 context。
    :param lookahead: 可选 peek 字节数（int），None 表示不 peek。
    :return: ``ProbeDescriptor`` 实例。
    """
    return ProbeDescriptor(into=into, lookahead=lookahead)

class ChecksumDescriptor:
    #: 构造器 ID：Rust 注册表 readonly.checksum 的派生视图；分派只按此 ID。。
    __constructor_id__ = "readonly.checksum"
    """``Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None)`` 描述符。

    校验和节点：parse 校验 hash，build 计算 hash。
    对应 Python construct 的 ``Checksum``（core.py L5532）。

    neoconstruct 扩展双轨方案：

    - **内置哈希路径**（推荐零拷贝）：``HashAlgo`` enum + ``start/end`` 表达式
    - **Python callable 路径**（Python 原版兼容）：callable + ``bytesfunc`` 字段引用

    parse 行为：

    1. ``checksumfield.parse(stream)`` 得到 ``hash1``
    2. 根据 bytes_source 取数据：
       - StreamRange：``stream.slice(start, end)`` 零拷贝切片
       - ContextBytes：``context[bytesfunc]`` 取 bytes 字段
    3. 根据 hashfunc 计算：
       - BuiltinHash：Rust crate 计算（零拷贝）
       - Python callable：FFI 回调计算
    4. ``hash1 == hash2``？等则返回 ``hash1``，不等抛 ``ChecksumError``

    build 行为：计算 ``hash2`` → ``checksumfield.build(hash2)``。

    ``_expr_params`` 协议：StreamRange 模式返回 ``{"start": ..., "end": ...}``；
    ContextBytes 模式返回 ``{}``（bytesfunc 是字段名引用，不需要表达式编译）。

    :param checksumfield: 校验字段（描述符，通常 ``Bytes(32)`` / ``Bytes(64)``）。
    :param hashfunc: ``HashAlgo`` enum（推荐）或 Python callable（兼容）。
    :param bytesfunc: ContextBytes 模式的字段名（str）。
    :param start: StreamRange 模式的起始偏移（int 或 FieldRef/ExprRef）。
    :param end: StreamRange 模式的结束偏移（int 或 FieldRef/ExprRef）。
    """

    __slots__ = ("checksumfield", "hashfunc", "bytesfunc", "start", "end")

    def __init__(self, checksumfield, hashfunc, bytesfunc=None, start=None, end=None):
        """初始化 Checksum 描述符。

        :param checksumfield: 校验字段描述符。
        :param hashfunc: HashAlgo enum 或 callable。
        :param bytesfunc: ContextBytes 字段名（str）。
        :param start: StreamRange 起始偏移。
        :param end: StreamRange 结束偏移。
        """
        self.checksumfield = checksumfield
        # hashfunc 必须是 HashAlgo 成员或 callable（不调用）。
        if not isinstance(hashfunc, HashAlgo):
            _callable_param(hashfunc, "hashfunc", "Checksum")
        self.hashfunc = hashfunc
        self.bytesfunc = bytesfunc
        self.start = start
        self.end = end

        # 校验：bytesfunc 与 start/end 必须二选一
        if bytesfunc is None and (start is None or end is None):
            raise CompilationError(
                "Checksum requires either bytesfunc (ContextBytes mode) "
                "or both start and end (StreamRange mode)"
            )
        if bytesfunc is not None and (start is not None or end is not None):
            raise CompilationError(
                "Checksum bytesfunc and start/end are mutually exclusive"
            )

    @property
    def _expr_params(self):
        """表达式参数协议。

        StreamRange 模式：返回 ``{"start": ..., "end": ...}`` 编译为 ExprOp 列表。
        ContextBytes 模式：返回 ``{}``（bytesfunc 是字段名引用，不编译）。
        """
        if self.start is not None and self.end is not None:
            return {"start": self.start, "end": self.end}
        return {}

    @property
    def bytesfunc_name(self):
        """ContextBytes 模式：返回字段名（供 compile.rs 读取）。"""
        return self.bytesfunc

    @property
    def start_expr(self):
        """StreamRange 模式：返回 start 表达式（供 compile.rs hasattr 检测）。"""
        return self.start

    @property
    def end_expr(self):
        """StreamRange 模式：返回 end 表达式（供 compile.rs hasattr 检测）。"""
        return self.end

    def __repr__(self):
        return "Checksum(checksumfield={!r}, hashfunc={!r})".format(
            self.checksumfield, self.hashfunc
        )

def Checksum(checksumfield, hashfunc, bytesfunc=None, start=None, end=None):
    """创建一个 Checksum 描述符。

    校验和节点。对应 Python construct 的 ``Checksum``（core.py L5532）。

    使用方式（HashAlgo + StreamRange，零拷贝推荐）::

        from neoconstruct import (
            StructMixin, Bytes, Tell, Checksum, HashAlgo, rfield, field
        )
        from dataclasses import dataclass

        @dataclass
        class Packet(StructMixin):
            start: int = rfield(Tell())                       # 标记起始
            data: bytes = field(Bytes(16))                    # 被校验数据
            end: int = rfield(Tell())                         # 标记结束
            checksum: bytes = rfield(Checksum(Bytes(32), HashAlgo.SHA256, start, end))

    使用方式（Python callable + ContextBytes 兼容）::

        import hashlib
        from neoconstruct import RawCopy

        @dataclass
        class Packet(StructMixin):
            fields: dict = field(RawCopy(Bytes(16)))
            checksum: bytes = field(Checksum(
                Bytes(32),
                lambda d: hashlib.sha256(d).digest(),
                bytesfunc="fields",   # 引用 RawCopy dict 的 "data" 字段
            ))

    限制：

    - **bytesfunc 不支持 lambda**（与 Rebuild 同约束）。
    - **HashAlgo 未知值编译期拒绝**。
    - **CRC32/Adler32 返回 big-endian 4 字节**（对齐 ``to_bytes(4, 'big')`` 习惯）。

    :param checksumfield: 校验字段描述符。
    :param hashfunc: ``HashAlgo`` enum（推荐）或 Python callable（兼容）。
    :param bytesfunc: ContextBytes 模式的字段名（str）。
    :param start: StreamRange 模式的起始偏移（int 或 FieldRef/ExprRef）。
    :param end: StreamRange 模式的结束偏移（int 或 FieldRef/ExprRef）。
    :return: ``ChecksumDescriptor`` 实例。
    """
    return ChecksumDescriptor(
        checksumfield, hashfunc, bytesfunc=bytesfunc, start=start, end=end
    )

class TellDescriptor:
    #: 构造器 ID：Rust 注册表 ``readonly.tell`` 的派生视图；分派只按此 ID。
    __constructor_id__ = "readonly.tell"
    """记录当前流位置的描述符。无参数。

    使用方式：``rfield(Tell())``。

    对应 Python construct 的 ``Tell``。parse 时返回当前流位置，
    build 时位置由字段值 resolve 直接取流位置（不入流）。

    ``_expr_params`` 协议返回空 dict：Tell 无表达式参数。
    """

    __slots__ = ()

    # 类级别常量（协议实现：无表达式参数）。
    _expr_params = {}

    def __repr__(self):
        return "Tell()"

def Tell():
    """创建一个 Tell 描述符。

    使用方式::

        @dataclass
        class Packet(StructMixin):
            start: int = rfield(Tell())
            count: int = field(Int8ub)
            end: int = rfield(Tell())

    :return: ``TellDescriptor`` 实例。
    """
    return TellDescriptor()

class ComputedDescriptor:
    #: 构造器 ID：Rust 注册表 ``readonly.computed`` 的派生视图；分派只按此 ID。
    __constructor_id__ = "readonly.computed"
    """从表达式计算值的描述符。

    使用方式：``rfield(Computed(end - start))``。

    对应 Python construct 的 ``Computed``。parse 时通过表达式 VM 求值，
    build 时由字段值 resolve 调用同样的求值逻辑。

    ``_expr_params`` 协议返回 ``{"func": <expr>}``：编译期将 expr
    （``_FieldDescriptor`` / ``_ExprRef``）翻译为 ExprOp 指令列表，
    作为该描述符的 func 站点程序传给 Rust。
    """

    __slots__ = ("expr",)

    def __init__(self, expr):
        """初始化 Computed 描述符。

        :param expr: 计算表达式（``_FieldDescriptor`` / ``_ExprRef``）。
            必须是引用当前 Struct 前序字段的表达式，求值结果为整数。
        """
        self.expr = expr

    @property
    def _expr_params(self):
        return {"func": self.expr}

    def __repr__(self):
        return "Computed({!r})".format(self.expr)

def Computed(expr):
    """创建一个 Computed 描述符。

    使用方式::

        @dataclass
        class Packet(StructMixin):
            start: int = rfield(Tell())
            end: int = rfield(Tell())
            size: int = rfield(Computed(end - start))

    :param expr: 计算表达式（FieldRef/ExprRef）。
    :return: ``ComputedDescriptor`` 实例。
    """
    return ComputedDescriptor(expr)


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
ConstDescriptor.__module__ = "neoconstruct._descriptors"
Const.__module__ = "neoconstruct._descriptors"
DefaultDescriptor.__module__ = "neoconstruct._descriptors"
Default.__module__ = "neoconstruct._descriptors"
CheckDescriptor.__module__ = "neoconstruct._descriptors"
Check.__module__ = "neoconstruct._descriptors"
TerminatedDescriptor.__module__ = "neoconstruct._descriptors"
ProbeDescriptor.__module__ = "neoconstruct._descriptors"
Probe.__module__ = "neoconstruct._descriptors"
ChecksumDescriptor.__module__ = "neoconstruct._descriptors"
Checksum.__module__ = "neoconstruct._descriptors"
TellDescriptor.__module__ = "neoconstruct._mixin"
Tell.__module__ = "neoconstruct._mixin"
ComputedDescriptor.__module__ = "neoconstruct._mixin"
Computed.__module__ = "neoconstruct._mixin"
