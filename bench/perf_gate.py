#!/usr/bin/env python
"""old→new 性能回归门禁：同一机器上对比两个已安装 neoconstruct 的解释器。

只覆盖**同语义普通热路径**（Struct parse/build、嵌套 StructRef、表达式字段、条件字段）；
类定义、Adapter 回调、错误路径与协议归一化不属于同语义门禁，不在此判定。

协议
----
- 每轮在两个解释器各起一个新子进程运行同一用例；轮次顺序逐轮交替（奇数轮 base 先、
  偶数轮 after 先），避免顺序漂移；所有轮次（含失败）都写入 JSON，不丢弃。
- 子进程内：先预热 ``--warmup`` 次，再 ``timeit.repeat(--repeat, number)``，取最小值
  作为该轮的单次调用耗时（ns）。``--number 0`` 表示按 ``--target-time`` 自动校准。
  子进程固定 ``PYTHONHASHSEED=0``。
- 点值 = 逐轮 after/base 比值的几何平均；95% CI 基于 log-ratio 的 t 区间
  （自由度 n−1）：``exp(mean(log r) ± t·sd(log r)/√n)``。
- 判定：``target_met = point <= --target``（达标项，不阻塞）；``gate_ok = ci_high <= --ci-limit``
  （硬门禁）。两者互不替代。

正式门禁的协议下限：轮次 ≥48、repeat ≥3、warmup ≥1、ci_limit ≤1.10、target ≤1.05、
两个环境一致、请求了 ``--pin-cpu`` 时必须真正绑定。任一不满足的运行是**冒烟/诊断运行**：
数字只作参考（``gate_evidence=false``），退出码 2，不能作为门禁通过。

退出码：0 = 门禁通过（可能 target miss）；1 = 门禁失败；2 = 冒烟/诊断运行、用法或环境错误、
结果不确定。本脚本不构建、不安装、不修改仓库；它只是把两个已就绪的解释器放在同一协议下测量。
"""

from __future__ import annotations

import argparse
import json
import math
import os
import platform
import re
import statistics
import subprocess
import sys
import tempfile
import time
import timeit
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Sequence

PROTOCOL_NAME = "perf_gate/1"
# 正式门禁的协议下限；任一不满足即为冒烟/诊断运行，不具门禁资格。
FORMAL_MIN_ROUNDS = 48
FORMAL_MIN_REPEAT = 3
FORMAL_MIN_WARMUP = 1
MAX_CI_LIMIT = 1.10
MAX_TARGET = 1.05
# 未显式 --allow-small-rounds 时，低于正式下限的轮次直接拒绝；带 flag 时至少要 2 轮。
MIN_ROUNDS_FLOOR = 20
CHILD_TIMEOUT_S = 600


class GateError(Exception):
    """用法、环境或样本问题；结果不能作为门禁结论。"""


# ---------------------------------------------------------------------------
# 统计
# ---------------------------------------------------------------------------


def _betacf(a: float, b: float, x: float) -> float:
    """正则化不完全贝塔函数的连分式（Lentz 算法）。"""
    MAXIT, EPS, FPMIN = 400, 3e-14, 1e-300
    qab, qap, qam = a + b, a + 1.0, a - 1.0
    c = 1.0
    d = 1.0 - qab * x / qap
    if abs(d) < FPMIN:
        d = FPMIN
    d = 1.0 / d
    h = d
    for m in range(1, MAXIT + 1):
        m2 = 2 * m
        aa = m * (b - m) * x / ((qam + m2) * (a + m2))
        d = 1.0 + aa * d
        if abs(d) < FPMIN:
            d = FPMIN
        c = 1.0 + aa / c
        if abs(c) < FPMIN:
            c = FPMIN
        d = 1.0 / d
        h *= d * c
        aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2))
        d = 1.0 + aa * d
        if abs(d) < FPMIN:
            d = FPMIN
        c = 1.0 + aa / c
        if abs(c) < FPMIN:
            c = FPMIN
        d = 1.0 / d
        delta = d * c
        h *= delta
        if abs(delta - 1.0) < EPS:
            break
    return h


def _regularized_beta(a: float, b: float, x: float) -> float:
    """I_x(a, b)。连分式只在 x < (a+1)/(a+b+2) 时收敛快；否则用对称性 I_x(a,b) = 1 - I_{1-x}(b,a)。"""
    if x <= 0.0:
        return 0.0
    if x >= 1.0:
        return 1.0
    if x > (a + 1.0) / (a + b + 2.0):
        return 1.0 - _regularized_beta(b, a, 1.0 - x)
    pref = math.exp(math.lgamma(a + b) - math.lgamma(a) - math.lgamma(b)
                    + a * math.log(x) + b * math.log1p(-x))
    return pref * _betacf(a, b, x) / a


def _student_t_cdf(t: float, df: int) -> float:
    """Student t 分布 CDF；t 可为任意实数，df ≥ 1。"""
    x = df / (df + t * t)
    tail = 0.5 * _regularized_beta(df / 2.0, 0.5, x)
    return 1.0 - tail if t > 0 else tail


