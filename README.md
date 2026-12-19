# neoconstruct

> 高性能二进制解析/构建库 —— 用 `@dataclass` 声明二进制结构，Rust 内核平均提速 10x 以上。

neoconstruct 是一个 Python 库，用来定义和解析二进制数据：二进制协议、文件格式、网络报文。你用普通的 `@dataclass` 语法声明结构，字段直接对应协议中的字节；`parse()` 把字节变对象，`build()` 把对象变字节，两者互为逆运算。

相比纯 Python 实现，neoconstruct 的 Rust 内核让解析和构建保持稳定的高性能：

- 在 555 个基准测量点平均比 Python construct 2.10.70 快 **11.98x**（parse 10.16x / build 13.99x）
- **96.6%** 的测量点达到 ≥4x 目标，从几字段的小结构到上万元素的数组均显著更快

详见[性能](docs/performance.md)。

## 适用场景

- 定义网络协议报文、文件格式、嵌入式/工控帧结构（如 Modbus、CAN）
- 需要高吞吐解析/序列化的数据处理管线
- 已在使用 construct，希望大幅提速且语法风格相近

## 安装

支持 CPython 3.10–3.13：

```bash
pip install neoconstruct
```

`Timestamp` 宏需要可选依赖，需要时安装：`pip install 'neoconstruct[timestamp]'`。

## 快速开始

```python
from dataclasses import dataclass
from neoconstruct import StructMixin, field, Int16ub, Int8ub, Bytes

@dataclass
class Header(StructMixin):
    magic:   int   = field(Int16ub)       # 2 字节大端无符号整数
    version: int   = field(Int8ub)        # 1 字节
    payload: bytes = field(Bytes(4))      # 固定 4 字节（长度引用另一字段也行）

# build：对象 -> 字节
h = Header(magic=0xCAFE, version=1, payload=b"ABCD")
assert h.build() == b"\xCA\xFE\x01ABCD"

# parse：字节 -> 对象（互为逆运算）
assert Header.parse(b"\xCA\xFE\x01ABCD") == h
```

## 核心特性

- **声明式 API**：`@dataclass class X(StructMixin)` + `field(subcon)`，结构即文档
- **parse/build 对称**：同一份定义既能解析也能构建
- **字段相互引用**：长度、偏移等可直接引用同 Struct 中已声明的字段，也支持表达式
- **丰富的构造器**：整数/浮点、位域、字符串、条件分支、枚举、校验和、指针、数组/循环等 100+ 构造器
- **高性能**：见上方性能摘要（详细数据在 [docs/performance.md](docs/performance.md)）

## 文档

- 文档地图：[docs/README.md](docs/README.md)
- API 参考：[docs/api/README.md](docs/api/README.md)（接口、支持/不支持、错误行为）
- 架构与设计：[docs/architecture.md](docs/architecture.md)、[docs/design/](docs/design/)
- 测试与验收：[docs/testing.md](docs/testing.md)、[docs/acceptance-criteria.md](docs/acceptance-criteria.md)
- 使用技能：[`skills/neoconstruct-usage/SKILL.md`](skills/neoconstruct-usage/SKILL.md)（Cookbook、示例与易错点）
- 性能：[docs/performance.md](docs/performance.md) · 功能覆盖：[docs/features.md](docs/features.md) · 已知限制：[docs/limitations.md](docs/limitations.md)
- 基准套件：[`bench/`](bench/README.md)
- 贡献指南：[`CONTRIBUTING.md`](CONTRIBUTING.md)（含开发流程与 Conventional Commits 提交规范）
- 测试：[`tests/`](tests/)

## License

MIT（见 [LICENSE](LICENSE)）。

## 致谢

- [construct](https://github.com/construct/construct)（Python 原版，参考实现与性能基线）
- [mashumaro](https://github.com/Fatal1ty/mashumaro)（`@dataclass` 声明式 API 参考）
- [pydantic-core](https://github.com/pydantic/pydantic-core)（Rust 内核架构参考）
