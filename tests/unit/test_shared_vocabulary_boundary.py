"""Runtime site-vocabulary boundary: neutral leaves stay leaves.

Phase 1 scope only: context/expr/nodes production code and the canonical
site-types leaf.  Later ownership phases add their own assertions separately.
"""

from functools import lru_cache
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "src"


def _strip_rust(text: str) -> str:
    """Blank comments and string literal contents while preserving newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    block_depth = 0
    in_string = False
    escaped = False
    while i < n:
        c = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if block_depth:
            if c == "/" and nxt == "*":
                block_depth += 1
                out.append("  ")
                i += 2
            elif c == "*" and nxt == "/":
                block_depth -= 1
                out.append("  ")
                i += 2
            else:
                out.append("\n" if c == "\n" else " ")
                i += 1
            continue
        if in_string:
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == '"':
                in_string = False
            out.append("\n" if c == "\n" else " ")
            i += 1
            continue
        if c == "/" and nxt == "/":
            end = text.find("\n", i)
            if end == -1:
                out.append(" " * (n - i))
                break
            out.append(" " * (end - i))
            i = end
            continue
        if c == "/" and nxt == "*":
            block_depth = 1
            out.append("  ")
            i += 2
            continue
        if c == '"':
            in_string = True
            out.append(" ")
            i += 1
            continue
        out.append(c)
        i += 1
    return "".join(out)


@lru_cache(maxsize=None)
def _code(path: str) -> str:
    return _strip_rust((ROOT / path).read_text(encoding="utf-8"))


def _matches(rel: str, pattern: str) -> list[str]:
    code = _code(rel)
    lines = code.splitlines()
    hits: list[str] = []
    for match in re.finditer(pattern, code):
        line_no = code.count("\n", 0, match.start()) + 1
        text = lines[line_no - 1].strip() if line_no <= len(lines) else ""
        hits.append(f"{rel}:{line_no}: {text}")
    return hits


def _files_under(*paths: str) -> list[str]:
    files: list[str] = []
    for raw in paths:
        path = SRC / raw
        if path.is_dir():
            files.extend(str(p.relative_to(ROOT)).replace("\\", "/") for p in path.rglob("*.rs"))
        elif path.exists():
            files.append(str(path.relative_to(ROOT)).replace("\\", "/"))
    return sorted(files)


def _assert_clean(patterns: dict[str, str], files: list[str], label: str) -> None:
    hits: list[str] = []
    for pattern in patterns:
        for rel in files:
            hits.extend(_matches(rel, pattern))
    assert not hits, f"{label} violations:\n" + "\n".join(hits[:40])


def test_runtime_site_vocabulary_is_neutral():
    # Neutral leaf: no crate:: import and the five runtime vocabulary types.
    leaf = _code("src/site_types.rs") if (SRC / "site_types.rs").exists() else ""
    assert leaf, "src/site_types.rs must exist"
    assert not re.search(r"\bcrate::", leaf), "site_types.rs must not import crate modules"
    for pattern in (
        r"\benum\s+SiteType\b",
        r"\bstruct\s+LocalEntry\b",
        r"\bstruct\s+LocalTable\b",
        r"\btype\s+SharedLocalTable\b",
        r"\benum\s+ResolvedRef\b",
    ):
        assert re.search(pattern, leaf), f"site_types.rs missing {pattern}"

    # Production runtime modules must not reach back into compiler/spec types.
    context_files = _files_under("context.rs")
    expr_files = _files_under("expr")
    node_files = _files_under("nodes")
    runtime_files = sorted(set(context_files + expr_files + node_files))
    _assert_clean(
        {
            r"\bcrate::compile\b": "runtime -> compile",
            r"\bcrate::constructors::spec::ExprTypeRef\b": "runtime -> constructors::spec::ExprTypeRef",
            r"\bcrate::expr::ResolvedRef\b": "runtime -> expr::ResolvedRef",
            r"\bExprTypeRef\b": "old SiteType alias",
        },
        runtime_files,
        "runtime vocabulary",
    )
    _assert_clean(
        {r"\bcrate::compile\b": "context -> compile", r"\bcrate::expr\b": "context -> expr"},
        context_files,
        "context boundary",
    )
    _assert_clean({r"\bcrate::compile\b": "expr -> compile"}, expr_files, "expr boundary")
    _assert_clean(
        {
            r"\bconstructors::spec\b": "node site_type -> constructors spec",
            r"\bcompile::sites\b": "node site_type -> compile sites",
        },
        ["src/nodes/site_type.rs"],
        "node site_type boundary",
    )

    # Old definitions/aliases and old compile-site paths are gone tree-wide.
    all_src = _files_under(".")
    _assert_clean(
        {
            r"\bExprTypeRef\b": "old ExprTypeRef name",
            r"\bcrate::expr::ResolvedRef\b": "old expr ResolvedRef path",
            r"\bcrate::compile::sites::(?:SiteType|LocalEntry|LocalTable|SharedLocalTable|program_result_type)\b": "old site vocabulary path",
            r"\btype\s+SiteType\b": "old compile::sites SiteType alias",
        },
        all_src,
        "canonical site vocabulary",
    )
    _assert_clean(
        {
            r"\btype\s+SiteType\b": "old SiteType alias",
            r"\bstruct\s+LocalEntry\b": "old LocalEntry definition",
            r"\bstruct\s+LocalTable\b": "old LocalTable definition",
            r"\btype\s+SharedLocalTable\b": "old SharedLocalTable definition",
            r"\bfn\s+program_result_type\b": "old program_result_type definition",
        },
        ["src/compile/sites.rs"],
        "compile sites old definitions",
    )
    _assert_clean(
        {r"\benum\s+ResolvedRef\b": "old ResolvedRef definition"},
        ["src/expr/mod.rs"],
        "expr old ResolvedRef definition",
    )
    assert re.search(r"\bfn\s+program_result_type\b", _code("src/expr/op_table.rs")), (
        "program_result_type must live in expr/op_table.rs"
    )