def t_critical(df: int) -> float:
    """双侧 95% 的 t 临界值（上分位 0.975），二分法求逆 CDF。"""
    if df < 1:
        raise GateError("degrees of freedom must be >= 1")
    lo, hi = 0.0, 1000.0
    for _ in range(200):
        mid = (lo + hi) / 2
        if _student_t_cdf(mid, df) < 0.975:
            lo = mid
        else:
            hi = mid
    return (lo + hi) / 2


@dataclass(frozen=True)
class GateResult:
    point: float
    ci_low: float
    ci_high: float
    n: int
    median_base_ns: float
    median_after_ns: float

    def target_met(self, target: float) -> bool:
        return self.point <= target

    def gate_ok(self, ci_limit: float) -> bool:
        return self.ci_high <= ci_limit


def summarize(base_ns: Sequence[float], after_ns: Sequence[float]) -> GateResult:
    """逐轮配对样本 → 点值与 95% CI。少于 2 轮、NaN/inf、非正样本都报错。"""
    if len(base_ns) != len(after_ns):
        raise GateError("base and after samples must have the same length")
    if len(base_ns) < 2:
        raise GateError("at least 2 completed rounds are required to summarize")
    for b, a in zip(base_ns, after_ns):
        if not (math.isfinite(b) and math.isfinite(a)):
            raise GateError("samples must be finite")
        if b <= 0 or a <= 0:
            raise GateError("samples must be positive")
    n = len(base_ns)
    logs = [math.log(a / b) for b, a in zip(base_ns, after_ns)]
    mean_log = math.fsum(logs) / n
    point = math.exp(mean_log)
    sd = math.sqrt(math.fsum((x - mean_log) ** 2 for x in logs) / (n - 1))
    half = t_critical(n - 1) * sd / math.sqrt(n)
    return GateResult(point, math.exp(mean_log - half), math.exp(mean_log + half), n,
                      statistics.median(base_ns), statistics.median(after_ns))


def validate_rounds(rounds: int, allow_small: bool) -> None:
    if rounds < 2:
        raise GateError("--rounds must be at least 2")
    if rounds < FORMAL_MIN_ROUNDS and not allow_small:
        raise GateError(
            f"--rounds {rounds} is below the formal minimum {FORMAL_MIN_ROUNDS}; "
            "add --allow-small-rounds for a smoke run (not gate evidence, exit code 2)"
        )


# ---------------------------------------------------------------------------
# 环境
# ---------------------------------------------------------------------------

_PY_VERSION_RE = re.compile(r"^(\d+)\.(\d+)")


def _minor_version(env: dict) -> tuple[int, int]:
    m = _PY_VERSION_RE.match(str(env.get("python_version", "")))
    if not m:
        raise GateError(f"cannot parse Python version {env.get('python_version')!r}")
    return int(m.group(1)), int(m.group(2))


def check_environments(base_env: dict, after_env: dict, allow_mismatch: bool) -> bool:
    """返回两侧环境是否一致；Python minor 或机器不同、或解析到同一安装时视为不一致。

    不一致且未允许 override 时抛 GateError；允许时返回 False 由调用方降级为诊断运行。
    """
    if _minor_version(base_env) != _minor_version(after_env):
        if not allow_mismatch:
            raise GateError(
                "base/after Python versions differ "
                f"({base_env.get('python_version')} vs {after_env.get('python_version')}); "
                "rebuild both on the same minor version or pass --allow-env-mismatch"
            )
        return False
    if base_env.get("package_dir") and base_env.get("package_dir") == after_env.get("package_dir"):
        raise GateError(
            "base and after resolve to the same neoconstruct installation "
            f"({base_env.get('package_dir')}); pass two distinct interpreters"
        )
    return base_env.get("machine") == after_env.get("machine")


# ---------------------------------------------------------------------------
# 用例
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class CaseSpec:
    name: str
    description: str
    direction: str
    cls_name: str
    setup: str
    payload: str
    build_expr: str | None = None


_INT_STRUCT_SETUP = """
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Int32ub, GreedyBytes, Bytes, If

@dataclass
class Case(StructMixin):
    address: int = field(Int8ub)
    function_code: int = field(Int8ub)
    data: bytes = field(GreedyBytes)
"""

_FLAT_SETUP = """
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int32ub

_lines = ["@dataclass", "class Case(StructMixin):"]
for _i in range(10):
    _lines.append("    f%d: int = field(Int32ub)" % _i)
_src = "\\n".join(_lines)
exec(_src, globals())
"""

_FLAT100_SETUP = _FLAT_SETUP.replace("range(10)", "range(100)")

_NESTED_SETUP = """
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub

exec("@dataclass\\nclass L5(StructMixin):\\n    x0: int = field(Int8ub)\\n    x1: int = field(Int8ub)", globals())
_prev = "L5"
for _level in range(4, 0, -1):
    exec("@dataclass\\nclass L%d(StructMixin):\\n    x0: int = field(Int8ub)\\n    x1: int = field(Int8ub)\\n    child: %s = field(%s)"
         % (_level, _prev, _prev), globals())
    _prev = "L%d" % _level
Case = L1
"""

_NESTED_OBJ = ("L1(x0=1, x1=2, child=L2(x0=1, x1=2, child=L3(x0=1, x1=2, "
               "child=L4(x0=1, x1=2, child=L5(x0=1, x1=2)))))")

