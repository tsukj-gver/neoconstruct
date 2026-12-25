# 层/职责：L3 描述符族——arrays。
"""构造器族 ``arrays`` 的公开描述符/工厂定义。"""

from .. import _constructors, _ops
from .._errors import CompilationError
from ._params import _int_param


__all__ = [
    "ArrayDescriptor",
    "Array",
    "GreedyRangeDescriptor",
    "GreedyRange",
    "PrefixedArrayDescriptor",
    "PrefixedArray",
    "IndexDescriptor",
    "Index",
    "StopIfDescriptor",
    "StopIf",
    "RepeatUntilDescriptor",
    "RepeatUntil",
    "ElementDescriptor",
    "Element",
]

class ArrayDescriptor:
    """``Array(count, subcon, discard=False)`` 描述符。

    固定次数数组：解析 ``count`` 个 ``subcon`` 元素到 Python list，
    或从 list 构建 ``count`` 个元素的字节序列。

    对应 Python construct 的 ``Array``。

    ``_expr_params`` 协议：当 ``count`` 是 int 时返回 ``{}``（跳过编译）；
    当 count 是 FieldRef/ExprRef 时返回 ``{"count": self.count}``（编译为 ExprOp 列表）。

    :param count: 元素数量（int 常量或 FieldRef/ExprRef 表达式）。
    :param subcon: 元素子构造器（描述符）。
    :param discard: 若为 True，解析时仍消耗流但不收集结果（返回空 list）。
    """

    __slots__ = ("count", "subcon", "discard")

    #: 构造器 ID：Rust 注册表 ``arrays.array`` 的派生视图；仅类属性，分派只按此 ID。
    __constructor_id__ = "arrays.array"

    def __init__(self, count, subcon, discard=False):
        """初始化 Array 描述符。

        :param count: 元素数量。
        :param subcon: 元素子构造器。
        :param discard: 是否丢弃解析结果。
        """
        self.count = _int_param(count, "count", "Array")
        self.subcon = subcon
        self.discard = discard

    @property
    def _expr_params(self):
        """表达式参数协议（与 BytesDescriptor._expr_params 同模式）。

        返回 ``{"count": self.count}``。当 count 是 int 时，
        ``_extract_and_compile_exprs`` 跳过编译；当 count 是 FieldRef/ExprRef 时
        编译为 ExprOp 列表。
        """
        if isinstance(self.count, int):
            return {}
        return {"count": self.count}

    def __repr__(self):
        return "Array(count={!r}, subcon={!r}, discard={!r})".format(
            self.count, self.subcon, self.discard
        )

def Array(count, subcon, discard=False):
    """创建一个 Array 描述符。

    固定次数数组。对应 Python construct 的 ``Array``。

    使用方式（count 为字段引用，``count`` 必须是同 Struct 内已声明的 int 字段）::

        @dataclass
        class Header(StructMixin):
            count: int = field(Int8ub)
            items: list = field(Array(count, Byte))

    运算符重载：``Byte[5]`` 等价于 ``Array(5, Byte)``（Python construct 推荐语法）。

    ``count`` 与 inner subcon 内的表达式参数都会在字段编译期收集；同一字段内各站点独立。

    :param count: 元素数量（int 或 FieldRef/ExprRef 表达式）。
    :param subcon: 元素子构造器。
    :param discard: 若为 True，解析返回空 list 但仍消耗流。
    :return: ``ArrayDescriptor`` 实例。
    """
    return ArrayDescriptor(count, subcon, discard)

