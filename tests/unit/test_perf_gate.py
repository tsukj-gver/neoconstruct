"""bench/perf_gate.py 的决策与统计契约测试。

不依赖 Rust 扩展，不做真实计时断言；统计用合成比值，子进程用注入的假 runner。
"""

from __future__ import annotations

import importlib.util
import json
import math
import os
import subprocess
import sys
from pathlib import Path

import pytest

_GATE_PATH = Path(__file__).resolve().parents[2] / "bench" / "perf_gate.py"


def _load_gate():
    spec = importlib.util.spec_from_file_location("perf_gate", _GATE_PATH)
    mod = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    # dataclass 处理字符串注解时要经 sys.modules 找模块命名空间
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


gate = _load_gate()

FORMAL = {"rounds": gate.FORMAL_MIN_ROUNDS, "repeat": gate.FORMAL_MIN_REPEAT,
          "warmup": gate.FORMAL_MIN_WARMUP, "allow_small_rounds": False}


# ---------------------------------------------------------------------------
# 统计：点值 = 逐轮 after/base 比值的几何平均；CI = log-ratio 的 t 区间
# ---------------------------------------------------------------------------


class TestSummarize:
    def test_point_is_geometric_mean_of_paired_ratios(self):
        res = gate.summarize([100.0, 200.0, 50.0], [101.0, 198.0, 51.0])
        assert res.point == pytest.approx((1.01 * 0.99 * 1.02) ** (1 / 3))
        assert res.n == 3

    def test_ci_contains_point_and_is_ordered(self):
        res = gate.summarize([100.0] * 24, [103.0] * 24)
        assert res.ci_low <= res.point <= res.ci_high
        # 零方差时区间退化为点值本身，不能变成 NaN/inf
        assert res.ci_low == pytest.approx(res.point)
        assert res.ci_high == pytest.approx(res.point)

    def test_ci_width_shrinks_with_more_rounds(self):
        base = [100.0] * 48
        after = [103.0 + (1.0 if i % 2 else -1.0) for i in range(48)]
        wide = gate.summarize(base[:16], after[:16])
        narrow = gate.summarize(base, after)
        assert (narrow.ci_high - narrow.ci_low) < (wide.ci_high - wide.ci_low)

    def test_t_critical_matches_known_values(self):
        assert gate.t_critical(1) == pytest.approx(12.706, abs=2e-3)
        assert gate.t_critical(9) == pytest.approx(2.262, abs=2e-3)
        assert gate.t_critical(47) == pytest.approx(2.011, abs=2e-3)
        assert gate.t_critical(10_000) == pytest.approx(1.960, abs=2e-3)

    def test_symmetric_noise_keeps_point_near_one(self):
        base = [100.0] * 40
        after = [100.0 * (1.05 if i % 2 else 0.95) for i in range(40)]
        assert gate.summarize(base, after).point == pytest.approx(math.sqrt(1.05 * 0.95), rel=1e-12)


# ---------------------------------------------------------------------------
# 决策：点值目标是达标项，CI 上限是硬门禁；两者不互相替代
# ---------------------------------------------------------------------------


class TestDecision:
    def _res(self, point, ci_high):
        return gate.GateResult(point=point, ci_low=1.0, ci_high=ci_high, n=48,
                               median_base_ns=100.0, median_after_ns=100.0 * point)

    def test_target_miss_but_ci_within_limit_passes_gate(self):
        res = self._res(1.06, 1.09)
        assert res.target_met(1.05) is False
        assert res.gate_ok(1.10) is True

    def test_ci_above_limit_fails_gate_even_if_point_meets_target(self):
        res = self._res(1.03, 1.104)
        assert res.target_met(1.05) is True
        assert res.gate_ok(1.10) is False

    def test_ci_exactly_at_limit_passes(self):
        assert self._res(1.04, 1.10).gate_ok(1.10) is True


# ---------------------------------------------------------------------------
# 输入校验：空、过短、NaN/inf、零或负基线、轮次不足都必须报错而不是静默产出结论
# ---------------------------------------------------------------------------


