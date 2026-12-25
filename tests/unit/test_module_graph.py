"""模块图/导入顺序与 Python 侧兼容导出门禁（09d 结构收口）。"""

import ast
import importlib
import os
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

_PACKAGE_DIR = Path(__file__).resolve().parents[2] / "python" / "neoconstruct"
_PYTHON_DIR = _PACKAGE_DIR.parent
_NATIVE = "_neoconstruct_core"
_FAMILIES = (
    "primitive", "strings", "arrays", "streams", "wrappers",
    "lookup", "conditional", "adapter", "struct", "readonly",
)
_READONLY_EXTRA = {"TellDescriptor", "Tell", "ComputedDescriptor", "Computed"}

# Explicit package-internal allowed edges (source -> targets). External stdlib,
# third-party, and native extension loading are outside this Python graph;
# `_neoconstruct_core` is modeled as a sink leaf so native imports stay visible.
_ALLOWED_EDGES = {
    "__init__": {
        "_adapters", "_conditional", "_descriptors", "_errors", "_hashalgo",
        "_macros", "_mixin", "_neoconstruct_core",
    },
    "_adapters": {"constructors.adapter"},
    "_conditional": {
        "_expr", "constructors.conditional", "constructors.struct",
        "constructors.wrappers",
    },
    "_constructors": {_NATIVE},
    "_descriptors": {
        "_errors", "_hashalgo", "_internals", "_normalize",
        "constructors._params", "constructors.arrays", "constructors.lookup",
        "constructors.primitive", "constructors.readonly",
        "constructors.streams", "constructors.strings", "constructors.struct",
        "constructors.wrappers",
    },
    "_macros": {
        "_errors", "_mixin", "constructors.adapter", "constructors.primitive",
        "constructors.wrappers",
    },
    "_mixin": {
        "_constructors", "_errors", "_expr", _NATIVE, "_normalize", "_ops",
        "constructors.readonly",
    },
    "_ops": {_NATIVE},
    "constructors._params": {"_expr", "_normalize"},
    "constructors.adapter": {"_errors"},
    "constructors.arrays": {
        "_constructors", "_errors", "_ops", "constructors._params",
    },
    "constructors.conditional": {
        "_errors", "_expr", "_normalize", "constructors.wrappers",
    },
    "constructors.lookup": {
        "_internals", "_normalize", "constructors._params",
    },
    "constructors.primitive": {_NATIVE, "constructors._params"},
    "constructors.readonly": {
        "_errors", "_hashalgo", "_normalize", "constructors._params",
        "constructors.primitive",
    },
    "constructors.streams": {"constructors._params"},
    "constructors.strings": {"constructors._params"},
    "constructors.struct": {"constructors._params"},
    "constructors.wrappers": {"_normalize", "constructors._params"},
    "lib": {"lib.hex"},
}

_MIXIN_READONLY_NAMES = {
    "Tell", "TellDescriptor", "Computed", "ComputedDescriptor",
}


def _module_name(path: Path) -> str:
    parts = list(path.relative_to(_PACKAGE_DIR).with_suffix("").parts)
    if parts[-1] == "__init__":
        parts = parts[:-1]
    return ".".join(parts) if parts else "__init__"


def _package_name(path: Path) -> str:
    parts = list(path.relative_to(_PACKAGE_DIR).with_suffix("").parts)
    is_pkg = parts[-1] == "__init__"
    if is_pkg:
        parts = parts[:-1]
        return ".".join(parts)
    return ".".join(parts[:-1])


def _internal_edges():
    modules = {_module_name(path): path for path in _PACKAGE_DIR.rglob("*.py")}
    nodes = set(modules) | {_NATIVE}
    edges = {}
    for source, path in modules.items():
        package = _package_name(path)
        tree = ast.parse(path.read_text(encoding="utf-8"))
        for node in ast.walk(tree):
            if isinstance(node, ast.ImportFrom):
                if node.level == 0:
                    full = node.module or ""
                    if full == "neoconstruct":
                        base = ""
                    elif full.startswith("neoconstruct."):
                        base = full[len("neoconstruct."):]
                    else:
                        continue
                else:
                    base = package
                    for _ in range(node.level - 1):
                        base = base.rsplit(".", 1)[0] if "." in base else ""
                    if node.module:
                        base = (base + "." + node.module) if base else node.module
                if node.level >= 1 and node.module is None:
                    for alias in node.names:
                        candidate = (base + "." + alias.name) if base else alias.name
                        if candidate in nodes:
                            edges.setdefault((source, candidate), set()).add(alias.name)
                        elif base in nodes:
                            edges.setdefault((source, base), set()).add(alias.name)
                        else:
                            raise AssertionError(
                                "unresolved import {} -> {}.{}".format(
                                    source, base, alias.name
                                )
                            )
                else:
                    target = base if base else "__init__"
                    if target not in nodes:
                        raise AssertionError(
                            "unresolved import {} -> {}".format(source, target)
                        )
                    edges.setdefault((source, target), set()).update(
                        alias.name for alias in node.names
                    )
            elif isinstance(node, ast.Import):
                for alias in node.names:
                    if alias.name == "neoconstruct":
                        target = "__init__"
                    elif alias.name.startswith("neoconstruct."):
                        target = alias.name[len("neoconstruct."):]
                    else:
                        continue
                    if target in nodes:
                        edges.setdefault((source, target), set())
    return nodes, edges


