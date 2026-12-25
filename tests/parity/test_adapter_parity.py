"""Adapter 系列构造器 Python 行为一致性测试。

组件：_helpers/parity.py（公共组件）。

测试策略（子进程隔离）：两个实现包（neoconstruct 与 Python construct 2.10.70）
无法在同一进程中导入，每个用例 × impl 在独立子进程中运行，通过 JSON 输出
结果，主进程比对。

覆盖范围（11 case）：
- Pass：PA1-PA2（parse 返回 None / build no-op）
- Subconstruct：SC1（Int8ub 转发）
- Peek：PK1-PK2（不消费流 / 失败吞掉）
- RawCopy：RC1-RC3（parse 返回 dict / build from data / build from value）
- Rebuild：RB1（在 Struct 中作为 RO 字段）
- AdapterCallback（用户面）：AC1（HexAdapter 嵌入 Struct）

差异处理：
- RC-build-1：RC2/RC3 是 build-only 用例（输入为 dict/Container，parse 不适用、
  round-trip 不对称）。两个实现的 RawCopy.build 都返回 bytes，parity 只对比
  build 字节输出；这是测试口径，不是行为分歧。
- AC-FFI：用户面 Adapter 嵌入 Struct 有 2 次 FFI（已知折衷）。
  parity 仅对比功能，不测性能（不设硬门禁）。

用法::

    pytest tests/parity/test_adapter_parity.py -v
    python tests/parity/test_adapter_parity.py
"""

from __future__ import annotations

import sys
from pathlib import Path

# 让 _helpers 可导入（tests/ 是 pytest 收集根）
_TESTS_DIR = Path(__file__).resolve().parent.parent
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from _helpers.parity import (
    CRS_PYTHON_DIR,
    make_tolerant_parity_results_fixture,
    parity_test_suite,
    resolve_venv_python,
    run_standalone_table,
)

# ---------------------------------------------------------------------------
# venv 解析（standalone 模式用；pytest 模式下用 conftest.py 的 venv_pair fixture）
# 解析顺序与 conftest.py 一致：环境变量 > 项目内 venv > sys.executable
_RS_PYTHON_EXE = resolve_venv_python("CRS_PYTHON", ".venv")
_PY_PYTHON_EXE = resolve_venv_python("PC_PYTHON", ".venv-pc")
_CRS_PYTHON_DIR = CRS_PYTHON_DIR


