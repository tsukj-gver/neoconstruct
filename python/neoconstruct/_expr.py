# 层/职责：L4 表达式前端类型（FieldRef/ExprRef）——运算符重载与表达式节点；不依赖 _mixin。
"""表达式类型身份与运算符重载。

``_FieldDescriptor`` / ``_ExprRef`` 共用 ``_ExprMixin``；类型 ``__module__``
保持为旧路径 ``neoconstruct._mixin``，兼容已有 repr/pickle/导入身份。
"""

import operator


# ---------------------------------------------------------------------------
# 哨兵值
# ---------------------------------------------------------------------------

_MISSING = object()
"""哨兵值：表示 field() 未指定 ``default`` 参数。

用于区分 ``field(Int8ub)``（无默认值）与 ``field(Int8ub, default=None)``
（默认值为 None）。采用全局单例 object() 保证 identity 唯一性。
"""


# ---------------------------------------------------------------------------
# 表达式类型系统：_ExprMixin / _FieldDescriptor / _ExprRef
# ---------------------------------------------------------------------------


class _ExprMixin:
    """FieldRef/ExprRef 共享的算术运算符重载。

    ``_FieldDescriptor`` 和 ``_ExprRef`` 都继承此类，使字段引用和表达式节点
    都能通过 Python 运算符构建表达式树。每次二元运算返回新的 ``_ExprRef`` 节点。

    运算符支持矩阵（映射到 ExprOp）：

    ============  ======  ===========================================
    分类           运算符   ExprOp
    ============  ======  ===========================================
    算术           + - *   Add / Sub / Mul
    算术           // %    FloorDiv / Mod
    位运算         &       BitAnd
    位运算         |       BitOr
    位运算         ^       BitXor
    位运算         << >>   Shl / Shr
    一元           - ~     Neg / Not
    比较           == !=   Eq / Ne
    比较           < <=    Lt / Le
    比较           > >=    Gt / Ge
    ============  ======  ===========================================

    **不支持** ``__truediv__``（``/``）：结果可能为浮点，VM 栈为 i64。
    **不支持** ``and``/``or``：Python 短路求值无法重载。
    """

    __slots__ = ()

    # --- 二元算术运算 ---
    def __add__(self, other):
        return _ExprRef(operator.add, self, other)

    def __radd__(self, other):
        return _ExprRef(operator.add, other, self)

    def __sub__(self, other):
        return _ExprRef(operator.sub, self, other)

    def __rsub__(self, other):
        return _ExprRef(operator.sub, other, self)

    def __mul__(self, other):
        return _ExprRef(operator.mul, self, other)

    def __rmul__(self, other):
        return _ExprRef(operator.mul, other, self)

    def __floordiv__(self, other):
        return _ExprRef(operator.floordiv, self, other)

    def __rfloordiv__(self, other):
        return _ExprRef(operator.floordiv, other, self)

    def __mod__(self, other):
        return _ExprRef(operator.mod, self, other)

    def __rmod__(self, other):
        return _ExprRef(operator.mod, other, self)

    # --- 位运算 ---
    def __and__(self, other):
        return _ExprRef(operator.and_, self, other)

    def __or__(self, other):
        return _ExprRef(operator.or_, self, other)

    def __xor__(self, other):
        return _ExprRef(operator.xor, self, other)

    def __lshift__(self, other):
        return _ExprRef(operator.lshift, self, other)

    def __rshift__(self, other):
        return _ExprRef(operator.rshift, self, other)

    # --- 一元运算 ---
    def __neg__(self):
        return _ExprRef(operator.neg, self, None)

    def __pos__(self):
        return self  # 正号无操作

    def __invert__(self):
        return _ExprRef(operator.invert, self, None)

    # --- 比较运算（返回 _ExprRef，编译为 Eq/Lt/Gt 等，VM 返回 0/1） ---
    def __eq__(self, other):
        return _ExprRef(operator.eq, self, other)

    def __ne__(self, other):
        return _ExprRef(operator.ne, self, other)

    def __lt__(self, other):
        return _ExprRef(operator.lt, self, other)

    def __le__(self, other):
        return _ExprRef(operator.le, self, other)

    def __gt__(self, other):
        return _ExprRef(operator.gt, self, other)

    def __ge__(self, other):
        return _ExprRef(operator.ge, self, other)

    def __class_getitem__(cls, item):
        """支持 ``FieldRef[int]`` / ``ExprRef[int]`` 语法（T 仅用于 IDE 提示）。"""
        return cls

    __hash__ = None  # 表达式不可哈希（与 Python construct 一致）


