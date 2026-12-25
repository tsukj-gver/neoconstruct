"""BL-07e 回归门禁自测：scripts/check_boundary.py 的可执行守卫。

被测语义
--------
``scripts/check_boundary.py`` 除 R-a/R-b/R-c 边界规则外，还承载 BL-07d 删除项
防回退规则（R-07d）：删除的 adapter duck / legacy 符号不得在 ``src/`` 生产代码
重现；compile 路径不得调用 ``ValueKind::classify``；名称分派字面量
（``"Renamed"`` / ``"__module__"`` / ``"StructMixin"`` / ``"BitStructMixin"``）
禁止（少量精确 file+context 允许）；registry 必须 60 条且无生产
``builder: None``；``boundary-allow(R-07d)`` 行内标记**不生效**（R-07d 例外
只走固定 allowlist）。

期望值来源：``[文档]``（07d 删除清单与 Lead 批准的例外）。

本测试**不修改业务源码**：正向（当前仓库树干净 + 批准例外不误报）+ 负向（往
临时目录注入违规文件后必须命中、注释/字符串提及与嵌套括号绕过均不漏）。
"""

import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "check_boundary.py"


def _run(root: Path) -> tuple[int, str]:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root)],
        capture_output=True, text=True, encoding="utf-8", errors="replace",
    )
    return proc.returncode, proc.stdout + proc.stderr


def _registry_source(entries: int = 60, overlay_none: bool = False) -> str:
    lines = ["pub static REGISTRY: &[ConstructorEntry] = &["]
    lines += [f"E{i}," for i in range(1, entries + 1)]
    lines += ["];", ""]
    if overlay_none:
        lines += [
            "#[cfg(test)]",
            "mod tests {",
            "    fn overlay() -> ConstructorEntry {",
            "        ConstructorEntry { builder: None }",
            "    }",
            "}",
            "",
        ]
    return "\n".join(lines)


def test_gate_clean_on_current_tree():
    """当前仓库树必须 0 violations；R-a/R-b/R-d 精确 allow 共 7 条 allowlisted。[文档]"""
    code, out = _run(REPO_ROOT)
    assert code == 0, f"boundary gate reported violations:\n{out}"
    assert "0 violation(s)" in out
    assert "7 allowlisted" in out


def test_gate_registry_invariants_hold():
    """REGISTRY 条目数与 builder:None 检查必须在输出中报告且为 60/0。[文档]"""
    code, out = _run(REPO_ROOT)
    assert code == 0
    assert "entries=60" in out and "builder:None=0" in out


def test_gate_r_scope_covers_migrated_constructors():
    """R-a 覆盖搬迁后的 family/shared 文件；精确 allow marker 只放行所在行。"""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src/constructors").mkdir(parents=True)
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(), encoding="utf-8",
        )
        (root / "src/constructors/family_c1.rs").write_text(
            "fn f(x: &PyAny) { let _ = x.getattr(\"_decode\"); }\n", encoding="utf-8",
        )
        (root / "src/constructors/shared.rs").write_text(
            "fn g(x: &PyAny) { let _ = x.getattr(\"_encode\"); }\n", encoding="utf-8",
        )
        (root / "src/constructors/family_struct.rs").write_text(
            "fn h(x: &PyAny) { let _ = x.getattr(\"_expr_params\"); }\n",
            encoding="utf-8",
        )
        code, out = _run(root)
        assert code != 0
        assert "family_c1.rs:1" in out
        assert "shared.rs:1" in out
        assert "family_struct.rs:1" in out

    for marked, extra, expect_clean in (
        (True, False, True),
        (True, True, False),
    ):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src/constructors").mkdir(parents=True)
            (root / "src/constructors/registry.rs").write_text(
                _registry_source(), encoding="utf-8",
            )
            lines = [
                "fn ok(x: &PyAny) { let _ = x.getattr(\"_decode\"); }"
                + (" // boundary-allow(R-a): package-internal metadata\n" if marked else "\n")
            ]
            if extra:
                lines.append("fn bad(x: &PyAny) { let _ = x.getattr(\"_encode\"); }\n")
            (root / "src/constructors/shared.rs").write_text(
                "".join(lines), encoding="utf-8",
            )
            code, out = _run(root)
            if expect_clean:
                assert code == 0, out
                assert "1 allowlisted" in out
            else:
                assert code != 0
                assert "shared.rs:2" in out