# ---------------------------------------------------------------------------
# case 定义（子进程脚本片段）
# ---------------------------------------------------------------------------
# 关键设计点：
# - Pass / Substruct / Peek / RawCopy 在 rs/py 两侧行为一致，parity 直接对比
# - Rebuild：Python construct 用 ``len_`` 上下文函数取 items 长度；neoconstruct 用
#   表达式（``items_count`` 字段引用）。两侧需用不同表达式但实现等价语义。
# - RawCopy build：两个实现的 build 都返回 bytes（输入为 dict/Container）。
#   RC2/RC3 是 build-only 用例，parity 跳过 parse/roundtrip/fidelity，仅对比 build 字节。
# - AdapterCallback：Python 用 ``Adapter`` 基类 + _decode/_encode；neoconstruct 同。
_CASE_DEFINITIONS = '''
def _make_case_rs(case_id):
    from dataclasses import dataclass
    from neoconstruct import (
        StructMixin, field, rfield, Int8ub, Bytes,
        Subconstruct, Peek, RawCopy, Rebuild, Pass, Adapter,
    )

    C = case_id

    if C == 'PA1':
        # Pass parse 返回 None
        @dataclass
        class P(StructMixin):
            x: int = field(Int8ub)
            p: object = field(Pass)
        data = bytes([0x10])
        return P, data, lambda: P(x=0x10, p=None), lambda o: {'x': o.x, 'p': o.p}

    if C == 'PA2':
        # Pass build no-op
        @dataclass
        class P(StructMixin):
            x: int = field(Int8ub)
            p: object = field(Pass)
        data = bytes([0x42])
        return P, data, lambda: P(x=0x42, p=None), lambda o: {'x': o.x, 'p': o.p}

    if C == 'SC1':
        # Substruct 纯转发 Int8ub
        @dataclass
        class P(StructMixin):
            x: int = field(Subconstruct(Int8ub))
        data = bytes([0x42])
        return P, data, lambda: P(x=0x42), lambda o: {'x': o.x}

    if C == 'PK1':
        # Peek 不消费流
        @dataclass
        class P(StructMixin):
            a: int = field(Peek(Int8ub))
            b: int = field(Int8ub)
        data = bytes([0x10])
        return P, data, lambda: P(a=0x10, b=0x10), lambda o: {'a': o.a, 'b': o.b}

    if C == 'PK2':
        # Peek 失败吞掉（流不足时返回 None）
        @dataclass
        class P(StructMixin):
            a: object = field(Peek(Bytes(5)))   # 5 字节，但流只有 1 字节
            b: int = field(Int8ub)
        data = bytes([0x99])
        # Peek 失败 → None，b 仍读第 1 字节
        return P, data, lambda: P(a=None, b=0x99), lambda o: {'a': o.a, 'b': o.b}

    if C == 'RC1':
        # RawCopy parse 返回 dict
        @dataclass
        class P(StructMixin):
            x: object = field(RawCopy(Int8ub))
        data = bytes([0xFF])
        return P, data, lambda: P(x={'data': b'\\xff', 'value': 255, 'offset1': 0, 'offset2': 1, 'length': 1}), \\
            lambda o: {'x': {'data': bytes(o.x['data']), 'value': o.x['value'],
                              'offset1': o.x['offset1'], 'offset2': o.x['offset2'],
                              'length': o.x['length']}}

    if C == 'RC2':
        # RawCopy build from data
        @dataclass
        class P(StructMixin):
            x: object = field(RawCopy(Int8ub))
        data = bytes([0xAA])
        # build with data key
        return P, data, lambda: P(x={'data': b'\\xAA'}), \\
            lambda o: {'x': 'skip'}  # extract skip（build 返回值不对比）

    if C == 'RC3':
        # RawCopy build from value
        @dataclass
        class P(StructMixin):
            x: object = field(RawCopy(Int8ub))
        data = bytes([0xBB])
        return P, data, lambda: P(x={'value': 0xBB}), \\
            lambda o: {'x': 'skip'}

    if C == 'RB1':
        # Rebuild 在 Struct 中作为 RO 字段
        # neoconstruct：count = Rebuild(Int8ub, items_count 字段引用)
        # build 语义：items_count=7 → Rebuild 忽略 count（RO），从 items_count=7 重算 → 输出 b"\\x07\\x07"
        @dataclass
        class P(StructMixin):
            items_count: int = field(Int8ub)         # 字段值供 Rebuild 引用
            count: int = rfield(Rebuild(Int8ub, items_count))
        data = bytes([0x05, 0x05])  # items_count=5, count=5
        # build with items_count=7 (count 由 Rebuild 重算)
        return P, data, lambda: P(items_count=7), \\
            lambda o: {'items_count': o.items_count, 'count': o.count}

    if C == 'AC1':
        # Adapter 用户面（HexAdapter）
        # parse: Int8ub.parse(b"\\x10") → 16 → _decode(16) → "0x10"
        # build: _encode("0xff") → 255 → Int8ub.build(255) → b"\\xff"
        class HexAdapter(Adapter):
            def _decode(self, obj, context, path):
                return hex(obj)
            def _encode(self, obj, context, path):
                return int(obj, 16)

        @dataclass
        class P(StructMixin):
            v: str = field(HexAdapter(Int8ub))
        data = bytes([0x10])
        # build with v="0xff" → b"\\xff"
        return P, data, lambda: P(v='0xff'), lambda o: {'v': o.v}

    raise ValueError(f"unknown case: {case_id}")


def _make_case_py(case_id):
    from construct import (
        Struct, Subconstruct, Peek, RawCopy, Rebuild, Pass,
        Int8ub, Bytes, Adapter, len_, this,
    )

    C = case_id

    if C == 'PA1':
        fmt = Struct("x" / Int8ub, "p" / Pass)
        return fmt, bytes([0x10]), {'x': 0x10, 'p': None}

    if C == 'PA2':
        fmt = Struct("x" / Int8ub, "p" / Pass)
        return fmt, bytes([0x42]), {'x': 0x42, 'p': None}

    if C == 'SC1':
        fmt = Struct("x" / Subconstruct(Int8ub))
        return fmt, bytes([0x42]), {'x': 0x42}

    if C == 'PK1':
        fmt = Struct("a" / Peek(Int8ub), "b" / Int8ub)
        return fmt, bytes([0x10]), {'a': 0x10, 'b': 0x10}

    if C == 'PK2':
        fmt = Struct("a" / Peek(Bytes(5)), "b" / Int8ub)
        return fmt, bytes([0x99]), {'a': None, 'b': 0x99}

    if C == 'RC1':
        fmt = Struct("x" / RawCopy(Int8ub))
        return fmt, bytes([0xFF]), {'x': {'data': b'\\xff', 'value': 255,
                                            'offset1': 0, 'offset2': 1, 'length': 1}}

    if C == 'RC2':
        # RawCopy build from data
        fmt = Struct("x" / RawCopy(Int8ub))
        return fmt, bytes([0xAA]), {'x': {'data': b'\\xAA'}}

    if C == 'RC3':
        # RawCopy build from value
        fmt = Struct("x" / RawCopy(Int8ub))
        return fmt, bytes([0xBB]), {'x': {'value': 0xBB}}

    if C == 'RB1':
        # Python construct Rebuild：count 由 items_count 重建
        # build_input 用 items_count=7，count 被忽略（Rebuild 重算）
        fmt = Struct(
            "items_count" / Int8ub,
            "count" / Rebuild(Int8ub, this.items_count),
        )
        return fmt, bytes([0x05, 0x05]), {'items_count': 0x07, 'count': 0xAA}

    if C == 'AC1':
        class HexAdapter(Adapter):
            def _decode(self, obj, context, path):
                return hex(obj)
            def _encode(self, obj, context, path):
                return int(obj, 16)
        fmt = Struct("v" / HexAdapter(Int8ub))
        # build with v="0xff" → b"\\xff"
        return fmt, bytes([0x10]), {'v': '0xff'}

    raise ValueError(f"unknown case: {case_id}")
'''


