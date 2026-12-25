"""构造器规格派生视图（内部模块；不进 ``__all__``）。

唯一事实源是 Rust 注册表 ``neoconstruct._neoconstruct_core.constructor_spec(id)`` /
``constructor_ids()``；本模块只做类型级 ID 查找（MRO 类字典，不触发实例属性）与缓存。
另维护按构造器 ID 注册的私有声明期预编译回调，供 ``_mixin`` 在表达式收集后查询。

缓存安全：
- 视图按 **ID 字符串**缓存（全局、不可变、与类生命周期无关）；
- 类 → ID 用 ``WeakKeyDictionary``（弱键，不阻止用户类回收）；不可弱引用的类型（如
  pyclass 类型对象）退化为每次 MRO 查找（O(MRO)，无状态）。
- ID 是类常量：重编译（``_compile_schema_for_class``）不改 ID；子类重设 ID 以 MRO 最近定义为准。
"""

import weakref
from typing import Any, NamedTuple

from . import _neoconstruct_core as _core

__all__ = ["SpecView", "spec_of", "constructor_ids", "constructor_id_of"]

_VALID_KINDS = frozenset({"static", "static_or_expr_site", "child"})
_VALID_SHAPES = frozenset({"single", "list", "list_of_pairs"})
_VALID_LOOP_SLOTS = frozenset({"index", "element"})
_FAMILIES = frozenset({
    "primitive", "strings", "arrays", "streams", "wrappers", "lookup",
    "conditional", "adapter", "struct", "readonly",
})


class SpecView(NamedTuple):
    """``constructor_spec()`` 的单一 schema（固定形状，无 3/4 元组混用）。

    :param id: ``"<family>.<snake_name>"``。
    :param family: 族前缀。
    :param params: 每项固定 4 元组 ``(name, kind, required, int_literal_is_expr)``；
        ``int_literal_is_expr`` 仅对 ``static_or_expr_site`` 有意义，其它 kind 恒为 False。
    :param expr_sites: ``(site_id, param, expected_type)``。
    :param children: ``(attr, shape)``。
    :param loop_slots: ``("index"|"element", ...)`` 子集；仅 arrays 族可非空（通常为空）。
    """

    id: str
    family: str
    params: tuple
    expr_sites: tuple
    children: tuple
    loop_slots: tuple


_SPEC_BY_ID: dict = {}
_ID_BY_CLASS: "weakref.WeakKeyDictionary" = weakref.WeakKeyDictionary()
_PRECOMPILE: dict = {}


def _raw_spec(constructor_id):
    view = _SPEC_BY_ID.get(constructor_id)
    if view is None:
        raw = _core.constructor_spec(constructor_id)
        view = SpecView(
            id=raw["id"],
            family=raw["family"],
            params=tuple(tuple(p) for p in raw["params"]),
            expr_sites=tuple(tuple(s) for s in raw["expr_sites"]),
            children=tuple(tuple(c) for c in raw["children"]),
            loop_slots=tuple(raw["loop_slots"]),
        )
        _SPEC_BY_ID[constructor_id] = view
    return view


def constructor_id_of(desc_cls: Any) -> str:
    """类的 ``__constructor_id__``（MRO 最近定义；只读类字典，不读实例属性）。

    接受类或实例（实例取其类型）。无 ID → ``LookupError``。
    """
    cls = desc_cls if isinstance(desc_cls, type) else type(desc_cls)
    try:
        cached = _ID_BY_CLASS.get(cls)
    except TypeError:  # 不可弱引用的类型：退化
        cached = None
        weak_ok = False
    else:
        weak_ok = True
    if cached is not None:
        return cached
    for klass in cls.__mro__:
        if "__constructor_id__" in vars(klass):
            constructor_id = vars(klass)["__constructor_id__"]
            if weak_ok:
                _ID_BY_CLASS[cls] = constructor_id
            return constructor_id
    raise LookupError("no __constructor_id__ on {!r}".format(cls))


def spec_of(desc: Any) -> SpecView:
    """按类（或实例的类型）的 ``__constructor_id__`` 读取派生视图并缓存。"""
    return _raw_spec(constructor_id_of(desc))


def constructor_ids():
    """全部已登记 ID（排序元组）。"""
    return tuple(_core.constructor_ids())


def register_precompile(constructor_id, fn):
    """注册构造器 ID 的声明期预编译回调（私有；不进 ``__all__``）。

    回调由 ``_mixin`` 在表达式收集后按 ID 查询/调用。重复注册同一 ID 以最后
    一次为准，便于模块重载；非字符串 ID 或非 callable 立即报 ``TypeError``。
    """
    if not isinstance(constructor_id, str) or not callable(fn):
        raise TypeError("register_precompile expects (str, callable)")
    _PRECOMPILE[constructor_id] = fn


def precompile_for(desc):
    """返回描述符类型/实例 ID 对应的预编译回调；无注册/无 ID 时返回 ``None``。"""
    try:
        constructor_id = constructor_id_of(desc)
    except LookupError:
        return None
    return _PRECOMPILE.get(constructor_id)


def validate_view(view: SpecView) -> None:
    """SpecView 形状校验（测试/门禁用）。"""
    assert isinstance(view, SpecView)
    assert view.family in _FAMILIES and view.id == view.family + "." + view.id.split(".", 1)[1]
    for name, kind, required, ile in view.params:
        assert kind in _VALID_KINDS, (view.id, name, kind)
        assert isinstance(required, bool) and isinstance(ile, bool)
        assert ile is False or kind == "static_or_expr_site"
    names = [p[0] for p in view.params]
    assert len(names) == len(set(names))
    for site_id, param, expected in view.expr_sites:
        assert isinstance(site_id, str) and param in names and isinstance(expected, str)
    for attr, shape in view.children:
        assert shape in _VALID_SHAPES, (view.id, attr, shape)
    assert set(view.loop_slots) <= _VALID_LOOP_SLOTS and len(set(view.loop_slots)) == len(view.loop_slots)
    assert not view.loop_slots or (view.family == "arrays" and view.expr_sites)