def test_gate_allows_approved_07d_exceptions():
    """批准例外不得误报：SequenceField 内部 classify（nodes）；compile/mod.rs
    真类型身份 getattr("StructMixin"/"BitStructMixin")；family_c4 required_attr
    的 "Renamed" 错误标签；cfg(test) overlay 的 builder:None。[文档]"""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for d in ("src/compile", "src/nodes", "src/constructors"):
            (root / d).mkdir(parents=True)
        (root / "src/nodes/sequence_ok.rs").write_text(
            "impl SequenceField {\n"
            "    pub fn new() -> Self {\n"
            "        let k = ValueKind::classify(py, &node, false);\n"
            "        Self\n"
            "    }\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/compile/mod.rs").write_text(
            "fn real(py: Python) -> PyResult<()> {\n"
            "    let ok1 = m.getattr(\"StructMixin\")?;\n"
            "    let ok2 = m.getattr(\"BitStructMixin\")?;\n"
            "    Ok(())\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/constructors/family_c4.rs").write_text(
            "fn bld(c: &C, i: &D) -> Result<(), ConstructError> {\n"
            "    let ok = required_attr(c, i.desc, \"Renamed\", \"subcon\")?;\n"
            "    Ok(())\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(entries=60, overlay_none=True), encoding="utf-8",
        )
        code, out = _run(root)
        assert code == 0, f"approved exceptions must not be flagged:\n{out}"
        assert "entries=60" in out and "builder:None=0" in out


def test_gate_detects_injected_07d_violations():
    """负向注入：删除符号/compile classify/名称分派/builder None 必须命中；
    注释与字符串提及、字符串里的 call/hasattr 文本、嵌套括号绕过均不得漏报；
    boundary-allow(R-07d) 行内标记无效。[文档]"""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for d in ("src/compile", "src/nodes", "src/constructors"):
            (root / d).mkdir(parents=True)
        (root / "src/nodes/remnant.rs").write_text(
            "fn f(x: &PyAny) -> bool {\n"
            "    if is_adapter_like(x) { return true; }\n"
            "    // build_node_legacy comment mention must NOT flag\n"
            "    let s = \"STRUCTMIXIN_COMPILED_ATTR in string must NOT flag\";\n"
            "}\n"
            "fn g(x: &PyAny) { let _ = x.hasattr(\"_decode\").unwrap(); }\n"
            "fn n(d: &PyAny) -> bool {\n"
            "    d.hasattr(type_desc(d), \"_encode\").unwrap_or(false)\n"
            "}\n"
            "fn m(x: &PyAny) -> bool {\n"
            "    let s = \"hasattr(o, \\\"_decode\\\") text in string\";\n"
            "    false\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/nodes/marker.rs").write_text(
            "fn c(x: &PyAny) -> bool { is_adapter_like(x) }"
            " // boundary-allow(R-07d): must not exempt\n",
            encoding="utf-8",
        )
        # hasattr 空白/跨行变体（词法 token 识别）与字符串提及负例。
        (root / "src/nodes/ws_forms.rs").write_text(
            "fn a(d: &PyAny) -> bool {"
            " d . hasattr (type_desc (d) , \"_decode\").unwrap_or(false) }\n"
            "fn b(e: &PyAny) -> bool {\n"
            "    e.hasattr (\n"
            "        type_desc(e),\n"
            "        \"_encode\",\n"
            "    ).unwrap_or(false)\n"
            "}\n"
            "fn c(x: &PyAny) -> bool {"
            " let s = \"hasattr (o, \\\"_decode\\\") text\"; false }\n"
            "fn ok(x: &PyAny) -> bool {"
            " x.hasattr(\"keys\").unwrap_or(false) }\n",
            encoding="utf-8",
        )
        # classify 的 `::` 两侧空白/跨行变体与字符串提及负例。
        (root / "src/compile/ws_classify.rs").write_text(
            "fn d() { let s = \"ValueKind :: classify(x)\"; }\n"
            "fn k() {\n"
            "    let v = ValueKind\n"
            "        ::\n"
            "        classify(\n"
            "            py, &n, false\n"
            "        );\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/compile/bad_classify.rs").write_text(
            "pub fn compile_schema() {\n"
            "    // ValueKind::classify comment only\n"
            "    let s = \"ValueKind::classify(py, &n, false) in string\";\n"
            "    let k = ValueKind::classify(py, &n, false);\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/compile/bad_names.rs").write_text(
            "fn h() -> bool {\n"
            "    if t.name().unwrap() == \"Renamed\" { return true; }\n"
            "    let leak = t.__dict__.get(\"__module__\");\n"
            "}\n",
            encoding="utf-8",
        )
        # 同一行混合：被允许的 getattr("StructMixin") 不能顺带放行 "Renamed"。
        (root / "src/compile/mixed.rs").write_text(
            "fn mx() -> bool {\n"
            "    let bad = x.name() == \"Renamed\" && m.getattr(\"StructMixin\")?;\n"
            "    false\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src/constructors/bad_label.rs").write_text(
            "fn b2() { let bad = required_attr(o, d, \"Renamed\", \"child\")?; }\n",
            encoding="utf-8",
        )
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(entries=59, overlay_none=True), encoding="utf-8",
        )
        code, out = _run(root)
        assert code != 0
        assert "is_adapter_like" in out
        assert "_decode" in out and "_encode" in out
        assert "ValueKind::classify call in compile path" in out
        assert "name-based type dispatch literal" in out
        assert "entries=59" in out
        # hasattr 空白/跨行变体必须命中（词法 token）
        assert "ws_forms.rs:1" in out and "ws_forms.rs:3" in out
        # classify 跨行/空白变体必须命中
        assert "ws_classify.rs:3" in out
        # 字符串提及与非协议字面量不得误报
        assert "ws_classify.rs:1" not in out
        assert "ws_forms.rs:4" not in out
        assert "ws_forms.rs:5" not in out
        # 注释/字符串提及不误报：违规行不得是纯注释/字符串行
        for violation_line in ("build_node_legacy comment mention",
                               "STRUCTMIXIN_COMPILED_ATTR in string",
                               "ValueKind::classify comment only",
                               "in string\\\""):
            assert violation_line not in out
        # 行内 R-07d marker 不豁免：marker.rs 仍作为违规出现
        assert "src/nodes/marker.rs:1" in out


