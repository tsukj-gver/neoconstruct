# 与 construct 的已知差异登记

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页是 neoconstruct 与参考实现 **Python `construct==2.10.70`** 之间已知 parity 差异的**登记表（含未决项）**。construct 侧行为均在参考实现上实测（`.venv-pc`，construct 2.10.70 / CPython 3.13.17）；标注 `待核实` 的条目表示 construct 侧行为未能可靠实测。parity 测试（[tests/parity/](../../tests/parity/)）表示“与 construct 的观测行为一致”；凡 parity 不比对、或比对结果有意不同的行为，都必须在本表有对应条目。本表只做登记与分类，不定义新行为：

- **有意差异**：有明确的架构决策（DEC）/需求（FR）/验收（AC）依据，并已在公开文档说明；是设计基线的一部分，不是缺陷。
- **已知限制 / 非有意差异**：当前实现与 construct 不同、但**没有**设计决策将其定为有意差异；属于已知缺陷、未实现或待对齐项，不得当作承诺。
- **待产品裁决 / 待核实**：分类尚不明确，或 construct 侧行为未实测；不写成有意差异。

状态取值：`已接受（有意）`、`已知限制`、`待产品裁决`、`待核实`。本表由 [tests/unit/test_parity_divergences.py](../../tests/unit/test_parity_divergences.py) 校验（ID 唯一、状态合法、必填列非空、依据与链接路径存在、有意差异必须有 DEC/FR/AC 依据、parity 跳过集被覆盖）。

## 1. 有意差异

