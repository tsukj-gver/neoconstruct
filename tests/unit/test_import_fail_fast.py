"""BL-06c：缺扩展时 fail-fast 的可操作 ImportError（FR-OWN-11 / AC-OWN-08）。

全部用例在 ``subprocess`` 中运行，不修改本进程 ``sys.modules``/``meta_path``：

- 真实缺扩展：用 ``sys.meta_path`` blocker 让 ``find_spec("neoconstruct._neoconstruct_core")``
  返回 ``None``（与未安装一致：由解释器自己抛 ``ModuleNotFoundError``，测试不手工构造异常名）
  → ``ImportError``，``e.name == "neoconstruct._neoconstruct_core"``，文案含模块名 /
  ``maturin develop --release`` / wheel / Python 版本 / 平台，``__cause__`` 为原始
  ``ModuleNotFoundError``，栈深 ≤ 3（``<module>`` → ``_import_native``）。
- 对照：blocker 返回一个 spec，但其 exec 抛 ``ImportError("inner")``（模拟异常类初始化失败）
  → 原样传播，不被改写成“未安装”。
"""

import json
import subprocess
import sys
import textwrap

import pytest

FULL = "neoconstruct._neoconstruct_core"


def _run(script: str) -> dict:
    proc = subprocess.run(
        [sys.executable, "-c", textwrap.dedent(script)],
        capture_output=True,
        text=True,
        timeout=120,
    )
    return {"rc": proc.returncode, "out": proc.stdout, "err": proc.stderr}


BLOCKER_FIND_SPEC_NONE = '''
    import importlib.abc, json, sys, traceback

    # 让所有 finder 对该模块名都“找不到”（与未安装一致）：解释器自己抛
    # ModuleNotFoundError(name=FULL)，测试不手工构造异常。
    FULL = %r

    class Hide(object):
        def __init__(self, finder):
            self._finder = finder

        def find_spec(self, name, path=None, target=None):
            if name == FULL:
                return None
            return self._finder.find_spec(name, path, target)

    sys.meta_path[:] = [Hide(f) for f in sys.meta_path]
    try:
        import neoconstruct
    except ImportError as e:
        tb = traceback.extract_tb(e.__traceback__)
        print(json.dumps({
            "type": type(e).__name__,
            "name": e.name,
            "msg": str(e),
            "cause": type(e.__cause__).__name__ if e.__cause__ else None,
            "cause_name": getattr(e.__cause__, "name", None),
            "frames": [f.name for f in tb],
            "is_mnfe": isinstance(e, ModuleNotFoundError),
        }))
        sys.exit(3)
    else:
        print(json.dumps({"type": "NO_ERROR"}))
''' % FULL

BLOCKER_EXEC_RAISES = '''
    import importlib.abc, importlib.machinery, json, sys

    class Blocker(importlib.abc.MetaPathFinder):
        def find_spec(self, name, path=None, target=None):
            if name == %r:
                class Loader(importlib.abc.Loader):
                    def exec_module(self, module):
                        raise ImportError("inner")

                loader = Loader()
                return importlib.machinery.ModuleSpec(name, loader)
            return None

    sys.meta_path.insert(0, Blocker())
    try:
        import neoconstruct
    except ImportError as e:
        print(json.dumps({"type": type(e).__name__, "msg": str(e), "name": e.name}))
        sys.exit(3)
    else:
        print(json.dumps({"type": "NO_ERROR"}))
''' % FULL


def test_missing_extension_raises_actionable_import_error():
    r = _run(BLOCKER_FIND_SPEC_NONE)
    assert r["rc"] == 3, r
    info = json.loads(r["out"].strip().splitlines()[-1])
    assert info["type"] == "ImportError"
    assert not info["is_mnfe"], "must be plain ImportError, not ModuleNotFoundError"
    assert info["name"] == FULL
    msg = info["msg"]
    assert FULL in msg
    assert "maturin develop --release" in msg
    assert "wheel" in msg
    assert sys.version.split()[0] in msg
    import platform as _p
    assert _p.platform() in msg
    # __cause__ 为原始 ModuleNotFoundError（解释器抛出，带完整模块名）。
    assert info["cause"] == "ModuleNotFoundError"
    assert info["cause_name"] == FULL
    # 栈深：__cause__ 链上只有 <module> → _import_native（不经过 _mixin/_descriptors）。
    # 栈深：脚本 <module> → neoconstruct/__init__ <module> → _import_native（≤3 帧；
    # 不经过 _mixin/_descriptors，也不是深栈 ConstructError）。
    assert info["frames"][-1] == "_import_native", info["frames"]
    assert len(info["frames"]) <= 3, info["frames"]


def test_inner_import_error_from_extension_exec_propagates_unchanged():
    r = _run(BLOCKER_EXEC_RAISES)
    assert r["rc"] == 3, r
    info = json.loads(r["out"].strip().splitlines()[-1])
    assert info["type"] == "ImportError"
    assert info["msg"] == "inner"
    assert "maturin develop" not in info["msg"]


def test_normal_import_exposes_private_only_native_names():
    import neoconstruct

    assert neoconstruct._native is not None
    assert callable(neoconstruct._import_native)
    # importlib/platform 不泄漏到模块命名空间。
    assert not hasattr(neoconstruct, "importlib") and not hasattr(neoconstruct, "platform")


@pytest.mark.parametrize("mod", ["_mixin", "_descriptors"])
def test_lazy_modules_have_no_import_fallback(mod):
    import importlib
    import inspect

    m = importlib.import_module("neoconstruct." + mod)
    src = inspect.getsource(m)
    assert "except ImportError" not in src.split("def ")[0], "top-level import fallback must be removed"


RAW_SCRIPT = '''
    import sys

    FULL = "neoconstruct._neoconstruct_core"

    class Hide(object):
        def __init__(self, finder):
            self._finder = finder

        def find_spec(self, name, path=None, target=None):
            if name == FULL:
                return None
            return self._finder.find_spec(name, path, target)

    sys.meta_path[:] = [Hide(f) for f in sys.meta_path]
    import neoconstruct
'''


def test_missing_extension_import_process_exits_nonzero_with_import_error():
    """不捕获：进程非零退出，stderr 以 ImportError（非 ConstructError）结束。"""
    r = _run(RAW_SCRIPT)
    assert r["rc"] != 0
    assert "ImportError" in r["err"] and FULL in r["err"]
    assert "ConstructError" not in r["err"]
    assert "maturin develop --release" in r["err"]
