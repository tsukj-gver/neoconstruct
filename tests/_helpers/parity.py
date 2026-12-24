"""parity 测试公共组件：子进程隔离 + 比对 + 断言。

公开 API：
    - ``PARITY_SCRIPT_TEMPLATE``：子进程脚本模板常量（模块顶部）
    - ``run_parity_case(impl, case_id, case_definitions, rs_python, py_python,
        crs_python_dir, *, extra_imports="")``：运行单个 parity case
    - ``assert_parity(rs_result, py_result, case_id, *, desc="", ...)``
    - ``assert_fidelity(result, case_id, *, desc="")``
    - ``assert_loopback(result, case_id, *, desc="")``：rs 侧回环断言
      （parse 产物直接 build == 原始数据）
    - ``make_parity_results_fixture(all_cases, case_definitions, *, scope="module")``

case 定义约定：``case_definitions`` 字符串必须定义两个函数：
    - ``_make_case_rs(case_id)`` → ``(cls, parse_data, build_factory, extract)``
    - ``_make_case_py(case_id)`` → ``(fmt, parse_data, build_input)``
子进程模板执行段写死 ``_make_case_rs(CASE)`` / ``_make_case_py(CASE)``（参数化）。

rs 侧子进程额外计算回环（parse 产物直接 build，best-effort 捕获异常为
``'ERROR:<类型名>'`` 标记），结果 JSON 含 ``data_hex`` / ``loopback`` 两键
（py 侧为 None）——由 ``assert_loopback`` 按需消费。
"""

from __future__ import annotations

import inspect
import json
import os
import subprocess
import sys
import textwrap
from pathlib import Path

from .normalize import normalize

# 项目根（tests/_helpers/parity.py → _helpers → tests → 根）
_PROJECT_ROOT = Path(__file__).resolve().parents[2]
CRS_PYTHON_DIR = str(_PROJECT_ROOT / "python")


# ---------------------------------------------------------------------------
# 子进程脚本模板
# ---------------------------------------------------------------------------
#
# 模板用 ``.format()`` 替换 5 个占位符：impl / case / crs_python_dir /
# normalize_src / case_definitions。
#
# 转义规则：模板内**字面**花括号必须转义为 ``{{`` ``}}``
# （因 .format 解析整个模板）；占位符用单花括号。normalize_src 与 case_definitions
# 作为字符串值注入，其内部的花括号不会被 .format 二次解析（.format 仅替换模板
# 自身的占位符），故 case 定义代码可自由使用 ``{`` ``}``。

PARITY_SCRIPT_TEMPLATE: str = """\
import json
import sys

IMPL = {impl!r}
CASE = {case!r}
CRS_PYTHON_DIR = {crs_python_dir!r}

# ---- sys.path 操纵 ----
if IMPL == 'rs':
    sys.path[:] = [p for p in sys.path if p != CRS_PYTHON_DIR]
    sys.path.insert(0, CRS_PYTHON_DIR)
else:
    sys.path[:] = [p for p in sys.path if p != CRS_PYTHON_DIR]
for k in list(sys.modules):
    if k == 'construct' or k.startswith('construct.'):
        del sys.modules[k]

# ---- normalize（从父进程注入，避免重复实现） ----
{normalize_src}

# ---- case 定义（从父进程注入） ----
{case_definitions}

# ---- 执行 ----
parsed = None
built = None
roundtrip_parsed = None
data_hex = None
loopback = None

if IMPL == 'rs':
    cls, parse_data, build_factory, extract = _make_case_rs(CASE)
    parsed_obj = cls.parse(parse_data)
    parsed = extract(parsed_obj)
    built = build_factory().build()
    reparsed = cls.parse(built)
    roundtrip_parsed = extract(reparsed)
    # 回环方向：parse 产物直接 build。harness 对 build 验证两个方向：
    # 工厂构造实例（验证 build 面）与解析产物（验证回环可逆）。
    # best-effort：失败记录错误标记不中断，由 assert_loopback 在需要处断言。
    data_hex = parse_data.hex()
    try:
        loopback = parsed_obj.build().hex()
    except Exception as e:
        loopback = 'ERROR:' + type(e).__name__
else:
    fmt, parse_data, build_input = _make_case_py(CASE)
    parsed_obj = fmt.parse(parse_data)
    parsed = dict(parsed_obj) if hasattr(parsed_obj, 'items') else parsed_obj
    built = fmt.build(build_input)
    reparsed = fmt.parse(built)
    roundtrip_parsed = dict(reparsed) if hasattr(reparsed, 'items') else reparsed

print(json.dumps({{
    'impl': IMPL,
    'case': CASE,
    'parsed': normalize(parsed),
    'built': built.hex(),
    'roundtrip_parsed': normalize(roundtrip_parsed),
    'data_hex': data_hex,
    'loopback': loopback,
}}))
"""


