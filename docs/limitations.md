# 已知限制

- **跨层引用**：嵌套 `StructMixin` 子类的类体在 Python 类体作用域求值，无法引用外层字段名（报 `NameError`）。变通：把所需字段提升到同一层，或在外层用 `Computed(...)` 预计算，或 parse 后在 Python 层做属性运算。注意：`field(..., context=...)` 参数当前未实现（保留位），请勿依赖。
- `Switch` / `If` / `IfThenElse` / `Computed` / `Bytes(len)` / `Array(count)` 等表达式消费者**可嵌套于包装器内**（`Prefixed` / `PrefixedArray` / `Bitwise` / `Hex` / `Select` 等），表达式引用同 Struct 前序字段。例外：`Union` 内的表达式引用外层字段暂不可用（Union 解析使用隔离 context，属已知边界）。
- `Select` 的 `default=Pass` 分支命中时提前返回 `None`（按设计如此，非缺陷）。
- 值提供型构造器（`Const` / `Default` / `Rebuild` / `Computed` / `Padding`）作为 `field()`/`wfield()` 时自动获得隐式 `default=None` + `kw_only=True`（实例化不再强制实参；build 由节点层补值）。mypy/pyright strict 下与 `int` 注解会有告警，可显式传 `default=` 或注解写 `int | None`。
