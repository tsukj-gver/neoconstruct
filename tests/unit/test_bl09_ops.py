"""Python 侧 op 表的唯一来源：``_ops`` 视图与收集器发射名的双向覆盖。"""
import ast
import operator
import subprocess
import sys
from pathlib import Path

import pytest

from neoconstruct import _ops
from neoconstruct._mixin import _OP_TO_EXPROP

_PACKAGE = Path(__file__).resolve().parents[2] / "python" / "neoconstruct"
_ALL_OPS = _ops.RUNTIME | _ops.COMPILE_ONLY


def _ops_attributes(path):
    tree = ast.parse(path.read_text(encoding="utf-8"))
    return {
        node.attr.lower()
        for node in ast.walk(tree)
        if isinstance(node, ast.Attribute)
        and isinstance(node.value, ast.Name)
        and node.value.id == "_ops"
    }


def _non_docstring_strings(path):
    tree = ast.parse(path.read_text(encoding="utf-8"))
    docstrings = set()
    for node in ast.walk(tree):
        if isinstance(
            node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)
        ):
            if (
                node.body
                and isinstance(node.body[0], ast.Expr)
                and isinstance(node.body[0].value, ast.Constant)
                and isinstance(node.body[0].value.value, str)
            ):
                docstrings.add(id(node.body[0].value))
    return {
        node.value
        for node in ast.walk(tree)
        if isinstance(node, ast.Constant)
        and isinstance(node.value, str)
        and id(node) not in docstrings
    }


def _collector_emitted():
    """收集器会发射的 op 名：``_mixin``/arrays 预编译回调经 ``_ops`` 取的名称 + operator 映射值。"""
    names = (
        _ops_attributes(_PACKAGE / "_mixin.py")
        | _ops_attributes(_PACKAGE / "constructors" / "arrays.py")
    ) & _ALL_OPS
    names |= set(_OP_TO_EXPROP.values())
    return names


EMITTED = frozenset(_collector_emitted())


def test_collector_emitted_names_cover_the_table_bidirectionally():
    # 表 = 23 个运行期 op + 1 个 compile-only op（getloop）。
    assert len(_ops.RUNTIME) == 23
    assert len(_ops.COMPILE_ONLY) == 1
    assert len(_ops.RUNTIME) + len(_ops.COMPILE_ONLY) == 24
    assert EMITTED <= _ALL_OPS
    # 只有 Rust 侧生成的 GetField / ToBool 不由 Python 收集器发射。
    assert _ALL_OPS - EMITTED == {"getfield", "tobool"}
    assert ("getloop" in _ops.COMPILE_ONLY) and ("getloop" not in _ops.RUNTIME)


def test_getloop_is_compile_only_and_resolves_by_name():
    assert _ops.GETLOOP == "getloop"
    assert _ops.getloop == "getloop"
    assert _ops.ADD == "add"
    with pytest.raises(AttributeError):
        _ops.no_such_expr_op


def test_operator_mapping_values_reference_table_names_and_arity():
    assert set(_OP_TO_EXPROP.values()) <= _ops.RUNTIME
    assert len(_OP_TO_EXPROP) == 18
    for fn, name in _OP_TO_EXPROP.items():
        expected = "unary" if fn in (operator.neg, operator.invert) else "binary"
        assert _ops.ARITY[name] == expected, (fn, name)
    assert _ops.ARITY["getint"] == "nullary"
    assert _ops.ARITY["getlocal"] == "nullary"
    assert _ops.ARITY["getfield"] == "nullary"
    assert _ops.ARITY["tobool"] == "unary"


def test_ops_module_has_no_hardcoded_op_name_literals():
    assert not (_non_docstring_strings(_PACKAGE / "_ops.py") & _ALL_OPS)


def test_mixin_emits_no_hardcoded_op_name_literals():
    # 示例性文档字符串保留名称说明；可执行表达式中只能引用 `_ops.<NAME>`。
    assert not (_non_docstring_strings(_PACKAGE / "_mixin.py") & _ALL_OPS)


def test_missing_native_op_table_reports_import_error():
    code = (
        "import importlib\n"
        "import neoconstruct._neoconstruct_core as core\n"
        "import neoconstruct._ops as ops\n"
        "del core.op_table\n"
        "try:\n"
        "    importlib.reload(ops)\n"
        "except ImportError as exc:\n"
        "    print('ImportError:', exc)\n"
        "else:\n"
        "    raise SystemExit('reload unexpectedly succeeded')\n"
    )
    proc = subprocess.run(
        [sys.executable, "-c", code],
        capture_output=True,
        text=True,
        cwd=str(_PACKAGE.parents[1]),
        timeout=60,
    )
    assert proc.returncode == 0, proc.stderr
    assert "ImportError" in proc.stdout and "op_table" in proc.stdout