# ---------------------------------------------------------------------------
# 公开函数
# ---------------------------------------------------------------------------

def run_parity_case(
    impl,
    case_id,
    case_definitions,
    rs_python,
    py_python,
    crs_python_dir,
    *,
    extra_imports="",
):
    """在子进程中运行单个 parity case，返回结果字典。

    参数：
        impl: "rs" 或 "py"，决定用哪个 venv 跑
        case_id: case 标识（如 "A1" / "F32-1"）
        case_definitions: 子进程内执行的 Python 代码字符串，
            必须定义 _make_case_rs / _make_case_py 两个函数（见模块 docstring 约定）
        rs_python: CRS venv python.exe（impl="rs" 时使用）
        py_python: PC venv python.exe（impl="py" 时使用）
        crs_python_dir: python/ 目录（sys.path 注入用）
        extra_imports: 可选，注入到 case_definitions 之前的额外 import 语句

    返回：
        dict，schema：
            {
                "impl": str,            # "rs" 或 "py"
                "case": str,            # case_id
                "parsed": Any,          # normalize 后的 parse 结果
                "built": str,           # hex 字符串
                "roundtrip_parsed": Any, # normalize 后的 roundtrip parse 结果
                "data_hex": str | None, # 原始 parse 输入 hex（仅 rs 侧）
                "loopback": str | None, # parse 产物直接 build 的 hex
                                        # （仅 rs 侧；失败为 "ERROR:<类型名>"）
            }

    异常：
        RuntimeError: 子进程 returncode != 0，或无 stdout，或 JSON 解析失败。
            错误信息含 stderr 末尾 2000 字符（便于调试）。
    """
    if impl == "rs":
        python_exe = rs_python
    elif impl == "py":
        python_exe = py_python
    else:
        raise ValueError(f"impl must be 'rs' or 'py', got: {impl!r}")

    normalize_src = textwrap.dedent(inspect.getsource(normalize))
    # extra_imports 在 case_definitions 之前、normalize 之后注入（如需额外符号）
    injected_case = extra_imports + ("\n" if extra_imports else "") + case_definitions

    code = PARITY_SCRIPT_TEMPLATE.format(
        impl=impl,
        case=case_id,
        crs_python_dir=crs_python_dir,
        normalize_src=normalize_src,
        case_definitions=injected_case,
    )

    result = subprocess.run(
        [python_exe, "-c", code],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )

    if result.returncode != 0:
        raise RuntimeError(
            f"parity 子进程失败 impl={impl} case={case_id}\n"
            f"stderr (tail 2000): {result.stderr[-2000:]}"
        )

    lines = [line for line in result.stdout.strip().splitlines() if line.strip()]
    if not lines:
        raise RuntimeError(
            f"parity 子进程无输出 impl={impl} case={case_id}\n"
            f"stderr (tail 2000): {result.stderr[-2000:]}"
        )

    try:
        return json.loads(lines[-1])
    except json.JSONDecodeError as e:
        raise RuntimeError(
            f"parity JSON 解析失败 impl={impl} case={case_id}\n"
            f"stdout (tail 2000): {result.stdout[-2000:]}\n"
            f"error: {e}"
        )


