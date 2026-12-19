"""BL-05c 集成回归：Enum decmapping 值类型与 Rust 运行期返回类型单源。

EnumDescriptor 在编译期用 ``EnumIntegerString.new`` 预构造 decmapping（Python 侧，
现从规范源 ``_internals`` 加载）；Rust 运行期 ``EnumNode.parse`` 直接返回 dict 中的
预构造实例，fallback 用 ``EnumInteger`` 构造。两者必须是同一类对象（AR-15）。
"""

import pytest

import os
import subprocess
import sys
import textwrap
from pathlib import Path

from dataclasses import dataclass
from typing import Any

from neoconstruct import Enum, Int8ub, StructMixin, field
import neoconstruct._descriptors as descriptors
import neoconstruct._internals as internals

_PACKAGE_DIR = Path(descriptors.__file__).resolve().parent
_PYTHON_DIR = _PACKAGE_DIR.parent


def _run_fresh(code: str) -> None:
    """在全新解释器中执行 ``code``（子进程）；失败时带输出断言。

    与 tests/integration/test_import_order_regressions.py 的 _run_fresh 同模式：
    设置 PYTHONPATH 指向 python/ 目录，覆盖真正 fresh 的导入顺序。
    """
    env = dict(os.environ)
    existing = env.get("PYTHONPATH")
    env["PYTHONPATH"] = str(_PYTHON_DIR) + (
        os.pathsep + existing if existing else ""
    )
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


class TestEnumMappingSingleSource:
    def test_enum_descriptor_decmapping_value_type(self):
        e = Enum(Int8ub, one=1, two=2)
        dec_value = next(iter(e.decmapping.values()))
        assert type(dec_value) is internals.EnumIntegerString
        assert type(dec_value) is descriptors.EnumIntegerString

    def test_enum_in_struct_roundtrip(self):
        @dataclass
        class S(StructMixin):
            status: Any = field(Enum(Int8ub, idle=0, busy=1))

        parsed = S.parse(b"\x01")
        assert parsed.status == "busy"
        assert isinstance(parsed.status, internals.EnumIntegerString)
        built = S(status="busy").build()
        assert built == b"\x01"

    def test_enum_in_struct_unmapped_fallback_type(self):
        @dataclass
        class S(StructMixin):
            status: Any = field(Enum(Int8ub, idle=0))

        parsed = S.parse(b"\xff")
        assert int(parsed.status) == 255
        assert type(parsed.status) is internals.EnumInteger

    def test_fresh_subprocess_descriptors_first(self):
        """fresh 解释器：``_descriptors`` 先导入，identity 与映射行为成立。"""
        _run_fresh(
            """
            import neoconstruct._descriptors as d
            import neoconstruct._internals as i

            assert d.EnumInteger is i.EnumInteger
            assert d.EnumIntegerString is i.EnumIntegerString

            from dataclasses import dataclass
            from neoconstruct import Enum, Int8ub, StructMixin, field

            @dataclass
            class S(StructMixin):
                status: object = field(Enum(Int8ub, idle=0, busy=1))

            parsed = S.parse(b"\\x01")
            assert parsed.status == "busy"
            assert type(parsed.status) is i.EnumIntegerString
            assert int(parsed.status) == 1
            assert S(status="idle").build() == b"\\x00"
            """
        )

    def test_fresh_subprocess_internals_first(self):
        """fresh 解释器：``_internals`` 先导入（规范叶子源），identity 与映射行为成立。"""
        _run_fresh(
            """
            import neoconstruct._internals as i
            import neoconstruct._descriptors as d

            assert d.EnumInteger is i.EnumInteger
            assert d.EnumIntegerString is i.EnumIntegerString

            from dataclasses import dataclass
            from neoconstruct import Enum, Int8ub, StructMixin, field

            @dataclass
            class S(StructMixin):
                status: object = field(Enum(Int8ub, idle=0))

            parsed = S.parse(b"\\xff")
            assert int(parsed.status) == 255
            assert type(parsed.status) is i.EnumInteger
            assert S(status="idle").build() == b"\\x00"
            """
        )

    def test_enum_build_in_struct_error_semantics(self):
        @dataclass
        class S(StructMixin):
            status: Any = field(Enum(Int8ub, idle=0))

        assert S(status="idle").build() == b"\x00"
        assert S(status=internals.EnumInteger(0)).build() == b"\x00"
        from neoconstruct import MappingError

        with pytest.raises(MappingError):
            S(status="nope").build()
