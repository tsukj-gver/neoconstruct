# neoconstruct

> 高性能二进制解析/构建库 —— **Rust 内核 + Python `@dataclass` API**。
>
> 性能目标：**≥4x vs Python [construct](https://github.com/construct/construct) 2.10.70**（10x 为理想）。实测 555 个测量点平均 **11.98x**（parse 10.16x / build 13.99x），96.6% 达到 ≥4x 目标。

neoconstruct 用 Rust 重写了 Python `construct` 库的内核：通过 [pyo3](https://pyo3.rs) 直接操作 CPython C API。每次公共 `parse`/`build` 只进入 Rust 扩展一次；纯内置数据类型路径在 Rust 内直接完成，不把 dict/AST 作为跨层结果返回。用户回调（Adapter、`__post_init__`、Timestamp 等）与部分表达式求值仍会调用 Python/CPython API。用户面是声明式的 `@dataclass` 语法（mashumaro 风格），适合表达二进制协议、文件格式、网络报文。

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int16ub, Int8ub, Bytes

@dataclass
class Header(StructMixin):
    magic:   int   = field(Int16ub)       # 2 字节大端无符号整数
    version: int   = field(Int8ub)        # 1 字节
    payload: bytes = field(Bytes(4))      # 固定 4 字节

# build：对象 -> 字节
h = Header(magic=0xCAFE, version=1, payload=b"ABCD")
assert h.build() == b"\xCA\xFE\x01ABCD"

# parse：字节 -> 对象（互为逆运算）
assert Header.parse(b"\xCA\xFE\x01ABCD") == h
```

## 核心特性

- **声明式 API**：`@dataclass class X(StructMixin)` + `field(subcon)`，编译在 `__init_subclass__` 自动触发
- **parse/build 对称**：parse 把字节变对象，build 把对象变字节
- **字段名直接引用**：`Bytes(n)` 中 `n` 直接指向同 Struct 中已声明的字段；表达式编译为 Rust VM 指令，运行时在 Rust 内求值（字段值读取仍经 CPython C API）
- **三种字段模式**：`field`（读写）/ `rfield`（只读，自动算）/ `wfield`（只写，padding/reserved）
- **全场景高性能**：从 3 字段小 Struct 到 10000 元素 Array，均显著快于纯 Python 实现

## 安装

从 PyPI 安装：

```bash
pip install neoconstruct
```

从源码构建需要 Rust 工具链（stable）与 [maturin](https://github.com/PyO3/maturin)（≥1.9.4），环境要求 CPython 3.10–3.13（无 abi3，每个 Python 版本独立 wheel）：

```bash
maturin build --release
pip install dist/*.whl
```

编译产物安装为 `neoconstruct._neoconstruct_core`，用户统一 `import neoconstruct`。

`Timestamp` 宏需要可选依赖 [arrow](https://arrow.readthedocs.io/)，核心功能不依赖它。需要使用时安装：

```bash
pip install 'neoconstruct[timestamp]'
```

## 性能

基准套件位于 [`bench/`](bench/README.md)。运行结果写入 `bench/results/`（本地生成，不纳入版本库）。

以下是此前一轮基准快照的统计（555 个测量点，逐点原始数据不随仓库分发；每点为相对基线 `construct==2.10.70` 的受控 A/B 实测）：

| 指标 | 数值 |
|------|------|
| 总体平均加速比 | **11.98x** |
| parse 平均 | 10.16x |
| build 平均 | 13.99x |
| 达到 ≥4x 目标 | 536 / 555 = **96.6%** |
| 达到 ≥10x 理想 | 354 / 555 = 63.8% |

按构造器平均（节选）：

| 构造器 | 平均 | 测量点数 |
|--------|------|---------|
| GreedyRange / PrefixedArray / Index / Array | 17.5-20.1x | 76 |
| VarInt / Sequence / Union / Int24ub | 14.8-15.2x | 22 |
| Check / FocusedSeq / Subconstruct / ProcessXor | 13.6-14.1x | 18 |
| Enum / PaddedString / NamedTuple / Mapping / Peek | 12.0-12.2x | 44 |
| Switch / Float32/64 / CString / Pointer / Prefixed | 10.2-10.6x | 70 |
| Float16 / FormatField / Bytes / GreedyString | 9.4-10.0x | 53 |
| FlagsEnum / RepeatUntil / Checksum / RawCopy | 6.5-7.6x | 57 |

> **未达 4x 的 19 个测量点**均为已知边界场景：PyCallable 模式 `RepeatUntil`（每元素回调跨 FFI）、`BytesInteger(16)` 慢路径、`RawCopy` 多字段、`Checksum` 显示对象固有税，以及深嵌套场景。

## 功能覆盖

已实现 **100 多个构造器**，覆盖：

- **Primitives**：`Int8ub`~`Int64sl` / `Float16b`~`Float64l` / `Byte`/`Short`/`Int`/`Long` 别名 / `Bytes` / `GreedyBytes` / `BytesInteger` / `VarInt` / `ZigZag`
- **Strings**：`CString` / `GreedyString` / `PaddedString` / `PascalString` / `NullTerminated` / `NullStripped`
- **Bit / Bitfield**：`Bit` / `Nibble` / `Octet` / `BitsInteger` / `Bitwise` / `Bytewise` / `BitsSwapped` / `ByteSwapped`
- **Adapter**：`Const` / `Default` / `Check` / `Rebuild` / `Computed` / `Peek` / `RawCopy` / `Hex` / `HexDump` / `Enum` / `FlagsEnum` / `Mapping` / `OneOf` / `NoneOf` / `Union` / `Checksum` / `Tell` / `Terminated` / `Probe` / `Pass`
- **Conditional**：`If` / `IfThenElse` / `Switch` / `Select` / `FocusedSeq` / `StopIf`
- **Streams**：`Seek` / `Pointer` / `Prefixed`
- **Array**：`Array` / `GreedyRange` / `PrefixedArray` / `RepeatUntil` / `Index` / `Element`

## 已知限制

- **跨层引用**：嵌套 `StructMixin` 子类的类体在 Python 类体作用域求值，无法引用外层字段名（报 `NameError`）。变通：把所需字段提升到同一层，或在外层用 `Computed(...)` 预计算，或 parse 后在 Python 层做属性运算。注意：`field(..., context=...)` 参数当前未实现（保留位），请勿依赖。
- `Switch` / `If` / `IfThenElse` / `Computed` / `Bytes(len)` / `Array(count)` 等表达式消费者**可嵌套于包装器内**（`Prefixed` / `PrefixedArray` / `Bitwise` / `Hex` / `Select` 等），表达式引用同 Struct 前序字段。例外：`Union` 内的表达式引用外层字段暂不可用（Union 解析使用隔离 context，属已知边界）。
- `Select` 的 `default=Pass` 分支命中时提前返回 `None`（按设计如此，非缺陷）。
- 值提供型构造器（`Const` / `Default` / `Rebuild` / `Computed` / `Padding`）作为 `field()`/`wfield()` 时自动获得隐式 `default=None` + `kw_only=True`（实例化不再强制实参；build 由节点层补值）。mypy/pyright strict 下与 `int` 注解会有告警，可显式传 `default=` 或注解写 `int | None`。

## 文档

- 基准套件：[`bench/README.md`](bench/README.md)
- 测试：[`tests/`](tests/)（含 4 个真实协议实现：Modbus RTU / CAN / IEC104 / IPv4，位于 [`tests/system/`](tests/system/)）
- 贡献指南：[`CONTRIBUTING.md`](CONTRIBUTING.md)（含开发流程与 Conventional Commits 提交规范）

## 目录结构

```
.github/          # GitHub Actions：CI 与发布
Cargo.toml        # Rust crate 清单（仓库根即项目根）
pyproject.toml    # maturin / Python 包元数据
src/              # Rust 业务代码（nodes / descriptors / ...）
python/           # Python 用户面包（import neoconstruct 入口）
tests/            # Python 单元 / 集成 / parity / 系统测试 + Rust 测试
bench/            # 性能基准套件（结果本地生成）
```

> parity 测试对比的参考实现是 `PC_PYTHON` 指向的 venv 中 pip 安装的 `construct==2.10.70`。

## 质量门禁

Rust 侧：

```bash
cargo fmt --all -- --check
cargo clippy --release -- -D warnings
cargo test
```

Python 侧：

```bash
python -m pytest tests/ -q
```

CI 配置见 [`.github/workflows/ci.yml`](.github/workflows/ci.yml)。

### 测试环境变量

parity / system 测试需要两个 Python 解释器，通过环境变量指定：

| 变量 | 指向 | 用途 |
|------|------|------|
| `PC_PYTHON` | 安装了 `construct==2.10.70` 的 venv 的 python.exe | parity 测试的参考实现（推荐 `.venv-pc`） |
| `CRS_PYTHON` | 安装了 neoconstruct 扩展的 venv 的 python.exe | system 测试的 neoconstruct 实现（推荐 `.venv`） |

未设置时回退 `sys.executable`（仅当该解释器已装对应包时可用）。换机运行测试前必须设置，否则 system parity 会因找不到参考实现而失败。`CRS_PYTHON` 为历史沿用名，指向 neoconstruct 测试环境；`PC_PYTHON` 指向参考实现 construct 环境。

## 项目状态

- 已实现 100 多个构造器，4 个真实协议系统测试通过
- 基线版本：Python `construct==2.10.70`
- 许可：MIT（见 [LICENSE](LICENSE)）

## 致谢

- [construct](https://github.com/construct/construct)（Python 原版，参考实现与性能基线）
- [pydantic-core](https://github.com/pydantic/pydantic-core)（pyo3 直接操作 Python 对象的架构参考）
- [mashumaro](https://github.com/Fatal1ty/mashumaro)（`@dataclass` 声明式 API 参考）
