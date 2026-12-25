"""parity 已知分歧登记表的结构校验。

被校验对象：``docs/api/parity-divergences.md``（与 Python construct 2.10.70 的已知差异登记）。

本测试只读取文档与 parity 测试源码，不导入 Rust 扩展、不修改任何行为。断言的是登记表的
**结构与可核验性**，不是具体文字：

- ID 唯一、状态取值合法、必填列非空；
- 有意差异（PD-INT-*）必须引用在规范/设计/验收文档中**实际定义**的 DEC/FR/AC；
- 已知限制/待裁决/待核实（PD-GAP-*）不得引用 DEC/FR/AC 冒充有意差异；
- 每行引用的本地路径存在，``#anchor`` 可解析（显式 ``<a id>`` 或 GitHub 风格标题 slug）；
- ``tests/parity/test_adapter_parity.py`` 的 parse/roundtrip/fidelity 跳过集合在“测试口径说明”表中被覆盖。
"""

from __future__ import annotations

import re
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
DOCS = REPO_ROOT / "docs"
REGISTRY = DOCS / "api" / "parity-divergences.md"
ADAPTER_PARITY = REPO_ROOT / "tests" / "parity" / "test_adapter_parity.py"
# 定义 DEC/FR/AC 的规范/设计/验收文档；有意差异引用的 ID 必须出现在这些文件中
DECISION_SOURCES = [
    DOCS / "architecture.md",
    DOCS / "acceptance-criteria.md",
    *sorted((DOCS / "design").glob("*.md")),
]

STATUSES = {"已接受（有意）", "已知限制", "待产品裁决", "待核实"}
INTENTIONAL_STATUSES = {"已接受（有意）"}
DECISION_RE = re.compile(r"\b(?:DEC|FR|AC)-[A-Z]+-\d{2}\b")
LOCAL_LINK_RE = re.compile(r"\[[^\]]*\]\(([^)\s]+)\)")
ID_RE = re.compile(r"^PD-(INT|GAP)-\d{2}$")
DATA_HEADER_PREFIX = "| ID |"
SCOPE_HEADER_PREFIX = "| 用例 |"
REQUIRED_COLUMNS = 7  # ID、construct 行为、neoconstruct 行为、状态、依据、证据、影响/说明


# ---------------------------------------------------------------------------

def _split_row(line: str) -> list[str]:
    cells = re.split(r"(?<!\\)\|", line.strip())
    return [c.strip() for c in cells[1:-1]]


def _tables(lines: list[str]) -> list[tuple[str, list[list[str]]]]:
    result: list[tuple[str, list[list[str]]]] = []
    in_fence = False
    i = 0
    while i < len(lines):
        line = lines[i]
        if line.lstrip().startswith("```"):
            in_fence = not in_fence
            i += 1
            continue
        if not in_fence and (line.startswith(DATA_HEADER_PREFIX) or line.startswith(SCOPE_HEADER_PREFIX)):
            header = line
            assert i + 1 < len(lines) and re.match(r"^\|\s*:?-{3,}", lines[i + 1]), f"表格缺少分隔行：{header}"
            rows: list[list[str]] = []
            j = i + 2
            while j < len(lines) and lines[j].startswith("|"):
                rows.append(_split_row(lines[j]))
                j += 1
            result.append((header, rows))
            i = j
            continue
        i += 1
    return result


def _data_rows() -> list[list[str]]:
    rows = [cells for header, table in _tables(REGISTRY.read_text(encoding="utf-8").split("\n"))
            if header.startswith(DATA_HEADER_PREFIX) for cells in table]
    assert rows, "登记表没有数据行"
    return rows


def _scope_rows() -> list[list[str]]:
    rows = [cells for header, table in _tables(REGISTRY.read_text(encoding="utf-8").split("\n"))
            if header.startswith(SCOPE_HEADER_PREFIX) for cells in table]
    assert rows, "登记表缺少“测试口径说明”表"
    return rows


def _local_links(text: str) -> list[str]:
    return [m for m in LOCAL_LINK_RE.findall(text) if not re.match(r"^(https?:|mailto:|#)", m)]


def _github_slug(heading: str) -> str:
    s = heading.strip().lower()
    s = re.sub(r"[^\w\- ]", "", s, flags=re.UNICODE)
    return s.replace(" ", "-")


def _anchors(path: Path) -> set[str]:
    text = path.read_text(encoding="utf-8")
    ids = set(re.findall(r'<a\s+id="([^"]+)"', text))
    for m in re.finditer(r"^#{1,6}\s+(.*)$", text, flags=re.M):
        ids.add(_github_slug(m.group(1)))
    return ids


