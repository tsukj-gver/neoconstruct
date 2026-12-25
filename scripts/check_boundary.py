#!/usr/bin/env python3
"""Static boundary gate for the Rust execution layer (BL-03c).

Enforces the L5/L6/L7 responsibility boundary defined in
``docs/design/interface-contract.md`` (AC-ARCH-11 / FR-IFC) and
``.dsh/notes/bl03-boundary-redesign.md`` §4:

R-a  ``src/nodes/**``, ``src/compile/**`` and ``src/constructors/**`` must
     not touch implicit Python protocols on non-exact objects: no ``.extract::<``, ``.repr(``,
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
R-d  ``src/compile/**`` and ``src/constructors/**`` must not dispatch by
     type name (``type(x).__name__`` / ``.name()`` comparisons or match
     arms) or read Descriptor classes via ``extract::<*Descriptor>``.
     Diagnostic-only ``.name()`` formatting is not a dispatch. Descriptor
     pyclass field reads need a precise same-line ``boundary-allow(R-d)``
     marker.
R-e  Production ``Node`` construction is family-only: ``Node::Variant(``
     and ``XxxNode::new(`` are allowed only in
     ``src/constructors/family_*.rs``, in a node's own ``impl`` block
     (``XxxNode::new`` only), in ``#[cfg(test)]`` blocks or under ``tests/``.
     Patterns (``match``/``if let``/``matches!``) are not constructions;
     ``use ...Node as Alias`` aliases are tracked. Same-line
     ``boundary-allow(R-e)`` markers are counted (expected count: 0).
R-07d  BL-07d deletion regression gate (constructor dispatch stays ID/spec-
     based): deleted adapter-duck/legacy symbols (``is_adapter_like``,
     ``build_node_legacy``, ``STRUCTMIXIN_COMPILED_ATTR``,
     ``SHADOW_NAME_TO_ID``, ``hasattr(..., "_decode"/"_encode")`` probing)
     must not reappear in ``src/`` production; ``src/compile/**`` must not
     call ``ValueKind::classify(...)`` (builders own value policy; the
     definition and SequenceField's internal use are outside this rule);
     quoted name-dispatch literals (``"Renamed"``, ``"__module__"``,
     ``"StructMixin"``, ``"BitStructMixin"``) are banned with a tiny
     file+anchor allowlist for real type-identity lookups and error labels;
     the registry must hold exactly EXPECTED_REGISTRY_IDS entries with no
     production ``builder: None``. NOT gated (open by decision): the
     classify definition / SequenceField internal use, the Python-side
     collector mirror in ``python/neoconstruct``.
R-g    A ``CompiledSchema {`` struct literal is allowed only as the unique
     struct literal inside ``fn new_owner``'s body in ``src/schema.rs``.
     Other functions/files must go through ``CompiledSchema::new_owner`` /
     the resolver. Comments and string interiors are ignored. No line-level
     allow marker can exempt R-g.

Exceptions must be explicit, fixed and documented:
- File-level: only ``src/value_gate.rs`` and ``src/call_user.rs`` (excluded
  from the R-a scope above; they ARE the two allowed L7 doors).
- Line-level: a trailing comment ``// boundary-allow(R-a): <reason>`` (or
  R-b / R-c / R-d / R-e) exempts exactly that line. Every such marker is reported so it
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
RA_SCOPE_DIRS = ("src/nodes", "src/compile", "src/constructors")
RA_EXEMPT_FILES = ("src/value_gate.rs", "src/call_user.rs")  # the L7 doors
RB_SCOPE_DIRS = ("src",)  # From<PyErr> rule scans all of src/
RB_MAP_ERR_SCOPE_DIRS = ("src/nodes",)
RC_SCOPE_DIRS = ("src",)
RD_SCOPE_DIRS = ("src/compile", "src/constructors")
RE_FAMILY_FILE = re.compile(r"^src/constructors/family_[^/]+\.rs$")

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
RULE_RG_SCHEMA_LITERAL = re.compile(r"\bCompiledSchema\s*\{")
RG_SCHEMA_FILE = "src/schema.rs"
RULE_RG_NEW_OWNER = re.compile(r"\bfn\s+new_owner\b")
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
ALLOW_MARKER = re.compile(r"boundary-allow\((R-[a-e])\)")
# R-07d violations are NOT line-marker exemptible: the deleted-symbol and
# name-dispatch bans are structural, so exceptions go through the fixed
# allowlists above only. (ALLOW_MARKER covers R-a through R-e only;
# "boundary-allow(R-07d)" is treated as plain text.)

# --------------------------------------------------------------- R-07d ----
# Regression gate for the BL-07d deletions (HEAD 123664a): constructor
# dispatch must stay ID/spec-based. These rules cover what 07d ACTUALLY
# deleted; items explicitly left open (ValueKind::classify definition and
# SequenceField's internal use, the Python-side collector mirror in
# python/neoconstruct, the compile family-file split, R-d/R-e) are NOT
# gated here.
#
# R-07d-a  Deleted adapter-duck / legacy symbols must not reappear anywhere
#          in ``src/`` production code: ``is_adapter_like``,
#          ``build_node_legacy``, ``STRUCTMIXIN_COMPILED_ATTR``,
#          ``SHADOW_NAME_TO_ID``, and duck probing of the Adapter protocol
#          (``hasattr(..., "_decode"/"_encode")``). Explicit Adapter
#          attribute READS remain governed by R-a (the two compile/mod.rs
#          boundary-allow sites).
# R-07d-b  The compile entry path (``src/compile/**``) must not call
#          ``ValueKind::classify(...)`` — builders own value policy. The
#          definition (``fn classify``) and SequenceField's internal use
#          (src/nodes/sequence.rs, outside this scope) are allowed.
# R-07d-c  Name-based type dispatch must not reappear: quoted literals
#          ``"Renamed"``, ``"__module__"``, ``"StructMixin"``,
#          ``"BitStructMixin"`` are banned in ``src/`` production code
#          (comments and tests are stripped/skipped), with a tiny reasoned
#          anchor allowlist for REAL type-identity lookups from our own
#          package module and error-message labels.
# R-07d-d  Registry invariants: production ``builder: None`` is banned in
#          src/constructors/registry.rs (test overlay helpers are skipped),
#          and the REGISTRY slice must hold exactly EXPECTED_REGISTRY_IDS
#          entries (currently 60; init_check enforces Some-builders at
#          runtime, this is the static mirror).
FORBIDDEN_07D_TOKENS = [
    # Identifier tokens: searched on the strings-blanked depth view so a
    # mention inside a string literal does not trigger (comments are
    # already stripped).
    (re.compile(r"\bis_adapter_like\b"), True, "deleted adapter duck-type helper"),
    (re.compile(r"\bbuild_node_legacy\b"), True, "deleted legacy build dispatch"),
    (re.compile(r"\bSTRUCTMIXIN_COMPILED_ATTR\b"), True, "deleted compiled-attr marker"),
    (re.compile(r"\bSHADOW_NAME_TO_ID\b"), True, "deleted shadow name->id table"),
]
RULE_07D_HASATTR_TOKEN = re.compile(r"\bhasattr\s*\(")
RULE_07D_HASATTR_LIT = re.compile(r'"(?:_decode|_encode)"')
RULE_07D_CLASSIFY = re.compile(r"\bValueKind\s*::\s*classify\s*\(")
RULE_07D_NAME_DISPATCH = re.compile(
    '"(Renamed|__module__|StructMixin|BitStructMixin)"'
)
# Anchor allowlist for R-07d-c (task-126 follow-up: precise, per-literal):
# (file, literal, context_regex). A quoted literal occurrence is exempted
# ONLY when its file matches AND the surrounding code window matches the
# context regex. Each entry exempts exactly one known call shape; a
# different literal on the same line (e.g. "Renamed" next to an allowed
# getattr("StructMixin")) is still flagged.
NAME_DISPATCH_ALLOW = [
    ("src/compile/mod.rs", "StructMixin",
     re.compile(r'getattr\(\s*"StructMixin"\s*\)'),
     "real type identity: fetch our own package's StructMixin type object "
     "for identity comparison (not name matching)"),
    ("src/compile/mod.rs", "BitStructMixin",
     re.compile(r'getattr\(\s*"BitStructMixin"\s*\)'),
     "real type identity: fetch our own package's BitStructMixin type object "
     "for identity comparison (not name matching)"),
    ("src/constructors/family_c4.rs", "Renamed",
     re.compile(r'required_attr\([^)]*"Renamed",\s*"subcon"\)'),
     "error-message constructor label in required_attr, not a type-name check"),
]
REGISTRY_FILE = "src/constructors/registry.rs"
EXPECTED_REGISTRY_IDS = 60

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


def _rg_code_view(rel: str, path: Path) -> tuple[str, list[str]]:
    """Return (active-code view, raw lines) using the same test/comment rules as scan()."""
    raw_lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    view_lines = [""] * len(raw_lines)
    for line_no, _code, depth_view, _raw, _allow in scan(rel, path):
        view_lines[line_no - 1] = depth_view.rstrip("\r\n")
    return "\n".join(view_lines), raw_lines


def _rg_new_owner_body(view: str) -> tuple[int, int] | None:
    """Find fn new_owner's brace span in the sanitized view (comments/strings blank)."""
    match = RULE_RG_NEW_OWNER.search(view)
    if match is None:
        return None
    open_at = view.find("{", match.end())
    semicolon_at = view.find(";", match.end())
    if open_at < 0 or (semicolon_at >= 0 and semicolon_at < open_at):
        return None
    depth = 0
    for pos in range(open_at, len(view)):
        char = view[pos]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return open_at + 1, pos
    return None


