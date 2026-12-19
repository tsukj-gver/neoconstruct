"""BL-05c 回归：EnumInteger / EnumIntegerString 单源（FR-DESC-15 / AC-DESC-15）。

`neoconstruct._internals` 是规范叶子源（Rust 编译/运行期从它加载）；
`neoconstruct._descriptors` 必须从它导入并重导出，两者类对象 identity 一致，
且 _descriptors 的 decmapping 使用的值类型与 Rust 运行期返回的类型相同。
"""

import neoconstruct._descriptors as descriptors
import neoconstruct._internals as internals


class TestEnumIntegerIdentity:
    def test_enum_integer_identity(self):
        assert descriptors.EnumInteger is internals.EnumInteger

    def test_enum_integer_string_identity(self):
        assert descriptors.EnumIntegerString is internals.EnumIntegerString

    def test_enum_integer_is_int_subclass(self):
        assert issubclass(internals.EnumInteger, int)
        obj = internals.EnumInteger(255)
        assert isinstance(obj, internals.EnumInteger)
        assert int(obj) == 255
        assert obj == 255

    def test_enum_integer_string_behavior(self):
        obj = internals.EnumIntegerString.new(1, "one")
        assert isinstance(obj, internals.EnumIntegerString)
        assert issubclass(internals.EnumIntegerString, str)
        assert str(obj) == "one"
        assert int(obj) == 1
        assert obj.intvalue == 1

    def test_enum_integer_string_int_fallback_zero(self):
        obj = internals.EnumIntegerString("raw")
        assert int(obj) == 0
