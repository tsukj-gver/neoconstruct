# neoconstruct

> 高性能二进制解析/构建库 —— **Rust 内核 + Python `@dataclass` API**。

neoconstruct 用 Rust 重写了 Python `construct` 库的内核：通过 [pyo3](https://pyo3.rs) 直接操作 CPython C API。每次公共 `parse`/`build` 只进入 Rust 扩展一次；纯内置数据类型路径在 Rust 内直接完成，不把 dict/AST 作为跨层结果返回，用户回调与部分表达式求值仍会调用 Python/CPython API。用户面是声明式的 `@dataclass` 语法（mashumaro 风格），适合表达二进制协议、文件格式、网络报文。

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
    payload: bytes = field(Bytes(4))      # 固定 4 字节

# build：对象 -> 字节
h = Header(magic=0xCAFE, version=1, payload=b"ABCD")
assert h.build() == b"\xCA\xFE\x01ABCD"

# parse：字节 -> 对象（互为逆运算）
assert Header.parse(b"\xCA\xFE\x01ABCD") == h
```

## 核心特性

- **声明式 API**：`@dataclass class X(StructMixin)` + `field(subcon)`
- **parse/build 对称**：parse 把字节变对象，build 把对象变字节
- **字段名直接引用**：`Bytes(n)` 中 `n` 直接指向同 Struct 中已声明的字段
- **三种字段模式**：`field`（读写）/ `rfield`（只读，自动算）/ `wfield`（只写，padding/reserved）
- **全场景高性能**：平均比纯 Python 实现快一个数量级（详见[性能](docs/performance.md)）

## 文档

- 性能（基准数据与说明）：[docs/performance.md](docs/performance.md)
- 已知限制：[docs/limitations.md](docs/limitations.md)
- 功能覆盖清单：[docs/features.md](docs/features.md)
- 基准套件：[`bench/`](bench/README.md)
- 贡献指南：[`CONTRIBUTING.md`](CONTRIBUTING.md)（含开发流程与 Conventional Commits 提交规范）
- 测试：[`tests/`](tests/)

## License

MIT（见 [LICENSE](LICENSE)）。

## 致谢

- [construct](https://github.com/construct/construct)（Python 原版，参考实现与性能基线）
- [pydantic-core](https://github.com/pydantic/pydantic-core)（pyo3 直接操作 Python 对象的架构参考）
- [mashumaro](https://github.com/Fatal1ty/mashumaro)（`@dataclass` 声明式 API 参考）