def _rg_is_declaration(view: str, start: int) -> bool:
    """`struct/impl CompiledSchema {` is a declaration, not a struct literal."""
    before = view[:start].rstrip()
    return before.endswith("struct") or before.endswith("impl")


def _rg_violations(rel: str, path: Path) -> list[Hit]:
    view, raw_lines = _rg_code_view(rel, path)
    body = _rg_new_owner_body(view) if rel == RG_SCHEMA_FILE else None
    allowed_used = False
    hits: list[Hit] = []
    for match in RULE_RG_SCHEMA_LITERAL.finditer(view):
        if _rg_is_declaration(view, match.start()):
            continue
        inside = body is not None and body[0] <= match.start() < body[1]
        if rel == RG_SCHEMA_FILE and inside and not allowed_used:
            allowed_used = True
            continue
        line_no = view.count("\n", 0, match.start()) + 1
        text = raw_lines[line_no - 1].strip() if line_no <= len(raw_lines) else ""
        if inside:
            reason = (
                "duplicate CompiledSchema struct literal in fn new_owner; "
                "only one literal is allowed"
            )
        else:
            reason = (
                "CompiledSchema struct literal is allowed only inside "
                "fn new_owner in src/schema.rs"
            )
        hits.append(Hit("R-g", rel, line_no, text, reason))
    return hits


