#!/usr/bin/env python3
"""Static boundary gate for the Rust execution layer (BL-03c).

Enforces the L5/L6/L7 responsibility boundary defined in
``docs/design/interface-contract.md`` (AC-ARCH-11 / FR-IFC) and
``.dsh/notes/bl03-boundary-redesign.md`` §4:

R-a  ``src/nodes/**`` and ``src/compile/**`` must not touch implicit Python
     protocols on non-exact objects: no ``.extract::<``, ``.repr(``,
     ``.getattr(``, ``.get_item(``, ``PyBuffer``, ``RichCompare``,
     ``PyIterator::``, no fallible ``.iter()`` / chained ``.contains(``
     (both heuristically detected; see LIMITATIONS). Exact-builtin gates and
     the L7 doors live in ``src/value_gate.rs`` / ``src/call_user.rs`` which
     are OUTSIDE the R-a scope by design, not by allowlist entries.
     ``.getattr`` with a NON-literal (variable) attribute name is flagged
     unless the call sits inside a ``call_user_with(...)`` argument list
     (the L7 AttributeRead closure; tracked by local paren-depth scope,
     not a blanket whitelist) or is covered by the small reasoned
     function allowlist (internal package loaders) / a boundary-allow
     marker.
R-b  No ``impl From<PyErr> for ConstructError`` anywhere in ``src/`` (implicit
     PyErr folding is banned), and no ``map_err(|_|`` (PyErr discarding) in
     ``src/nodes/**``.
R-c  No quoted protocol-name string literals (``"__index__"`` etc.) anywhere
     in ``src/`` — runtime probing of user protocols by name is banned.

Exceptions must be explicit, fixed and documented:
- File-level: only ``src/value_gate.rs`` and ``src/call_user.rs`` (excluded
  from the R-a scope above; they ARE the two allowed L7 doors).
- Line-level: a trailing comment ``// boundary-allow(R-a): <reason>`` (or
  R-b / R-c) exempts exactly that line. Every such marker is reported so it
  stays reviewable.

LIMITATIONS (by design, keep the script simple):
- ``.iter()`` on a Rust ``Vec``/slice is indistinguishable from a pyo3
  iterator at line level; only the fallible forms (``?``, ``.map_err``,
  ``.ok(``, ``.unwrap``, ``.expect``, ``.and_then``) are flagged. Python
  protocol iteration that then converts values still trips R-a via
  ``.extract``.
- ``.contains(&x)`` (``Vec``/``str`` membership, infallible, no user code) is
  not flagged; fallible/chained ``.contains(...)`` is.
- ``.get_item(`` is not flagged: ``pyo3`` get_item is used pervasively on
  internal descriptor/dict carriers (safe-by-construction) and cannot be
  separated from user-object lookups at line level; user-object lookups must
  go through the ``value_gate`` / ``call_user`` doors and are reviewed there.
- Dynamic ``getattr(name)`` with a non-literal attribute is flagged and must
  be inside a ``call_user_with(...)`` closure, in the tiny FN_ALLOWLIST
  (internal package loaders on our own modules), or carry a
  ``boundary-allow(R-a)`` marker. A getattr whose ``(`` is the last token of
  the line is conservatively treated as dynamic (the argument is not visible
  on that line).
- ``#[cfg(test)]`` module bodies are skipped: tests intentionally exercise
  real pyo3 calls.

Usage: ``python scripts/check_boundary.py`` (exit 0 = clean, 1 = violations,
2 = usage/setup error).
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path

# ---------------------------------------------------------------- config ---

RA_SCOPE_FILES: tuple[str, ...] = ()
RA_SCOPE_DIRS = ("src/nodes", "src/compile")
RA_EXEMPT_FILES = ("src/value_gate.rs", "src/call_user.rs")  # the L7 doors
RB_SCOPE_DIRS = ("src",)  # From<PyErr> rule scans all of src/
RB_MAP_ERR_SCOPE_DIRS = ("src/nodes",)
RC_SCOPE_DIRS = ("src",)

PROTOCOL_NAMES = (
    "index", "float", "int", "trunc", "buffer", "hash", "repr", "iter",
    "next", "eq", "ne", "bool", "contains", "getitem", "setitem",
    "getattribute", "len",
)

RULE_RA_STRONG = [
    # extract with a downcast-only target (Py<...>) is a plain type check and
    # runs no user protocol; any other extract target may run __index__ /
    # __float__ / __buffer__ / __iter__.
    (r"\.extract::<(?!Py<)", "pyo3 extract (runs user __index__/__float__/__buffer__ protocol)"),
    (r"\.extract\(\)", "pyo3 extract with inferred type (runs user protocol)"),
    (r"\.repr\(", "pyo3 repr (runs user __repr__)"),
    # getattr flagged only when the attribute literal starts with an
    # underscore: those are protocol/contract attributes (e.g. "_decode",
    # "__dict__", "__post_init__") read from user objects and dispatch user
    # __getattribute__. Reads of plain internal carrier attributes
    # (".getattr(\"subcon\")" on Rust pyclass descriptors) are the designed
    # L5b mechanism and are not flagged.
    (r'\.getattr\(\s*"_', "pyo3 getattr on contract/protocol attribute (runs user __getattribute__)"),
    (r"PyBuffer", "pyo3 buffer protocol (runs user __buffer__)"),
    (r"RichCompare", "pyo3 rich compare (runs user __eq__/ordering protocols)"),
    (r"PyIterator::", "pyo3 iterator (runs user __iter__/__next__)"),
]
RULE_RA_ITER = re.compile(r"\.iter\(\)\s*(\?|\.map_err|\.ok\(|\.unwrap|\.expect|\.and_then)")
RULE_RA_CONTAINS = re.compile(r"\.contains\([^)]*\)\s*(\?|\.)")
RULE_RB_FROM = re.compile(r"impl\s+From<PyErr>\s+for\s+ConstructError")
RULE_RB_MAP_ERR = re.compile(r"map_err\(\|_\|")
RULE_RC_PROTO = re.compile(
    '"__(' + "|".join(PROTOCOL_NAMES) + ')__"'
)
RULE_RA_DYN_GETATTR = re.compile(r'\.getattr\(\s*(?!")')
RULE_FN_DEF = re.compile(
    r"^(?:pub(?:\((?:crate|super|self|in\s+[\w:]+)\))?\s+)?"
    r"(?:async\s+)?(?:unsafe\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+(\w+)"
)
RULE_CALL_USER = "call_user_with"

# Small, reasoned function-level allowlist for R-a dynamic getattr: pure
# internal module/descriptor loaders that read OUR OWN package's classes
# (``neoconstruct.lib.hex`` display classes) at compile time. The receiver is
# an internal module object and the names are package-internal; no user
# instance is involved. Keep this list tiny; prefer call_user_with or
# boundary-allow markers for anything else.
FN_ALLOWLIST = {
    # Compile-time loader for our own neoconstruct.lib.hex display classes;
    # module.getattr(name) with package-internal names, no user object.
    ("src/nodes/hex.rs", "load_hex_display_classes"),
    ("src/nodes/hex.rs", "load_hexdump_display_classes"),
}
ALLOW_MARKER = re.compile(r"boundary-allow\((R-[abc])\)")

# ------------------------------------------------------------ line model ---


@dataclass
class Hit:
    rule: str
    path: str
    line_no: int
    text: str
    reason: str


def strip_comment(line: str, in_block: bool) -> tuple[str, str, bool]:
    """Strip comments and return TWO views of the line.

    Returns ``(matched, depth_view, in_block)``:

    - ``matched``: comments removed, string-literal CONTENTS PRESERVED —
      used for rule matching (e.g. ``getattr("_decode")``) and
      ``boundary-allow`` detection.
    - ``depth_view``: comments removed AND string-literal contents blanked
      to spaces (quotes kept) — used exclusively for parenthesis/brace
      depth counting so parens inside strings cannot corrupt the
      call_user_with-scope tracker (approximate; char literals are rare
      in this codebase and not handled).
    """
    matched: list[str] = []
    depth: list[str] = []
    i = 0
    in_str = False
    while i < len(line):
        ch = line[i]
        if in_block:
            if line.startswith("*/", i):
                in_block = False
                i += 2
                continue
            i += 1
            continue
        if in_str:
            if ch == "\\" and i + 1 < len(line):
                matched.append(line[i:i + 2])
                depth.append("  ")
                i += 2
                continue
            if ch == '"':
                in_str = False
                matched.append(ch)
                depth.append(ch)
            else:
                matched.append(ch)
                depth.append(" ")
            i += 1
            continue
        if ch == '"':
            in_str = True
            matched.append(ch)
            depth.append(ch)
            i += 1
            continue
        if line.startswith("//", i):
            break
        if line.startswith("/*", i):
            in_block = True
            i += 2
            continue
        matched.append(ch)
        depth.append(ch)
        i += 1
    return "".join(matched), "".join(depth), in_block


def iter_source_files(src_root: Path):
    for path in sorted(src_root.rglob("*.rs")):
        rel = path.relative_to(src_root.parent).as_posix()
        yield rel, path


# ``#[cfg(test)] mod NAME;`` declares a test-only sibling file ``NAME.rs``. It is
# gated exactly like the inline ``#[cfg(test)] mod tests { ... }`` block that
# ``scan`` skips (never compiled into production builds), so the whole file is
# skipped instead of being scanned as production code.
CFG_TEST_OUTLINE_MOD = re.compile(
    r"#\[cfg\(test\)\]\s*(?:#\[[^\]\n]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;"
)


def iter_test_only_files(src_root: Path):
    for path in sorted(src_root.rglob("*.rs")):
        in_block = False
        code_lines = []
        with path.open(encoding="utf-8", errors="replace") as fh:
            for raw in fh:
                _, code, in_block = strip_comment(raw, in_block)
                code_lines.append(code)
        for name in CFG_TEST_OUTLINE_MOD.findall("\n".join(code_lines)):
            target = path.parent / f"{name}.rs"
            if target.is_file():
                yield target.relative_to(src_root.parent).as_posix()


def scan(rel: str, path: Path):
    """Yield (line_no, matched_code, depth_view, raw_line, allow_rules).

    ``matched_code`` keeps string-literal contents (for rule matching);
    ``depth_view`` blanks them (for paren/brace depth counting).
    """
    in_block = False
    in_test = False
    test_depth = 0
    expect_mod = False
    with path.open(encoding="utf-8", errors="replace") as fh:
        for line_no, raw in enumerate(fh, 1):
            code, depth_view, in_block = strip_comment(raw, in_block)
            stripped = code.strip()
            allow = set(ALLOW_MARKER.findall(raw))
            if expect_mod and re.match(r"(pub\s+)?mod\s", stripped):
                expect_mod = False
                in_test = True
                test_depth = depth_view.count("{") - depth_view.count("}")
                continue
            if expect_mod:
                expect_mod = False
            if stripped.startswith("#[cfg(test)]"):
                expect_mod = True
                continue
            if in_test:
                test_depth += depth_view.count("{") - depth_view.count("}")
                if test_depth <= 0:
                    in_test = False
                continue
            if not stripped:
                continue
            yield line_no, code, depth_view, raw.rstrip("\n"), allow


def in_scope(rel: str, files: tuple[str, ...], dirs: tuple[str, ...]) -> bool:
    if files and rel in files:
        return True
    return any(rel.startswith(d.rstrip("/") + "/") for d in dirs)


# ----------------------------------------------------------------- rules ---


def check(rel: str, path: Path, hits: list[Hit], allowed: list[Hit]) -> None:
    def add(rule, line_no, code, raw, reason):
        hit = Hit(rule, rel, line_no, raw.strip(), reason)
        if rule in allow_rules:
            allowed.append(hit)
        else:
            hits.append(hit)

    prev_code = ""
    # Function-body scope for FN_ALLOWLIST (task-126): the allowlisted name
    # is bound from its signature to the matching closing brace only.
    fn_allow_active = False
    pending_fn = None      # fn name seen on a signature line, awaiting `{`
    fn_body_depth = None   # brace depth *before* the fn body `{`
    paren_depth = 0
    brace_depth = 0
    # Stack of paren depths just inside each open `call_user_with(` (task-126:
    # per-call, char-position aware; a call_user_with token inside a string
    # literal is invisible because tokens are searched in depth_view).
    cu_stack: list[int] = []
    # `code` (string contents preserved) is used for rule matching;
    # `depth_view` (string contents blanked) is used for paren/brace depth
    # and token positions so parens/identifiers inside string literals
    # cannot corrupt the scope trackers.
    for line_no, code, depth_view, raw, allow_rules in scan(rel, path):
        # Allowlisted fn scope ends when its body braces close.
        if fn_allow_active and fn_body_depth is not None and brace_depth <= fn_body_depth:
            fn_allow_active = False
        fn_match = RULE_FN_DEF.match(code.strip())
        if fn_match:
            pending_fn = fn_match.group(1)

        # Char walk over depth_view: updates paren/brace depth, opens/closes
        # call_user_with scopes, and records each .getattr( occurrence with
        # whether it sits inside a call_user_with argument list. Same-line
        # getattrs before a call_user_with token are NOT exempted, and a
        # call that closes mid-line stops exempting later getattrs on that
        # line.
        getattr_inside: list[bool] = []
        i = 0
        n = len(depth_view)
        while i < n:
            if depth_view.startswith(RULE_CALL_USER, i):
                j = i + len(RULE_CALL_USER)
                while j < n and depth_view[j] in " \t":
                    j += 1
                if j < n and depth_view[j] == "(":
                    cu_stack.append(paren_depth + 1)
                    i = j  # the '(' itself is handled below
                    continue
                i += 1
                continue
            if depth_view.startswith(".getattr(", i):
                # Only dynamic getattrs (non-string-literal first argument)
                # are subject to the call_user_with requirement; string
                # literals keep their opening quote even in depth_view.
                k = i + len(".getattr(")
                while k < n and depth_view[k] in " \t":
                    k += 1
                if k < n and depth_view[k] != '"':
                    # Inside iff the running depth is at or below the
                    # call's argument-list level (marker = depth right
                    # after its opening paren).
                    getattr_inside.append(bool(cu_stack) and paren_depth >= cu_stack[-1])
                i += len(".getattr(")
                continue
            ch = depth_view[i]
            if ch == "(":
                paren_depth += 1
            elif ch == ")":
                paren_depth -= 1
                while cu_stack and paren_depth < cu_stack[-1]:
                    cu_stack.pop()
            elif ch == "{":
                if pending_fn is not None and fn_body_depth is None:
                    fn_body_depth = brace_depth
                    fn_allow_active = (rel, pending_fn) in FN_ALLOWLIST
                    pending_fn = None  # consumed; never leaks to later `{`
                brace_depth += 1
            elif ch == "}":
                brace_depth -= 1
                if fn_body_depth is not None and brace_depth <= fn_body_depth:
                    # Function body closed: end allow scope, free the slot.
                    fn_allow_active = False
                    fn_body_depth = None
            i += 1

        if fn_allow_active and fn_body_depth is not None and brace_depth <= fn_body_depth:
            fn_allow_active = False

        if in_scope(rel, RA_SCOPE_FILES, RA_SCOPE_DIRS):
            for pattern, reason in RULE_RA_STRONG:
                if re.search(pattern, code):
                    add("R-a", line_no, code, raw, reason)
            if RULE_RA_ITER.search(code):
                add("R-a", line_no, code, raw,
                    "fallible .iter() (pyo3 iterator runs user __iter__/__next__)")
            if RULE_RA_CONTAINS.search(code):
                add("R-a", line_no, code, raw,
                    "chained/fallible .contains() (runs user __contains__/__eq__)")
            # Dynamic attribute name: obj.getattr(variable) reads a
            # user-controlled attribute outside the literal rule and must go
            # through the L7 AttributeRead door (inside a call_user_with(...)
            # argument list, judged per getattr occurrence by char/paren
            # position) or carry an explicit boundary-allow(R-a) marker.
            # Scoped to src/nodes/**: in src/compile/** dynamic carrier reads
            # (desc.getattr(spec_param_name)) are the designed L5b mechanism
            # — compile time only sees package-internal descriptor carriers,
            # never user instances.
            if (rel.startswith("src/nodes/")
                    and any(not inside for inside in getattr_inside)
                    and not fn_allow_active):
                add("R-a", line_no, code, raw,
                    "dynamic getattr (variable attribute name) outside "
                    "call_user_with closure")

        if in_scope(rel, (), RB_SCOPE_DIRS) and RULE_RB_FROM.search(code):
            add("R-b", line_no, code, raw,
                "impl From<PyErr> for ConstructError (implicit PyErr folding)")
        if in_scope(rel, (), RB_MAP_ERR_SCOPE_DIRS) and RULE_RB_MAP_ERR.search(code):
            # ``downcast::<T>()`` / ``downcast_into::<T>()`` produce pyo3
            # DowncastError, ``from_utf8`` / ``try_into`` produce Rust-only
            # errors (Utf8Error / TryFrom*Error): none of them is a user
            # PyErr, so discarding them loses no user ``__cause__``.
            prev_or_self = f"{prev_code}\n{code}"
            if not re.search(r"downcast(?:_into)?::<|from_utf8|\.try_into\(", prev_or_self):
                add("R-b", line_no, code, raw,
                    "map_err(|_| ...) discards the PyErr (cause lost)")
        prev_code = code

        if in_scope(rel, (), RC_SCOPE_DIRS) and RULE_RC_PROTO.search(code):
            add("R-c", line_no, code, raw,
                "quoted protocol-name literal (runtime protocol probing)")


# ------------------------------------------------------------------ main ---


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent,
                        help="repository root (default: script's parent dir)")
    parser.add_argument("--verbose", action="store_true",
                        help="also print allowlisted (boundary-allow) lines")
    args = parser.parse_args(argv)

    src_root = args.root / "src"
    if not src_root.is_dir():
        print(f"error: {src_root} not found", file=sys.stderr)
        return 2

    test_only = set(iter_test_only_files(src_root))
    hits: list[Hit] = []
    allowed: list[Hit] = []
    for rel, path in iter_source_files(src_root):
        if rel.replace("\\", "/") in RA_EXEMPT_FILES:
            continue  # the two L7 doors: exact-builtin gates + call_user/normalize
        if rel in test_only:
            continue  # compiled only under #[cfg(test)] (see CFG_TEST_OUTLINE_MOD)
        check(rel.replace("\\", "/"), path, hits, allowed)

    for rule in ("R-a", "R-b", "R-c"):
        rule_hits = [h for h in hits if h.rule == rule]
        rule_allowed = [h for h in allowed if h.rule == rule]
        status = "clean" if not rule_hits else f"{len(rule_hits)} violation(s)"
        print(f"[{rule}] {status}"
              + (f" (+{len(rule_allowed)} allowlisted)" if rule_allowed else ""))
        for h in rule_hits:
            print(f"  {h.path}:{h.line_no}: [{h.reason}] {h.text}")
        if args.verbose:
            for h in rule_allowed:
                print(f"  ALLOWED {h.path}:{h.line_no}: {h.text}")

    print(f"\ncheck_boundary: {len(hits)} violation(s), "
          f"{len(allowed)} allowlisted line(s)")
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main())