class GreedyRangeDescriptor:
    """``GreedyRange(subcon, discard=False)`` 描述符。

    读到流结束的数组：解析零或多个 ``subcon`` 元素到 Python list，
    直到流末尾或子构造器解析失败。对应 Python construct 的 ``GreedyRange``。

    ``_expr_params`` 协议返回空 dict：GreedyRange 无表达式参数（无 count，
    subcon 由递归处理）。

    :param subcon: 元素子构造器（描述符）。
    :param discard: 若为 True，解析时仍消耗流但不收集结果（返回空 list）。
    """

    __slots__ = ("subcon", "discard")
    #: 构造器 ID：Rust 注册表 arrays.greedy_range 的派生视图；分派只按此 ID。。
    __constructor_id__ = "arrays.greedy_range"

    def __init__(self, subcon, discard=False):
        """初始化 GreedyRange 描述符。

        :param subcon: 元素子构造器。
        :param discard: 是否丢弃解析结果。
        """
        self.subcon = subcon
        self.discard = discard

    # 类级别常量：GreedyRange 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "GreedyRange(subcon={!r}, discard={!r})".format(self.subcon, self.discard)

def GreedyRange(subcon, discard=False):
    """创建一个 GreedyRange 描述符。

    读到流结束的数组。对应 Python construct 的 ``GreedyRange``。

    使用方式::

        @dataclass
        class Packet(StructMixin):
            magic: int = field(Int8ub)
            payload: list = field(GreedyRange(Int8ub))  # 读到 EOF

    parse 行为：
    - 子构造器解析失败（如 EOF、字节不足）：seek 回最后一次成功位置，正常终止
    - StopIf 触发（StopField 哨兵）：正常终止

    限制：

    - sizeof 永远返回 ``SizeofError``（元素数量运行时未知）
    - 嵌套 ``GreedyRange(GreedyRange(...))`` 在 EOF 时会无限循环（与 Python
      construct 行为一致），属用户误用。请改用 ``GreedyRange(Array(N, ...))``
      或 ``Array(N, GreedyRange(...))``。

    :param subcon: 元素子构造器。
    :param discard: 若为 True，解析返回空 list 但仍消耗流。
    :return: ``GreedyRangeDescriptor`` 实例。
    """
    return GreedyRangeDescriptor(subcon, discard)

class PrefixedArrayDescriptor:
    """``PrefixedArray(countfield, subcon)`` 描述符。

    前缀长度数组：先解析/构建 ``countfield`` 得到元素数量 ``count``，再循环 ``count``
    次 ``subcon`` 的解析/构建。对应 Python construct 的 ``PrefixedArray``。

    neoconstruct 用独立 Node 实现（不依赖 FocusedSeq/Rebuild）。

    ``_expr_params`` 协议返回空 dict：PrefixedArray 自身无表达式参数
    （countfield 与 subcon 内的表达式由编译期递归收集，v0.1.1 起支持）。

    :param countfield: 计数字段（描述符），常见 ``Int8ub`` / ``Int16ub`` / ``VarInt``。
                       build 时取 list 长度作为 countfield 的输入值。
    :param subcon: 元素子构造器（描述符）。
    """

    __slots__ = ("countfield", "subcon")
    #: 构造器 ID：Rust 注册表 arrays.prefixed_array 的派生视图；分派只按此 ID。。
    __constructor_id__ = "arrays.prefixed_array"

    def __init__(self, countfield, subcon):
        """初始化 PrefixedArray 描述符。

        :param countfield: 计数字段（必须能产生/接收整数）。
        :param subcon: 元素子构造器。
        """
        self.countfield = countfield
        self.subcon = subcon

    # 类级别常量：PrefixedArray 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "PrefixedArray(countfield={!r}, subcon={!r})".format(
            self.countfield, self.subcon
        )

def PrefixedArray(countfield, subcon):
    """创建一个 PrefixedArray 描述符。

    前缀长度数组。对应 Python construct 的 ``PrefixedArray``。

    使用方式::

        @dataclass
        class Packet(StructMixin):
            items: list = field(PrefixedArray(Int8ub, Int32ub))
            # 等价于 Python：PrefixedArray(Byte, Int32ub)

    parse 行为：
    - 先解析 ``countfield`` 得到 count（必须是非负整数，否则 RangeError）
    - 循环 count 次解析 ``subcon``，返回 Python 原生 list（非 ListContainer）

    build 行为：
    - 取 list 长度，先 build ``countfield`` 写入长度
    - 遍历 list build ``subcon``
    限制：

    - sizeof 永远返回 ``SizeofError``（元素数量运行时未知）
    - count 超出 countfield 表示范围时由 countfield 节点自行报错

    :param countfield: 计数字段（描述符）。
    :param subcon: 元素子构造器。
    :return: ``PrefixedArrayDescriptor`` 实例。
    """
    return PrefixedArrayDescriptor(countfield, subcon)

