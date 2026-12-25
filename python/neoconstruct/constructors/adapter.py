# 层/职责：L2c Adapter 接口 —— 用户面 Adapter/SymmetricAdapter/Validator；只定义 `_decode`/`_encode` 协议，不定义何时调用。
"""用户面 Adapter 基类（Adapter / SymmetricAdapter）。

通用 Adapter / SymmetricAdapter **基本在 Python 层实现**。
用户继承此类并实现 ``_decode`` / ``_encode``。Rust 仅提供"最小通用钩子"
（AdapterCallbackNode），用于 Adapter 嵌入 Struct 字段场景。

# 双层分工

| 层 | 实现位置 | FFI 次数 | 性能目标 | 用户主动选择 |
|----|---------|---------|---------|------------|
| 内置 Adapter（Subconstruct/RawCopy/Peek/Rebuild/Pass） | Rust Node 变体 | 1 次 | ≥10x | 用户用具体名（如 ``Peek(Int8ub)``） |
| 用户面 Adapter（Adapter/SymmetricAdapter 基类） | Python 类（用户继承） | ≥2 次 | 不设硬门禁 | 用户继承 ``Adapter`` 写 ``_decode``/``_encode`` |

# FFI 边界

用户面 Adapter 嵌入 Struct 字段时，subcon 部分在 Rust 内执行（零 FFI），
但 ``_decode`` / ``_encode`` 是用户 Python 方法，需 Rust→Python 回调（1 次额外 FFI）。
总计 2 次 FFI 穿越（parse 入口 + _decode 回调）。

用户主动继承 Adapter = 显式接受此性能折衷。用户面 Adapter
不设硬性能门禁。

# 合规性说明

AdapterCallbackNode 在执行树内（Node enum 变体），2 次 FFI 是用户主动选择的
后处理开销（``_decode``/``_encode`` 是用户 Python 回调），不引入 Rust 端
临时中间数据类型再转换。

# 使用示例（唯一受支持的用法：嵌入 StructMixin 字段）

::

    class HexAdapter(Adapter):
        def _decode(self, obj, context, path):
            return hex(obj)
        def _encode(self, obj, context, path):
            return int(obj, 16)

    @dataclass
    class Packet(StructMixin):
        value: str = field(HexAdapter(Int8ub))

    Packet.parse(b"\\x10")      # → Packet(value="0x10")
    Packet(value="0x10").build()  # → b"\\x10"

# 独立调用（DEC-12）

Adapter / SymmetricAdapter / Validator 及其子类实例**不能**独立 ``parse`` /
``build``：``adapter.parse(data)`` / ``adapter.build(obj)`` 无条件抛 ``TypeError``
（含类型名与嵌入示例）。嵌入 StructMixin 字段时由 Rust ``AdapterCallbackNode``
回调 ``_decode`` / ``_encode``，context 为只读快照、异常经 ``call_user`` 分类、
``CancelParsing`` 由顶层捕获——这些语义只有嵌入路径提供。
"""

from __future__ import annotations

__all__ = ["Adapter", "SymmetricAdapter", "Validator", "AdapterDescriptor"]


# ---------------------------------------------------------------------------
# 独立调用拒绝（DEC-12 / FR-DESC-16）
# ---------------------------------------------------------------------------


def _raise_standalone_unsupported(op, adapter):
    """Adapter 实例独立 ``parse``/``build`` 的统一拒绝。

    描述符没有独立执行入口（无顶层 Context / 统一错误边界 / 取消捕获）；
    任何调用形态（含 ``**kw``）都得到同一个 ``TypeError``，不执行 subcon 或
    用户回调。``TypeError`` 属静态 API 误用，不会被 ``Select``/``Peek`` 当作
    候选失败重试。

    :param op: 操作名（``"parse"`` / ``"build"``）。
    :param adapter: 被独立调用的 Adapter 实例（用于类型名）。
    """
    raise TypeError(
        "{name}.{op}() is not supported: descriptors cannot parse/build on their own. "
        "Embed the adapter in a StructMixin field and use the class entry point:\n"
        "  @dataclass\n"
        "  class P(StructMixin):\n"
        "      v = field({name}(...))\n"
        "  P.parse(data) / P(...).build()".format(name=type(adapter).__name__, op=op)
    )


# ---------------------------------------------------------------------------
# Adapter 基类
# ---------------------------------------------------------------------------