_EXPR_SETUP = """
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Bytes, If

@dataclass
class Expr(StructMixin):
    count: int = field(Int8ub)
    data: bytes = field(Bytes(count))

@dataclass
class Cond(StructMixin):
    flag: int = field(Int8ub)
    data: bytes = field(If(flag, Bytes(4)))
"""

_CONST_SETUP = """
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int8ub, Bytes, AlignedStruct, Enum
import enum

class Kind(enum.IntEnum):
    A = 1

@dataclass
class Const(StructMixin):
    data: bytes = field(Bytes(2))

Aligned = AlignedStruct(4, a=Int8ub)

@dataclass
class EnumS(StructMixin):
    k: object = field(Enum(Int8ub, Kind))
"""

CASES: dict[str, CaseSpec] = {}
for _spec in (
    CaseSpec("struct_small_parse", "3 字段 Struct（Int8ub×2 + GreedyBytes）parse", "parse",
             "Case", _INT_STRUCT_SETUP, 'bytes([1, 3, 0, 1, 0, 2])'),
    CaseSpec("struct_small_build", "3 字段 Struct（Int8ub×2 + GreedyBytes）build", "build",
             "Case", _INT_STRUCT_SETUP, 'bytes([1, 3, 0, 1, 0, 2])',
             "Case(address=1, function_code=3, data=b'\\x00\\x01\\x00\\x02')"),
    CaseSpec("flat10_parse", "扁平 Struct 10×Int32ub parse", "parse", "Case", _FLAT_SETUP, "bytes(40)"),
    CaseSpec("flat10_build", "扁平 Struct 10×Int32ub build", "build", "Case", _FLAT_SETUP, "bytes(40)",
             "Case(**{('f%d' % i): i for i in range(10)})"),
    CaseSpec("flat100_parse", "扁平 Struct 100×Int32ub parse", "parse", "Case", _FLAT100_SETUP, "bytes(400)"),
    CaseSpec("flat100_build", "扁平 Struct 100×Int32ub build", "build", "Case", _FLAT100_SETUP, "bytes(400)",
             "Case(**{('f%d' % i): i for i in range(100)})"),
    CaseSpec("nested_parse", "嵌套 StructRef 5 层×2 Int8ub parse", "parse", "Case", _NESTED_SETUP, "bytes(10)"),
    CaseSpec("nested_build", "嵌套 StructRef 5 层×2 Int8ub build", "build", "Case", _NESTED_SETUP, "bytes(10)",
             _NESTED_OBJ),
    CaseSpec("expr_bytes_parse", "表达式字段 Bytes(count) parse", "parse", "Expr", _EXPR_SETUP, "b'\\x04ABCD'"),
    CaseSpec("expr_bytes_build", "表达式字段 Bytes(count) build", "build", "Expr", _EXPR_SETUP, "b'\\x04ABCD'",
             "Expr(count=4, data=b'ABCD')"),
    CaseSpec("cond_true_parse", "条件字段 If(flag, Bytes(4)) 真分支 parse", "parse", "Cond", _EXPR_SETUP,
             "b'\\x01ABCD'"),
    CaseSpec("cond_false_parse", "条件字段 If(flag, Bytes(4)) 假分支 parse", "parse", "Cond", _EXPR_SETUP,
             "b'\\x00'"),
    CaseSpec("cond_build", "条件字段 If(flag, Bytes(4)) build", "build", "Cond", _EXPR_SETUP, "b'\\x01ABCD'",
             "Cond(flag=1, data=b'ABCD')"),
    CaseSpec("const_bytes_parse", "常量长度 Bytes(2) parse", "parse", "Const", _CONST_SETUP, "b'ab'"),
    CaseSpec("const_bytes_build", "常量长度 Bytes(2) build", "build", "Const", _CONST_SETUP, "b'ab'",
             "Const(data=b'ab')"),
    CaseSpec("enum_parse", "Enum(Int8ub) parse", "parse", "EnumS", _CONST_SETUP, "b'\\x01'"),
    CaseSpec("aligned_parse", "AlignedStruct(4) 单字段 parse", "parse", "Aligned", _CONST_SETUP,
             "b'\\x05\\x00\\x00\\x00'"),
):
    CASES[_spec.name] = _spec

# 默认门禁集合：小而稳定，覆盖 parse/build 两方向与四类普通热路径。
DEFAULT_CASES = (
    "struct_small_parse", "struct_small_build",
    "flat10_parse", "flat10_build",
    "nested_parse", "nested_build",
    "expr_bytes_parse", "expr_bytes_build",
    "cond_true_parse", "cond_false_parse", "cond_build",
)


def default_case_names() -> tuple[str, ...]:
    return DEFAULT_CASES


def format_case_list() -> list[str]:
    lines = []
    for name, spec in CASES.items():
        marker = "(default)" if name in DEFAULT_CASES else "(optional)"
        lines.append(f"  - {name} {marker}  {spec.direction}  {spec.description}")
    return lines


# ---------------------------------------------------------------------------
# 子进程：在目标解释器里测量一个用例
# ---------------------------------------------------------------------------


