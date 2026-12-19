"""StructMixin ``__post_init__`` 用户异常分类回归测试。

契约（``python/neoconstruct/_errors.py`` 与 ``src/error.rs``）：

- ``__post_init__`` 内 ``raise CancelParsing`` → 顶层捕获，``parse`` 返回 None；
- ``__post_init__`` 内 ``raise ExplicitError`` → 保真向上传播为 ExplicitError，
  不被降级成 Generic；
- 其余普通异常仍包装为 ``GenericConstructError``，消息保留
  ``"__post_init__ raised: ..."`` 上下文，path 指向出错的结构。

修复前：``struct_node.rs`` 的 ``__post_init__`` 调用把一切 PyErr 都
``map_err`` 成 ``ConstructError::Generic``，CancelParsing 被包装后不再被
顶层匹配、ExplicitError 也被降级。本文件锁定分类后的三向行为。
"""

from dataclasses import dataclass

import pytest

from neoconstruct import (
    CancelParsing,
    ExplicitError,
    GenericConstructError,
    Int8ub,
    StructMixin,
    field,
)


def test_post_init_cancel_parsing_returns_none():
    """``__post_init__`` raise CancelParsing → ``parse`` 返回 None（不抛）。[文档]"""

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self):
            raise CancelParsing()

    assert P.parse(b"\x01") is None


def test_post_init_explicit_error_propagates_unwrapped():
    """``__post_init__`` raise ExplicitError → 仍是 ExplicitError 且消息保真。[文档]"""

    @dataclass
    class P(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self):
            raise ExplicitError("explicit post-init stop")

    with pytest.raises(ExplicitError) as exc_info:
        P.parse(b"\x01")

    err = exc_info.value
    assert type(err) is ExplicitError
    assert err.message == "explicit post-init stop"
    assert "__post_init__ raised:" not in err.message


def test_post_init_ordinary_exception_wrapped_as_generic_with_path():
    """普通异常保持原语义：包装为 Generic，含上下文消息与结构 path。[基线]"""

    @dataclass
    class Inner(StructMixin):
        x: int = field(Int8ub)

        def __post_init__(self):
            raise ValueError("boom in post init")

    @dataclass
    class Outer(StructMixin):
        inner: Inner = field(Inner)

    with pytest.raises(GenericConstructError) as exc_info:
        Outer.parse(b"\x01")

    err = exc_info.value
    assert type(err) is GenericConstructError
    assert "__post_init__ raised:" in err.message
    assert "boom in post init" in err.message
    assert err.path == "root.inner"