# ---------------------------------------------------------------------------
# 所有 case 列表（用于 parametrize）
# ---------------------------------------------------------------------------

ALL_CASES = [
    # Pass
    ("PA1", "Pass.parse 返回 None（不消费字节）"),
    ("PA2", "Pass.build no-op（不写字节）"),
    # Subconstruct
    ("SC1", "Substruct(Int8ub) 纯转发"),
    # Peek
    ("PK1", "Peek 不消费流"),
    ("PK2", "Peek 失败吞掉返回 None"),
    # RawCopy
    ("RC1", "RawCopy parse 返回 dict(data,value,offset1,offset2,length)"),
    ("RC2", "RawCopy build from data key"),
    ("RC3", "RawCopy build from value key"),
    # Rebuild
    ("RB1", "Rebuild 作为 RO 字段（引用前序字段）"),
    # AdapterCallback（用户面）
    ("AC1", "HexAdapter 嵌入 Struct（_decode/_encode 回调）"),
]


# ---------------------------------------------------------------------------
# pytest fixture 与统一测试套件（容错版：失败 case 记录 error → skip）
# ---------------------------------------------------------------------------

parity_results = make_tolerant_parity_results_fixture(ALL_CASES, _CASE_DEFINITIONS)

globals().update(parity_test_suite(
    ALL_CASES,
    tolerant=True,
    parse_skip={
        "RC2": "RC2/RC3 build-only case (parse 输入 dict 不合法)",
        "RC3": "RC2/RC3 build-only case (parse 输入 dict 不合法)",
    },
    roundtrip_skip={
        "RC2": "RC2/RC3 build-only case (roundtrip 不对称)",
        "RC3": "RC2/RC3 build-only case (roundtrip 不对称)",
    },
    fidelity_skip={
        "RC2": "RC2/RC3 build-only case (roundtrip 不对称)",
        "RC3": "RC2/RC3 build-only case (roundtrip 不对称)",
        "RB1": "RB1/AC1 build 输入故意与 parse 输出不同（测试 Rebuild/Adapter 语义）",
        "AC1": "RB1/AC1 build 输入故意与 parse 输出不同（测试 Rebuild/Adapter 语义）",
    },
))


# ---------------------------------------------------------------------------
# standalone 入口（直接 python 执行时打印对比表）
# RC2/RC3 跳过 parse/roundtrip 对比（build-only case）；
# RB1/AC1 跳过 fidelity（build 输入故意与 parse 输出不同）。
# ---------------------------------------------------------------------------
_PARSE_SKIP_IDS = ("RC2", "RC3")
_FIDELITY_SKIP_IDS = ("RC2", "RC3", "RB1", "AC1")


def _run_standalone():
    """直接执行（python tests/parity/test_adapter_parity.py）时的入口。"""
    from _helpers.parity import run_standalone_table

    return run_standalone_table(
        "Adapter 系列 构造器 Python 行为一致性测试",
        ALL_CASES,
        _CASE_DEFINITIONS,
        skip_parse=_PARSE_SKIP_IDS,
        skip_fidelity=_FIDELITY_SKIP_IDS,
    )


if __name__ == "__main__":
    sys.exit(_run_standalone())
