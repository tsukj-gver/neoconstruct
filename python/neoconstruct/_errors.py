# 层/职责：共享异常契约 + L7 —— Python 异常层次（各层共享）与 `CALL_SITES` 表（与 Rust `CallSite` 对账）；`StringEncoded` 为公开兼容桩。
"""neoconstruct Python 异常层次。

所有异常携带 ``message`` 与可选的 ``path`` 属性，``str(e)`` 格式与 Python construct
2.10.70 对齐：path 非 None 时为 ``"Error in path {path}\\n{message}"``。

异常层次与 Rust 侧 ``ConstructError`` 枚举变体一一对应：

===========================  ==========================================
Python 异常                    Rust ConstructError 变体
===========================  ==========================================
:class:`ConstructError`       （基类，对应所有变体）
:class:`StreamError`          ``ConstructError::Stream``
:class:`FormatFieldError`     ``ConstructError::FormatField``
:class:`FieldLengthError`     ``ConstructError::FieldLength``
:class:`SizeofError`          （sizeof 调用失败时）
:class:`CompilationError`     ``ConstructError::Compilation``
:class:`UnresolvedReferenceError`  ``ConstructError::UnresolvedReference``
:class:`GenericConstructError``ConstructError::Generic``
:class:`FieldValueMissingError``  ``ConstructError::BuildValueMissing``
:class:`IntegerError`         ``ConstructError::Integer``
:class:`PaddingError`         ``ConstructError::Padding``
:class:`RangeError`           ``ConstructError::Range``
:class:`RepeatError`          ``ConstructError::Repeat``
:class:`StopFieldError`       ``ConstructError::StopField``
:class:`IndexFieldError`      ``ConstructError::IndexField``
:class:`StringError`          ``ConstructError::String``
:class:`ExplicitError`        ``ConstructError::Explicit``
:class:`SelectError`          ``ConstructError::Select``
===========================  ==========================================

.. note::

    Rust 侧在模块初始化时缓存本模块的异常类引用，``From<ConstructError>
    for PyErr`` 按变体精确映射——用户可通过 ``except StreamError`` 等精确捕获，
    错误消息统一为 path 非 None 时的 ``"Error in path {path}\\n{message}"``。

    用户回调边界（DEC-06/09）：所有用户 Python 回调（Adapter ``_decode`` /
    ``_encode``、``__post_init__``、Checksum hashfunc、NamedTuple factory、
    EnumInteger、Hex/HexDump、属性读取、Probe print 等）经内核唯一
    ``call_user`` 边界，异常按下表处理：

    - ``ExplicitError`` / ``CancelParsing`` 及其**用户子类**按 ``isinstance``
      识别并保真：原始异常对象（含子类类型与 traceback）原样重新抛出；
    - ``KeyboardInterrupt`` / ``SystemExit`` 等非 ``Exception`` 的 ``BaseException``
      原样传播，不包装、不吞、不参与候选重试；
    - 其他普通 ``Exception`` 包装为构造错误（如 ``GenericConstructError``），
      保留 ``path``、``call_site``（回调点标识）属性，原始异常保留为
      ``__cause__``；
    - ``SelectError`` 携带 ``candidates`` 候选错误链。

    值契约（BL-03b，输入类型契约）：隐式 Python 协议（``__index__`` /
    ``__float__`` / ``__buffer__`` / ``__iter__`` / ``__getitem__`` / ``__repr__``）
    **不属于**回调清单，内核不对非精确内置对象执行协议。声明期参数在描述符
    构造器内由 Python 归一化（``neoconstruct._normalize``），失败直接在构造器
    抛出；运行期非精确值经唯一 ``value_normalize`` 门交给同一模块。归一化的
    异常分类与回调相同（BaseException→Host 原样、Explicit/Cancel 子类→Control
    保真、其它→User 带 ``call_site="value_normalize"``/path/``__cause__``）；
    “类型不支持”（``_normalize.Mismatch``）不是异常路径，而是节点自己的
    DataMismatch（``Select``/``Peek`` 可重试）。``call_site`` 取值见下方
    ``CALL_SITES`` 表。
"""