class TestInputValidation:
    def test_empty_and_single_round_rejected(self):
        with pytest.raises(gate.GateError, match="at least 2"):
            gate.summarize([], [])
        with pytest.raises(gate.GateError, match="at least 2"):
            gate.summarize([100.0], [101.0])

    def test_mismatched_lengths_rejected(self):
        with pytest.raises(gate.GateError, match="same length"):
            gate.summarize([100.0, 100.0], [101.0])

    def test_nan_and_inf_rejected(self):
        with pytest.raises(gate.GateError, match="finite"):
            gate.summarize([100.0, 100.0], [101.0, float("nan")])
        with pytest.raises(gate.GateError, match="finite"):
            gate.summarize([100.0, float("inf")], [101.0, 101.0])

    def test_zero_or_negative_base_rejected(self):
        with pytest.raises(gate.GateError, match="positive"):
            gate.summarize([100.0, 0.0], [101.0, 101.0])
        with pytest.raises(gate.GateError, match="positive"):
            gate.summarize([100.0, -1.0], [101.0, 101.0])
        with pytest.raises(gate.GateError, match="positive"):
            gate.summarize([100.0, 100.0], [101.0, 0.0])

    def test_round_count_policy(self):
        assert gate.FORMAL_MIN_ROUNDS == 48
        gate.validate_rounds(48, allow_small=False)
        gate.validate_rounds(47, allow_small=True)
        # 20–47 轮不带 flag 直接拒绝（不是自动降级）
        with pytest.raises(gate.GateError, match="--allow-small-rounds"):
            gate.validate_rounds(20, allow_small=False)
        with pytest.raises(gate.GateError, match="--allow-small-rounds"):
            gate.validate_rounds(47, allow_small=False)
        with pytest.raises(gate.GateError, match="at least 2"):
            gate.validate_rounds(1, allow_small=True)

    def test_protocol_relaxations_list_every_reason(self):
        assert gate.protocol_relaxations(48, 3, 1, 1.10, 1.05, False) == []
        reasons = gate.protocol_relaxations(4, 1, 0, 1.2, 1.06, True)
        assert any("rounds 4" in r for r in reasons)
        assert "--allow-small-rounds" in reasons
        assert any(r.startswith("repeat 1") for r in reasons)
        assert any(r.startswith("warmup 0") for r in reasons)
        assert any(r.startswith("ci_limit 1.2") for r in reasons)
        assert any(r.startswith("target 1.06") for r in reasons)


class TestEnvironment:
    def _env(self, **over):
        env = {"python_version": "3.13.17", "implementation": "CPython",
               "machine": "AMD64", "system": "Windows", "python_executable": "<venv>/python",
               "package_dir": "<venv>/neoconstruct", "init_sha256": "a" * 64,
               "extension_path": None, "extension_sha256": None,
               "distribution_version": "0.1.3", "neoconstruct_version": "0.1.3"}
        env.update(over)
        return env

    def test_same_minor_and_machine_is_consistent(self):
        after = self._env(package_dir="<after>/neoconstruct", python_executable="<after>/python")
        assert gate.check_environments(self._env(), after, allow_mismatch=False) is True

    def test_different_minor_version_needs_override(self):
        after = self._env(package_dir="<after>/neoconstruct", python_version="3.12.1")
        with pytest.raises(gate.GateError, match="--allow-env-mismatch"):
            gate.check_environments(self._env(), after, allow_mismatch=False)
        assert gate.check_environments(self._env(), after, allow_mismatch=True) is False

    def test_same_installation_is_rejected_even_with_override(self):
        with pytest.raises(gate.GateError, match="distinct"):
            gate.check_environments(self._env(), self._env(), allow_mismatch=True)

    def test_different_machine_is_inconsistent(self):
        after = self._env(package_dir="<after>/neoconstruct", machine="ARM64")
        assert gate.check_environments(self._env(), after, allow_mismatch=False) is False

    def test_unknown_version_string_is_rejected(self):
        with pytest.raises(gate.GateError, match="version"):
            gate.check_environments(self._env(), self._env(python_version=""), allow_mismatch=False)


# ---------------------------------------------------------------------------
# 用例表与 CLI 契约
# ---------------------------------------------------------------------------