class IndexDescriptor:
    """``Index()`` 描述符。

    取当前数组迭代下标。对应 Python construct 的 ``Index``。

    必须在 ``Array`` / ``GreedyRange`` / ``RepeatUntil`` / ``PrefixedArray``
    内使用。在数组外使用时 parse 返回 ``None``（对齐 Python
    ``context.get("_index", None)``）。

    ``_expr_params`` 协议返回空 dict：Index 无表达式参数。
    """

    __slots__ = ()
    #: 构造器 ID：Rust 注册表 arrays.index 的派生视图；分派只按此 ID。。
    __constructor_id__ = "arrays.index"

    # 类级别常量：Index 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "Index()"

def Index():
    """创建一个 Index 描述符。

    取当前数组迭代下标。对应 Python construct 的 ``Index``。

    使用方式::

        @dataclass
        class Item(StructMixin):
            i: int = rfield(Index())      # 当前下标
            v: int = field(Int8ub)

        @dataclass
        class Packet(StructMixin):
            items: list = field(Array(3, Item))

        Packet.parse(b"\\x01\\x02\\x03")
        # items = [Item(i=0, v=1), Item(i=1, v=2), Item(i=2, v=3)]

    在数组外使用时，``Index()`` parse 返回 ``None``：

    ::

        @dataclass
        class Top(StructMixin):
            idx: int = rfield(Index())    # 不在数组内，parse 得到 None

    在表达式中引用下标：先用 Index 字段声明，再用字段名引用::

        @dataclass
        class Item(StructMixin):
            i: int = rfield(Index())
            v: bytes = field(Bytes(i + 1))   # 引用字段名 i，编译为 [GetInt(0), Const(1), Add]

    :return: ``IndexDescriptor`` 实例。
    """
    return IndexDescriptor()

class StopIfDescriptor:
    """``StopIf(condfunc)`` 描述符。

    早停信号：检查条件，条件为真时返回 ``StopFieldError`` 哨兵，
    被外层 ``Struct`` / ``GreedyRange`` 捕获，停止后续字段/迭代。

    对应 Python construct 的 ``StopIf``。

    ``_expr_params`` 协议：当 ``condfunc`` 是 bool 常量时返回 ``{}``（跳过编译）；
    当 condfunc 是 FieldRef/ExprRef 时返回 ``{"cond": self.condfunc}``（编译为 ExprOp 列表）。

    :param condfunc: 条件（``True`` / ``False`` / FieldRef / ExprRef 表达式）。
    """

    __slots__ = ("condfunc",)
    #: 构造器 ID：Rust 注册表 arrays.stop_if 的派生视图；分派只按此 ID。。
    __constructor_id__ = "arrays.stop_if"

    def __init__(self, condfunc):
        """初始化 StopIf 描述符。

        :param condfunc: 条件。``True`` 永远停止（调试用），``False`` 永远不停止（调试用），
                         或 FieldRef/ExprRef 表达式（如 ``x == 0``）。
        """
        self.condfunc = condfunc

    @property
    def _expr_params(self):
        """表达式参数协议（与 ComputedDescriptor._expr_params 同模式）。

        返回 ``{"cond": self.condfunc}``。当 condfunc 是 bool 时，
        ``_extract_and_compile_exprs`` 跳过编译；当 condfunc 是 FieldRef/ExprRef 时
        编译为 ExprOp 列表。
        """
        if isinstance(self.condfunc, bool):
            return {}
        return {"cond": self.condfunc}

    def __repr__(self):
        return "StopIf({!r})".format(self.condfunc)