def test_module_import_graph_has_no_cycles_and_uses_allowed_edges():
    nodes, edges = _internal_edges()
    allowed_pairs = {
        (source, target)
        for source, targets in _ALLOWED_EDGES.items()
        for target in targets
    }
    assert set(edges) == allowed_pairs

    adjacency = {node: set() for node in nodes}
    for source, target in edges:
        adjacency.setdefault(source, set()).add(target)
        adjacency.setdefault(target, set())

    colors = {}
    stack = []

    def visit(node):
        colors[node] = 1
        stack.append(node)
        for target in adjacency.get(node, ()):
            if colors.get(target) == 1:
                cycle = stack[stack.index(target):] + [target]
                raise AssertionError(
                    "module import cycle: " + " -> ".join(cycle)
                )
            if colors.get(target, 0) == 0:
                visit(target)
        stack.pop()
        colors[node] = 2

    for node in sorted(adjacency):
        if colors.get(node, 0) == 0:
            visit(node)

    assert edges[("_mixin", "constructors.readonly")] == _MIXIN_READONLY_NAMES
    assert ("_mixin", "_descriptors") not in edges
    assert ("_mixin", "__init__") not in edges
    assert ("_descriptors", "constructors.conditional") not in edges
    assert ("constructors.conditional", "constructors.struct") not in edges


def _runtime():
    try:
        import neoconstruct as package
    except ImportError as exc:  # pragma: no cover - native extension unavailable
        pytest.skip("native extension unavailable: {}".format(exc))
    return package


def test_runtime_export_snapshots_and_owner_manifest():
    package = _runtime()
    constructor_specs = importlib.import_module("neoconstruct._constructors")
    descriptors = importlib.import_module("neoconstruct._descriptors")
    conditional = importlib.import_module("neoconstruct._conditional")
    adapters = importlib.import_module("neoconstruct._adapters")
    mixin = importlib.import_module("neoconstruct._mixin")
    families = {
        name: importlib.import_module("neoconstruct.constructors." + name)
        for name in _FAMILIES
    }
    family_all = {name: tuple(module.__all__) for name, module in families.items()}
    owner = {}
    for family, names in family_all.items():
        assert len(names) == len(set(names)), family
        for name in names:
            assert name not in owner, (name, family, owner.get(name))
            owner[name] = family
    expected = (
        (set(descriptors.__all__) - {"EnumInteger", "EnumIntegerString"})
        | (set(conditional.__all__) - {"Renamed"})
        | set(adapters.__all__)
        | _READONLY_EXTRA
    )
    assert set(owner) == expected
    assert len(owner) == 157
    assert owner["Renamed"] == "struct"
    assert owner["Pass"] == "wrappers"
    assert len(descriptors.__all__) == 142
    assert len(conditional.__all__) == 10
    assert len(mixin.__all__) == 7
    assert len(adapters.__all__) == 4
    assert len(package.__all__) == 195
    assert "constructors" not in package.__all__
    assert conditional.Pass is families["wrappers"].Pass
    assert conditional.Renamed is families["struct"].Renamed
    assert "Pass" not in conditional.__all__
    assert "Renamed" in conditional.__all__
    ids = set()
    for module in families.values():
        for name in module.__all__:
            try:
                ids.add(constructor_specs.constructor_id_of(getattr(module, name)))
            except LookupError:
                pass
    assert ids == set(constructor_specs.constructor_ids())