import threading as _threading

# ---------------------------------------------------------------------------
# call_site 名称表（与内核 ``CallSite::as_str`` 一一对应；设计 §3.2/§4）
#
# 两类分区：
# - CALLBACK_CALL_SITES：A 类显式用户回调（Adapter / __post_init__ / hashfunc /
#   factory / Probe / Hex 显示 / 属性读取 / 实例创建）。
# - VALUE_CALL_SITES：B 类隐式协议的唯一入口——内核 normalize 门调用包内
#   ``neoconstruct._normalize``；不再按协议细分站点。
# LEGACY_CALL_SITES 是 BL-03a（Rust 边界收缩）落地前的过渡站点名，内核当前
# 仍可能发出；BL-03a 完成后应从内核移除，届时本集合清空。
# ---------------------------------------------------------------------------

CALLBACK_CALL_SITES = frozenset(
    {
        "adapter_decode",
        "adapter_encode",
        "post_init",
        "hashfunc",
        "namedtuple_factory",
        "enum_integer",
        "hex_display",
        "attribute_read",
        "probe_print",
        "instance_create",
    }
)

VALUE_CALL_SITES = frozenset({"value_normalize"})

LEGACY_CALL_SITES = frozenset(
    {
        "value_extract",
        "iterable_read",
        "mapping_read",
        "set_membership",
        "equality_compare",
        "truthiness",
        "repr",
    }
)

#: 目标规范下内核可能发出的全部 call_site。
CALL_SITES = CALLBACK_CALL_SITES | VALUE_CALL_SITES

#: 过渡期（含 BL-03a 尚未移除的旧站点）内核可能发出的全部 call_site。
CALL_SITES_WITH_LEGACY = CALL_SITES | LEGACY_CALL_SITES


class ConstructError(Exception):
    """所有 neoconstruct 错误的基类。

    :param message: 错误详情。
    :param path: 错误发生的路径（如 ``"root.header.flags"``），编译期错误为 ``None``。
    """

    def __init__(self, message: str = "", path: str = None):
        self.message = message
        self.path = path
        if path is not None:
            full = "Error in path {}\n{}".format(path, message)
        else:
            full = message
        super().__init__(full)

    def __str__(self):
        if self.path is not None:
            return "Error in path {}\n{}".format(self.path, self.message)
        return self.message


class StreamError(ConstructError):
    """流错误：字节不足、流读/写失败等。

    对应 Python construct 的 ``StreamError`` 和 Rust 的
    ``ConstructError::Stream``。
    """


class FormatFieldError(ConstructError):
    """格式字段错误：整数/浮点解析或构建失败。

    对应 Python construct 的 ``FormatFieldError`` 和 Rust 的
    ``ConstructError::FormatField``。
    """


class FieldLengthError(ConstructError):
    """字段长度错误：``Bytes(n)`` 的实际数据长度不匹配等。

    对应 Python construct 的 ``FieldError`` / ``StreamError``（长度不匹配场景）和
    Rust 的 ``ConstructError::FieldLength``。
    """


class SizeofError(ConstructError):
    """大小计算错误：字段大小无法在编译期或当前上下文确定。

    内核 sizeof 失败路径已接线此异常（如 RepeatUntil 无静态尺寸、
    Aligned 动态 modulus）；用户面 sizeof API 尚未提供（后续版本引入时
    此类即为该 API 的错误面）。
    """


class IntegerError(ConstructError):
    """整数错误：``BitsInteger`` 解析/构建失败（非整数类型、超出范围等）。

    对应 Python construct 的 ``IntegerError`` 和 Rust 的
    ``ConstructError::Integer``。

    ``BitsInteger`` 节点的运行时错误统一映射到此异常类，
    使用户可通过 ``except IntegerError`` 精确捕获（与 Python construct 一致）。
    """