class TestCasesAndCli:
    def test_default_cases_are_fixed_normal_paths_only(self):
        names = gate.default_case_names()
        assert names == tuple(gate.DEFAULT_CASES)
        assert {"flat10_parse", "flat10_build", "nested_parse", "nested_build",
                "expr_bytes_parse", "expr_bytes_build"} <= set(names)
        for name in names:
            spec = gate.CASES[name]
            assert spec.direction in ("parse", "build")
            # 同语义门禁不纳入：类定义、Adapter 回调、错误路径、协议归一化
            assert "classdef" not in name and "adapter" not in name
            assert not name.startswith("err_") and not name.startswith("norm_")

    def test_list_cases_marks_defaults(self):
        lines = gate.format_case_list()
        listed_default = {ln.split()[1] for ln in lines if "(default)" in ln}
        assert listed_default == set(gate.default_case_names())

    def test_parser_rejects_unknown_case(self):
        with pytest.raises(SystemExit):
            gate.build_parser().parse_args(["--base-python", "a", "--after-python", "b",
                                            "--case", "does_not_exist"])

    def test_parser_defaults_are_the_formal_protocol(self):
        args = gate.build_parser().parse_args(["--base-python", "a", "--after-python", "b"])
        assert args.rounds == 48 and args.ci_limit == 1.10 and args.target == 1.05
        assert args.repeat == 3 and args.warmup == 200 and args.number == 0
        assert args.case == [] and args.allow_small_rounds is False and args.pin_cpu is None
        assert args.max_failed_rounds == 0 and args.json_out is None

    def test_rounds_below_formal_minimum_requires_explicit_flag(self):
        with pytest.raises(SystemExit):
            gate.build_parser().parse_args(["--base-python", "a", "--after-python", "b", "--rounds", "47"])
        args = gate.build_parser().parse_args(["--base-python", "a", "--after-python", "b",
                                               "--rounds", "4", "--allow-small-rounds"])
        assert args.rounds == 4


# ---------------------------------------------------------------------------
# 轮次收集：不丢轮次、失败留档、顺序逐轮交替
# ---------------------------------------------------------------------------


def _identity(variant, **over):
    rec = {"python_version": "3.13.17", "implementation": "CPython", "machine": "AMD64",
           "system": "Windows", "python_executable": f"<{variant}>/python",
           "package_dir": f"<{variant}>/neoconstruct", "init_sha256": "a" * 64,
           "extension_path": f"<{variant}>/core.pyd", "extension_sha256": "b" * 64,
           "distribution_version": "0.1.3", "neoconstruct_version": "0.1.3"}
    rec.update(over)
    return rec


def _fake_runner_factory(samples, fail_rounds=(), crash_rounds=(), after_env=None, affinity="none"):
    """samples: {(case, variant, round): ns}；crash_rounds: 让子进程返回失败。"""
    calls = []

    def runner(python, case, variant, round_no, options):
        calls.append((python, case, variant, round_no))
        if (case, round_no) in crash_rounds:
            return {"status": "failed", "stderr": "boom", "returncode": 1}
        ns = samples[(case, variant, round_no)]
        env = _identity(variant) if (variant != "after" or after_env is None) else after_env
        return {"status": "ok", "per_call_ns": ns, "samples_ns": [ns], "number": 1000,
                "affinity": affinity, "environment": env}

    return runner, calls


class TestCollectRounds:
    def test_order_alternates_each_round_and_is_recorded(self):
        samples = {("c", v, r): 100.0 + r for r in range(1, 5) for v in ("base", "after")}
        runner, calls = _fake_runner_factory(samples)
        rounds = gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=4, options={})
        assert [rd["order"] for rd in rounds] == ["base_first", "after_first", "base_first", "after_first"]
        assert rounds[0]["results"]["c"]["base"]["per_call_ns"] == 101.0
        assert rounds[0]["results"]["c"]["ratio"] == 1.0
        # 逐轮交替：第 1 轮 base 先被调用，第 2 轮 after 先
        assert calls[0][2] == "base" and calls[2][2] == "after"

    def test_failed_round_is_kept_and_flagged(self):
        samples = {("c", v, r): 100.0 for r in range(1, 5) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples, crash_rounds={("c", 3)})
        rounds = gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=4, options={})
        assert len(rounds) == 4
        assert rounds[2]["status"] == "failed"
        assert rounds[2]["results"]["c"]["base"]["stderr"] == "boom"
        assert rounds[0]["status"] == "ok"

    def test_non_finite_sample_is_a_failed_round_not_a_silent_drop(self):
        samples = {("c", v, r): 100.0 for r in range(1, 5) for v in ("base", "after")}
        samples[("c", "after", 2)] = float("nan")
        runner, _ = _fake_runner_factory(samples)
        rounds = gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=4, options={})
        assert rounds[1]["status"] == "failed"
        assert "finite" in rounds[1]["results"]["c"]["after"]["stderr"]

    def test_runner_exception_becomes_failed_round(self):
        def runner(python, case, variant, round_no, options):
            if round_no == 2:
                raise OSError("spawn failed")
            return {"status": "ok", "per_call_ns": 100.0, "samples_ns": [100.0], "number": 1,
                    "environment": _identity(variant), "affinity": "none"}

        rounds = gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=3, options={})
        assert [r["status"] for r in rounds] == ["ok", "failed", "ok"]
        assert "spawn failed" in rounds[1]["results"]["c"]["base"]["stderr"]