| ID | construct 2.10.70 行为 | neoconstruct 行为 | 状态 | 依据 | 证据 | 影响/说明 |
|---|---|---|---|---|---|---|
| PD-INT-01 | 回调收到可写的共享 `context` dict，写入对后续表达式/字段可见 | Adapter 回调收到只读 `MappingProxyType` 快照（`neoconstruct.ContextView`，所有路径一致）；写入抛 `TypeError`；表达式只读 owned 槽位权威值 | 已接受（有意） | DEC-10；FR-OWN-03、FR-OWN-14；AC-OWN-03、AC-OWN-12；AC-ARCH-10 | [test_context_view.py](../../tests/unit/test_context_view.py)、[test_context_transactions.py](../../tests/unit/test_context_transactions.py) | 不能再用“改 context”影响表达式；见 [known-issues.md §3](known-issues.md#context) |
| PD-INT-02 | 控制流异常按精确类识别；子类与 `KeyboardInterrupt`/`SystemExit` 在 `Select`/`Peek` 中可能被吞或包装；普通异常无原因链 | `ExplicitError`/`CancelParsing` 按 `isinstance`（含子类）保真；非 `Exception` 的 `BaseException` 原样传播；普通用户异常包装为带 `__cause__`/`call_site`/`path` 的构造错误 | 已接受（有意） | DEC-06、DEC-09；FR-OWN-08、FR-OWN-13；AC-OWN-05、AC-OWN-13；AC-ARCH-04 | [test_error_boundary_taxonomy.py](../../tests/errors/test_error_boundary_taxonomy.py) | 见 [errors.md](errors.md#special-control-flow) |
| PD-INT-03 | 容错构造器回退时可能重试各类错误 | `Select`/`Peek`/`GreedyRange` 只把 DataMismatch 当候选失败；Program/Control/Host/User 直接传播 | 已接受（有意） | DEC-09；FR-OWN-09、FR-OWN-13；AC-OWN-06、AC-OWN-13；AC-ARCH-04 | [test_error_boundary_taxonomy.py](../../tests/errors/test_error_boundary_taxonomy.py) | 见 [errors.md](errors.md#special-control-flow) |
| PD-INT-04 | 候选失败不回滚上下文副作用 | 候选为事务：失败（含传播前）回滚流与 Context 副作用；`Peek` 成功亦回滚 | 已接受（有意） | DEC-10；FR-OWN-14；AC-OWN-11；AC-ARCH-10 | [test_context_transactions.py](../../tests/unit/test_context_transactions.py) | 不再出现实例值与表达式值不一致的对象 |
| PD-INT-05 | 默认 `Select` 失败可携带候选信息 | `SelectError` 默认只含 base `message`、`path` 与 DataMismatch 类别，无 `candidates` 属性 | 已接受（有意） | DEC-09；FR-OWN-09、FR-OWN-13；AC-OWN-13 | [test_select_error_contract.py](../../tests/errors/test_select_error_contract.py) | 见 [errors.md](errors.md#special-control-flow) |
| PD-INT-06 | 字段值按 Python 协议隐式转换，错误在运行期以通用异常暴露 | 精确内置值走快路径；非精确值经 Python 归一化（`call_site="value_normalize"`）；类型不支持为 DataMismatch；协议内异常按 Host/Control/User 分类 | 已接受（有意） | DEC-18；FR-IFC-01、FR-IFC-02、FR-IFC-07；AC-IFC-01、AC-IFC-02；AC-ARCH-11 | [test_normalize_contract.py](../../tests/errors/test_normalize_contract.py)、[test_boundary_value_gate_regressions.py](../../tests/errors/test_boundary_value_gate_regressions.py) | 接受范围见 [input-types.md](input-types.md)，规范见[接口契约设计](../design/interface-contract.md) |
| PD-INT-07 | 构造器参数不做声明期归一化 | int/bytes/集合/callable 参数在构造器归一化；不支持的类型在构造器抛 `TypeError`（不再留到编译期或运行期） | 已接受（有意） | DEC-18；FR-IFC-04；AC-IFC-03、AC-IFC-07 | [test_input_normalization.py](../../tests/integration/test_input_normalization.py)、[test_boundary_value_gate_regressions.py](../../tests/errors/test_boundary_value_gate_regressions.py) | 见 [input-types.md §2](input-types.md) |
| PD-INT-08 | `parse` 只接受 `bytes`（或按实现转换） | `parse(data)` 接受 bytes-like（`bytes`/`bytearray`/`memoryview`/`__bytes__`/`__buffer__`），入口归一化为精确 `bytes`；`str`/`None` 抛 `TypeError` | 已接受（有意） | DEC-18；FR-IFC-05；AC-IFC-04 | [test_input_normalization.py](../../tests/integration/test_input_normalization.py) | 见 [struct.md](struct.md#entry-points) |
| PD-INT-09 | 常量整数参数按普通参数处理 | `Bytes(2)`/`Array(2, X)` 等静态长度/计数不生成表达式程序，字段保持 Required；`Bytes(count)` 字段引用为站点（Optional） | 已接受（有意） | DEC-13；FR-EXPR-13、FR-DESC-13；AC-EXPR-12、AC-DESC-13 | [test_constant_int_params.py](../../tests/integration/test_constant_int_params.py) | 见 [struct.md](struct.md#value-resolution) |
| PD-INT-10 | 不校验 `@dataclass`/`InitVar`/`__post_init__` 签名/`slots` | 缺少 `@dataclass` 在首次 parse/build 拒绝；`InitVar`、带必需参数的 `__post_init__`、`slots=True` 在类定义期拒绝 | 已接受（有意） | DEC-14；FR-DESC-14；AC-DESC-14 | [test_declaration_protocol.py](../../tests/unit/test_declaration_protocol.py) | 见 [struct.md](struct.md#declaration) |
| PD-INT-11 | 描述符与 Adapter 可独立 `parse`/`build` | 任何描述符/Adapter 的独立 `parse`/`build` 不支持（`TypeError` 或 `AttributeError`）；唯一入口是 `StructMixin`/`BitStructMixin` 与嵌入字段 | 已接受（有意） | DEC-12；FR-DESC-16；AC-DESC-16 | [test_adapter_standalone_rejected.py](../../tests/integration/test_adapter_standalone_rejected.py) | 见 [macros.md](macros.md#adapter) |
| PD-INT-12 | 构造器按 Python 类名/鸭子类型分派，同名类可被误认 | 编译器按 `ConstructorId` 注册表分派；Adapter 以根类 `__constructor_id__` 识别；StructRef 按真实类型身份；无 ID 的鸭子对象 → `CompilationError` | 已接受（有意） | DEC-03；FR-DESC-01、FR-DESC-02；AC-DESC-01、AC-DESC-02 | [test_constructor_registry.py](../../tests/unit/test_constructor_registry.py)、[test_adapter_standalone_rejected.py](../../tests/integration/test_adapter_standalone_rejected.py) | 见 [compatibility.md](compatibility.md) 有意变更条目 |
| PD-INT-13 | 表达式可用 lambda/可调用对象、任意 Python 值与运算 | 表达式只接受字段引用与整数常量（i64）；`/`、`**`、`and`/`or`、float/bool 常量、callable 在编译期或构造期拒绝；只能引用同层前序字段 | 已接受（有意） | DEC-04；FR-EXPR-01、FR-EXPR-02、FR-EXPR-04；AC-EXPR-01、AC-EXPR-02 | [test_expr_compile.py](../../tests/unit/test_expr_compile.py)、[test_field_types.py](../../tests/unit/test_field_types.py)、[test_compile_errors.py](../../tests/unit/test_compile_errors.py) | 见 [expressions.md](expressions.md#operators) |
| PD-INT-14 | 表达式嵌套深度无显式上限 | 表达式程序栈深超过 VM 32 槽在类定义期报 `CompilationError` | 已接受（有意） | DEC-04；FR-EXPR-15；AC-EXPR-14 | [test_bl08_sites.py](../../tests/unit/test_bl08_sites.py) | 见 [expressions.md](expressions.md#errors) |
| PD-INT-15 | 支持 `Union(parsefrom=<表达式>)`；`Probe(into="x")` 对不存在的名字在运行期打印失败并返回 `None`；`Checksum(bytesfunc=...)` 接受 callable | `Union(parsefrom=表达式)` 不支持（`CompilationError`）；`Probe(into=...)`/`Checksum(bytesfunc=...)`/包装器局部名在编译期解析，缺失/歧义/前向为 `CompilationError`；`Checksum(bytesfunc=...)` 只接受字段名字符串（见 PD-GAP-12） | 已接受（有意） | DEC-10；FR-EXPR-14；AC-EXPR-13 | [test_context_by_name_resolution.py](../../tests/unit/test_context_by_name_resolution.py)、[test_bl08_sites.py](../../tests/unit/test_bl08_sites.py)、[test_compile_errors.py](../../tests/unit/test_compile_errors.py) | 见 [expressions.md](expressions.md#limits) |
| PD-INT-17 | bytes/str/Enum 等对象字段用于整数站点或参与算术在**运行期**以 `TypeError` 失败 | 在**类创建期**报带字段/站点的 `CompilationError`（`site expects Int but program yields Bytes` / `object value cannot participate in arithmetic`） | 已接受（有意） | DEC-18；FR-IFC-07；FR-EXPR-02；AC-IFC-01；AC-EXPR-02 | [test_bl08_sites.py](../../tests/unit/test_bl08_sites.py)、[test_compile_errors.py](../../tests/unit/test_compile_errors.py) | 见 [expressions.md](expressions.md#limits) |
| PD-INT-16 | 提供 `sizeof()` 公共 API | 不提供公共 `sizeof`/stream API；内部静态大小用于预分配，公共 API 需独立决策 | 已接受（有意） | DEC-15；FR-OWN-15；AC-OWN-14 | [test_static_size_u1.py](../../tests/unit/test_static_size_u1.py) | 见 [limitations.md](../limitations.md) |

## 2. 已知限制 / 非有意差异

这些条目**不是**有意差异；它们是已知缺陷、未实现或待对齐项，修复前不得作为承诺。construct 侧行为为参考实现实测结果。

| ID | construct 2.10.70 行为 | neoconstruct 行为 | 状态 | 依据 | 证据 | 影响/说明 |
|---|---|---|---|---|---|---|
| PD-GAP-01 | `Timestamp(Int32ub, "msdos", "msdos")` 可 parse/build（build 得 4 字节） | msdos parse 可用，build 失败（`FieldValueMissingError`，指向 `.year`） | 已知限制 | [known-issues.md](known-issues.md)、[compatibility.md](compatibility.md) | 无自动化测试（直接实测） | 见 [macros.md](macros.md#timestamp) |
| PD-GAP-02 | `FlagsEnum(Byte, IntEnumClass)` 展开 `IntEnum` 成员为 flags | `*merge` 只展开 `dict`；`IntEnum` 类被接受但不展开（得到空 flags） | 已知限制 | [compatibility.md](compatibility.md) | [test_enum_mapping_semantics.py](../../tests/integration/test_enum_mapping_semantics.py) | 见 [descriptors.md](descriptors.md#mapping) |
| PD-GAP-03 | `CString(encoding)` 无 `consume` 参数；传 `consume=False` 抛 `TypeError` | `CString` 接受 `consume` 参数但忽略（始终消费终止符） | 已知限制 | [compatibility.md](compatibility.md)、[descriptors.md](descriptors.md#strings) | [test_strings_parity.py](../../tests/parity/test_strings_parity.py) | 需要“不消费终止符”时使用 `NullTerminated(..., consume=False)`（两侧均支持） |
| PD-GAP-04 | `Sequence(Seek(0), Byte).build(...)` 可 build | `Sequence` 成员 `Seek` 的 build 当前失败 | 已知限制 | [known-issues.md](known-issues.md#expr-forwarding) | 无专门测试 | 见 [descriptors.md](descriptors.md#streams) |
| PD-GAP-05 | 可用 lambda/`this` 表达式引用任意上下文 | `Union` 多成员与 `FocusedSeq` 表达式侧的局部名语义未扩展；局部名值为 Object 时只能作为 Any 站点终值或用于 `ToBool` | 已知限制 | [known-issues.md](known-issues.md#expr-forwarding) | [test_bl08_sites.py](../../tests/unit/test_bl08_sites.py) | 见 [expressions.md](expressions.md#limits) |
| PD-GAP-06 | `Struct(x=Index).parse(...)` 返回 `x=None`，build 为空 | `Index()` 在迭代之外 parse 报 `IndexFieldError`（不是返回 `None`）；`Array(2, Index())` 两侧一致 | 已知限制 | [descriptors.md](descriptors.md#arrays)、[compatibility.md](compatibility.md) | [test_array_parity.py](../../tests/parity/test_array_parity.py) | 见 [descriptors.md](descriptors.md#arrays) |
| PD-GAP-07 | `GreedyRange(Index).parse(...)` 在参考实现上无界循环（实测挂起，未能证实可终止） | `GreedyRange` 迭代内的 `Index()` 表达式当前不可用 | 待核实 | [limitations.md](../limitations.md) | 无专门测试 | construct 侧行为未可靠实测，不作为已知差异依据 |
| PD-GAP-08 | `CString`/`PaddedString` 接受无后缀编码名 `utf16`/`utf_16`/`u16`/`utf32`/`u32` | 无后缀编码在类定义期报 `CompilationError`，只接受显式 `_le`/`_be` 变体 | 已知限制 | [compatibility.md](compatibility.md)、[descriptors.md](descriptors.md#strings) | [test_strings_parity.py](../../tests/parity/test_strings_parity.py) | 见 [descriptors.md](descriptors.md#strings) |
| PD-GAP-09 | 提供 `StringEncoded(subcon, encoding)` 适配器 | `StringEncoded(...)` 任何调用立即抛 `StringError`（已弃用） | 已知限制 | [compatibility.md](compatibility.md)、[errors.md](errors.md#stringencoded) | [test_strings_parity.py](../../tests/parity/test_strings_parity.py) | 改用具体字符串构造器或 `Adapter` |
| PD-GAP-10 | `BitsSwapped(GreedyBytes).parse(...)` 可解析 | `BitsSwapped(GreedyBytes)` 的 parse 报 `SizeofError`（Transform 要求定长子构造器，消息含 fixed-sized subcon）；`ByteSwapped(GreedyBytes)` 同样报 `SizeofError` | 已知限制 | [compatibility.md](compatibility.md)、[descriptors.md](descriptors.md#bit) | 无专门测试（直接实测） | 见 [descriptors.md](descriptors.md#bit) |
| PD-GAP-11 | `Timestamp(42, 1.0, 1970)` 在构造时抛 `TimestampError` | 非 `None` 非法 `subcon` 推迟到类编译期报 `CompilationError`（未知描述符） | 已知限制 | [compatibility.md](compatibility.md)、[macros.md](macros.md#timestamp) | 无专门测试（直接实测） | 见 [macros.md](macros.md#timestamp) |
| PD-GAP-12 | `Checksum(checksumfield, hashfunc, bytesfunc=<callable>)` 要求 callable | `Checksum(bytesfunc=...)` 只接受字段名字符串；callable 在构造期拒绝 | 待产品裁决 | [compatibility.md](compatibility.md)、[descriptors.md](descriptors.md#checksum) | [test_value_semantics_matrix.py](../../tests/integration/test_value_semantics_matrix.py) | 两种 `bytesfunc` 形态不兼容；是否接受为有意差异待裁决 |

### 已核对无差异（非登记项）

以下各项在参考实现与 neoconstruct 上实测一致，或属于本仓 API 形态而非与 construct 的差异，不作为 parity 分歧登记：

- `Switch` 的 case 键：`int`、`IntEnum` 成员（与 `int` 相等可命中）、普通 `Enum` 成员（不匹配 `int` 键）、`bytes`/`str` 常量键，以及 `bytes` 字段作为 `keyfunc`——两侧结果一致。
- `RawCopy.build`：两侧均返回 `bytes`，且都要求 `dict`/`Container`（含 `data` 或 `value`）作为输入；parse 两侧均返回带 `data`/`value`/偏移的容器。parity 的 RC2/RC3 只是 build-only 测试口径（见 §3）。
- `Array(2, Index())`：两侧 parse 得 `[0, 1]`，build 得空字节。
- `ByteSwapped(GreedyBytes)`：两侧均报错。
- `Bytes`/`BytesInteger` 在本仓是 Python 工厂函数（`type(Bytes(4)) is BytesDescriptor`，`Bytes is BytesDescriptor` 不成立）：construct 没有描述符类体系，这是本仓 API 形态说明，不是 construct 差异。

## 3. parity 测试口径说明

以下条目描述 parity 测试**为何不比对**，属于测试口径/覆盖说明，**不自动等于分歧**；若其中某项确实构成行为差异，必须在上文另有登记。

| 用例 | 跳过的维度 | 原因 | 是否分歧 | 说明 |
|---|---|---|---|---|
| RC2 | parse、round-trip、fidelity | build-only 用例：输入是 dict/Container 而非字节串，parse 不适用，round-trip 不对称 | 否 | 只比对 build 字节输出（两侧均返回 bytes）；见 [test_adapter_parity.py](../../tests/parity/test_adapter_parity.py) |
| RC3 | parse、round-trip、fidelity | build-only 用例：输入是 dict/Container 而非字节串，parse 不适用，round-trip 不对称 | 否 | 只比对 build 字节输出（两侧均返回 bytes）；见 [test_adapter_parity.py](../../tests/parity/test_adapter_parity.py) |
| RB1 | fidelity | build 输入故意与 parse 输出不同（测试 `Rebuild` 语义） | 否 | parse/round-trip 仍比对；见 [test_adapter_parity.py](../../tests/parity/test_adapter_parity.py) |
| AC1 | fidelity | build 输入故意与 parse 输出不同（测试嵌入 Adapter 回调） | 否 | parse/round-trip 仍比对；见 [test_adapter_parity.py](../../tests/parity/test_adapter_parity.py) |
| 容错跳过 | 全部维度 | 参考实现解释器/子进程基础设施不可用时，用例记录 error 并跳过 | 否 | 环境问题，不是行为差异；CI 必须显式配置参考实现，见 [testing.md](../testing.md) |

## 4. 维护规则

- 新增或改动 parity 跳过、或实现与 construct 不同的行为时，必须同时更新本表：有意差异补 DEC/FR/AC 依据；非有意差异登记为已知限制；不确定的标 `待产品裁决`/`待核实`。
- 不得把已知缺陷、未验证行为或测试跳过写成有意差异。
- 本表不改变任何运行时行为；分类变化需经评审并同步 [compatibility.md](compatibility.md)、[known-issues.md](known-issues.md)、[limitations.md](../limitations.md)。