def _pin_process(cpu: int | None) -> str:
    if cpu is None:
        return "none"
    try:
        if sys.platform == "win32":
            import ctypes
            from ctypes import wintypes

            kernel32 = ctypes.windll.kernel32
            # 不设 argtypes 时 HANDLE 会被截断成 32 位，导致绑定失败
            kernel32.SetProcessAffinityMask.argtypes = [wintypes.HANDLE, wintypes.DWORD]
            kernel32.SetProcessAffinityMask.restype = wintypes.BOOL
            kernel32.SetThreadAffinityMask.argtypes = [wintypes.HANDLE, wintypes.DWORD]
            kernel32.SetThreadAffinityMask.restype = wintypes.DWORD
            mask = 1 << int(cpu)
            if not kernel32.SetProcessAffinityMask(kernel32.GetCurrentProcess(), mask):
                return "unsupported"
            kernel32.SetThreadAffinityMask(wintypes.HANDLE(kernel32.GetCurrentThread()), mask)
            return f"pinned:{cpu}"
        if hasattr(os, "sched_setaffinity"):
            os.sched_setaffinity(0, {int(cpu)})
            return f"pinned:{cpu}"
    except (OSError, ValueError, AttributeError):
        pass
    return "unsupported"


def _sha256(path: Path) -> str | None:
    try:
        import hashlib

        h = hashlib.sha256()
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        return h.hexdigest()
    except OSError:
        return None


def _git_identity(start: Path) -> dict:
    """包目录所在 git 仓库的提交与脏状态；不是仓库或 git 不可用时记录原因。"""
    try:
        probe = subprocess.run(["git", "-C", str(start), "rev-parse", "--show-toplevel"],
                               capture_output=True, text=True, timeout=30)
        if probe.returncode != 0:
            return {"available": False, "reason": "not a git work tree"}
        top = probe.stdout.strip()
        commit = subprocess.run(["git", "-C", top, "rev-parse", "HEAD"], capture_output=True,
                                text=True, timeout=30).stdout.strip()
        dirty = subprocess.run(["git", "-C", top, "status", "--porcelain"], capture_output=True,
                               text=True, timeout=60).stdout.strip() != ""
        return {"available": True, "toplevel": top, "commit": commit or None, "dirty": dirty}
    except (OSError, subprocess.SubprocessError) as exc:
        return {"available": False, "reason": f"{type(exc).__name__}: {exc}"}


def _package_identity() -> dict:
    """被测解释器里 neoconstruct 的身份：路径、哈希、发行元数据、git 状态。"""
    import importlib.metadata as md

    import neoconstruct

    pkg_dir = Path(neoconstruct.__file__).resolve().parent
    extension_path = extension_sha = None
    try:
        import neoconstruct._neoconstruct_core as core

        extension_path = str(Path(core.__file__).resolve())
        extension_sha = _sha256(Path(extension_path))
    except (ImportError, AttributeError, OSError):
        pass
    try:
        dist_version = md.version("neoconstruct")
    except md.PackageNotFoundError:
        dist_version = None
    return {
        "python_executable": str(Path(sys.executable).resolve()),
        "python_version": platform.python_version(),
        "implementation": platform.python_implementation(),
        "machine": platform.machine(),
        "system": platform.system(),
        "cpu_count": os.cpu_count(),
        "python_hash_seed": os.environ.get("PYTHONHASHSEED"),
        "neoconstruct_version": getattr(neoconstruct, "__version__", None),
        "package_dir": str(pkg_dir),
        "init_sha256": _sha256(pkg_dir / "__init__.py"),
        "extension_path": extension_path,
        "extension_sha256": extension_sha,
        "distribution_version": dist_version,
        "git": _git_identity(pkg_dir),
    }


# 环境一致性只比较这些键：采样期间任何一项变化都说明两个版本不是在同一环境下测的。
_ENV_KEYS = ("python_executable", "python_version", "implementation", "machine", "system",
             "neoconstruct_version", "package_dir", "init_sha256", "extension_path",
             "extension_sha256", "distribution_version", "git")


def _env_record(identity: dict) -> dict:
    return {k: identity.get(k) for k in _ENV_KEYS}


def _make_target(spec: CaseSpec):
    ns: dict = {}
    # dont_inherit：不让本模块的 `from __future__ import annotations` 把用例类的注解变成字符串，
    # 否则 dataclass 需要回查模块命名空间来解析类型。
    exec(compile(spec.setup, "<perf_gate case>", "exec", dont_inherit=True), ns)
    cls = ns[spec.cls_name]
    data = eval(spec.payload, ns)
    if spec.direction == "parse":
        return lambda: cls.parse(data)
    obj = eval(compile(spec.build_expr, "<perf_gate build>", "eval", dont_inherit=True), ns)
    return lambda: obj.build()


def _calibrate(fn, target_time: float) -> int:
    best = None
    for _ in range(3):
        t0 = time.perf_counter()
        for _ in range(20):
            fn()
        per = (time.perf_counter() - t0) / 20
        best = per if best is None else min(best, per)
    return min(2_000_000, max(20, int(target_time / max(best, 1e-9))))