class PaddingError(ConstructError):
    """填充错误：``Padding`` 字段的 pattern 非法（bit 域仅接受 0x00/0x01）等。

    对应 Python construct 的 ``PaddingError`` 和 Rust 的
    ``ConstructError::Padding``。

    ``BitPaddingNode`` 在编译期对非法 pattern 返回此错误
    （比 Python 在 ``bits2bytes`` 阶段延迟 ``KeyError`` 更早暴露）。
    """


class CompilationError(ConstructError):
    """编译错误：schema 编译失败（未知描述符、字段重复等）。

    对应 Rust 的 ``ConstructError::Compilation``。编译期错误不携带 ``path``。
    """


class UnresolvedReferenceError(ConstructError):
    """未解析的类型引用：前向引用未在运行时解析成功。

    对应 Rust 的 ``ConstructError::UnresolvedReference``。
    通常发生在互相引用的结构体中，被引用类尚未完成延迟编译时。
    """


class GenericConstructError(ConstructError):
    """通用错误：其他无法归类的运行时错误。

    对应 Rust 的 ``ConstructError::Generic``。
    """


class FieldValueMissingError(ConstructError):
    """build 时字段缺值：实例未提供该字段的值。

    对应 Rust 的 ``ConstructError::BuildValueMissing``。错误消息含字段名
    与指引（构造实例时未提供该字段值）。错误时机＝值使用点（build），
    而非实例化——表达式派生/哑值可省字段在实例化时可省。
    ``path`` 属性精确定位到缺值字段（如 ``root.y``，含 BitStruct 位域路径）。
    """


class RangeError(ConstructError):
    """范围错误：Array count 无效（负数或与给定列表长度不符）。

    对应 Python construct 的 ``RangeError`` 和 Rust 的
    ``ConstructError::Range``。

    Array 系列节点的 count 校验失败时触发
    （core.py L2528、L2541、L2543）。
    """


class RepeatError(ConstructError):
    """重复错误：RepeatUntil build 时无元素满足终止表达式。

    对应 Python construct 的 ``RepeatError`` 和 Rust 的
    ``ConstructError::Repeat``。

    RepeatUntil build 遍历完列表无元素满足终止表达式时触发
    （core.py L2700）。
    """


class StopFieldError(ConstructError):
    """早停信号：StopIf 条件为真时抛出，被外层 Struct/GreedyRange 捕获。

    对应 Python construct 的 ``StopFieldError`` 和 Rust 的
    ``ConstructError::StopField``。

    作为 Result 哨兵变体（非 panic），正常路径被
    GreedyRangeNode / StructNode 捕获视为正常终止（core.py L4106）。
    """


class IndexFieldError(ConstructError):
    """Index 字段错误：Index 字段用在非数组迭代上下文中。

    Index 字段的语义是"当前数组迭代下标"；脱离数组迭代（Array /
    GreedyRange / PrefixedArray / RepeatUntil 之外）时无值可言，
    parse 显式报此错误（早暴露误用，优于静默 None 让哑值流入下游）。
    """


class StringError(ConstructError):
    """字符串错误：编解码失败、非 Unicode 输入、不支持的编码等。

    对应 Python construct 的 ``StringError``（core.py L54）和 Rust 的
    ``ConstructError::String``。

    String 系列构造器（CString / GreedyString / PaddedString /
    PascalString）的编解码失败统一映射到此异常类，使用户可通过
    ``except StringError`` 精确捕获（与 Python construct 一致）。

    触发场景：

    - ``Encoding::decode``：非法字节序列（如无效 UTF-8 字节）
    - ``Encoding::encode``：输入非 ``str`` 类型（如 ``bytes``）
    - ASCII 编码遇到非 ASCII 字符（>= 128）
    - 编码名不合法（``Encoding::from_user_str`` 编译期失败，由 Descriptor 转为此异常）
    """


class ExplicitError(ConstructError):
    """显式错误：用户主动抛出（Select / Peek 不吞掉，直接向上传播）。

    触发场景：

    - 用户在 Adapter 回调中 ``raise ExplicitError`` → 跨内核边界类型
      保真，Select / Peek **透传不吞**（不像普通回调异常那样包装降级
      或尝试下一候选）
    - 嵌入 Struct 的 Select 内某候选回调 raise ExplicitError → 立即向
      上传播给调用者（``except ExplicitError`` 可精确捕获）
    """