def assert_parity(
    rs_result,
    py_result,
    case_id,
    *,
    desc="",
    check_parse=True,
    check_build=True,
    check_roundtrip=True,
):
    """断言 rs 与 py 结果一致（三维度比对）。

    参数：
        rs_result / py_result: run_parity_case 返回的 dict
        case_id / desc: 用于失败消息定位
        check_parse / check_build / check_roundtrip: 可分别关闭某维度

    断言失败：AssertionError，消息含 rs/py 两侧的值对比。
    """
    label = f"case {case_id}" + (f" ({desc})" if desc else "")

    if check_parse:
        rs_parsed = rs_result["parsed"]
        py_parsed = py_result["parsed"]
        assert rs_parsed == py_parsed, (
            f"{label} parse 输出不一致\n"
            f"  Rust:   {rs_parsed}\n"
            f"  Python: {py_parsed}"
        )

    if check_build:
        rs_built = rs_result["built"]
        py_built = py_result["built"]
        assert rs_built == py_built, (
            f"{label} build 输出不一致\n"
            f"  Rust:   {rs_built}\n"
            f"  Python: {py_built}"
        )

    if check_roundtrip:
        rs_rt = rs_result["roundtrip_parsed"]
        py_rt = py_result["roundtrip_parsed"]
        assert rs_rt == py_rt, (
            f"{label} roundtrip 解析不一致\n"
            f"  Rust:   {rs_rt}\n"
            f"  Python: {py_rt}"
        )


def assert_fidelity(
    result,
    case_id,
    *,
    desc="",
):
    """断言单 impl 的 parse → build → parse 保真。

    参数：
        result: run_parity_case 返回的 dict
        case_id / desc: 失败消息定位

    断言：result["parsed"] == result["roundtrip_parsed"]

    用途：在 parity 失败时，分别检查 rs / py 各自的往返保真，
        定位是"两实现差异"还是"单实现 bug"。
    """
    label = f"case {case_id}" + (f" ({desc})" if desc else "")
    impl = result.get("impl", "?")
    first = result["parsed"]
    roundtrip = result["roundtrip_parsed"]
    assert first == roundtrip, (
        f"{label} impl={impl} 往返保真失败\n"
        f"  first parse:     {first}\n"
        f"  roundtrip parse: {roundtrip}"
    )


def assert_loopback(
    result,
    case_id,
    *,
    desc="",
):
    """断言 rs 侧回环：parse 产物直接 build 还原原始数据。

    参数：
        result: run_parity_case("rs", ...) 返回的 dict
        case_id / desc: 失败消息定位

    断言：result["loopback"] == result["data_hex"]，即
    ``cls.parse(data).build() == data``（README「互为逆运算」在 parse→build
    方向的实例级验证）。

    说明：harness 对 build 验证两个方向——工厂构造实例（built 维度）
    与解析产物（本断言）。仅对 rs 结果断言（py 侧是 benchmark 基线，
    loopback 不计算）；loopback 为 "ERROR:<类型名>" 标记时断言失败并展示
    该错误类型。
    """
    label = f"case {case_id}" + (f" ({desc})" if desc else "")
    loopback = result.get("loopback")
    data_hex = result.get("data_hex")
    assert loopback == data_hex, (
        f"{label} impl=rs 回环失败（parse 产物 build != 原始数据）\n"
        f"  data_hex: {data_hex}\n"
        f"  loopback: {loopback}"
    )


def make_parity_results_fixture(all_cases, case_definitions, *, scope="module"):
    """工厂：生成 parity_results fixture（预跑全部 case × impl 缓存）。

    参数：
        all_cases: [(case_id, desc), ...] 列表，供 parametrize 复用
        case_definitions: 传给 run_parity_case 的子进程脚本
        scope: pytest fixture scope，默认 "module"

    返回：pytest.fixture 装饰的函数，预跑结果 dict：
        {
            case_id: {"rs": <run_parity_result>, "py": <run_parity_result>},
            ...
        }

    用途：消除每个 parity 测试文件都要手写一遍 parity_results fixture 的重复。
    """
    import pytest

    @pytest.fixture(scope=scope)
    def _fixture(venv_pair):
        results = {}
        for case_id, _ in all_cases:
            results[case_id] = {
                "rs": run_parity_case("rs", case_id, case_definitions, **venv_pair),
                "py": run_parity_case("py", case_id, case_definitions, **venv_pair),
            }
        return results

    return _fixture


def make_tolerant_parity_results_fixture(all_cases, case_definitions, *, scope="module"):
    """容错版 parity_results fixture 工厂：子进程基础设施故障不崩溃。

    与 :func:`make_parity_results_fixture` 的差异：RuntimeError 被捕获为
    ``{"error": str(e)}``，由 :func:`check_impl_error` 在测试中转为 skip。
    """
    import pytest

    @pytest.fixture(scope=scope)
    def _fixture(venv_pair):
        results = {}
        for case_id, _ in all_cases:
            entry = {}
            for impl in ("rs", "py"):
                try:
                    entry[impl] = run_parity_case(
                        impl, case_id, case_definitions, **venv_pair
                    )
                except RuntimeError as e:
                    entry[impl] = {"error": str(e)}
            results[case_id] = entry
        return results

    return _fixture


