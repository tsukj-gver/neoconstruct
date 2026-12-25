"""导入顺序回归：消除 ``_descriptors`` ⇄ ``_conditional`` 的循环依赖。

锁定契约：

- ``Renamed`` 归 ``constructors.struct``、``Pass`` 归 ``constructors.wrappers``；
  ``UnionDescriptor`` / ``SequenceDescriptor`` 直接使用 ``Renamed``，
  不再局部 ``from ._conditional import``。
- ``_conditional`` 顶层**无条件**从 family owner 导入 ``Pass``、``Renamed``，
  不再用 ``try/except ImportError`` 把真实错误掩成
  ``"Pass descriptor is required ... (Rust extension not built)"``；旧
  ``_descriptors`` 兼容层不再参与该导入链。
- 公开导出兼容：``neoconstruct.Renamed`` /
  ``neoconstruct._conditional.Renamed`` / ``neoconstruct._descriptors.Renamed``
  是同一个类。
- fresh subprocess 按 ``_conditional`` 先 / ``_descriptors`` 先导入后，条件构造器
  与短 schema 的编译/parse/build 均正常。
"""

import ast
import os
import subprocess
import sys
import textwrap
from pathlib import Path

import neoconstruct
import neoconstruct._conditional as _conditional
import neoconstruct._descriptors as _descriptors

_PACKAGE_DIR = Path(_descriptors.__file__).resolve().parent
_PYTHON_DIR = _PACKAGE_DIR.parent


