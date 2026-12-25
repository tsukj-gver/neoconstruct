# 功能覆盖

已实现 **100 多个构造器**，覆盖：

> 这是一份功能清单，不等于任意构造器组合都可嵌套。当前确认的已知限制（如 `Union(parsefrom=表达式)` 不支持、嵌套 Struct 字段不可跨层引用）见[已知问题](api/known-issues.md)与[已知限制](limitations.md)。

- **Primitives**：`Int8ub`~`Int64sl` / `Float16b`~`Float64l` / `Byte`/`Short`/`Int`/`Long` 别名 / `Bytes` / `GreedyBytes` / `BytesInteger` / `VarInt` / `ZigZag`
- **Strings**：`CString` / `GreedyString` / `PaddedString` / `PascalString` / `NullTerminated` / `NullStripped`
- **Bit / Bitfield**：`Bit` / `Nibble` / `Octet` / `BitsInteger` / `Bitwise` / `Bytewise` / `BitsSwapped` / `ByteSwapped`
- **Adapter**：`Const` / `Default` / `Check` / `Rebuild` / `Computed` / `Peek` / `RawCopy` / `Hex` / `HexDump` / `Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `Union` / `Checksum` / `Tell` / `Terminated` / `Probe` / `Pass`
- **Conditional**：`If` / `IfThenElse` / `Switch` / `Select` / `FocusedSeq` / `StopIf`
- **Streams**：`Seek` / `Pointer` / `Prefixed`
- **Array**：`Array` / `GreedyRange` / `PrefixedArray` / `RepeatUntil` / `Index` / `Element`

几点核心说明：

- **声明式 API**：`@dataclass class X(StructMixin)` + `field(subcon)`，编译在 `__init_subclass__` 自动触发
- **字段名直接引用**：`Bytes(n)` 中 `n` 直接指向同 Struct 中已声明的字段；表达式编译为 Rust VM 指令，运行时在 Rust 内求值（字段值读取仍经 CPython C API）
- **表达式按站点消歧**：同一字段内多个同名站点各自独立（`Select(Bytes(a), Bytes(b))`）；包装器 inner（含 `Enum`/`Mapping`/`NamedTuple`）可使用表达式；包装器局部名表达式可引用已命名成员（`Sequence(Renamed("n", Int8ub), Bytes(Refs.n))`）；`Switch` 支持 bytes/str/Enum/自定义常量键与对象字段键。`Union(parsefrom=...)` 不接受表达式。

## 实现说明

neoconstruct 用 Rust 重写了 Python `construct` 库的内核：通过 [pyo3](https://pyo3.rs) 直接操作 CPython C API。每次公共 `parse`/`build` 只进入 Rust 扩展一次；纯内置数据类型路径在 Rust 内直接完成，不把 dict/AST 作为跨层结果返回。用户回调（Adapter、`__post_init__`、Timestamp 等）与部分表达式求值仍会调用 Python/CPython API。用户面是声明式的 `@dataclass` 语法（mashumaro 风格）。