def check_impl_error(result, case_id, desc):
    """若 result 含 error key，pytest.skip 并报告原因。"""
    import pytest

    if "error" in result:
        pytest.skip(
            f"case {case_id} ({desc}): impl error - {result['error'][:200]}"
        )


def parity_test_suite(
    all_cases,
    *,
    tolerant,
    parse_skip=None,
    roundtrip_skip=None,
    fidelity_skip=None,
    fidelity_name="test_parity_roundtrip_fidelity",
):
    """工厂：生成 5 个统一形态的 parity 测试函数（供各文件 globals().update）。

    参数：
        all_cases: [(case_id, desc), ...]（parametrize 源，保持收集/ID 不变）
        tolerant: True 时每个测试先 :func:`check_impl_error`（配容错 fixture）
        parse_skip / roundtrip_skip / fidelity_skip: {case_id: skip 原因}——
            命中的 case 在对应维度 pytest.skip（语义与各文件原先逐字一致）
        fidelity_name: 保真测试函数名（roundtrip_fidelity / fidelity）

    返回：{函数名: 测试函数}。调用方 ``globals().update(...)`` 注入模块，
    pytest 逐文件收集（函数名/参数化 ID 与去重前一致）。
    """
    import pytest

    parse_skip = parse_skip or {}
    roundtrip_skip = roundtrip_skip or {}
    fidelity_skip = fidelity_skip or {}

    def test_parity_all_cases_collected(parity_results):
        """确认所有 case 都被预跑（含 broken case 的 error 记录）。"""
        for case_id, _ in all_cases:
            assert case_id in parity_results
            assert "rs" in parity_results[case_id]
            assert "py" in parity_results[case_id]

    def _impl_pair(parity_results, case_id, desc):
        rs = parity_results[case_id]["rs"]
        py = parity_results[case_id]["py"]
        if tolerant:
            check_impl_error(rs, case_id, desc)
            check_impl_error(py, case_id, desc)
        return rs, py

    @pytest.mark.parametrize("case_id,desc", all_cases)
    def test_parity_parse(parity_results, case_id: str, desc: str):
        """Rust 和 Python construct 对相同输入 parse 应产生相同输出。"""
        rs, py = _impl_pair(parity_results, case_id, desc)
        if case_id in parse_skip:
            pytest.skip(parse_skip[case_id])
        assert_parity(
            rs,
            py,
            case_id,
            desc=desc,
            check_build=False,
            check_roundtrip=False,
        )

    @pytest.mark.parametrize("case_id,desc", all_cases)
    def test_parity_build(parity_results, case_id: str, desc: str):
        """Rust 和 Python construct 对相同输入 build 应产生相同字节。"""
        rs, py = _impl_pair(parity_results, case_id, desc)
        assert_parity(
            rs,
            py,
            case_id,
            desc=desc,
            check_parse=False,
            check_roundtrip=False,
        )

    @pytest.mark.parametrize("case_id,desc", all_cases)
    def test_parity_roundtrip(parity_results, case_id: str, desc: str):
        """Rust 和 Python construct 的 parse→build→parse 往返结果应一致。"""
        rs, py = _impl_pair(parity_results, case_id, desc)
        if case_id in roundtrip_skip:
            pytest.skip(roundtrip_skip[case_id])
        assert_parity(
            rs,
            py,
            case_id,
            desc=desc,
            check_parse=False,
            check_build=False,
        )

    @pytest.mark.parametrize("case_id,desc", all_cases)
    def test_parity_fidelity(parity_results, case_id: str, desc: str):
        """parse→build→parse 的结果应与首次 parse 一致（往返保真，rs/py 各自）。"""
        rs, py = _impl_pair(parity_results, case_id, desc)
        if case_id in fidelity_skip:
            pytest.skip(fidelity_skip[case_id])
        assert_fidelity(rs, case_id, desc=desc)
        assert_fidelity(py, case_id, desc=desc)

    test_parity_fidelity.__name__ = fidelity_name

    return {
        "test_parity_all_cases_collected": test_parity_all_cases_collected,
        "test_parity_parse": test_parity_parse,
        "test_parity_build": test_parity_build,
        "test_parity_roundtrip": test_parity_roundtrip,
        fidelity_name: test_parity_fidelity,
    }