def _run_fresh(code: str) -> str:
    """在全新解释器中执行 ``code``（子进程），返回 stdout；失败时带输出断言。"""
    env = dict(os.environ)
    existing = env.get("PYTHONPATH")
    env["PYTHONPATH"] = str(_PYTHON_DIR) + (
        os.pathsep + existing if existing else ""
    )
    # 供“绕过 __init__.py”的子进程构造包 stub 用。
    env["NEOCONSTRUCT_PACKAGE_DIR"] = str(_PACKAGE_DIR)
    proc = subprocess.run(
        [sys.executable, "-c", textwrap.dedent(code)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
        timeout=120,
    )
    assert proc.returncode == 0, (
        "fresh subprocess failed (rc={})\n--- stdout ---\n{}\n--- stderr ---\n{}"
        .format(proc.returncode, proc.stdout, proc.stderr)
    )
    return proc.stdout


# ---------------------------------------------------------------------------
# fresh subprocess：两种导入顺序
# ---------------------------------------------------------------------------


def test_fresh_subprocess_conditional_first():
    """``_conditional`` 先导入：条件构造器可用，短 schema 编译/parse/build 正常。"""
    out = _run_fresh(
        """
        import neoconstruct._conditional as conditional
        from neoconstruct import (
            FocusedSeq,
            If,
            Int8ub,
            Renamed,
            Select,
            StructMixin,
            Switch,
            field,
        )
        import neoconstruct._descriptors as descriptors
        from dataclasses import dataclass

        # 顶层无条件导入：指向 _descriptors 中的同一对象，不存在 Pass=None 回退。
        assert conditional.Pass is descriptors.Pass
        assert conditional.Renamed is descriptors.Renamed
        assert Renamed is descriptors.Renamed
        assert "Renamed" in conditional.__all__
        assert "Renamed" in descriptors.__all__

        # If / Switch / Select / FocusedSeq 构造器都可用。
        if_desc = If(True, Int8ub)
        assert type(if_desc).__name__ == "IfThenElseDescriptor"
        assert if_desc.elsesubcon is descriptors.Pass
        assert Switch(0, {0: Int8ub}).default is descriptors.Pass
        assert Select(Int8ub).subcons == [Int8ub]
        assert FocusedSeq("x", Renamed("x", Int8ub)).parsebuildfrom == "x"

        @dataclass
        class Packet(StructMixin):
            flag: int = field(Int8ub)
            value: object = field(If(flag > 0, Int8ub))

        parsed = Packet.parse(b"\\x01\\x2a")
        assert (parsed.flag, parsed.value) == (1, 42)
        assert parsed.build() == b"\\x01\\x2a"
        assert Packet.parse(b"\\x00").value is None
        print("conditional-first-ok")
        """
    )
    assert "conditional-first-ok" in out


def test_fresh_subprocess_descriptors_first():
    """``_descriptors`` 先导入：Union/Sequence 构造可用，随后条件构造器也正常。"""
    out = _run_fresh(
        """
        import neoconstruct._descriptors as descriptors
        from neoconstruct import (
            If,
            Int8ub,
            StructMixin,
            field,
        )
        from dataclasses import dataclass

        # 旧实现在 Union/Sequence 构造时会局部 import _conditional（形成循环）。
        union = descriptors.Union(
            None, raw=descriptors.Bytes(2), ints=descriptors.Int16ub
        )
        assert [type(s) for s in union.subcons] == [descriptors.Renamed] * 2
        assert [s.name for s in union.subcons] == ["raw", "ints"]
        seq = descriptors.Sequence(
            count=descriptors.Int8ub, payload=descriptors.Bytes(2)
        )
        assert [type(s) for s in seq.subcons] == [descriptors.Renamed] * 2
        assert [s.name for s in seq.subcons] == ["count", "payload"]

        import neoconstruct._conditional as conditional

        assert conditional.Renamed is descriptors.Renamed
        assert conditional.Pass is descriptors.Pass
        assert conditional.If(True, descriptors.Int8ub).elsesubcon is descriptors.Pass

        @dataclass
        class Packet(StructMixin):
            flag: int = field(Int8ub)
            value: object = field(If(flag > 0, Int8ub))

        parsed = Packet.parse(b"\\x01\\x2a")
        assert (parsed.flag, parsed.value) == (1, 42)
        assert parsed.build() == b"\\x01\\x2a"
        assert Packet.parse(b"\\x00").value is None
        print("descriptors-first-ok")
        """
    )
    assert "descriptors-first-ok" in out


# ---------------------------------------------------------------------------
# 绕过 __init__.py 的固定导入顺序，真正验证“谁先谁后”都成立
# ---------------------------------------------------------------------------


_STUB_PACKAGE_PRELUDE = """
    import os, sys, types

    # 直接加载已有包目录、不执行 neoconstruct/__init__.py，避免它固定的
    # “先 _descriptors 后 _conditional”掩盖目标模块自身的导入顺序。
    pkg = types.ModuleType("neoconstruct")
    pkg.__path__ = [os.environ["NEOCONSTRUCT_PACKAGE_DIR"]]
    sys.modules["neoconstruct"] = pkg
"""


def test_fresh_subprocess_conditional_first_without_package_init():
    """真正先加载 ``_conditional``：它无条件加载 ``_descriptors`` 并正常工作。"""
    out = _run_fresh(
        _STUB_PACKAGE_PRELUDE
        + """
    import neoconstruct._conditional as conditional
    import neoconstruct._descriptors as descriptors

    assert conditional.Pass is descriptors.Pass
    assert conditional.Renamed is descriptors.Renamed
    desc = conditional.If(True, descriptors.Int8ub)
    assert desc.elsesubcon is descriptors.Pass
    desc2 = conditional.If(False, descriptors.Int8ub)
    assert desc2.elsesubcon is descriptors.Pass
    print("conditional-first-no-init-ok")
    """
    )
    assert "conditional-first-no-init-ok" in out


def test_fresh_subprocess_descriptors_first_does_not_load_conditional():
    """``_descriptors`` 不再依赖 ``_conditional``（连延迟导入也没有）。"""
    out = _run_fresh(
        _STUB_PACKAGE_PRELUDE
        + """
    import neoconstruct._descriptors as descriptors

    # 旧实现在 Union/Sequence 构造时局部 import _conditional，会把
    # neoconstruct._conditional 拉进 sys.modules 并卷入循环初始化。
    union = descriptors.Union(
        None, raw=descriptors.Bytes(2), ints=descriptors.Int16ub
    )
    seq = descriptors.Sequence(
        count=descriptors.Int8ub, payload=descriptors.Bytes(2)
    )
    assert type(union.subcons[0]) is descriptors.Renamed
    assert type(seq.subcons[0]) is descriptors.Renamed
    assert "neoconstruct._conditional" not in sys.modules, (
        "_descriptors 不得（直接或延迟）导入 _conditional"
    )
    print("descriptors-first-isolated-ok")
    """
    )
    assert "descriptors-first-isolated-ok" in out


def test_conditional_does_not_depend_on_descriptors_initialization():
    """``_conditional`` 从 family owner 取 Pass/Renamed，不依赖 ``_descriptors`` 初始化。"""
    out = _run_fresh(
        _STUB_PACKAGE_PRELUDE
        + """
    # 模拟 _descriptors 仍处于初始化中（空模块）；conditional 不应依赖它。
    sys.modules["neoconstruct._descriptors"] = types.ModuleType(
        "neoconstruct._descriptors"
    )
    import neoconstruct._conditional as conditional
    from neoconstruct.constructors.primitive import Int8ub
    from neoconstruct.constructors.struct import Renamed
    from neoconstruct.constructors.wrappers import Pass

    assert conditional.Pass is Pass
    assert conditional.Renamed is Renamed
    if_desc = conditional.If(True, Int8ub)
    assert if_desc.elsesubcon is Pass
    print("conditional-independent-ok")
    """
    )
    assert "conditional-independent-ok" in out


# ---------------------------------------------------------------------------
# 同进程可观察到的导出/结构不变量
# ---------------------------------------------------------------------------


def test_renamed_is_single_shared_public_class():
    """公开导出兼容：三个路径指向同一个 Renamed 类。"""
    assert _conditional.Renamed is _descriptors.Renamed
    assert neoconstruct.Renamed is _descriptors.Renamed
    assert _conditional.Pass is _descriptors.Pass
    assert "Renamed" in _conditional.__all__
    assert "Renamed" in _descriptors.__all__


def test_descriptors_module_has_no_conditional_imports():
    """源码级不变量：_descriptors.py 中不存在任何对 _conditional 的 import。"""
    source = Path(_descriptors.__file__).read_text(encoding="utf-8")
    tree = ast.parse(source)
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom):
            assert node.module != "_conditional", (
                "_descriptors 不得从 _conditional 导入（含函数内延迟导入）"
            )
        elif isinstance(node, ast.Import):
            for alias in node.names:
                assert alias.name != "neoconstruct._conditional"