class Adapter:
    """通用 Adapter 基类（用户继承 + 实现 _decode/_encode）。

    对应 Python construct core.py:813 的 Adapter。在 neoconstruct 中，
    用户继承此类并实现 ``_decode`` / ``_encode``；Adapter **只能嵌入
    StructMixin 字段使用**（编译为 Rust ``AdapterCallbackNode``，由内核回调
    ``_decode`` / ``_encode``）。独立 ``adapter.parse(...)`` / ``adapter.build(...)``
    不受支持，无条件抛 :class:`TypeError`（DEC-12）。

    **双层分工**：Adapter/SymmetricAdapter 是用户面构造器，
    性能损失用户已显式接受（Rust→Python 回调额外 ~200-300ns/次）。
    内置 Adapter（Subconstruct/RawCopy/Peek/Rebuild/Pass）走 Rust Node 路径，
    性能 ≥10x。

    # 使用方式（嵌入 Struct 字段——唯一受支持的用法）

    ::

        class HexAdapter(Adapter):
            def _decode(self, obj, context, path):
                return hex(obj)
            def _encode(self, obj, context, path):
                return int(obj, 16)

        @dataclass
        class Packet(StructMixin):
            value: str = field(HexAdapter(Int8ub))

        Packet.parse(b"\\x10")      # → Packet(value="0x10")
        Packet(value="0x10").build()  # → b"\\x10"

    # 独立调用

    ``HexAdapter(Int8ub).parse(b"...")`` / ``.build(...)`` 抛 :class:`TypeError`
    （消息含类型名与嵌入示例）。

    # 性能说明

    用户主动继承 Adapter = 显式接受 Python 层解码开销。

    # 编译期识别

    Adapter 实例（如 ``HexAdapter(Int8ub)``）被 ``field()`` 包装为 Struct 字段时，
    实例本身作为描述符传给 compile_schema。Rust 端按类型名 ``"AdapterDescriptor"``
    或 duck typing（类型命名空间中可调用的 ``_decode``/``_encode``）识别，构建
    ``Node::AdapterCallback``；用户子类无需改 ``__name__``。详见
    :class:`AdapterDescriptor`。
    """
    #: 构造器 ID：Rust 注册表 ``adapter.callback`` 的派生视图；分派只按此 ID。
    #: 放在用户面根类 ``Adapter`` 上：SymmetricAdapter / Validator / AdapterDescriptor 及所有用户子类经 MRO 继承。
    __constructor_id__ = "adapter.callback"

    def __init__(self, subcon):
        """初始化 Adapter。

        :param subcon: 被包装的子构造器（任意 neoconstruct 描述符或 Adapter）。
        :raises TypeError: subcon 为 None 或非合法描述符。
        """
        if subcon is None:
            raise TypeError("Adapter requires a subcon, got None")
        self.subcon = subcon
        # flagbuildnone：兼容 Python construct 的 None build 标志。
        # neoconstruct 当前不使用此标志，保留以兼容用户面属性访问。
        self.flagbuildnone = getattr(subcon, "flagbuildnone", False)

    # --- _decode / _encode 用户必须重写 ---

    def _decode(self, obj, context, path):
        """parse 后处理：将 subcon 解析的 obj 转换为用户期望的输出。

        用户必须重写此方法。默认实现抛 NotImplementedError。

        :param obj: subcon 解析的结果（如 ``Int8ub`` → int）。
        :param context: 只读上下文快照（嵌入 Struct 的可见字段投影）。
        :param path: 错误追踪路径字符串（如 "<root>"）。
        :return: 用户期望的输出（任意 Python 对象）。
        """
        raise NotImplementedError(
            "{}._decode must be overridden in subclass".format(
                type(self).__name__
            )
        )

    def _encode(self, obj, context, path):
        """build 前处理：将用户输入转换为 subcon.build 能接受的值。

        用户必须重写此方法。默认实现抛 NotImplementedError。

        :param obj: 用户的输入（如 hex 字符串）。
        :param context: 只读上下文快照（嵌入 Struct 的可见字段投影）。
        :param path: 错误追踪路径字符串。
        :return: subcon.build 能接受的值（如 int）。
        """
        raise NotImplementedError(
            "{}._encode must be overridden in subclass".format(
                type(self).__name__
            )
        )

    # --- 独立 parse / build：不受支持（DEC-12）---

    def parse(self, *args, **kw):
        """不支持：描述符不能独立 parse；嵌入 StructMixin 字段后使用。

        :raises TypeError: 任何调用形态均抛出（消息含类型名与嵌入示例）。
        """
        _raise_standalone_unsupported("parse", self)

    def build(self, *args, **kw):
        """不支持：描述符不能独立 build；嵌入 StructMixin 字段后使用。

        :raises TypeError: 任何调用形态均抛出（消息含类型名与嵌入示例）。
        """
        _raise_standalone_unsupported("build", self)

    # --- 描述符协议（让 Adapter 实例可被 compile_schema 识别）---

    @property
    def _expr_params(self):
        """表达式参数协议。

        Adapter 自身无表达式参数（subcon 内的表达式由递归处理）。
        返回空 dict。
        """
        return {}

    def __repr__(self):
        return "{}({!r})".format(type(self).__name__, self.subcon)