def StopIf(condfunc):
    """创建一个 StopIf 描述符。

    早停信号。对应 Python construct 的 ``StopIf``。

    使用方式（在 Struct 中）::

        @dataclass
        class Packet(StructMixin):
            x: int = field(Int8ub)
            stop = rfield(StopIf(x == 0))    # x 为 0 时停止
            y: int = field(Int8ub)           # 仅在 x != 0 时解析

        Packet.parse(b"\\x00")              # x=0, stop 触发，y 不解析
        # Packet(x=0, y=None)
        Packet.parse(b"\\x05\\x99")         # x=5, 不停, y=0x99
        # Packet(x=5, y=0x99)

    使用方式（在 GreedyRange 中）::

        @dataclass
        class Item(StructMixin):
            x: int = field(Int8ub)
            stop = rfield(StopIf(x == 0xFF))   # 0xFF 为终止符

        items = GreedyRange(Item)
        items.parse(b"\\x01\\x02\\xFF")
        # [Item(x=1), Item(x=2), Item(x=0xFF)]

    注：``StopIf`` 在 ``Array`` 内不捕获（Array 是固定次数，
    StopIf 在 Array 内是用户误用，错误向上传播）。

    :param condfunc: 条件（``True`` / ``False`` / 字段名引用表达式）。
    :return: ``StopIfDescriptor`` 实例。
    """
    return StopIfDescriptor(condfunc)

class RepeatUntilDescriptor:
    """``RepeatUntil(terminator, subcon, discard=False)`` 描述符。

    终止表达式数组：解析元素到 list 直到终止表达式求值非零（最后元素包含在内），
    或从 list 构建字节序列直到某元素满足终止表达式。对应 Python construct 的 ``RepeatUntil``。

    **EOF 行为契约**：终止表达式（哨兵）是组帧契约——必须在流内某元素处
    求值非零。若整流读尽（EOF）仍未出现满足元素，parse 显式报
    ``StreamError``（path 定位到首个失败元素索引）；**不是**像 GreedyRange
    那样在 EOF 优雅停止（"读到 EOF 停"是 GreedyRange 的语义，两者不可混）。
    build 侧对称：遍历完列表无元素满足终止表达式 → ``RepeatError``。

    :param terminator: 终止表达式（``_FieldDescriptor`` / ``_ExprRef`` /
                       ``int`` 组合）。必须引用同 Struct 中已声明的 Element 字段
                       （如 ``e > 5``，其中 ``e`` 是 ``rfield(Element())``）。
                       求值结果非零即终止。不接收 Python lambda / callable。
    :param subcon: 元素子构造器（描述符）。
    :param discard: 若为 True，parse 返回空 list 但仍消耗流。

    ``_expr_params`` 协议：

    - 返回 ``{"terminator": <expr>, "element_field_idx": <int>}``（编译期由
      ``set_compiled_expr_params`` 注入）。
    - ``terminator`` 是终止表达式（由 ``_compile_expr_tree`` 编译为 ExprOp 列表）。
    - ``element_field_idx`` 是终止表达式引用的 Element 字段在 Struct 中的索引
      （由 ``_compile_expr_tree`` 在编译时从表达式中提取的 GetInt 索引推导）。

    与 Python construct 的差异：

    - **不接收 Python lambda / callable**（避免隐藏决策路径）。
      字段表达式 VM 无法描述的终止逻辑（如 list 切片），用户须改用 Adapter
      （显式慢路径）。
    - **discard 语义简化**：discard 仅影响 parse 方向 list 收集；
      build 方向 discard 不影响终止表达式求值（终止表达式不接收 list 参数）。
    """

    __slots__ = ("terminator", "subcon", "discard", "_expr_params", "_element_field_idx")
    #: 构造器 ID：Rust 注册表 arrays.repeat_until 的派生视图；分派只按此 ID。。
    __constructor_id__ = "arrays.repeat_until"

    def __init__(self, terminator, subcon, discard=False):
        """初始化 RepeatUntil 描述符。

        :param terminator: 终止表达式。
        :param subcon: 元素子构造器。
        :param discard: 是否丢弃解析结果。
        """
        # terminator 不能是 callable。
        # callable 包括 lambda / 函数 / 实现了 __call__ 的类实例。
        if callable(terminator):
            raise CompilationError(
                "RepeatUntil terminator must be a field expression "
                "(_FieldDescriptor / _ExprRef / int), not a Python callable. "
                "Example: RepeatUntil(e > 5, Int8ub) where 'e' is rfield(Element()). "
                "For complex termination logic depending on list/context, "
                "use Adapter (explicit slow path)."
            )
        self.terminator = terminator
        self.subcon = subcon
        self.discard = discard
        # _element_field_idx 由 _compile_expressions 在编译期填充（延迟设置）。
        self._element_field_idx = None
        # _expr_params 初始为 {"terminator": <expr>}，set_compiled_expr_params
        # 会替换为含 element_field_idx 的版本。
        self._expr_params = {"terminator": terminator}

    def set_compiled_expr_params(self, ops, element_field_idx, index_field_indices=None):
        """编译期由 _compile_expressions 调用，注入已编译的 ops 和 Element/Index 字段索引。

        :param ops: 编译后的 ExprOp 元组列表（如 ``[("getint", 0), ("const", 5), ("gt",)]``）。
        :param element_field_idx: Element 字段在 Struct 中的索引。
        :param index_field_indices: Index 字段索引列表（终止表达式中引用的 Index 字段，
                                     不含 element_field_idx）。每次迭代同步为当前下标。
        """
        self._element_field_idx = element_field_idx
        if index_field_indices is None:
            index_field_indices = []
        self._expr_params = {
            "terminator": ops,
            "element_field_idx": element_field_idx,
            "index_field_indices": index_field_indices,
        }

    def __repr__(self):
        return "RepeatUntil(terminator={!r}, subcon={!r}, discard={!r})".format(
            self.terminator, self.subcon, self.discard
        )