def test_runtime_legacy_identity_module_repr_and_pickle():
    import pickle

    package = _runtime()
    descriptors = importlib.import_module("neoconstruct._descriptors")
    conditional = importlib.import_module("neoconstruct._conditional")
    adapters = importlib.import_module("neoconstruct._adapters")
    e = importlib.import_module("neoconstruct._expr")
    mixin = importlib.import_module("neoconstruct._mixin")
    families = {
        name: importlib.import_module("neoconstruct.constructors." + name)
        for name in _FAMILIES
    }
    assert descriptors.Renamed is conditional.Renamed is families["struct"].Renamed
    assert descriptors.Pass is conditional.Pass is families["wrappers"].Pass
    assert descriptors.Bytes is families["primitive"].Bytes
    assert mixin._FieldDescriptor is e._FieldDescriptor
    assert descriptors._is_expression is e.is_expression
    assert descriptors.Bytes.__module__ == "neoconstruct._descriptors"
    assert conditional.If.__module__ == "neoconstruct._conditional"
    assert mixin.Tell.__module__ == "neoconstruct._mixin"
    assert adapters.AdapterDescriptor.__module__ == "neoconstruct._adapters"
    assert "neoconstruct._descriptors.Renamed" in repr(descriptors.Renamed)
    assert repr(descriptors.VarInt) == "VarInt()"
    for obj in (
        descriptors.Bytes,
        descriptors.Renamed,
        conditional.IfThenElseDescriptor,
        mixin.Tell,
        mixin.ComputedDescriptor,
        adapters.AdapterDescriptor,
    ):
        assert pickle.loads(pickle.dumps(obj)) is obj


def test_runtime_precompile_registration_by_constructor_id():
    _runtime()
    constructors = importlib.import_module("neoconstruct._constructors")
    arrays = importlib.import_module("neoconstruct.constructors.arrays")
    primitive = importlib.import_module("neoconstruct.constructors.primitive")
    descriptor = arrays.RepeatUntilDescriptor
    callback = constructors.precompile_for(descriptor)
    assert callable(callback)
    assert constructors.precompile_for(descriptor(1, primitive.Int8ub)) is callback
    assert constructors.precompile_for(object()) is None
    assert "precompile_for" not in constructors.__all__
    assert "register_precompile" not in constructors.__all__
    assert constructors.__all__ == [
        "SpecView", "spec_of", "constructor_ids", "constructor_id_of",
    ]
    with pytest.raises(TypeError):
        constructors.register_precompile("__invalid__", None)
    with pytest.raises(TypeError):
        constructors.register_precompile(None, lambda: None)


_STUB_PACKAGE_PRELUDE = """
import os, sys, types
pkg = types.ModuleType("neoconstruct")
pkg.__path__ = [os.environ["NEOCONSTRUCT_PACKAGE_DIR"]]
sys.modules["neoconstruct"] = pkg
"""


def _run_fresh(code):
    env = dict(os.environ)
    existing = env.get("PYTHONPATH")
    env["PYTHONPATH"] = str(_PYTHON_DIR) + (
        os.pathsep + existing if existing else ""
    )
    env["NEOCONSTRUCT_PACKAGE_DIR"] = str(_PACKAGE_DIR)
    proc = subprocess.run(
        [sys.executable, "-c", textwrap.dedent(code)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
        timeout=120,
    )
    assert proc.returncode == 0, (
        "fresh subprocess failed\nstdout:\n{}\nstderr:\n{}".format(
            proc.stdout, proc.stderr
        )
    )
    return proc.stdout


def _schema_probe():
    return textwrap.dedent(
        """
        import neoconstruct._descriptors as descriptors
        from neoconstruct._mixin import StructMixin, field
        from dataclasses import dataclass

        @dataclass
        class ProbeSchema(StructMixin):
            value: int = field(descriptors.Int8ub)

        assert ProbeSchema.parse(b"\\x05").value == 5
        assert ProbeSchema(value=7).build() == b"\\x07"
        """
    )


def test_fresh_subprocess_import_order_matrix():
    targets = (
        "_expr", "_mixin", "_descriptors", "_conditional",
        "_macros", "_adapters", "neoconstruct",
    ) + tuple("constructors." + name for name in _FAMILIES)
    for target in targets:
        if target == "neoconstruct":
            code = "import neoconstruct\n" + _schema_probe()
        else:
            code = (
                _STUB_PACKAGE_PRELUDE
                + "\nimport neoconstruct.{}\n".format(target)
                + _schema_probe()
            )
        out = _run_fresh(code)
        assert out == ""