class SymmetricAdapter(Adapter):
    """对称 Adapter：``_encode = _decode``（用户只需实现 ``_decode``）。

    对应 Python construct core.py:837 的 SymmetricAdapter。

    适用于编解码同函数的场景（如大小写转换、字符串 normalize 等）。

    # 使用方式（嵌入 Struct 字段）

    ::

        class UpperAdapter(SymmetricAdapter):
            def _decode(self, obj, context, path):
                return obj.upper()

        @dataclass
        class P(StructMixin):
            v: bytes = field(UpperAdapter(Bytes(4)))
    """

    def _encode(self, obj, context, path):
        """对称编码：直接调用 ``_decode``。

        用户实现 ``_decode`` 时应保证其对反向输入也有效（对称函数）。
        """
        return self._decode(obj, context, path)


# ---------------------------------------------------------------------------
# Validator：用户面校验基类
#
# Python 参考：construct core.py:849 的 Validator / ExprValidator。
#
# Validator 是 SymmetricAdapter 的子类（``_encode = _decode = _validate``）。
# neoconstruct 用户继承此类并实现 ``_validate(self, obj, context, path) -> bool``，
# 校验失败（返回 False）时由 ``_decode`` 抛出 ``ValidationError``。
#
# 嵌入 Struct 字段时复用 AdapterCallbackNode（2 次 FFI，
# 用户主动选择继承 Validator = 接受性能折衷）。
#
# neoconstruct **不导出 ExprValidator**（不接 lambda/callable）。
# 用户要表达式版校验，使用 Check。
# ---------------------------------------------------------------------------


from .._errors import ValidationError  # noqa: E402  在 SymmetricAdapter 之后导入避免循环


class Validator(SymmetricAdapter):
    """Abstract class that validates a condition on the encoded/decoded object.

    对应 Python construct core.py:849 的 Validator。

    neoconstruct 用户继承此类实现 ``_validate(self, obj, context, path) -> bool``。
    返回 False 时由 ``_decode`` 抛出 :class:`ValidationError`。

    # 嵌入 Struct 字段

    嵌入 Struct 字段时走 AdapterCallbackNode，2 次 FFI（parse 入口 +
    ``_validate`` 回调）。用户主动选择继承 Validator = 接受性能折衷。

    若需表达式版校验（无 Python 回调），使用 ``Check``。

    # 使用方式

    ::

        class MyV(Validator):
            def _validate(self, obj, context, path):
                return obj > 0

        @dataclass
        class P(StructMixin):
            val: int = field(MyV(Int8ub))

        P.parse(b'\\x05')      # → P(val=5)
        P.parse(b'\\xff')      # → ValidationError（-1 不 > 0）

    # 与 Python construct 的差异

    - **不导出 ExprValidator**：neoconstruct 不接收 lambda/callable。
      用户要表达式版校验用 ``Check``，要 Python 逻辑校验继承 ``Validator``。
    """

    def _decode(self, obj, context, path):
        """parse 后处理：调用 ``_validate`` 校验，失败抛 ValidationError。"""
        if not self._validate(obj, context, path):
            raise ValidationError(
                "object failed validation: {}".format(obj), path=path
            )
        return obj

    def _validate(self, obj, context, path):
        """校验条件——用户必须重写。返回 bool。"""
        raise NotImplementedError(
            "{}._validate must be overridden in subclass".format(
                type(self).__name__
            )
        )


# ---------------------------------------------------------------------------
# AdapterDescriptor：用于 compile_schema 识别 Adapter 实例
# ---------------------------------------------------------------------------


class AdapterDescriptor(Adapter):
    """Adapter 的显式类型名标识（``AdapterDescriptor``）。

    ``compile_schema`` 识别 Adapter 的两条路径（``src/compile/mod.rs``）：

    1. 描述符类型名恰为 ``"AdapterDescriptor"`` 时直接走 Adapter 分支；
    2. 其它类型名进入 duck typing 分支 ``is_adapter_like(desc)``：只读该实例
       **类型的命名空间**（沿 MRO 查 ``__dict__``，不读实例属性、不执行用户
       代码），要求 ``_decode`` 与 ``_encode`` 都存在且 callable。用户自定义子类
       （如 ``class HexAdapter(Adapter)``）经此路径识别，无需改 ``__name__``。

    两条路径都构建 ``Node::AdapterCallback``。识别依据是类型命名空间中的
    ``_decode``/``_encode``，**不是** ``isinstance(desc, Adapter)``：未继承
    ``Adapter`` 但在类上定义了可调用 ``_decode``/``_encode`` 的描述符同样会被
    当作 Adapter 编译。

    本类主要为测试与显式构造保留；普通用户直接继承 :class:`Adapter` 即可。
    独立 ``parse`` / ``build`` 同样不受支持（见 :class:`Adapter`）。
    """

    pass


# 旧路径的模块身份/序列化兼容：类仍可由 neoconstruct._adapters 定位。
Adapter.__module__ = "neoconstruct._adapters"
SymmetricAdapter.__module__ = "neoconstruct._adapters"
Validator.__module__ = "neoconstruct._adapters"
AdapterDescriptor.__module__ = "neoconstruct._adapters"