def _matching_paren(text: str, open_pos: int) -> int:
    """Index of the paren matching text[open_pos]=='(', or -1 (unbalanced)."""
    depth = 0
    for i in range(open_pos, len(text)):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return i
    return -1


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
    scan_lines = list(scan(rel, path))
    hits.extend(_rg_violations(rel, path))
    # Whole-file two-view text (lines joined with "\n"; views stay the same
    # length per line, so offsets map 1:1). Used for token rules whose call
    # may span lines (hasattr(...), ValueKind::classify(...)).
    matched_full = "\n".join(l[1] for l in scan_lines)
    depth_full = "\n".join(l[2] for l in scan_lines)
    line_offsets: list[int] = []
    off = 0
    for l in scan_lines:
        line_offsets.append(off)
        off += len(l[1]) + 1

    def line_of(pos: int) -> int:
        """scan() line_no for a whole-file offset (last line started <= pos)."""
        lo, hi = 0, len(line_offsets) - 1
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if line_offsets[mid] <= pos:
                lo = mid
            else:
                hi = mid - 1
        return scan_lines[lo][0] if scan_lines else 1

    # R-07d whole-file scans ----------------------------------------------
    # Adapter duck probing: find every real `hasattr (` call (whitespace and
    # newlines allowed between token and paren) in the strings-blanked view,
    # take the balanced-paren span, and inspect the literal argument text in
    # the matched view.
    def _report_07d(line_no: int, reason: str) -> None:
        entries = [l for l in scan_lines if l[0] == line_no]
        raw_text = entries[0][3].strip() if entries else ""
        hits.append(Hit("R-07d", rel, line_no, raw_text, reason))

    for m in RULE_07D_HASATTR_TOKEN.finditer(depth_full):
        open_pos = m.end() - 1
        close = _matching_paren(depth_full, open_pos)
        if close < 0:
            continue
        if RULE_07D_HASATTR_LIT.search(matched_full[open_pos + 1:close]):
            _report_07d(
                line_of(m.start()),
                "adapter duck fallback (hasattr _decode/_encode probing)")
    # Value policy: classify calls searched on the strings-blanked view
    # (whitespace/newlines around `::` and before `(` allowed); a mention
    # inside a string literal must not trigger; definition (`fn classify`)
    # does not match.
    if in_scope(rel, (), ("src/compile",)):
        for m in RULE_07D_CLASSIFY.finditer(depth_full):
            _report_07d(
                line_of(m.start()),
                "ValueKind::classify call in compile path "
                "(builders own value policy)")

    for line_no, code, depth_view, raw, allow_rules in scan_lines:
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

        # --- R-07d: BL-07d deletion regression rules -----------------------
        # Identifier tokens: searched on the strings-blanked depth view so a
        # mention inside a string literal does not trigger (comments are
        # already stripped).
        for pattern, on_depth_view, reason in FORBIDDEN_07D_TOKENS:
            haystack = depth_view if on_depth_view else code
            if pattern.search(haystack):
                add("R-07d", line_no, code, raw, reason)
        # Adapter duck probing / compile-path classify: token rules whose
        # calls may span lines run as whole-file scans above (whitespace/
        # newline tolerant, string/comment safe).
        # Name-based dispatch: quoted literals verified as REAL string
        # literals (same span in depth_view must be quotes + blanks), and
        # exempted only by a precise (file, literal, context) allow spec.
        for m in RULE_07D_NAME_DISPATCH.finditer(code):
            span = depth_view[m.start():m.end()]
            if not (span.startswith('"') and span.endswith('"')
                    and span[1:-1] == " " * (len(span) - 2)):
                continue  # mention inside a larger string, not a literal
            literal = m.group(1)
            window = code[max(0, m.start() - 60):m.end() + 60]
            dispatch_allowed = any(
                f == rel and lit == literal and ctx.search(window)
                for f, lit, ctx, _ in NAME_DISPATCH_ALLOW
            )
            if not dispatch_allowed:
                add("R-07d", line_no, code, raw,
                    "name-based type dispatch literal (Renamed/__module__/"
                    "StructMixin/BitStructMixin)")

    # R-d / R-e whole-file production checks (scan() has already dropped
    # #[cfg(test)] blocks and test-only outline modules).
    raw_by_line = {entry[0]: entry[3] for entry in scan_lines}
    code_by_line = {entry[0]: entry[1] for entry in scan_lines}
    aux_seen: set[tuple[str, int]] = set()

    def record_aux(rule: str, line_no: int, reason: str) -> None:
        if (rule, line_no) in aux_seen:
            return
        aux_seen.add((rule, line_no))
        raw = raw_by_line.get(line_no, "")
        code = code_by_line.get(line_no, "")
        hit = Hit(rule, rel, line_no, raw.strip(), reason)
        if rule in ALLOW_MARKER.findall(raw):
            allowed.append(hit)
        else:
            hits.append(hit)

    if rel.startswith(RD_SCOPE_DIRS):
        for m in re.finditer(r"\.__name__\b", depth_full):
            record_aux("R-d", line_of(m.start()),
                       "type-name string dispatch (.__name__)")

        def name_call_is_dispatch(pos: int) -> bool:
            line_start = depth_full.rfind("\n", 0, pos) + 1
            line_end = depth_full.find("\n", pos)
            if line_end < 0:
                line_end = len(depth_full)
            before_line = depth_full[line_start:pos]
            after_line = depth_full[pos:line_end]
            string_lit = r"""(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')"""
            if re.search(r"(?:==|!=)", after_line) and re.search(string_lit, after_line):
                return True
            if re.search(r"(?:==|!=)", before_line) and re.search(string_lit, before_line):
                return True
            if re.search(r"\bmatch\b", before_line):
                brace = depth_full.find("{", pos)
                semi = depth_full.find(";", pos)
                if brace != -1 and (semi == -1 or brace < semi):
                    depth = 0
                    k = brace
                    while k < len(depth_full):
                        if depth_full[k] == "{":
                            depth += 1
                        elif depth_full[k] == "}":
                            depth -= 1
                            if depth == 0:
                                break
                        k += 1
                    block = depth_full[brace + 1:k]
                    if re.search(
                        r"""(?m)^\s*(?:\|\s*)*["'][^"']*["']\s*(?:\||=>)""",
                        block,
                    ):
                        return True
            return False

        for m in re.finditer(r"\.name\(\)", depth_full):
            if name_call_is_dispatch(m.start()):
                record_aux("R-d", line_of(m.start()),
                           "type-name .name() dispatch")

        for m in re.finditer(
            r"\.extract::<[^\n;]*?\b[A-Za-z_]\w*Descriptor\b", depth_full
        ):
            record_aux("R-d", line_of(m.start()),
                       "Descriptor extract dispatch/parameter read")

    family_file = bool(RE_FAMILY_FILE.match(rel))
    if not family_file:
        aliases: dict[str, str] = {}
        for use in re.finditer(r"\buse\b[^;]+;", depth_full):
            for am in re.finditer(
                r"\b([A-Za-z_]\w*)\s+as\s+([A-Za-z_]\w*)", use.group(0)
            ):
                original, alias = am.group(1), am.group(2)
                if original == "Node" or original.endswith("Node"):
                    aliases[alias] = original

        def impl_target(header: str) -> str | None:
            h = re.split(r"\bwhere\b", header.strip())[0]
            target = re.split(r"\bfor\b", h)[-1].strip()
            target = re.sub(r"<[^<>]*>\s*$", "", target)
            tm = re.search(r"([A-Za-z_]\w*)\s*$", target)
            return tm.group(1) if tm else None

        impl_ranges: list[tuple[int, int, str]] = []
        for im in re.finditer(r"\bimpl\b", depth_full):
            j = im.end()
            while j < len(depth_full) and depth_full[j] not in "{;":
                j += 1
            if j >= len(depth_full) or depth_full[j] == ";":
                continue
            target = impl_target(depth_full[im.end():j])
            if target is None:
                continue
            depth = 0
            k = j
            while k < len(depth_full):
                if depth_full[k] == "{":
                    depth += 1
                elif depth_full[k] == "}":
                    depth -= 1
                    if depth == 0:
                        break
                k += 1
            impl_ranges.append((im.start(), k, target))

        def inside_impl(pos: int) -> str | None:
            for start, end, target in impl_ranges:
                if start <= pos <= end:
                    return target
            return None

        def inside_matches(pos: int, spans: list[tuple[int, int]]) -> bool:
            return any(start <= pos <= end for start, end in spans)

        matches_spans: list[tuple[int, int]] = []
        for mm in re.finditer(r"\bmatches\s*!\s*\(", depth_full):
            open_pos = mm.end() - 1
            close = _matching_paren(depth_full, open_pos)
            if close != -1:
                matches_spans.append((mm.start(), close))

        def let_pattern(pos: int) -> bool:
            start = max(depth_full.rfind(ch, 0, pos) for ch in "\n;{}") + 1
            if not re.search(r"\blet\b", depth_full[start:pos]):
                return False
            j = pos
            while j < len(depth_full) and depth_full[j] not in ";{":
                j += 1
            tail = depth_full[pos:j]
            return re.search(r"(?<![=!<>])=(?![=>])", tail) is not None

        def match_pattern(pos: int) -> bool:
            paren = bracket = brace = 0
            j = pos
            limit = min(len(depth_full), pos + 5000)
            while j < limit:
                if depth_full.startswith("=>", j) and paren == bracket == brace == 0:
                    return True
                ch = depth_full[j]
                if ch in "([{":
                    if ch == "(":
                        paren += 1
                    elif ch == "[":
                        bracket += 1
                    else:
                        brace += 1
                elif ch in ")]}":
                    if ch == ")" and paren == 0:
                        return False
                    if ch == "]" and bracket == 0:
                        return False
                    if ch == "}" and brace == 0:
                        return False
                    if ch == ")":
                        paren -= 1
                    elif ch == "]":
                        bracket -= 1
                    else:
                        brace -= 1
                elif paren == bracket == brace == 0 and ch in ";,{":
                    return False
                j += 1
            return False

        node_path = (
            r"(?P<path>[A-Za-z_]\w*(?:\s*::\s*[A-Za-z_]\w*)*)"
            r"\s*::\s*(?P<variant>[A-Z]\w*)\s*\("
        )
        for m in re.finditer(node_path, depth_full):
            path_parts = [p.strip() for p in m.group("path").split("::")]
            base = path_parts[-1]
            canonical = aliases.get(base, base)
            if canonical != "Node":
                continue
            pos = m.start()
            if inside_matches(pos, matches_spans) or let_pattern(pos) or match_pattern(pos):
                continue
            record_aux(
                "R-e",
                line_of(pos),
                f"Node::{m.group('variant')} construction outside family builder",
            )

        new_path = (
            r"(?P<path>[A-Za-z_]\w*(?:\s*::\s*[A-Za-z_]\w*)*)"
            r"\s*::\s*new\s*\("
        )
        for m in re.finditer(new_path, depth_full):
            path_parts = [p.strip() for p in m.group("path").split("::")]
            base = path_parts[-1]
            canonical = aliases.get(base, base)
            if not (canonical == "Node" or canonical.endswith("Node")):
                continue
            pos = m.start()
            if rel.startswith("src/nodes/") and canonical != "Node":
                target = inside_impl(pos)
                if target is not None and aliases.get(target, target) == canonical:
                    continue
            record_aux(
                "R-e",
                line_of(pos),
                f"{canonical}::new construction outside family builder",
            )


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

    for rule in ("R-a", "R-b", "R-c", "R-d", "R-e", "R-07d", "R-g"):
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

    # R-07d registry invariant: count REGISTRY slice entries and check for
    # production `builder: None` in the registry file (scan() skips the
    # #[cfg(test)] overlay helpers, which legitimately use None).
    registry_path = src_root / "constructors" / "registry.rs"
    if registry_path.is_file():
        entries, builder_none = 0, 0
        in_registry = False
        for line_no, code, depth_view, raw, allow_rules in scan(
                REGISTRY_FILE, registry_path):
            if "pub static REGISTRY" in code:
                in_registry = True
                continue
            if in_registry:
                if re.match(r"^\s*\w+,\s*$", code):
                    entries += 1
                elif re.match(r"^\s*\];", code):
                    in_registry = False
            if "builder: None" in code:
                builder_none += 1
                hits.append(Hit("R-07d", REGISTRY_FILE, line_no, raw.strip(),
                                "production builder: None in registry "
                                "(only test overlay helpers may use None)"))
        if entries != EXPECTED_REGISTRY_IDS:
            hits.append(Hit("R-07d", REGISTRY_FILE, 1, "",
                            f"REGISTRY holds {entries} entries, expected "
                            f"{EXPECTED_REGISTRY_IDS}"))
        print(f"[R-07d registry] entries={entries} (expected "
              f"{EXPECTED_REGISTRY_IDS}), builder:None={builder_none}")

    print(f"\ncheck_boundary: {len(hits)} violation(s), "
          f"{len(allowed)} allowlisted line(s)")
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main())
