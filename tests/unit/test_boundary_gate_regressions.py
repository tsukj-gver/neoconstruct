"""Boundary gate R-g regression: the only schema literal lives in fn new_owner."""

import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "check_boundary.py"
_LITERAL = "fn make() { let _ = CompiledSchema { plan: 1, cls: 2 }; }\n"
_NEW_OWNER = '''
pub struct CompiledSchema { plan: (), cls: () }

impl CompiledSchema {
    pub(crate) fn new_owner() {
        // CompiledSchema { comment text is ignored
        let _text = "CompiledSchema { string text is ignored";
        let _ = CompiledSchema { plan: 1, cls: 2 };
    }
}
'''


def _run(root: Path) -> tuple[int, str]:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return proc.returncode, proc.stdout + proc.stderr


def _write_schema(root: Path, text: str) -> None:
    (root / "src").mkdir()
    (root / "src/schema.rs").write_text(text, encoding="utf-8")


def test_r_g_allows_only_the_new_owner_function_literal():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_schema(root, _NEW_OWNER)
        code, out = _run(root)
        assert code == 0, out
        assert "[R-g] clean" in out


def test_r_g_rejects_other_schema_functions_with_literals():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_schema(
            root,
            _NEW_OWNER + "\nfn from_plan() { let _ = CompiledSchema { plan: 3, cls: 4 }; }\n",
        )
        code, out = _run(root)
        assert code != 0
        assert "[R-g] 1 violation(s)" in out
        assert "src/schema.rs:" in out
        assert "fn new_owner in src/schema.rs" in out


def test_r_g_rejects_duplicate_literals_inside_new_owner():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        duplicate = _NEW_OWNER.replace(
            "        let _ = CompiledSchema { plan: 1, cls: 2 };",
            "        let _ = CompiledSchema { plan: 1, cls: 2 };\n"
            "        let _ = CompiledSchema { plan: 5, cls: 6 };",
        )
        _write_schema(root, duplicate)
        code, out = _run(root)
        assert code != 0
        assert "[R-g] 1 violation(s)" in out
        assert "duplicate CompiledSchema struct literal" in out


def test_r_g_rejects_schema_literals_in_other_files():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src").mkdir()
        (root / "src/other.rs").write_text(_LITERAL, encoding="utf-8")
        code, out = _run(root)
        assert code != 0
        assert "[R-g] 1 violation(s)" in out
        assert "src/other.rs:1" in out


def test_r_g_does_not_accept_a_line_allow_marker():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_schema(
            root,
            _NEW_OWNER
            + "fn from_plan() { let _ = CompiledSchema { plan: 3, cls: 4 }; }"
            + " // boundary-allow(R-g): invalid exemption\n",
        )
        code, out = _run(root)
        assert code != 0
        assert "[R-g] 1 violation(s)" in out