def run_child(args: argparse.Namespace) -> int:
    result = {"protocol": PROTOCOL_NAME, "case": args.child, "status": "failed",
              "affinity": _pin_process(args.pin_cpu), "python_hash_seed": os.environ.get("PYTHONHASHSEED")}
    try:
        spec = CASES[args.child]
        fn = _make_target(spec)
        for _ in range(args.warmup):
            fn()
        number = args.number or _calibrate(fn, args.target_time)
        samples = [t / number * 1e9 for t in timeit.Timer(fn).repeat(args.repeat, number)]
        result.update(status="ok", number=number, samples_ns=samples,
                      per_call_ns=min(samples), environment=_package_identity())
    except Exception as exc:  # 子进程任何失败都以结构化形式回到父进程
        result["error"] = f"{type(exc).__name__}: {exc}"
    out = Path(args.json_out)
    out.parent.mkdir(parents=True, exist_ok=True)
    # 先删除旧文件：父进程以文件存在与否判断子进程是否产出，不能读到上一次的内容
    out.unlink(missing_ok=True)
    out.write_text(json.dumps(result), encoding="utf-8")
    return 0 if result["status"] == "ok" else 1


# ---------------------------------------------------------------------------
# 父进程：逐轮交替采样、汇总、判定
# ---------------------------------------------------------------------------

Runner = Callable[[str, str, str, int, dict], dict]

# 正式门禁的协议下限；任一不满足即为冒烟/诊断运行，不具门禁资格。
FORMAL_MIN_ROUNDS = 48
FORMAL_MIN_REPEAT = 3
FORMAL_MIN_WARMUP = 1
MAX_CI_LIMIT = 1.10
MAX_TARGET = 1.05


def protocol_relaxations(rounds: int, repeat: int, warmup: int, ci_limit: float, target: float,
                         allow_small_rounds: bool) -> list[str]:
    """列出使本次运行不满足正式协议的原因；空列表表示可作为门禁证据。"""
    reasons = []
    if rounds < FORMAL_MIN_ROUNDS:
        reasons.append(f"rounds {rounds} < {FORMAL_MIN_ROUNDS}")
    if allow_small_rounds:
        reasons.append("--allow-small-rounds")
    if repeat < FORMAL_MIN_REPEAT:
        reasons.append(f"repeat {repeat} < {FORMAL_MIN_REPEAT}")
    if warmup < FORMAL_MIN_WARMUP:
        reasons.append(f"warmup {warmup} < {FORMAL_MIN_WARMUP}")
    if ci_limit > MAX_CI_LIMIT + 1e-12:
        reasons.append(f"ci_limit {ci_limit} > {MAX_CI_LIMIT}")
    if target > MAX_TARGET + 1e-12:
        reasons.append(f"target {target} > {MAX_TARGET}")
    return reasons


