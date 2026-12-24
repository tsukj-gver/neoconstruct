"""BL-08a（Rust-only）：L5b 程序加载校验在类定义期生效。

- AC-EXPR-14：右嵌套 32 个操作数通过；33/40 在类定义期以 CompilationError 拒绝（旧：parse 期
  GenericConstructError）。左嵌套/一元嵌套任意深度通过（max_stack ≤ 2）。
- 旧 {param: ops} 适配器：旧合法输入行为不变（Select(Bytes(n), Bytes(2)) 等仍可用）。
"""
import pytest

from neoconstruct import Byte, CompilationError, StructMixin, field


def _right_nested(k):
    e = "f%d" % (k - 1)
    for i in range(k - 2, -1, -1):
        e = "f%d + (%s)" % (i, e)
    return e


def _left_nested(k):
    return " + ".join("f%d" % i for i in range(k))


def _define(k, expr):
    ns = {"StructMixin": StructMixin, "field": field, "Int8ub": __import__("neoconstruct").Int8ub,
          "Bytes": __import__("neoconstruct").Bytes}
    body = "\n".join("    f%d: int = field(Int8ub)" % i for i in range(k))
    exec("@__import__('dataclasses').dataclass\nclass P(StructMixin):\n%s\n    b: bytes = field(Bytes(%s))" % (body, expr), ns)
    return ns["P"]


def test_right_nested_32_operands_compile_and_run():
    P = _define(32, _right_nested(32))
    data = bytes([1] * 32) + b"\x01" * 32
    assert P.parse(data).b == b"\x01" * 32


@pytest.mark.parametrize("k", [33, 40])
def test_right_nested_over_limit_rejected_at_class_definition(k):
    with pytest.raises(CompilationError, match=r"expression needs %d stack slots \(limit 32\)" % k):
        _define(k, _right_nested(k))


def test_left_nested_deep_expression_compiles():
    P = _define(64, _left_nested(64))
    assert P.parse(bytes([1] * 64) + b"\x02" * 64).b == b"\x02" * 64


def test_legacy_same_param_static_plus_expr_still_compiles():
    from neoconstruct import Bytes

    # Select/Sequence 中同名 length：一个表达式站点 + 一个静态常量 → 旧合法输入不变。
    @__import__("dataclasses").dataclass
    class S(StructMixin):
        n: int = field(Byte)
        x: object = field(__import__("neoconstruct").Select(Bytes(n), Bytes(2)))

    assert S.parse(b"\x01A").x == b"A"