class _FieldDescriptor(_ExprMixin):
    """``field()`` / ``rfield()`` / ``wfield()`` 的返回值。

    同时满足三套协议：

    - **@dataclass 字段协议**：作为字段的默认值。``@dataclass`` 将其视为普通默认值，
      用户构造实例时传入真正的值（如 ``MyMsg(address=1)``），默认值不参与热路径。
    - **Mixin 编译协议**：``__init_subclass__`` 从类体提取 ``_FieldDescriptor`` 实例，
      读取其 ``subcon`` / ``mode`` / ``default`` 属性配置编译。
    - **FieldRef 协议**：可被其他字段的表达式引用（如 ``Bytes(count)`` 中的 ``count``）。
      通过对象 identity（``id()``）唯一标识，编译期建立 ``id→field_index`` 映射。
      该对象支持算术运算重载（``__add__`` 等），返回 ``_ExprRef``。
    """

    __slots__ = ("subcon", "mode", "default", "name", "_context_injections")

    def __init__(self, subcon, *, mode="rw", default=_MISSING, context=None):
        """初始化字段描述符。

        :param subcon: 类型描述符对象（``Int8ub``、``Bytes(n)``、``GreedyBytes``、
                        或另一个 ``StructMixin`` 子类）。
        :param mode: 字段模式，``"rw"``（读写，默认）/ ``"ro"``（只读）/ ``"wo"``（只写）。
        :param default: 可选默认值。``_MISSING`` 表示未指定（默认无默认值）。
        :param context: 可选，跨层引用的 context 注入映射（``context=`` 参数）。
        """
        self.subcon = subcon
        self.mode = mode
        self.default = default
        self.name = None  # __set_name__ 填充（用于错误信息）
        self._context_injections = context

    def __set_name__(self, owner, name):
        """Python 3.6+ 描述符协议：类创建时自动调用，填充字段名。"""
        self.name = name

    def __repr__(self):
        return "_FieldDescriptor(name={!r}, mode={!r}, subcon={!r})".format(
            self.name, self.mode, self.subcon
        )


class _ExprRef(_ExprMixin):
    """表达式节点，编译期翻译为 ExprOp 指令序列。

    ``_ExprRef`` 形成一棵二叉表达式树：

    - ``lhs`` / ``rhs`` 可以是 ``_FieldDescriptor``、``_ExprRef`` 或常量（int）
    - ``op`` 是 ``operator`` 模块的函数（``operator.add`` 等）
    - 一元运算时 ``rhs=None``

    ``_ExprRef`` 本身也重载算术运算，支持无限嵌套。
    通过对象 identity 与 ``_FieldDescriptor`` 区分。
    """

    __slots__ = ("op", "lhs", "rhs")

    def __init__(self, op, lhs, rhs):
        """初始化表达式节点。

        :param op: ``operator`` 模块的函数（``operator.add`` 等）。
        :param lhs: 左操作数（``_FieldDescriptor`` / ``_ExprRef`` / int）。
        :param rhs: 右操作数（同 lhs），一元运算时为 ``None``。
        """
        self.op = op
        self.lhs = lhs
        self.rhs = rhs

    def __repr__(self):
        return "_ExprRef(op={!r})".format(getattr(self.op, "__name__", self.op))


def is_expression(value):
    """值是否是表达式节点（按真实类型 MRO 身份，不按类名/模块名识别）。"""
    return any(cls is _ExprMixin for cls in type(value).__mro__)


# 兼容旧序列化/诊断路径：类可由 neoconstruct._mixin 的私有别名定位。
_ExprMixin.__module__ = "neoconstruct._mixin"
_FieldDescriptor.__module__ = "neoconstruct._mixin"
_ExprRef.__module__ = "neoconstruct._mixin"