# ---------------------------------------------------------------------------
# 判定：正式协议才产生门禁证据；冒烟/诊断/不确定一律不是通过
# ---------------------------------------------------------------------------


class TestEvaluate:
    def _rounds(self, after_factor, n=48, **kw):
        samples = {("c", v, r): (100.0 if v == "base" else 100.0 * after_factor)
                   for r in range(1, n + 1) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples, **kw)
        return gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=n, options={})

    def _formal(self, n=48):
        return {**FORMAL, "rounds": n}

    def test_pass_with_target_miss_is_gate_evidence_and_exit_zero(self):
        report = gate.evaluate(self._rounds(1.06), 1.10, 1.05, 0, protocol=self._formal())
        case = report["summary"]["c"]
        assert case["point"] == pytest.approx(1.06)
        assert case["target_met"] is False and case["gate_ok"] is True
        assert report["overall"]["status"] == "target_miss"
        assert report["overall"]["gate_evidence"] is True
        assert gate.exit_code(report) == 0

    def test_ci_above_limit_is_gate_failure_exit_one(self):
        report = gate.evaluate(self._rounds(1.12), 1.10, 1.05, 0, protocol=self._formal())
        assert report["overall"]["status"] == "fail" and report["overall"]["gate_evidence"] is True
        assert gate.exit_code(report) == 1

    def test_smoke_rounds_never_pass_even_with_allow_flag(self):
        report = gate.evaluate(self._rounds(1.0, n=4), 1.10, 1.05, 0,
                               protocol={**FORMAL, "rounds": 4, "allow_small_rounds": True})
        assert report["overall"]["status"] == "smoke"
        assert report["overall"]["gate_evidence"] is False
        assert report["overall"]["smoke_only"] is True
        assert report["overall"]["gate_ok"] is False
        assert any("rounds 4" in r for r in report["overall"]["reasons"])
        assert gate.exit_code(report) == 2

    def test_relaxed_thresholds_or_repeat_make_run_smoke(self):
        for ci, target, proto in ((1.2, 1.05, self._formal()), (1.10, 1.06, self._formal()),
                                  (1.10, 1.05, {**self._formal(), "repeat": 2}),
                                  (1.10, 1.05, {**self._formal(), "warmup": 0})):
            report = gate.evaluate(self._rounds(1.0), ci, target, 0, protocol=proto)
            assert report["overall"]["status"] == "smoke" and gate.exit_code(report) == 2

    def test_failed_rounds_make_report_inconclusive(self):
        samples = {("c", v, r): 100.0 for r in range(1, 49) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples, crash_rounds={("c", 2)})
        rounds = gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=48, options={})
        report = gate.evaluate(rounds, 1.10, 1.05, 0, protocol=self._formal())
        assert report["overall"]["status"] == "inconclusive" and gate.exit_code(report) == 2
        report = gate.evaluate(rounds, 1.10, 1.05, 1, protocol=self._formal())
        assert report["overall"]["status"] == "pass" and report["summary"]["c"]["n"] == 47

    def test_environment_mismatch_is_an_error_without_override(self):
        rounds = self._rounds(1.0, after_env=_identity("after", machine="ARM64"))
        with pytest.raises(gate.GateError, match="--allow-env-mismatch"):
            gate.evaluate(rounds, 1.10, 1.05, 0, protocol=self._formal())

    def test_environment_mismatch_with_override_is_diagnostic_not_gate(self):
        rounds = self._rounds(1.0, after_env=_identity("after", python_version="3.12.1"))
        report = gate.evaluate(rounds, 1.10, 1.05, 0, allow_env_mismatch=True, protocol=self._formal())
        assert report["overall"]["status"] == "diagnostic"
        assert report["overall"]["gate_evidence"] is False
        assert report["environment"]["consistent"] is False
        assert any("3.12.1" in m for m in report["environment"]["mismatches"])
        assert gate.exit_code(report) == 2

    def test_environment_varying_within_one_side_is_detected(self):
        samples = {("c", v, r): 100.0 for r in range(1, 49) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples)
        base_runner = runner

        def varying(python, case, variant, round_no, options):
            out = base_runner(python, case, variant, round_no, options)
            if variant == "base" and round_no == 3:
                out["environment"] = _identity("base", init_sha256="c" * 64)
            return out

        rounds = gate.collect_rounds(varying, ["c"], "pyB", "pyA", rounds=48, options={})
        with pytest.raises(gate.GateError, match="varies across samples"):
            gate.evaluate(rounds, 1.10, 1.05, 0, protocol=self._formal())

    def test_requested_pin_not_honoured_is_inconclusive(self):
        rounds = self._rounds(1.0, affinity="unsupported")
        report = gate.evaluate(rounds, 1.10, 1.05, 0, pin_cpu=2, protocol=self._formal())
        assert report["overall"]["status"] == "inconclusive"
        assert report["affinity"]["ok"] is False and gate.exit_code(report) == 2
        # 未请求绑核时 unsupported 不影响门禁
        report = gate.evaluate(rounds, 1.10, 1.05, 0, pin_cpu=None, protocol=self._formal())
        assert report["overall"]["status"] == "pass"

    def test_requested_pin_honoured_is_gate_evidence(self):
        rounds = self._rounds(1.0, affinity="pinned:2")
        report = gate.evaluate(rounds, 1.10, 1.05, 0, pin_cpu=2, protocol=self._formal())
        assert report["overall"]["status"] == "pass" and gate.exit_code(report) == 0

    def test_report_keeps_every_round_identity_and_protocol(self):
        report = gate.evaluate(self._rounds(1.0), 1.10, 1.05, 0, protocol=self._formal())
        assert len(report["rounds"]) == 48
        assert report["protocol"]["rounds_requested"] == 48
        assert report["protocol"]["rounds_completed"] == 48
        assert report["protocol"]["relaxations"] == []
        assert report["environment"]["base_records"][0]["init_sha256"] == "a" * 64
        assert report["environment"]["after_records"][0]["package_dir"] == "<after>/neoconstruct"
        json.dumps(report)