def test_conditional_imports_pass_and_renamed_unconditionally_at_top_level():
    """源码级不变量：_conditional 从 family owner 顶层导入 Pass、Renamed（无 try/except）。"""
    source = Path(_conditional.__file__).read_text(encoding="utf-8")
    tree = ast.parse(source)
    top_level_names = {}
    for node in tree.body:
        if isinstance(node, ast.ImportFrom):
            top_level_names.setdefault(node.module, set()).update(
                alias.name for alias in node.names
            )
    assert "Pass" in top_level_names.get("constructors.wrappers", set()), (
        "_conditional 必须在模块顶层无条件从 constructors.wrappers 导入 Pass"
    )
    assert "Renamed" in top_level_names.get("constructors.struct", set()), (
        "_conditional 必须在模块顶层无条件从 constructors.struct 导入 Renamed"
    )
    assert "_descriptors" not in top_level_names, (
        "_conditional 不应再依赖旧 _descriptors 初始化"
    )


def test_conditional_expression_types_come_from_expr_not_mixin():
    """表达式类型归 _expr 所有；_conditional 不再依赖 _mixin 模块。"""
    source = Path(_conditional.__file__).read_text(encoding="utf-8")
    tree = ast.parse(source)
    top_level_expr = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom):
            assert node.module != "_mixin", (
                "_conditional 不得从 _mixin 导入表达式类型"
            )
        if isinstance(node, ast.ImportFrom) and node.module == "_expr":
            if node in tree.body:
                top_level_expr.update(alias.name for alias in node.names)
    assert {"_FieldDescriptor", "_ExprRef"} <= top_level_expr, (
        "_conditional 必须从 _expr 顶层导入 _FieldDescriptor/_ExprRef"
    )


def test_descriptors_do_not_import_mixin_for_expression_detection():
    """_descriptors 的表达式识别经 _params/_expr，不依赖 _mixin 模块。"""
    source = Path(_descriptors.__file__).read_text(encoding="utf-8")
    tree = ast.parse(source)
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom):
            assert node.module != "_mixin", (
                "_descriptors 不得从 _mixin 导入表达式识别"
            )
        elif isinstance(node, ast.Import):
            for alias in node.names:
                assert alias.name != "neoconstruct._mixin"