def RepeatUntil(terminator, subcon, discard=False):
    """创建一个 RepeatUntil 描述符。

    终止表达式数组。对应 Python construct 的 ``RepeatUntil``。

    使用方式（终止表达式引用 Element 字段）::

        @dataclass
        class Packet(StructMixin):
            e: int = rfield(Element())                # 当前元素引用入口
            payload: list = field(RepeatUntil(e > 5, Int8ub))

        Packet.parse(b"\\x01\\x02\\x06\\xAA")
        # Packet(e=None, payload=[1, 2, 6])    # 最后元素 6 满足 e > 5

    限制：

    - **不接收 Python lambda / callable**。如传入 callable,
      ``RepeatUntilDescriptor.__init__`` 立即抛 ``CompilationError``。
    - 终止表达式必须引用 Element 字段（编译期校验，否则 ``terminator must reference
      an Element field`` 错误）。
    - sizeof 永远返回 ``SizeofError``
    - inner subcon 不支持含表达式的子描述符（与 ``Array`` / ``Bitwise`` 同限制）

    字段表达式 VM 无法描述的终止逻辑（如 list 切片、字符串比较），
    用户须改用 Adapter（显式慢路径）。

    :param terminator: 终止表达式（引用 Element 字段）。
    :param subcon: 元素子构造器。
    :param discard: 若为 True，parse 返回空 list 但仍消耗流。
    :return: ``RepeatUntilDescriptor`` 实例。
    """
    return RepeatUntilDescriptor(terminator, subcon, discard)

class ElementDescriptor:
    """``Element()`` 描述符。

    RepeatUntil 终止表达式中"当前元素"的引用入口。无参数。

    必须在 ``rfield()`` 中使用（RO 模式），且必须声明在 RepeatUntil 字段之前。
    Element 字段在 Packet 实例中始终为 None（不持有真实数据）——其值由
    RepeatUntilNode 在迭代时通过 set_field_at 借用设置。

    与 Index 字段平行：用户面形式一致
    （``rfield(<构造器字段>())`` + 字段名引用），表达式系统输入类型保持纯粹
    （仅 ``_FieldDescriptor`` / ``_ExprRef`` / ``int``，不引入新 ExprOp 指令）。

    ``_expr_params`` 协议返回空 dict：Element 无表达式参数。
    """

    __slots__ = ()
    #: 构造器 ID：Rust 注册表 arrays.element 的派生视图；分派只按此 ID。。
    __constructor_id__ = "arrays.element"

    # 类级别常量：Element 无表达式参数。
    _expr_params = {}

    def __repr__(self):
        return "Element()"