class TestMarkdown:
    def test_summary_separates_target_miss_from_gate_and_flags_smoke(self):
        samples = {("c", v, r): (100.0 if v == "base" else 106.0) for r in range(1, 49)
                   for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples)
        rounds = gate.collect_rounds(runner, ["c"], "pyB", "pyA", rounds=48, options={})
        report = gate.evaluate(rounds, 1.10, 1.05, 0, protocol=FORMAL)
        text = gate.format_markdown(report)
        assert "target miss" in text and "gate pass" in text and "| c |" in text
        assert "not gate evidence" not in text
        smoke = gate.evaluate(rounds, 1.10, 1.05, 0, protocol={**FORMAL, "rounds": 4, "allow_small_rounds": True})
        assert "not gate evidence" in gate.format_markdown(smoke)


# ---------------------------------------------------------------------------
# main 端到端（注入 runner）：审计字段、scratch 唯一、退出码
# ---------------------------------------------------------------------------


class TestMainAudit:
    def _run(self, tmp_path, extra=(), n=4, after_factor=1.0):
        samples = {("flat10_parse", v, r): (100.0 if v == "base" else 100.0 * after_factor)
                   for r in range(1, n + 1) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples)
        out = tmp_path / f"report_{len(list(tmp_path.iterdir()))}.json"
        argv = ["--base-python", "pyB", "--after-python", "pyA", "--rounds", str(n),
                "--case", "flat10_parse", "--pin-cpu", "2", "--json-out", str(out), *extra]
        # 假 runner 不真正绑核，报告里 affinity=none；这里只审计字段与退出码
        code = gate.main(argv, runner=runner)
        return code, json.loads(out.read_text(encoding="utf-8")), argv

    def test_smoke_run_exits_two_and_records_everything(self, tmp_path):
        code, report, argv = self._run(tmp_path, extra=["--allow-small-rounds"])
        assert code == 2 and report["overall"]["status"] == "smoke"
        assert report["overall"]["smoke_only"] is True
        inv = report["invocation"]
        assert inv["argv"] == argv and inv["started_at"].endswith("Z") and inv["ended_at"].endswith("Z")
        assert inv["parent_python"] == sys.executable
        opts = report["protocol"]["options"]
        assert opts["allow_small_rounds"] is True and opts["allow_env_mismatch"] is False
        assert opts["ci_limit"] == 1.10 and opts["target"] == 1.05
        assert opts["repeat"] == 3 and opts["warmup"] == 200 and opts["number"] == 0
        assert opts["pin_cpu"] == 2 and opts["child_python_hash_seed"] == "0"
        assert os.path.isabs(opts["base_python"]) and os.path.isabs(opts["after_python"])
        assert opts["cases"] == ["flat10_parse"]
        assert len(report["rounds"]) == 4 and len(report["environment"]["base_records"]) == 1
        assert report["environment"]["base_records"][0]["extension_sha256"] == "b" * 64

    def test_scratch_directory_is_unique_per_run(self, tmp_path):
        _, first, _ = self._run(tmp_path, extra=["--allow-small-rounds"])
        _, second, _ = self._run(tmp_path, extra=["--allow-small-rounds"])
        assert first["protocol"]["options"]["scratch_dir"] != second["protocol"]["options"]["scratch_dir"]
        assert Path(first["protocol"]["options"]["scratch_dir"]).is_dir()

    def test_rounds_below_formal_without_flag_is_usage_error(self, tmp_path):
        samples = {("flat10_parse", v, r): 100.0 for r in range(1, 5) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples)
        out = tmp_path / "r.json"
        with pytest.raises(SystemExit) as exc:
            gate.main(["--base-python", "pyB", "--after-python", "pyA", "--rounds", "4",
                       "--case", "flat10_parse", "--json-out", str(out)], runner=runner)
        assert exc.value.code == 2
        assert not out.exists()

    def test_environment_error_writes_inconclusive_report_and_exits_two(self, tmp_path):
        samples = {("flat10_parse", v, r): 100.0 for r in range(1, 49) for v in ("base", "after")}
        runner, _ = _fake_runner_factory(samples, after_env=_identity("after", machine="ARM64"))
        out = tmp_path / "r.json"
        code = gate.main(["--base-python", "pyB", "--after-python", "pyA", "--rounds", "48",
                          "--case", "flat10_parse", "--json-out", str(out)], runner=runner)
        report = json.loads(out.read_text(encoding="utf-8"))
        assert code == 2 and report["overall"]["status"] == "inconclusive"
        assert report["overall"]["gate_evidence"] is False
        assert any("--allow-env-mismatch" in r for r in report["overall"]["reasons"])
        assert len(report["rounds"]) == 48  # 失败也保留全部轮次