def _defined_decision_ids() -> set[str]:
    ids: set[str] = set()
    for src in DECISION_SOURCES:
        assert src.exists(), f"缺少规范/设计文档：{src}"
        ids.update(DECISION_RE.findall(src.read_text(encoding="utf-8")))
    assert ids, "未能从规范/设计/验收文档提取任何 DEC/FR/AC ID"
    return ids


# ---------------------------------------------------------------------------

def test_registry_ids_are_unique_and_well_formed():
    ids = [cells[0] for cells in _data_rows()]
    for row_id in ids:
        assert ID_RE.match(row_id), f"非法 ID：{row_id!r}（应为 PD-INT-xx 或 PD-GAP-xx）"
    dupes = {i for i in ids if ids.count(i) > 1}
    assert not dupes, f"重复 ID：{sorted(dupes)}"


def test_required_columns_are_non_empty():
    for n, cells in enumerate(_data_rows(), 1):
        assert len(cells) == REQUIRED_COLUMNS, f"第 {n} 行列数应为 {REQUIRED_COLUMNS}，实际 {len(cells)}：{cells[0]}"
        for idx, value in enumerate(cells):
            assert value, f"第 {n} 行（{cells[0]}）第 {idx + 1} 列为空"


def test_statuses_are_valid():
    for cells in _data_rows():
        assert cells[3] in STATUSES, f"{cells[0]} 状态 {cells[3]!r} 不在 {sorted(STATUSES)}"


def test_intentional_rows_reference_defined_decisions():
    defined = _defined_decision_ids()
    for cells in _data_rows():
        row_id, status, basis = cells[0], cells[3], cells[4]
        if not row_id.startswith("PD-INT-"):
            continue
        assert status in INTENTIONAL_STATUSES, f"{row_id} 是有意差异 ID，状态应为 {sorted(INTENTIONAL_STATUSES)}"
        refs = DECISION_RE.findall(basis)
        assert refs, f"{row_id} 缺少 DEC/FR/AC 依据：{basis!r}"
        unknown = sorted(set(refs) - defined)
        assert not unknown, f"{row_id} 引用了规范/设计/验收文档中不存在的 ID：{unknown}"


def test_gap_rows_do_not_claim_decision_basis():
    for cells in _data_rows():
        row_id, basis = cells[0], cells[4]
        if row_id.startswith("PD-GAP-"):
            assert not DECISION_RE.search(basis), (
                f"{row_id} 是已知限制/待裁决条目，不应以 DEC/FR/AC 作为依据冒充有意差异：{basis!r}"
            )


def test_local_links_and_anchors_resolve():
    missing: list[str] = []
    for lineno, line in enumerate(REGISTRY.read_text(encoding="utf-8").split("\n"), 1):
        for link in _local_links(line):
            path_part, _, fragment = link.partition("#")
            target = (REGISTRY.parent / path_part).resolve() if path_part else REGISTRY
            if not target.exists():
                missing.append(f"{lineno}: {link}（文件不存在）")
                continue
            if fragment and target.suffix == ".md" and fragment not in _anchors(target):
                missing.append(f"{lineno}: {link}（锚点不存在）")
    assert not missing, "登记表引用的本地链接不可达：\n" + "\n".join(missing)


# --------------------------------------------------------------------------- parity 跳过集合

def _skip_sets_from_adapter_parity() -> dict[str, set[str]]:
    src = ADAPTER_PARITY.read_text(encoding="utf-8")
    sets: dict[str, set[str]] = {}
    for name in ("parse_skip", "roundtrip_skip", "fidelity_skip"):
        m = re.search(name + r"\s*=\s*\{(.*?)\}", src, flags=re.S)
        assert m, f"未在 {ADAPTER_PARITY.name} 找到 {name}"
        sets[name] = set(re.findall(r'"([A-Z]+\d+)"\s*:', m.group(1)))
        assert sets[name], f"{name} 为空"
    return sets


def test_adapter_parity_skip_ids_are_covered_by_scope_table():
    covered = {cells[0] for cells in _scope_rows()}
    all_ids = set().union(*_skip_sets_from_adapter_parity().values())
    missing = sorted(all_ids - covered)
    assert not missing, f"parity 跳过用例未在“测试口径说明”表登记：{missing}"


@pytest.mark.parametrize("skip_name", ["parse_skip", "roundtrip_skip", "fidelity_skip"])
def test_scope_table_marks_skip_as_non_divergence(skip_name: str):
    """跳过集合里的用例在口径表中必须标为“否”（不是分歧），或在上文另有登记。"""
    scope = {cells[0]: cells for cells in _scope_rows()}
    data_ids = {cells[0] for cells in _data_rows()}
    for case_id in _skip_sets_from_adapter_parity()[skip_name]:
        if case_id in data_ids:
            continue
        assert case_id in scope, f"{case_id} 既未登记为差异也未在口径表说明"
        assert scope[case_id][3] == "否", f"{case_id} 在口径表应标“否”，实际 {scope[case_id][3]!r}"