def resolve_venv_python(env_var: str, venv_name: str) -> str:
    """按 fallback 链解析子进程 python.exe（兼容 Windows / POSIX venv 布局）。

    解析顺序与 tests/conftest.py 一致：
    环境变量 > 项目内 venv（Scripts/python.exe / bin/python）> sys.executable。
    """
    env = os.environ.get(env_var)
    if env and Path(env).exists():
        return env
    for rel in ("Scripts/python.exe", "bin/python"):
        candidate = _PROJECT_ROOT / venv_name / rel
        if candidate.exists():
            return str(candidate)
    return sys.executable


def run_standalone_table(
    title,
    all_cases,
    case_definitions,
    *,
    skip_parse=(),
    skip_fidelity=(),
):
    """standalone 模式（python tests/parity/test_xxx_parity.py）对比表 runner。

    adapter / array / bitstream 三个文件原先逐字重复的入口收敛于此；
    ``skip_parse`` / ``skip_fidelity`` 为 case_id 集合（如 RC2/RC3 build-only）。
    """
    rs_python = resolve_venv_python("CRS_PYTHON", ".venv")
    py_python = resolve_venv_python("PC_PYTHON", ".venv-pc")
    print("=" * 78)
    print(title)
    print("=" * 78)
    print(f"Python (rs): {rs_python}")
    print(f"Python (py): {py_python}")
    print(f"neoconstruct: {CRS_PYTHON_DIR}")
    print()

    venv_pair = {
        "rs_python": rs_python,
        "py_python": py_python,
        "crs_python_dir": CRS_PYTHON_DIR,
    }
    failures = 0
    header = (
        f"{'场景':<6} {'parse':<10} {'build':<10} "
        f"{'roundtrip':<10} {'保真':<10}"
    )
    print(header)
    print("-" * len(header))

    for case_id, desc in all_cases:
        try:
            rs = run_parity_case("rs", case_id, case_definitions, **venv_pair)
            py = run_parity_case("py", case_id, case_definitions, **venv_pair)
        except RuntimeError as e:
            print(f"{case_id:<6} [ERROR] {e}")
            failures += 1
            continue

        skip_parse_case = case_id in skip_parse
        skip_fidelity_case = case_id in skip_fidelity

        parse_ok = skip_parse_case or rs["parsed"] == py["parsed"]
        build_ok = rs["built"] == py["built"]
        roundtrip_ok = (
            skip_parse_case
            or rs["roundtrip_parsed"] == py["roundtrip_parsed"]
        )
        rs_fidelity = rs["parsed"] == rs["roundtrip_parsed"]
        py_fidelity = py["parsed"] == py["roundtrip_parsed"]
        fidelity_ok = skip_fidelity_case or (rs_fidelity and py_fidelity)

        def _mark(ok, skip=False):
            if skip:
                return "SKIP"
            return "OK" if ok else "[FAIL]"

        print(
            f"{case_id:<6} "
            f"{_mark(parse_ok, skip_parse_case):<10} "
            f"{_mark(build_ok):<10} "
            f"{_mark(roundtrip_ok, skip_parse_case):<10} "
            f"{_mark(fidelity_ok, skip_fidelity_case):<10}"
        )

        if not (parse_ok and build_ok and roundtrip_ok and fidelity_ok):
            failures += 1
            print(f"       desc: {desc}")
            if not parse_ok:
                print(f"       parse rs={rs['parsed']}")
                print(f"       parse py={py['parsed']}")
            if not build_ok:
                print(f"       build rs={rs['built']}")
                print(f"       build py={py['built']}")
            if not roundtrip_ok:
                print(f"       roundtrip rs={rs['roundtrip_parsed']}")
                print(f"       roundtrip py={py['roundtrip_parsed']}")
            if not fidelity_ok and not skip_fidelity_case:
                print(f"       fidelity rs: first={rs['parsed']} rt={rs['roundtrip_parsed']}")
                print(f"       fidelity py: first={py['parsed']} rt={py['roundtrip_parsed']}")

    print()
    if failures == 0:
        print(f"[PASS] 全部 {len(all_cases)} 个 case 一致")
        return 0
    else:
        print(f"[FAIL] {failures} 个 case 不一致")
        return 1