def test_gate_registry_production_builder_none_flagged():
    """生产路径 builder: None（非 cfg(test)）必须被拦。[文档]"""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src/constructors").mkdir(parents=True)
        source = _registry_source(entries=60, overlay_none=False)
        source += "fn prod() { let e = ConstructorEntry { builder: None }; }\n"
        (root / "src/constructors/registry.rs").write_text(
            source, encoding="utf-8",
        )
        code, out = _run(root)
        assert code != 0
        assert "builder:None=1" in out
        assert "entries=60" in out


def test_gate_r_e_family_only_construction_and_allow_marker():
    """R-e: Node/Node::new 仅 family/自身 impl/cfg(test) 可通过；别名也追踪。"""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for d in ("src/compile", "src/nodes", "src/constructors"):
            (root / d).mkdir(parents=True)
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(), encoding="utf-8",
        )
        fixtures = {
            "src/nodes/legacy_probe.rs":
                "fn f() { let _ = Node::Pass(PassNode::new()); }\n",
            "src/compile/mod.rs":
                "fn f() { let _ = Node::Bytes(BytesNode::new_const(1)); }\n",
            "src/constructors/pilot.rs":
                "fn f() { let _ = Node::Array(ArrayNode::new(1, 2, 3)); }\n",
            "src/compile/alias.rs":
                "use crate::nodes::Node as N;\n"
                "fn f() { let _ = N::Bytes(BytesNode::new_const(1)); }\n",
            "src/compile/ctor.rs":
                "fn f() { let _ = BytesNode::new(); }\n",
        }
        for rel, source in fixtures.items():
            (root / rel).write_text(source, encoding="utf-8")
        code, out = _run(root)
        assert code != 0
        for rel, line in (
            ("legacy_probe.rs", 1),
            ("compile/mod.rs", 1),
            ("constructors/pilot.rs", 1),
            ("alias.rs", 2),
            ("ctor.rs", 1),
        ):
            assert f"{rel}:{line}" in out, out
        assert "[R-e]" in out

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for d in ("src/compile", "src/nodes", "src/constructors"):
            (root / d).mkdir(parents=True)
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(), encoding="utf-8",
        )
        (root / "src/constructors/family_c1.rs").write_text(
            "fn f() { let _ = Node::Bytes(BytesNode::new_const(1)); "
            "let _ = BytesNode::new(); }\n",
            encoding="utf-8",
        )
        (root / "src/nodes/foo.rs").write_text(
            "impl FooNode { fn new() -> Self { Self } "
            "fn make() -> Node { FooNode::new() } }\n"
            "impl Construct for FooNode { fn f() { let _ = FooNode::new(); } }\n",
            encoding="utf-8",
        )
        (root / "src/nodes/patterns.rs").write_text(
            "fn a(n: &Node) -> bool { matches!(n, Node::Bytes(_)) }\n"
            "fn b(n: &Node) -> bool { match n { Node::Bytes(_) => true, _ => false } }\n"
            "fn c(n: &Node) { if let Node::Bytes(_) = n { } }\n",
            encoding="utf-8",
        )
        (root / "src/nodes/cfg_test.rs").write_text(
            "fn prod() {}\n"
            "#[cfg(test)]\n"
            "mod tests { fn t() { let _ = Node::Bytes(BytesNode::new_const(1)); } }\n",
            encoding="utf-8",
        )
        code, out = _run(root)
        assert code == 0, out
        assert "0 violation(s)" in out

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src/compile").mkdir(parents=True)
        (root / "src/constructors").mkdir(parents=True)
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(), encoding="utf-8",
        )
        (root / "src/compile/mod.rs").write_text(
            "fn f() { let _ = Node::Bytes(BytesNode::new_const(1)); }"
            " // boundary-allow(R-e): test-only fixture\n",
            encoding="utf-8",
        )
        code, out = _run(root)
        assert code == 0, out
        assert "1 allowlisted" in out