class SelectError(ConstructError):
    """Select 错误：所有 subcon 都未成功。

    对应 Python construct 的 ``SelectError``（core.py L109）和 Rust 的
    ``ConstructError::Select``。

    Select 构造器遍历全部 subcons 后无成功者时触发。

    :param candidates: 候选错误链——按尝试顺序排列的 ``ConstructError`` 实例列表，
        每个候选附 ``category`` 属性（``"data_mismatch"``）。只有 DataMismatch
        类候选失败会被记入链；``ExplicitError`` / ``CancelParsing``（含子类）、
        ``KeyboardInterrupt`` / ``SystemExit``、回调普通异常不会被 Select 吞掉，
        而是直接传播，不产生 ``SelectError``。

    .. note::

        与 Python construct 的有意差异：Python ``Select`` 捕获全部
        ``ConstructError``（含 ``CancelParsing``）；neoconstruct 只重试
        DataMismatch 类候选失败（DEC-09）。
    """

    def __init__(self, message: str = "", path: str = None, candidates=None):
        # Rust 侧的 fast-path 构造会绕过 __init__ 直接写 message/path/args；惰性路径
        # 只写 `_candidate_specs`。因此 ``candidates`` 用 property：首次访问时把 specs
        # 物化成普通 ``list`` 并缓存（``type(e.candidates) is list``，重复访问同一对象）。
        self._candidates_cache = list(candidates) if candidates is not None else []
        super().__init__(message, path)

    @property
    def candidates(self):
        """候选错误链（普通 ``list``，按尝试顺序；每个候选附 ``category`` 属性）。

        Rust 内核产生的 ``SelectError`` 在首次读取本属性时才逐个构造候选异常
        （惰性物化），之后缓存为普通 list 并重复返回同一对象。首次物化在模块级锁
        内双重检查，多线程并发访问只构造一次、所有线程得到同一 list。
        """
        cache = self.__dict__.get("_candidates_cache")
        if cache is not None:
            return cache
        with _SELECT_CANDIDATES_LOCK:
            cache = self.__dict__.get("_candidates_cache")
            if cache is not None:
                return cache
            specs = self.__dict__.get("_candidate_specs")
            cache = [] if specs is None else [specs.materialize(i) for i in range(len(specs))]
            self.__dict__["_candidates_cache"] = cache
            return cache

    @candidates.setter
    def candidates(self, value):
        with _SELECT_CANDIDATES_LOCK:
            self.__dict__["_candidates_cache"] = list(value) if value is not None else []
            self.__dict__.pop("_candidate_specs", None)

    def __reduce__(self):
        # pickle / copy：先物化候选（惰性 specs 是 Rust pyclass，不可序列化），
        # 再以 (cls, (message, path, candidates), state) 还原；state 排除 specs，
        # 保留 message/path/candidates 与其它既有属性。还原后 ``candidates`` 是普通 list。
        candidates = self.candidates
        state = {k: v for k, v in self.__dict__.items() if k != "_candidate_specs"}
        return (self.__class__, (self.message, self.path, candidates), state)

    def __setstate__(self, state):
        self.__dict__.update(state)
        self.__dict__.pop("_candidate_specs", None)
        if "_candidates_cache" not in self.__dict__:
            self.__dict__["_candidates_cache"] = []


# 首次物化的互斥锁（模块级，不放入实例 __dict__，避免影响 pickle/copy）。
_SELECT_CANDIDATES_LOCK = _threading.RLock()


# ---------------------------------------------------------------------------
# 常量 / 校验 / 校验和 / 终止 / 取消解析异常
# ---------------------------------------------------------------------------


class ConstError(ConstructError):
    """常量字段错误：parse 时 subcon 结果与期望值不符，或 build 时 obj 非 None/期望值。

    对应 Python construct 的 ``ConstError``（core.py L74）和 Rust 的
    ``ConstructError::Const``。

    ``Const`` 构造器的 parse/build 校验失败时触发
    （core.py L2832/L2867/L2872）。
    """


