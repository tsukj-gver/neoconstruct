# neoconstruct API 参考

[项目首页](../../README.md) · [功能](../features.md) · [已知限制](../limitations.md) · [性能](../performance.md) · **API 索引**

本目录是 neoconstruct 的**接口契约**：说明公开 API 的声明方式、可接受的参数形态、返回值、边界与误用时的异常，以及明确不支持的写法。本文不是教程，也不是功能清单；功能范围见[功能](../features.md)，外部行为边界见[已知限制](../limitations.md)，基准数据见[性能](../performance.md)。

本文以当前源码和测试实测行为为依据。`neoconstruct.__all__` 当前共 **195** 个公开名字（顶层 API；`neoconstruct.lib` 兼容子包不计入，见下文）；完整索引见 [reference.md](reference.md)，所有名字均在本目录中至少出现一次。**已确认的当前缺陷与遗漏限制集中记录于 [known-issues.md](known-issues.md)，阅读“支持”条目时应同时核对该文件。**

## 页面地图

| 页面 | 内容 |
|---|---|
| [reference.md](reference.md) | 导出名的签名、类别与详细说明入口 |
| [struct.md](struct.md) | `StructMixin` / `BitStructMixin`、`field()` / `rfield()` / `wfield()` 的声明、dataclass 集成、默认值、嵌套和生命周期 |
| [descriptors.md](descriptors.md) | 构造器的参数形态、返回值、别名、单例，以及各族的支持边界 |
| [expressions.md](expressions.md) | 字段引用可用的运算、上下文可见范围与失败写法 |
| [errors.md](errors.md) | 异常层次、触发场景、`path` / `message` / `str()`，以及 `CancelParsing` / `ExplicitError` |
| [macros.md](macros.md) | `AlignedStruct`、`Timestamp`、`HashAlgo` 与用户 Adapter 扩展点 |
| [compatibility.md](compatibility.md) | 支持/不支持矩阵、对应错误、测试证据和验收基线 |
| [parity-divergences.md](parity-divergences.md) | 与 Python construct 2.10.70 的**已知差异唯一登记**：有意差异（DEC/FR/AC 依据）、已知限制/非有意差异、待裁决/待核实，以及 parity 跳过用例的测试口径说明 |
| [input-types.md](input-types.md) | 输入类型的封闭接受范围：按构造器族的 exact/conv/opaque/Mismatch 矩阵（运行期值与声明期参数）、表外拒绝、`None` 语义 |
| [known-issues.md](known-issues.md) | **⚠️ 已知问题（非承诺）**：当前确认的 VM 等行为偏差；已修复项（表达式站点/包装器 inner、错误边界、Context、声明协议、常量参数、内部类型单源、GC 回收）以 ✅ 标注并附测试证据 |

### 阅读路径