def test_gate_r_d_name_dispatch_and_descriptor_extract():
    """R-d: 名称分派/ Descriptor extract 命中；错误文案 .name() 与非 Descriptor 放行。"""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for d in ("src/compile", "src/constructors"):
            (root / d).mkdir(parents=True)
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(), encoding="utf-8",
        )
        (root / "src/compile/mod.rs").write_text(
            "fn a(x: &PyAny) -> bool { x.get_type().name().unwrap() == \"Bytes\" }\n"
            "fn b(x: &PyAny) -> &'static str { type(x).__name__ }\n"
            "fn c(x: &PyAny) -> bool { match x.get_type().name().unwrap() "
            "{ \"Bytes\" => true, _ => false } }\n",
            encoding="utf-8",
        )
        (root / "src/constructors/family_c1.rs").write_text(
            "fn f(x: &PyAny) { let _ = x.extract::<BytesDescriptor>(); }\n",
            encoding="utf-8",
        )
        code, out = _run(root)
        assert code != 0
        assert "[R-d]" in out
        assert "src/compile/mod.rs:1" in out
        assert "src/compile/mod.rs:2" in out
        assert "src/compile/mod.rs:3" in out
        assert "src/constructors/family_c1.rs:1" in out

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for d in ("src/compile", "src/constructors"):
            (root / d).mkdir(parents=True)
        (root / "src/constructors/registry.rs").write_text(
            _registry_source(), encoding="utf-8",
        )
        (root / "src/compile/mod.rs").write_text(
            "fn diag(x: &PyAny) -> String { "
            "format!(\"got {}\", x.get_type().name().unwrap_or_default()) }\n"
            "fn value(x: &PyAny) -> String { "
            "format!(\"{}\", x.extract::<Py<String>>().unwrap()) }\n",
            encoding="utf-8",
        )
        (root / "src/constructors/family_c1.rs").write_text(
            "fn f(x: &PyAny) { let _ = x.extract::<Py<BytesDescriptor>>(); }"
            " // boundary-allow(R-d): pyclass field\n",
            encoding="utf-8",
        )
        code, out = _run(root)
        assert code == 0, out
        assert "1 allowlisted" in out