class CheckError(ConstructError):
    """断言检查错误：Check 节点的表达式求值为假。

    对应 Python construct 的 ``CheckError``（core.py L84）和 Rust 的
    ``ConstructError::Check``。

    ``Check`` 构造器的表达式求值为假时触发
    （core.py L3105/L3118/L3122）。
    """


class ChecksumError(ConstructError):
    """校验和错误：parse 时 hash 不匹配。

    对应 Python construct 的 ``ChecksumError``（core.py L144）和 Rust 的
    ``ConstructError::Checksum``。

    ``Checksum`` 构造器的 hash 比对失败时触发
    （core.py L5574）。
    """


class TerminatedError(ConstructError):
    """终止符错误：Terminated 节点 parse 时 stream 未到 EOF。

    对应 Python construct 的 ``TerminatedError``（core.py L129）和 Rust 的
    ``ConstructError::Terminated``。

    ``Terminated`` 构造器在 stream 仍有剩余字节时触发
    （core.py L4748）。
    """


class CancelParsing(ConstructError):
    """用户主动取消解析（仅能由用户代码显式 raise）。

    对应 Python construct 的 ``CancelParsing``（core.py L149）和 Rust 的
    ``ConstructError::CancelParsing``。

    触发场景：

    - 用户在 Adapter ``_decode`` 内 ``raise CancelParsing()`` → parse 入口捕获，返回 None
    - 用户在 ``__post_init__`` 内 ``raise CancelParsing()`` → 同上
    - schema.rs ``_parse_raw`` 顶层 catch（对齐 Python core.py L416-419）

    neoconstruct 已知差异（相对 Python construct；DEC-06/09）：

    - ``CancelParsing`` 及其**子类**在 Adapter 回调 / ``__post_init__`` / hashfunc
      等任何用户回调路径抛出时，按 ``isinstance`` 语义识别：parse 顶层返回 None，
      build 顶层原样传播（不转 None）。
    - ``Select`` / ``Peek`` / ``GreedyRange`` 不再吞掉 ``CancelParsing`` /
      ``ExplicitError``：它们属于 Control 类错误，与 Program / Host / User 类
      一样原样传播；这些容错节点只对 DataMismatch 类候选失败重试 / 返回空。

    neoconstruct 表达式系统不接 lambda，用户无法在 Computed 表达式
    中 raise CancelParsing——**仅 Python 层用户代码可触发**。
    """


# ---------------------------------------------------------------------------
# 映射 / 校验 / 联合体 / 旋转 / NamedTuple / 时间戳异常
# ---------------------------------------------------------------------------


class MappingError(ConstructError):
    """映射错误：Enum/FlagsEnum/Mapping 的 label↔value 查找失败。

    对应 Python construct 的 ``MappingError``（core.py L102）和 Rust 的
    ``ConstructError::Mapping``。

    触发场景：

    - ``Enum`` build 时 label 不在 encmapping
    - ``FlagsEnum`` build 时未知 label（str/dict 路径）
    - ``Mapping`` parse/build 时 key 不在映射（**包含 TypeError → MappingError 转换**：
      自定义不可哈希 key 的 TypeError 也会被捕获转换）
    """


class ValidationError(ConstructError):
    """校验错误：OneOf/NoneOf 的值集合校验失败，或 Validator 子类 _validate 返回 False。

    对应 Python construct 的 ``ValidationError``（core.py L125）和 Rust 的
    ``ConstructError::Validation``。

    触发场景：

    - ``OneOf`` parse/build 时 obj ∉ valids（含 bool 边界：``True == 1`` 视为 int 1）
    - ``NoneOf`` parse/build 时 obj ∈ invalids
    - 用户继承 ``Validator`` 实现 ``_validate`` 返回 False
    """


class UnionError(ConstructError):
    """Union 错误：build 时无 subcon 匹配，或 parsefrom 解析失败。

    对应 Python construct 的 ``UnionError``（core.py L130）和 Rust 的
    ``ConstructError::Union``。
    """


