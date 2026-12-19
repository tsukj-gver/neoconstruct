# 已知限制

- **跨层引用**：嵌套 `StructMixin` 子类的类体在 Python 类体作用域求值，无法引用外层字段名（报 `NameError`）。变通：把所需字段提升到同一层，或在外层用 `Computed(...)` 预计算，或 parse 后在 Python 层做属性运算。注意：`field(..., context=...)` 参数未实现，传入会在类定义时触发 `CompilationError`。
- `Switch` / `If` / `IfThenElse` / `Computed` / `Bytes(len)` / `Array(count)` 等表达式消费者**可嵌套于包装器内**（`Prefixed` / `PrefixedArray` / `Bitwise` / `Hex` / `Select` 等），表达式引用同 Struct 前序字段；`Sequence` / `Union` / `FocusedSeq` 等容器内的消费者也可以引用外层字段。例外：`Union(parsefrom=...)` 的 `parsefrom` 仍只接受 `None` / 非负整数 / 字段名，不接受表达式。
- `Select` 的 `default=Pass` 分支命中时提前返回 `None`（按设计如此，非缺陷）。
- 值提供型构造器（`Const` / `Default` / `Rebuild` / `Computed` / `Padding`）作为 `field()`/`wfield()` 时自动获得隐式 `default=None` + `kw_only=True`（实例化不再强制实参；build 由节点层补值）。mypy/pyright strict 下与 `int` 注解会有告警，可显式传 `default=` 或注解写 `int | None`。
