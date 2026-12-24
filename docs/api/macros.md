# 宏、哈希算法与 Adapter 扩展点

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · [API 索引](README.md)

本页覆盖无法归入普通构造器表的公开接口：`AlignedStruct`、`Timestamp`、`HashAlgo`，以及用户继承的 `Adapter` / `SymmetricAdapter` / `Validator` 和类型标识 `AdapterDescriptor`。对齐、位域和字符串构造器的基本语义见 [descriptors.md](descriptors.md)。**Adapter 只在嵌入 `StructMixin` 字段时生效，独立 `parse`/`build` 一律 `TypeError`；嵌入时的 Context 与异常边界见 [known-issues.md](known-issues.md#context)。**

<a id="alignedstruct"></a>
## 1. `AlignedStruct`：按字段独立对齐的动态类宏

```python
AlignedStruct(modulus, **subconskw) -> type[StructMixin]
```

示例：

```python
from neoconstruct import AlignedStruct, Int8ub, Int16ub

AP4 = AlignedStruct(4, a=Int8ub, b=Int16ub)

assert AP4(a=1, b=2).build() == b"\x01\x00\x00\x00" + b"\x00\x02\x00\x00"
```

契约：

- 返回**动态生成的 dataclass 类**（名称固定为 `"AlignedStruct"`），不是实例；返回的类已继承 `StructMixin`，可直接 `parse` / `build`。
- 每个关键字字段 `name=subcon` 都展开为 `field(Aligned(modulus, subcon))`，因此**每个字段各自补齐**到 `modulus` 的整数倍，而不是整个结构统一补齐一次。
- 不支持位置字段、字段默认值或自定义类名。生成字段的注解是 `typing.Any`，由运行时描述符决定类型。
- `modulus` 应当是 >= 2 的整数常量；字段在 `Aligned` 包装后按通常的 dataclass 规则实例化（原子字段 `Int8ub`/`Int16ub` 是必需 positional；带值提供/表达式程序的字段按 [struct.md](struct.md#value-resolution) 推导）。
- 返回的类在创建时就会编译；非法 `modulus` / `pattern` 等按 `Aligned` 的编译期规则抛错（常量 `modulus < 2` 为 `CompilationError`）。

测试：[test_alignment_semantics.py](../../tests/integration/test_alignment_semantics.py)。

<a id="timestamp"></a>
## 2. `Timestamp`：Arrow 时间戳宏

```python
Timestamp(subcon, unit, epoch) -> Adapter 实例
```

`Timestamp` 是 Python 函数宏，返回一个用户面 `Adapter` 实例。它将整数子构造器的值转换为 `arrow.Arrow`，反向再转回整数；因此字段类型通常标注为 `Any`，且实例通常需要显式提供时间值。

正常（epoch/unit）模式：

- `unit`：每个 tick 的秒数。`1.0` 是秒，`0.001` 是毫秒；也接受 int。约等于 `epoch.shift(seconds=ticks * unit)`。
- `epoch`：整数年份（表示该年 1 月 1 日，UTC）或 `arrow.Arrow` 实例；也接受字符串 `"msdos"`（见下）。`Timestamp(Int64ub, 1.0, 1970)` 的示例解析见测试。
- parse：子构造器得到数字 → `Arrow` 对象；build：`int((obj - epoch).total_seconds() / unit)` 截断为整数后交给 `subcon.build`。
- parse 的字段值本身是 `Arrow`；build 的错误类型（非 Arrow、不可相减等）由 Python 层抛出，不是统一的 `TimestampError`。

限制与错误：

- `subcon is None`、`unit` 非 int/float 且不是 `"msdos"`、非 `"msdos"` 的字符串 unit、`epoch` 非 int/`Arrow` 且不是 `"msdos"`、非 `"msdos"` 的 epoch 字符串 → 构造时 `TimestampError`。
- 非 `None` 但无效的 `subcon` 对象不会在宏层被完整校验：传 `Timestamp(42, 1.0, 1970)` 后再作为字段使用时，类编译会报 `CompilationError`（未知描述符），不是 `TimestampError`。
- **`arrow` 是可选依赖**：`import neoconstruct` 与定义结构类不需要 arrow；调用 `Timestamp(...)` 时才在函数体内导入。当前环境已安装 `arrow` 1.4.0，“缺 arrow 时调用”的具体异常类型未实测（按源码推断为 `ModuleNotFoundError`/`ImportError`，且不影响 `AlignedStruct` 的导入）。
- **msdos 模式**（`unit == "msdos"` 或 `epoch == "msdos"`）：按 32 位打包日期字段（年 7 bit、月 4、日 5、时 5、分 6、秒 5，2 秒粒度）解析，可得到 `Arrow`；但当前构建路径因容器形态问题失败（实测字段 `<name>.year` 报 `FieldValueMissingError`，例如 `root.ts.year`）。**当前仅 msdos parse 可依赖，msdos build 不可依赖；该模式未纳入自动化测试，修复前应避免使用。**
- 返回的对象是 `Adapter` 子类实例；像其他 `Adapter` 一样，嵌入 Struct 的 `field(Timestamp(...))` 是受支持且唯一的路径；`Timestamp(...)` 是 `Adapter` 实例，独立 `.parse()`/`.build()` 一律 `TypeError`。

测试：[test_transform_semantics.py](../../tests/integration/test_transform_semantics.py)、[test_string_timestamp_rotation_errors.py](../../tests/errors/test_string_timestamp_rotation_errors.py)。msdos 边界为直接实测，没有测试文件覆盖。

<a id="hashalgo"></a>
## 3. `HashAlgo`：Checksum 的内置哈希枚举

```python
class HashAlgo(enum.Enum):
    MD5 = ...
    SHA1 = ...
    SHA256 = ...
    SHA512 = ...
    CRC32 = ...
    ADLER32 = ...
```

- 只能用于 `Checksum` 的 `hashfunc` 参数；它是普通 `enum.Enum`，不是 `str` 子类；内部成员值由 `auto()` 生成，不应依赖 `.value` 的具体整数。
- 对应结果：

  | 成员 | 摘要 |
  |---|---|
  | `MD5` | 16 字节，等价 `hashlib.md5(data).digest()` |
  | `SHA1` | 20 字节，等价 `hashlib.sha1(data).digest()` |
  | `SHA256` | 32 字节，等价 `hashlib.sha256(data).digest()` |
  | `SHA512` | 64 字节，等价 `hashlib.sha512(data).digest()` |
  | `CRC32` | 4 字节 **big-endian**，等价 `zlib.crc32(data).to_bytes(4, "big")` |
  | `ADLER32` | 4 字节 **big-endian**，等价 `zlib.adler32(data).to_bytes(4, "big")` |

- 配合 `Checksum(checksumfield, HashAlgo.SHA256, start=..., end=...)` 使用；`Checksum` 支持 `HashAlgo` 或 Python callable，`bytesfunc` 与 `start/end` 互斥。完整契约见 [descriptors.md](descriptors.md#checksum)。

<a id="adapter"></a>
## 4. 用户面 Adapter 基类

```python
Adapter(subcon)
SymmetricAdapter(subcon)
Validator(subcon)
```

继承并实现 Python 回调：

```python
from dataclasses import dataclass
from neoconstruct import Adapter, Int8ub, StructMixin, field

class HexAdapter(Adapter):
    def _decode(self, obj, context, path):
        return hex(obj)
    def _encode(self, obj, context, path):
        return int(obj, 16)

@dataclass
class Packet(StructMixin):
    value: str = field(HexAdapter(Int8ub))

assert Packet.parse(b"\x10").value == "0x10"
assert Packet(value="0x10").build() == b"\x10"
```

### 回调协议

| 类 | 需实现的回调 | 行为 |
|---|---|---|
| `Adapter` | `_decode(self, obj, context, path)` 和 `_encode(self, obj, context, path)` | parse 先让 `subcon` 解析，再 `_decode`；build 先 `_encode`，再把结果交给 `subcon.build`。默认实现抛 `NotImplementedError` |
| `SymmetricAdapter` | 只实现 `_decode` | `_encode` 直接调用同一个 `_decode`；仅适用于变换对正反向都成立的场景 |
| `Validator` | 实现 `_validate(self, obj, context, path) -> bool` | 继承 `SymmetricAdapter`；`_decode` 调用 `_validate`，返回假时抛 `ValidationError`，返回 `obj`；build 也走同一个校验。未实现时 `NotImplementedError`。**嵌入 Struct 字段时**，回调边界会把 `ValidationError` 包装成 `GenericConstructError`（实测；消息内仍保留原始 ValidationError/原因）；直接调用 `_decode` 才直接得到 `ValidationError` |

- `context` 是只读 `MappingProxyType` 快照（`neoconstruct.ContextView`）：所有路径形态一致且不为 `None`。在回调中写入 `context["x"]` 抛 `TypeError`（经回调边界分类为 User）；表达式读 owned 槽位，不受回调影响。详见 [known-issues.md](known-issues.md#context)。
- `path` 是错误追踪路径字符串（嵌入字段的路径，如 `root.x`）。
- `Adapter.__init__` 只要求 `subcon` 非 `None`（否则 `TypeError`）；不保证它是合法描述符，实际错误延迟到类编译或运行期。
- 普通 `Adapter` 子类可直接作为 `field(MyAdapter(Int8ub))` 的 `subcon`；**无需**修改 `__name__` 或继承 `AdapterDescriptor`。编译器按 `ConstructorId` 分派：`Adapter` 根类声明 `__constructor_id__ = "adapter.callback"`，所有子类经 MRO 继承该 ID，因此普通 `Adapter` 子类无需依赖类型名；仅实现 `_decode/_encode` 但不是 `Adapter` 子类、也未声明 ID 的对象不再被接受（`CompilationError`：未知描述符）。
- 在 Struct 内回调抛普通异常或签名错误 → `GenericConstructError`（带字段 `path`、`__cause__` 为原异常、`call_site` 为 `adapter_decode`/`adapter_encode`）。`ExplicitError` / `CancelParsing`（含用户子类）保留控制流语义：`ExplicitError` 在 Select/Peek/GreedyRange 透传，`CancelParsing` 在 parse 顶层变成 `None`；`KeyboardInterrupt`/`SystemExit` 原样传播。见 [errors.md](errors.md#special-control-flow)。

### 独立调用不受支持

`Adapter`/`SymmetricAdapter`/`Validator`/`AdapterDescriptor` 及用户子类**不支持独立 `parse`/`build`**：直接调用无条件抛 `TypeError`（消息含类型名与嵌入 `StructMixin` 的示例）；唯一受支持用法是嵌入 `StructMixin` 字段：`x: int = field(MyAdapter(Int8ub))`（DEC-12）。`Adapter` 不再有可用的独立入口，也没有“仅当 `subcon` 自身有 `.parse`/`.build` 时可独立调用”的例外：

```python
class Wrapper(Adapter):
    def _decode(self, obj, context, path): return obj
    def _encode(self, obj, context, path): return obj

Wrapper(Int8ub).parse(b"\x01")   # TypeError：descriptors cannot parse/build on their own
Wrapper(Int8ub).build(1)         # TypeError：同上；请嵌入 StructMixin 字段

@dataclass
class P(StructMixin):
    a: int = field(Wrapper(Int8ub))   # 支持：P.parse(b"\x01").a == 1
```

嵌入字段的回调语义（只读 `context`、异常分类、`Validator` 失败包装）见 [known-issues.md](known-issues.md#context) 与 [errors.md](errors.md#special-control-flow)。

<a id="adapterdescriptor"></a>
## 5. `AdapterDescriptor`

`AdapterDescriptor(subcon)` 是导出的类型标识类，继承自 `Adapter`。当前字段编译能识别普通 `Adapter` 子类，因此**通常无需直接使用**。它本身未实现 `_decode` / `_encode`：置于字段后 parse/build 会在回调中报 `NotImplementedError`，并被包成 `GenericConstructError`；独立调用其 `.parse()`/`.build()` 与其它 Adapter 一样抛 `TypeError`。应将其视为兼容/类型标注层面的名称，而不是可直接完成转换的 Adapter。

`SymmetricAdapter`、`Validator`、`AdapterDescriptor` 没有在当前的 `__all__` 之外另有隐藏入口；导入均从 `neoconstruct` 顶层进行。

<a id="acceptance"></a>
## 6. 验收与测试证据

| 契约 | 测试 |
|---|---|
| `AlignedStruct` 逐字段补齐与实例化 | [test_alignment_semantics.py](../../tests/integration/test_alignment_semantics.py) |
| `Timestamp` 秒/毫秒/epoch、参数校验、缺值 | [test_transform_semantics.py](../../tests/integration/test_transform_semantics.py)、[test_string_timestamp_rotation_errors.py](../../tests/errors/test_string_timestamp_rotation_errors.py) |
| Adapter 嵌入字段、回调异常、Explicit/Cancel | [test_repeat_generic_adapter_errors.py](../../tests/errors/test_repeat_generic_adapter_errors.py)、[test_adapter_parity.py](../../tests/parity/test_adapter_parity.py) |
| Adapter 表达式快照/上下文 | [test_adapter_expr_owned_snapshot.py](../../tests/unit/test_adapter_expr_owned_snapshot.py) |

`SymmetricAdapter`、`Validator`、`AdapterDescriptor` 的独立调用拒绝矩阵与嵌入 `Validator` 对照由 [test_adapter_standalone_rejected.py](../../tests/integration/test_adapter_standalone_rejected.py) 覆盖。