class RotationError(ConstructError):
    """旋转错误：ProcessRotateLeft 的 group/amount 参数非法或数据长度不对齐。

    对应 Python construct 的 ``RotationError``（core.py L138）和 Rust 的
    ``ConstructError::Rotation``。

    触发场景：

    - ``group < 1``
    - ``len(data) % group != 0``
    """


class NamedTupleError(ConstructError):
    """NamedTuple 错误：inner 非 Struct/Sequence/Array/GreedyRange，或字段提取失败。

    对应 Python construct 的 ``NamedTupleError``（core.py L120）和 Rust 的
    ``ConstructError::NamedTuple``。
    """


class TimestampError(ConstructError):
    """Timestamp 错误：参数类型错误（unit/epoch 非法）。

    对应 Python construct 的 ``TimestampError``（core.py L128）。

    **仅 Python 层使用**（Timestamp macro 是 Python 实现，
    不进入 Rust ConstructError）。触发场景：

    - ``unit`` 非 int/float/str
    - ``epoch`` 非 int/Arrow/str
    """


# ---------------------------------------------------------------------------
# StringEncoded 兼容性别名
#
# Python construct 原版中 ``StringEncoded(subcon, encoding)`` 是 Adapter 子类，
# 包装任意 bytes-producing Construct 并做 bytes↔str 转换。
#
# neoconstruct 把编解码逻辑下沉到 CString / GreedyString /
# PaddedString / PascalString 内部，StringEncoded 失去存在意义。保留名字仅为
# 向后兼容：一调用即抛 ``StringError``，错误信息引导用户改用具体 String Node。
#
# **BREAKING CHANGE**：从 Python construct 迁移的用户，如代码用
# ``StringEncoded(Bytes(4), "utf8")``，需改用 ``PaddedString(4, "utf8")`` 等。
# 自定义 bytes 来源 + decode 的场景，请走用户面 Adapter
# （继承 ``Adapter`` 写 ``_decode``/``_encode``）。
# ---------------------------------------------------------------------------

def StringEncoded(subcon=None, encoding=None):  # noqa: D401 (函数名故意大写对齐 Python construct)
    """兼容性别名（不推荐使用）—— 一调用即抛 :class:`StringError`。

    neoconstruct 中，编解码逻辑已下沉到 :class:`CString` / :class:`GreedyString` /
    :class:`PaddedString` / :class:`PascalString` 内部。``StringEncoded`` 在
    Python construct 中是内部 Adapter（docstring 标注 "Used internally"），
    neoconstruct 不再需要它。

    :param subcon: 任意 Construct 实例（Python construct 兼容参数，neoconstruct 忽略）。
    :param encoding: 编码字符串（Python construct 兼容参数，neoconstruct 忽略）。
    :raises StringError: 始终抛出，错误信息引导用户改用具体 String Node。

    迁移指引：

    - ``StringEncoded(Bytes(4), "utf8")`` → ``PaddedString(4, "utf8")``
    - ``StringEncoded(GreedyBytes, "utf8")`` → ``GreedyString("utf8")``
    - 自定义 bytes 来源 + decode → 继承 ``Adapter`` 写 ``_decode``/``_encode``。
    """
    raise StringError(
        "StringEncoded is deprecated in neoconstruct; use CString / GreedyString / "
        "PaddedString / PascalString directly. For custom bytes->str adapters, "
        "inherit from Adapter."
    )


__all__ = [
    "ConstructError",
    "StreamError",
    "FormatFieldError",
    "FieldLengthError",
    "SizeofError",
    "CompilationError",
    "UnresolvedReferenceError",
    "GenericConstructError",
    "FieldValueMissingError",
    "IntegerError",
    "PaddingError",
    "RangeError",
    "RepeatError",
    "StopFieldError",
    "IndexFieldError",
    "StringError",
    "ExplicitError",
    "SelectError",
    "ConstError",
    "CheckError",
    "ChecksumError",
    "TerminatedError",
    "CancelParsing",
    "MappingError",
    "ValidationError",
    "UnionError",
    "RotationError",
    "NamedTupleError",
    "TimestampError",
]