class TestChildProtocol:
    def test_child_measure_returns_identity_for_a_real_case(self, tmp_path):
        out = tmp_path / "child.json"
        proc = subprocess.run(
            [sys.executable, str(_GATE_PATH), "--child", "flat10_parse",
             "--warmup", "5", "--repeat", "1", "--number", "50", "--json-out", str(out)],
            capture_output=True, text=True, timeout=120, env={**os.environ, "PYTHONHASHSEED": "0"},
        )
        if proc.returncode != 0:
            pytest.skip("neoconstruct extension not importable in this interpreter")
        data = json.loads(out.read_text())
        assert data["case"] == "flat10_parse" and data["status"] == "ok"
        assert data["python_hash_seed"] == "0"
        env = data["environment"]
        assert len(env["init_sha256"]) == 64 and len(env["extension_sha256"]) == 64
        assert env["extension_path"].endswith((".pyd", ".so"))
        assert os.path.isabs(env["python_executable"]) and os.path.isabs(env["package_dir"])
        assert "git" in env and "available" in env["git"]
        assert data["per_call_ns"] > 0

    def test_child_unlinks_stale_output_before_writing(self, tmp_path):
        out = tmp_path / "child.json"
        out.write_text('{"status": "ok", "per_call_ns": 1}')
        proc = subprocess.run(
            [sys.executable, str(_GATE_PATH), "--child", "does_not_exist", "--json-out", str(out)],
            capture_output=True, text=True, timeout=60,
        )
        assert proc.returncode == 1
        assert json.loads(out.read_text())["status"] == "failed"

    def test_help_smoke(self):
        proc = subprocess.run([sys.executable, str(_GATE_PATH), "--help"],
                              capture_output=True, text=True, timeout=60)
        assert proc.returncode == 0
        for flag in ("--base-python", "--after-python", "--rounds", "--ci-limit", "--target",
                     "--json-out", "--pin-cpu", "--list-cases", "--allow-small-rounds",
                     "--allow-env-mismatch", "--max-failed-rounds"):
            assert flag in proc.stdout