- **首次使用**：先读本文的[最小示例](#minimal-example)，再读 [struct.md](struct.md) 的声明与默认值规则；查询具体构造器时参考 [descriptors.md](descriptors.md)；关心“什么值能传、什么会被拒”时读 [input-types.md](input-types.md)。
- **从 construct 2.x 迁移**：先查阅 [compatibility.md](compatibility.md) 的“不支持/不同”表，再核对 [expressions.md](expressions.md) 与 [errors.md](errors.md)。
- **排查错误**：按异常类查 [errors.md](errors.md)，按 `path` 定位字段/数组下标；不应依赖完整错误文案逐字不变。
- **维护者/评审**：将 [compatibility.md](compatibility.md) 的矩阵作为验收清单；每条契约都对应测试文件或最小实测。

<a id="minimal-example"></a>
## 最小示例

```python
from dataclasses import dataclass

from neoconstruct import Bytes, Int16ub, StructMixin, field, rfield, Tell


@dataclass
class Header(StructMixin):
    magic: int = field(Int16ub)
    version: bytes = field(Bytes(1))
    start: int = rfield(Tell())


built = Header(magic=0xCAFE, version=b"\x01").build()
assert built == b"\xCA\xFE\x01"
parsed = Header.parse(built)
assert parsed.magic == 0xCAFE and parsed.version == b"\x01"
assert parsed.start == 0
```

关键规则：

- 二进制字段必须同时有类型注解和 `neoconstruct.field()` / `rfield()` / `wfield()` 赋值；**普通 `@dataclass` 字段不会参与编解码**。
- `field()` 的返回值是字段引用，可在同一类后面的 `Bytes(n)`、`Array(n, ...)`、`Computed(...)` 等表达式中直接使用。
- 类创建时就编译 schema；`parse()` / `build()` 是 `StructMixin` 的类方法/实例方法。单独的 `Bytes(1)`、`Array(...)` 等描述符对象**没有**公共的 `.parse()` / `.build()`。
- 解析成功不要求消费全部输入；若需断言输入恰好到 EOF，应在末尾声明 `rfield(Terminated)`，否则多余字节被忽略。
- 默认值、`kw_only`、`rfield` 不在 `__init__` 中、值和错误时机，详见 [struct.md](struct.md)。

## 公开 API 的范围

公开名字由 `neoconstruct.__all__` 定义（195 个顶层 API 名）；其他模块、下划线属性、`_construct_compiled`、`_parse_raw()` 等是内部实现，不能当作稳定接口依赖。**`neoconstruct.lib` 不是顶层 API**：它是 `Hex`/`HexDump` 在运行期按名导入的兼容子包（与 Python `construct.lib` 对齐，提供 `hex` 等显示类），不属于 `__all__`、不计入 195 个导出名，也不是用户应直接导入的稳定接口；仓库测试只允许引用这一个已知的兼容子包模块。

当前导出分成以下几类：

1. **声明与结构**：`StructMixin`、`BitStructMixin`、`field`、`rfield`、`wfield`、`Tell`、`Computed`。
2. **构造器工厂与单例**：`Bytes`、`GreedyBytes`、数值/字符串/位域/数组/流/条件/映射等函数或预定义对象；int/bytes/集合型参数在构造时归一化，不支持的类型在构造器抛 `TypeError`（封闭接受范围见 [input-types.md](input-types.md)）。
3. **描述符类型**：名称通常以 `Descriptor` 结尾，与同名工厂配对；多数可直接构造，但推荐使用工厂函数；它们仍不能单独 `.parse()` / `.build()`。
4. **用户 Adapter 扩展点**：`Adapter`、`SymmetricAdapter`、`Validator`、`AdapterDescriptor`。
5. **宏与辅助类型**：`AlignedStruct`、`Timestamp`、`HashAlgo`。
6. **运行时产物**：`CompiledSchema`（只读、不是用户构造入口）。
7. **异常和兼容函数**：`ConstructError` 层次、`StringEncoded`。

<a id="stability"></a>
## 稳定性标签约定

这些标签是文档约定，不是运行时的额外开关；用于区分“已导出”与“所有调用形态均支持”。

| 标签 | 含义 | 本文中的典型对象 |
|---|---|---|
| **公开** | 推荐使用的稳定接口；行为由本目录和对应测试锁定。保持参数/返回契约，破坏性改动需要迁移说明。 | `StructMixin`、`field`、各构造器工厂、`If`/`Switch`/`Union`、异常类 |
| **兼容** | 为迁移保留的名字或入口。可用时仍受本文约束，但新代码应优先使用规范名。 | `Byte` / `Short` / `Int` / `Long`、`Half` / `Single` / `Double`、`BytesInteger` 与 `BytesIntegerDescriptor` 的类别名关系 |
| **高级/实验** | 公开导出，供类型标注、扩展、自建描述符或调试使用；不是首选调用路径，兼容性关注点比主 API 窄。 | `*Descriptor` 类型、`AdapterDescriptor`、`CompiledSchema`；没有单独的“纯实验”构造器 |
| **预留** | 已导出并属于异常层次，但当前没有面向普通用户的正触发路径。 | `SizeofError`、`UnresolvedReferenceError`（以及仅作内部哨兵的 `StopFieldError`） |
| **不支持** | 明确拒绝、忽略或不属于 API 的写法；不能以“当前未报错”推断为契约。 | 单独描述符 `.parse()`、表达式 `/` 与 `**`、`Union(parsefrom=表达式)`、`Pointer(stream=非 None)`、位域 `Padding` 表达式长度、`StringEncoded` 等；完整清单见 [compatibility.md](compatibility.md) |
| **⚠️ 已知问题（非承诺）** | 已确认的当前实现偏差或缺陷；修复前不应依赖，也不代表目标设计。 | 表达式在六类包装器中丢失、VM 32 槽只在运行期报错等；已修复项（声明协议、常量参数、内部类型单源、GC 回收、错误边界、输入值契约、Context 单权威/只读快照/事务回滚/编译期按名解析）在 known-issues 中标注 ✅；见 [known-issues.md](known-issues.md) |

**未验证**：某些实现路径当前没有自动化断言（例如缺 `arrow` 依赖时的 `Timestamp` 分支）；随文单独标注，不作为“支持”承诺。

## 写法和术语

- `field` / `rfield` / `wfield` 统称**字段声明函数**；它们的返回值本文称**字段引用**，用于表达式。
- **描述符**是传给字段声明函数或另一个构造器的蓝图对象，例如 `Bytes(4)`、`Int8ub`、`If(...)`。描述符本身不是可独立执行的解析器。
- **README 的示例**和本文示例使用 `@dataclass class X(StructMixin)` 形式；`@dataclass` 必须在 `StructMixin` 之后应用，不能省略。
- **错误文案**用于定位；契约保证的是异常类和 `path` 的基本形态，不是完整的英文/中文措辞。`str(e)` 的格式见 [errors.md](errors.md)。
- 字段值中的 `None` 与“未提供值”在字段初始化层面可能同义；表达式叶子不接受 `None` / `False`。具体见 [struct.md](struct.md#value-resolution) 的解析/构建表，不应按 dataclass 的常规直觉推断。
- 字段注解不参与运行期校验或转换；写法建议见 [struct.md](struct.md#annotations)。

## 文档与测试的关系

- 代码是最终事实；测试将契约固化为可执行验收。契约页以链接形式指向测试文件，例如 [compatibility.md](compatibility.md)。
- [限制说明](../limitations.md) 记录当前明确不保证的边界；本页给出对应的完整契约。两者若出现不一致，**以当前代码和测试的实测结果为准**，并应同步修正文档。
- 修改构造器、字段默认规则或异常映射时，至少同时更新本目录对应页和 [compatibility.md](compatibility.md) 的证据行。

## 验证入口

在仓库根使用项目虚拟环境的 Python（不写 `.pyc`）：

```powershell
.venv\Scripts\python.exe -B -c "import neoconstruct as n; print(len(n.__all__))"
.venv\Scripts\python.exe -B -m pytest -q tests/unit/test_compile_errors.py tests/unit/test_compile_rejections.py tests/unit/test_expression_arithmetic.py tests/unit/test_expression_context_limits.py tests/errors tests/integration/test_value_semantics_matrix.py tests/integration/test_union_semantics.py tests/integration/test_stream_pointer.py tests/integration/test_conditional_roundtrip_semantics.py
```

完整验收矩阵和每项的测试证据见 [compatibility.md](compatibility.md)。