def Element():
    """创建一个 Element 描述符。

    RepeatUntil 终止表达式中"当前元素"的引用入口。

    使用方式（在 RepeatUntil 终止表达式中引用当前元素）::

        @dataclass
        class Packet(StructMixin):
            e: int = rfield(Element())                # Element 字段
            payload: list = field(RepeatUntil(e > 5, Int8ub))

        Packet.parse(b"\\x01\\x02\\x06\\xAA")
        # Packet(e=None, payload=[1, 2, 6])    # 最后元素 6 满足 e > 5

    Element 字段在 Packet 实例中始终为 None（值由 RepeatUntilNode 借用设置）。

    限制：

    - 必须为 RO 模式（``rfield(Element())``），编译期校验
    - 必须声明在 RepeatUntil 字段之前（前序字段引用约束）
    - 同 Struct 内建议 ≤1 个 Element 字段（多个无意义）

    :return: ``ElementDescriptor`` 实例。
    """
    return ElementDescriptor()


# 保持旧模块身份：repr/pickle/_type_label 经旧路径定位。
ArrayDescriptor.__module__ = "neoconstruct._descriptors"
Array.__module__ = "neoconstruct._descriptors"
GreedyRangeDescriptor.__module__ = "neoconstruct._descriptors"
GreedyRange.__module__ = "neoconstruct._descriptors"
PrefixedArrayDescriptor.__module__ = "neoconstruct._descriptors"
PrefixedArray.__module__ = "neoconstruct._descriptors"
IndexDescriptor.__module__ = "neoconstruct._descriptors"
Index.__module__ = "neoconstruct._descriptors"
StopIfDescriptor.__module__ = "neoconstruct._descriptors"
StopIf.__module__ = "neoconstruct._descriptors"
RepeatUntilDescriptor.__module__ = "neoconstruct._descriptors"
RepeatUntil.__module__ = "neoconstruct._descriptors"
ElementDescriptor.__module__ = "neoconstruct._descriptors"
Element.__module__ = "neoconstruct._descriptors"