def subprocess_runner(python: str, case: str, variant: str, round_no: int, options: dict) -> dict:
    out_path = Path(options["scratch_dir"]) / f"{case}.{variant}.r{round_no}.json"
    cmd = [python, str(Path(__file__).resolve()), "--child", case,
           "--warmup", str(options["warmup"]), "--repeat", str(options["repeat"]),
           "--number", str(options["number"]), "--target-time", str(options["target_time"]),
           "--json-out", str(out_path)]
    if options.get("pin_cpu") is not None:
        cmd += ["--pin-cpu", str(options["pin_cpu"])]
    # 固定哈希种子：dict 迭代顺序会影响用例类的字段布局，不能在两个版本间随机
    env = dict(os.environ, PYTHONHASHSEED="0")
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=options["timeout"],
                              encoding="utf-8", errors="replace", env=env)
    except subprocess.TimeoutExpired:
        return {"status": "failed", "stderr": f"child timed out after {options['timeout']}s"}
    except OSError as exc:
        return {"status": "failed", "stderr": f"spawn failed: {exc}"}
    if out_path.exists():
        try:
            data = json.loads(out_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            data = {}
        if data.get("status") == "ok" and proc.returncode == 0:
            return data
        err = data.get("error") or proc.stderr.strip()[-2000:]
        return {"status": "failed", "stderr": err or f"child exit {proc.returncode}", "returncode": proc.returncode}
    return {"status": "failed", "stderr": proc.stderr.strip()[-2000:] or f"child exit {proc.returncode}",
            "returncode": proc.returncode}


def _validated_sample(raw: dict) -> dict:
    """子进程结果 → 带 status 的样本；非有限/非正数视为失败而不是丢弃。"""
    if raw.get("status") != "ok":
        return {**raw, "status": "failed"}
    ns = raw.get("per_call_ns")
    if not isinstance(ns, (int, float)) or not math.isfinite(ns) or ns <= 0:
        return {"status": "failed", "stderr": f"child sample must be finite and positive, got {ns!r}"}
    return {**raw, "per_call_ns": float(ns)}


def collect_rounds(runner: Runner, cases: Sequence[str], base_python: str, after_python: str,
                   rounds: int, options: dict) -> list[dict]:
    out = []
    for r in range(1, rounds + 1):
        order = ("base", "after") if r % 2 == 1 else ("after", "base")
        results: dict[str, dict] = {}
        for case in cases:
            entry: dict = {}
            for variant in order:
                python = base_python if variant == "base" else after_python
                try:
                    raw = runner(python, case, variant, r, options)
                except Exception as exc:  # 记录为失败轮次，不中断其余轮次
                    raw = {"status": "failed", "stderr": f"{type(exc).__name__}: {exc}"}
                entry[variant] = _validated_sample(raw)
            b, a = entry["base"], entry["after"]
            entry["ratio"] = (a["per_call_ns"] / b["per_call_ns"]
                              if b["status"] == "ok" and a["status"] == "ok" else None)
            results[case] = entry
        out.append({"round": r, "order": f"{order[0]}_first",
                    "status": "ok" if all(e["ratio"] is not None for e in results.values()) else "failed",
                    "results": results})
    return out


def environment_report(rounds: list[dict], allow_env_mismatch: bool) -> dict:
    """汇总每个成功样本的环境记录并检查一致性。

    - 同一侧（base 或 after）所有样本的环境记录必须完全相同；
    - 两侧 Python major.minor 与机器必须相同，且解析到不同的 neoconstruct 安装。
    不一致时：未允许则抛 GateError；已允许只记录，由 evaluate 降级为诊断运行。
    """
    records = {"base": [], "after": []}
    for rd in rounds:
        for entry in rd["results"].values():
            for variant in ("base", "after"):
                sample = entry[variant]
                if sample["status"] == "ok":
                    rec = _env_record(sample.get("environment") or {})
                    if rec not in records[variant]:
                        records[variant].append(rec)
    mismatches = []
    for variant in ("base", "after"):
        if len(records[variant]) > 1:
            keys = sorted({k for rec in records[variant][1:] for k in _ENV_KEYS if rec.get(k) != records[variant][0].get(k)})
            mismatches.append(f"{variant} environment varies across samples (keys: {', '.join(keys)})")
    base_rec = records["base"][0] if records["base"] else {}
    after_rec = records["after"][0] if records["after"] else {}
    if base_rec and after_rec:
        try:
            if not check_environments(base_rec, after_rec, True):
                mismatches.append(f"python minor differs: {base_rec.get('python_version')} vs "
                                  f"{after_rec.get('python_version')}")
        except GateError as exc:
            mismatches.append(str(exc))
        if base_rec.get("machine") != after_rec.get("machine"):
            mismatches.append(f"machine differs: {base_rec.get('machine')} vs {after_rec.get('machine')}")
    consistent = not mismatches and bool(base_rec) and bool(after_rec)
    if mismatches and not allow_env_mismatch:
        raise GateError("environment mismatch: " + "; ".join(mismatches) + " (pass --allow-env-mismatch for a diagnostic run)")
    return {"base_records": records["base"], "after_records": records["after"],
            "mismatches": mismatches, "consistent": consistent}


def _affinity_check(rounds: list[dict], pin_cpu: int | None) -> dict:
    seen = {}
    for rd in rounds:
        for entry in rd["results"].values():
            for variant in ("base", "after"):
                sample = entry[variant]
                if sample["status"] == "ok":
                    seen.setdefault(sample.get("affinity"), 0)
                    seen[sample.get("affinity")] += 1
    if pin_cpu is None:
        return {"requested": None, "observed": seen, "ok": True, "reason": None}
    expected = f"pinned:{pin_cpu}"
    ok = bool(seen) and set(seen) == {expected}
    return {"requested": pin_cpu, "observed": seen, "ok": ok,
            "reason": None if ok else f"expected {expected} for every sample, observed {seen}"}


def evaluate(rounds: list[dict], ci_limit: float, target: float, max_failed: int,
             allow_env_mismatch: bool = False, pin_cpu: int | None = None,
             protocol: dict | None = None) -> dict:
    if not rounds:
        raise GateError("no rounds collected")
    protocol = dict(protocol or {})
    cases = list(rounds[0]["results"])
    failed = [rd["round"] for rd in rounds if rd["status"] != "ok"]
    relaxations = protocol_relaxations(protocol.get("rounds", len(rounds)), protocol.get("repeat", FORMAL_MIN_REPEAT),
                                       protocol.get("warmup", FORMAL_MIN_WARMUP), ci_limit, target,
                                       protocol.get("allow_small_rounds", False))
    env = environment_report(rounds, allow_env_mismatch)
    affinity = _affinity_check(rounds, pin_cpu)
    summary = {}
    for case in cases:
        pairs = [(rd["results"][case]["base"]["per_call_ns"], rd["results"][case]["after"]["per_call_ns"])
                 for rd in rounds if rd["status"] == "ok"]
        if len(pairs) < 2:
            summary[case] = {"n": len(pairs), "status": "insufficient_rounds"}
            continue
        res = summarize([p[0] for p in pairs], [p[1] for p in pairs])
        summary[case] = {
            "n": res.n, "point": res.point, "ci_low": res.ci_low, "ci_high": res.ci_high,
            "median_base_ns": res.median_base_ns, "median_after_ns": res.median_after_ns,
            "target_met": res.target_met(target), "gate_ok": res.gate_ok(ci_limit),
        }
    reasons = []
    if relaxations:
        status = "smoke"
        reasons.append("protocol below formal minimum: " + ", ".join(relaxations))
    elif env["mismatches"]:
        status = "diagnostic"
        reasons.append("environment mismatch (allowed for diagnostics only): " + "; ".join(env["mismatches"]))
    elif not affinity["ok"]:
        status = "inconclusive"
        reasons.append("cpu pinning not honoured: " + str(affinity["reason"]))
    elif len(failed) > max_failed:
        status = "inconclusive"
        reasons.append(f"failed rounds {failed} exceed --max-failed-rounds {max_failed}")
    elif any(s.get("n", 0) < 2 for s in summary.values()):
        status = "inconclusive"
        reasons.append("fewer than 2 completed rounds for at least one case")
    elif all(s["gate_ok"] for s in summary.values()):
        status = "pass" if all(s["target_met"] for s in summary.values()) else "target_miss"
    else:
        status = "fail"
    evidence = status in ("pass", "target_miss", "fail")
    return {
        "protocol": {"name": PROTOCOL_NAME, "rounds_requested": len(rounds),
                     "rounds_completed": len(rounds) - len(failed), "failed_rounds": failed,
                     "order": "alternating base_first/after_first by round parity",
                     "ci_method": "exp(mean(log ratio) +/- t(0.975, n-1) * sd(log ratio) / sqrt(n))",
                     "point": "geometric mean of per-round after/base ratios",
                     "ci_limit": ci_limit, "target": target, "max_failed_rounds": max_failed,
                     "formal_minimum": {"rounds": FORMAL_MIN_ROUNDS, "repeat": FORMAL_MIN_REPEAT,
                                        "warmup": FORMAL_MIN_WARMUP, "ci_limit_max": MAX_CI_LIMIT,
                                        "target_max": MAX_TARGET},
                     "relaxations": relaxations},
        "environment": env,
        "affinity": affinity,
        "rounds": rounds,
        "summary": summary,
        "overall": {"status": status, "gate_evidence": evidence,
                    "gate_ok": evidence and status != "fail",
                    "target_met": evidence and status == "pass",
                    "smoke_only": status == "smoke", "reasons": reasons},
    }


def exit_code(report: dict) -> int:
    overall = report["overall"]
    if overall.get("gate_evidence"):
        return 1 if overall["status"] == "fail" else 0
    return 2


def _verdict(s: dict) -> str:
    if s.get("status") == "insufficient_rounds":
        return "insufficient rounds"
    parts = ["gate pass" if s["gate_ok"] else "gate fail"]
    parts.append("target met" if s["target_met"] else "target miss")
    return ", ".join(parts)


def format_markdown(report: dict) -> str:
    overall = report["overall"]
    env = report.get("environment") or {}
    base_records, after_records = env.get("base_records", []), env.get("after_records", [])
    base_rec = base_records[0] if base_records else {}
    after_rec = after_records[0] if after_records else {}
    affinity = report.get("affinity") or {}
    lines = ["# perf gate summary", ""]
    lines.append(f"- status: **{overall['status']}** (gate evidence: {overall['gate_evidence']}; "
                 f"gate {'pass' if overall['gate_ok'] else 'fail'}, target {'met' if overall['target_met'] else 'miss'}; "
                 f"exit code {exit_code(report)})")
    for reason in overall.get("reasons", []):
        lines.append(f"- {reason}")
    p = report["protocol"]
    completed = p.get("rounds_completed", sum(1 for rd in report.get("rounds", []) if rd["status"] == "ok"))
    requested = p.get("rounds_requested", len(report.get("rounds", [])))
    lines.append(f"- rounds: {completed}/{requested} completed, failed {p.get('failed_rounds', [])}; "
                 f"ci_limit {p.get('ci_limit')}, target {p.get('target')}")
    lines.append(f"- base: {base_rec.get('python_version')} {base_rec.get('package_dir')}")
    lines.append(f"- after: {after_rec.get('python_version')} {after_rec.get('package_dir')}")
    lines.append(f"- environment consistent: {env.get('consistent')}; affinity {affinity.get('observed', {})}")
    if not overall["gate_evidence"]:
        lines.append("- **not gate evidence**: this run does not meet the formal protocol "
                     "(see reasons); numbers are indicative only")
    lines.append("")
    lines.append("| case | n | base median ns | after median ns | point | 95% CI | verdict |")
    lines.append("|---|---|---|---|---|---|---|")
    for case, s in report["summary"].items():
        if s.get("status") == "insufficient_rounds":
            lines.append(f"| {case} | {s['n']} | - | - | - | - | {_verdict(s)} |")
            continue
        lines.append(f"| {case} | {s['n']} | {s['median_base_ns']:.1f} | {s['median_after_ns']:.1f} | "
                     f"{s['point']:.4f} | [{s['ci_low']:.4f}, {s['ci_high']:.4f}] | {_verdict(s)} |")
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


class _GateParser(argparse.ArgumentParser):
    def parse_args(self, args=None, namespace=None):
        ns = super().parse_args(args, namespace)
        if ns.child is None:
            try:
                validate_rounds(ns.rounds, ns.allow_small_rounds)
                for case in ns.case:
                    if case not in CASES:
                        self.error(f"unknown case {case!r}; use --list-cases")
            except GateError as exc:
                self.error(str(exc))
        return ns


def build_parser() -> argparse.ArgumentParser:
    parser = _GateParser(description=__doc__.split("\n\n")[0], formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base-python", help="baseline interpreter (must import neoconstruct)")
    parser.add_argument("--after-python", help="candidate interpreter (must import neoconstruct)")
    parser.add_argument("--rounds", type=int, default=FORMAL_MIN_ROUNDS,
                        help=f"sampling rounds (formal minimum {FORMAL_MIN_ROUNDS})")
    parser.add_argument("--allow-small-rounds", action="store_true",
                        help=f"permit rounds below {FORMAL_MIN_ROUNDS}; the run becomes a smoke run "
                             "(not gate evidence, exit code 2)")
    parser.add_argument("--case", action="append", default=[],
                        help="case to run (repeatable); default is the fixed gate set")
    parser.add_argument("--ci-limit", type=float, default=MAX_CI_LIMIT,
                        help=f"hard gate: CI upper bound limit (values above {MAX_CI_LIMIT} make the run a smoke run)")
    parser.add_argument("--target", type=float, default=MAX_TARGET,
                        help=f"target: point estimate (values above {MAX_TARGET} make the run a smoke run)")
    parser.add_argument("--warmup", type=int, default=200, help="warm-up calls per child (formal minimum 1)")
    parser.add_argument("--repeat", type=int, default=FORMAL_MIN_REPEAT,
                        help="timeit repeats per child, minimum is used (formal minimum 3)")
    parser.add_argument("--number", type=int, default=0, help="calls per repeat; 0 = auto-calibrate")
    parser.add_argument("--target-time", type=float, default=0.02, help="auto-calibration budget per repeat (s)")
    parser.add_argument("--timeout", type=int, default=CHILD_TIMEOUT_S, help="child timeout (s)")
    parser.add_argument("--pin-cpu", type=int, default=None,
                        help="pin each child to one logical CPU; if unsupported the run is inconclusive")
    parser.add_argument("--allow-env-mismatch", action="store_true",
                        help="continue when environments differ (diagnostic run only, not gate evidence)")
    parser.add_argument("--max-failed-rounds", type=int, default=0,
                        help="failed rounds tolerated before the report is inconclusive")
    parser.add_argument("--json-out", default=None,
                        help="JSON report path (default bench/results/perf_gate_<timestamp>.json)")
    parser.add_argument("--list-cases", action="store_true", help="print cases and exit")
    # 子进程模式（由父进程调用）
    parser.add_argument("--child", default=None, help=argparse.SUPPRESS)
    return parser


def main(argv: Sequence[str] | None = None, runner: Runner = subprocess_runner) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.list_cases:
        print("\n".join(format_case_list()))
        return 0
    if args.child is not None:
        return run_child(args)
    if not args.base_python or not args.after_python:
        parser.error("--base-python and --after-python are required")
    cases = args.case or list(DEFAULT_CASES)
    started = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    json_out = Path(args.json_out) if args.json_out else \
        Path(__file__).resolve().parent / "results" / f"perf_gate_{time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())}.json"
    json_out.parent.mkdir(parents=True, exist_ok=True)
    # 每次运行一个全新的 scratch 目录，子进程写前先 unlink：不会读到上一次的样本
    scratch = Path(tempfile.mkdtemp(prefix=json_out.stem + "_rounds_", dir=json_out.parent))
    base_python = str(Path(args.base_python).resolve())
    after_python = str(Path(args.after_python).resolve())
    options = {"base_python": base_python, "after_python": after_python,
               "warmup": args.warmup, "repeat": args.repeat, "number": args.number,
               "target_time": args.target_time, "timeout": args.timeout, "pin_cpu": args.pin_cpu,
               "allow_small_rounds": args.allow_small_rounds, "allow_env_mismatch": args.allow_env_mismatch,
               "ci_limit": args.ci_limit, "target": args.target, "max_failed_rounds": args.max_failed_rounds,
               "cases": list(cases), "child_python_hash_seed": "0", "scratch_dir": str(scratch)}
    print(f"perf gate: {len(cases)} cases × {args.rounds} rounds; base={base_python} after={after_python}",
          flush=True)
    rounds = collect_rounds(runner, cases, base_python, after_python, args.rounds,
                            {**options, "scratch_dir": str(scratch)})
    protocol = {"rounds": args.rounds, "repeat": args.repeat, "warmup": args.warmup,
                "allow_small_rounds": args.allow_small_rounds}
    try:
        report = evaluate(rounds, args.ci_limit, args.target, args.max_failed_rounds,
                          args.allow_env_mismatch, args.pin_cpu, protocol)
    except GateError as exc:
        report = {"protocol": {"name": PROTOCOL_NAME}, "environment": {}, "affinity": {},
                  "rounds": rounds, "summary": {},
                  "overall": {"status": "inconclusive", "gate_evidence": False, "gate_ok": False,
                              "target_met": False, "smoke_only": False, "reasons": [str(exc)]}}
    report["protocol"]["options"] = options
    report["invocation"] = {"argv": list(sys.argv) if argv is None else [str(a) for a in argv],
                            "script": str(Path(__file__).resolve()),
                            "started_at": started,
                            "ended_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                            "parent_pid": os.getpid(), "parent_python": sys.executable}
    json_out.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(format_markdown(report))
    print(f"\nreport written to {json_out}")
    return exit_code(report)


if __name__ == "__main__":
    sys.exit(main())