def _precompile_repeat_until(desc, terminator_ops, field_index, field_name,
                           descriptors, bound_element_fields):
    """完成 RepeatUntilDescriptor 的编译期参数注入。

    对遍历中遇到的**每个** RepeatUntilDescriptor（含包装器内任意深度的
    嵌套 RU）调用；``descriptors/idx/name`` 参数沿用宿主字段。

    从 terminator ops 中提取所有 getint 索引：
    - 第一个 getint 索引作为 element_field_idx（Element 字段）
    - 其余 getint 索引作为 index_field_indices（Index 字段，每次迭代同步下标）
    调 ``desc.set_compiled_expr_params(ops, element_field_idx, index_field_indices)``。

    :param desc: RepeatUntilDescriptor 实例（任意深度）。
    :param terminator_ops: 已编译的 terminator ExprOp 列表；None 时报缺失错误。
    :param field_index: 宿主字段在 descriptors 列表中的索引。
    :param field_name: 宿主字段名（用于错误信息）。
    :param descriptors: ``[(name, _FieldDescriptor), ...]`` 宿主完整字段列表。
    :raises CompilationError: terminator 不引用任何 Element 字段。
    """
    ops = terminator_ops
    if ops is None:
        raise CompilationError(
            "RepeatUntil field '{}' (index {}) missing 'terminator' expression. "
            "terminator must be a field expression (e.g. e > 5).".format(
                field_name, field_index
            )
        )

    # 提取所有 getint 索引（按出现顺序，去重）。
    all_getint_indices = []
    seen = set()
    for op in ops:
        if op[0] == _ops.GETINT:
            idx = op[1]
            if idx not in seen:
                seen.add(idx)
                all_getint_indices.append(idx)

    if not all_getint_indices:
        raise CompilationError(
            "RepeatUntil terminator in field '{}' (index {}) does not reference any "
            "field. terminator must reference an Element field declared before "
            "RepeatUntil (e.g. e > 5 where e = rfield(Element())).".format(
                field_name, field_index
            )
        )

    # 第一个 getint 索引作为 element_field_idx（Element 字段）。
    element_field_idx = all_getint_indices[0]

    # 校验 element_field_idx 引用的字段确实是 Element 字段。
    if element_field_idx >= len(descriptors):
        raise CompilationError(
            "RepeatUntil element_field_idx {} out of range (field_count {}) in "
            "field '{}' (index {}).".format(
                element_field_idx, len(descriptors), field_name, field_index
            )
        )
    elem_name, elem_desc = descriptors[element_field_idx]
    elem_subcon = elem_desc.subcon
    if not isinstance(elem_subcon, ElementDescriptor):
        raise CompilationError(
            "RepeatUntil terminator in field '{}' (index {}) references field '{}' "
            "(index {}) which is not an Element field. The first field reference in "
            "terminator must be an Element field (rfield(Element())) — this is the "
            "field that gets updated with the current element each iteration.".format(
                field_name, field_index, elem_name, element_field_idx
            )
        )

    # 嵌套 RepeatUntil 不得绑定同一 Element 字段（内层需独立 Element()/Index()）。
    if element_field_idx in bound_element_fields:
        raise CompilationError(
            "nested RepeatUntil binds the same Element/Index field: field '{}' (index {}) "
            "is already bound by an outer loop in field '{}'. Declare a separate "
            "rfield(Element()) for the inner loop.".format(elem_name, element_field_idx, field_name)
        )
    bound_element_fields.add(element_field_idx)

    # 其余 getint 索引分类：
    # - Index 字段（rfield(Index())）：每次迭代同步为当前下标
    # - 其他字段（普通 RW/RO 字段）：保留 StructNode.parse 写入的值（稳定值）
    #   终止表达式可读，但不随迭代变化。
    index_field_indices = []
    for idx in all_getint_indices[1:]:
        if idx >= len(descriptors):
            # 越界：保留 element_field_idx 校验已在上方完成，其他字段越界
            # 也应报错。但为容错（普通字段引用），仅跳过。
            continue
        _ref_name, ref_desc = descriptors[idx]
        ref_subcon = ref_desc.subcon
        if isinstance(ref_subcon, IndexDescriptor):
            index_field_indices.append(idx)
        # 其他类型字段（Element/普通字段）：保留原值，不加入 index_field_indices。

    # terminator 中的 Element/Index 字段引用改写为循环虚拟槽位 op：
    #   ("getint", element_field_idx) → ("getloop", 1)；("getint", index_idx) → ("getloop", 0)
    # 其它字段引用（普通 RW/RO 字段）保持 getint（稳定值）。Rust L5b 在 build_repeat_until
    # 按 LoopScope 绑定把 getloop 改写为 GetInt/GetField（不进运行期程序）。
    index_set = set(index_field_indices)
    loop_ops = []
    for op in ops:
        if op[0] == _ops.GETINT and op[1] == element_field_idx:
            loop_ops.append((_ops.GETLOOP, 1))
        elif op[0] == _ops.GETINT and op[1] in index_set:
            loop_ops.append((_ops.GETLOOP, 0))
        else:
            loop_ops.append(op)

    # 注入编译产物到描述符（供 Rust 侧 build_repeat_until_node 读取）。
    desc.set_compiled_expr_params(loop_ops, element_field_idx, index_field_indices)


# 该回调由 _constructors 按构造器 ID 延迟查询；_mixin 不依赖 arrays 族。
_constructors.register_precompile("arrays.repeat_until", _precompile_repeat_until)
