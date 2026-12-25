# neoconstruct 架构与设计实现证据（非规范）

> **这不是架构说明书，也不是规范性设计。** 本文只记录当前实现（as-built）相对于 [架构说明书](architecture.md) 与四篇特性设计说明书的**符合性/差距证据**、测量与迁移线索；它不是规范来源，也不得被反向用来改写或推翻目标架构。实现的正确性应以目标文档和验收/测试为准：**实现与测试遵循架构/设计，而不是架构反向依赖或翻译实现。** 架构/设计变更先走 DEC/评审修改目标文档，再更新本证据。
>
> 状态说明：本文是某一时点的审视/测量快照，**实现仍待评估/验证**；证据里的“已落地/已修复/需修”不构成发布承诺或合规认证，也不表示自动门禁已建立。第三方正式认证、标准全文逐条审计、实现全面验证均不在本文证明范围内。42010 文档自查见 [architecture.md 附录 B](architecture.md#附录-b非规范42010-架构描述符合性自查非第三方认证)；相关规范原则见 [CONTRIBUTING](../CONTRIBUTING.md) 与各目标文档。

本文的来源：原 `architecture.md` 附录 A（A.1–A.6，含 AR-01–AR-22、测量、as-built 依赖/违规边/R6 清单/失败探针）以及原三篇设计文档附录 A 的现状差距/证据/测量（设计正文保留设计级风险与开放问题）。**证据失效或目标变化时，先更新目标文档及 DEC，再刷新本文。**


## 文档地图

| 证据部分 | 原来源 | 对应目标规范 |
|----------|--------|--------------|
| A. 架构层证据 | 原 architecture.md 附录 A | [architecture.md](architecture.md) 目标架构及四篇设计 |
| B. 表达式子系统证据 | 原 expressions.md 附录 A | [design/expressions.md](design/expressions.md) |
| C. 所有权、GC 与 FFI 边界证据 | 原 ownership-and-ffi.md 附录 A | [design/ownership-and-ffi.md](design/ownership-and-ffi.md) |
| D. 描述符与可扩展性证据 | 原 descriptors-and-extensibility.md 附录 A | [design/descriptors-and-extensibility.md](design/descriptors-and-extensibility.md) |

> 标签约定：`AR-xx`、`G-ARCH-xx`、`R6`/`R1` 及探针编号等是证据/审视标签，不是目标架构规范编号；规范编号见 architecture.md 的 ID 命名空间。

<a id="arch-evidence"></a>
## A. 架构层证据（原 architecture.md 附录 A）


> 本附录不属于规范性要求；记录当前实现、与正文的差距、迁移阶段和验证/测量。实现变化时同步本附录。

<a id="arch-a1"></a>
### A.1 已落地基线

- **owned 表达式槽位**：`Context` 的表达式槽位为 `Option<Py<PyAny>>`（前 16 个内联，超出放溢出 `Vec`，不再截断）；`set_expr_value_raw`/`expr_value_ptr` 等借用指针 setter 已删除。`RepeatUntil` 的 Index/Element 使用 owned 写入；`inject_fields`/`take_fields`/`init_expr_values` 清空旧槽。生产包装器（`Sequence`/`Union`/`FocusedSeq`）通过 `new_child` 共享宿主 frame 并叠加局部命名（locals），不复制父槽位；旧的整份复制路径 `new_child_inherit_expr`/`inherit_expr` 仅保留为兼容 API 与单元测试，无生产调用点（历史基线）。
- `Node::has_expressions` 已去掉通配并覆盖 `Bytes(Expr)`/`Computed` 等变体（但仍为手写汇总，见 A.2）。
- `__post_init__`/Adapter 回调错误已按 DEC-06/09 统一分类（isinstance 子类、BaseException 直通、cause/`call_site`，见 A.5 AR-05 当前状态）。
- `Union::build` 已去掉重复查找的 `expect`；`_descriptors` 与 `_conditional` 的循环导入已通过移动 `Renamed` 解除。
- 详见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)的验证基线。

<a id="arch-a2"></a>
### A.2 与规范正文的差距

| 编号 | 当前实现 | 与正文的差距/目标 |
|------|----------|-------------------|
| G-ARCH-01 | owned 槽位已落地；`Sequence`/`Union`/`FocusedSeq` 已改为共享宿主 frame + locals（不再复制父槽位，旧 `inherit_expr` 路径仅为兼容 API/测试）；仍存在：`RepeatUntil` 把 Index/Element 写进字段槽位而非显式循环虚拟槽位；无显式 `ExprEnv` 父链类型与 `EvalView`（`src/context.rs`、`src/nodes/repeat_until.rs`） | 目标为显式 `ExprEnv` 父链 + 循环虚拟槽位；`EvalView` 可选；不得回退 owned 基线（见[表达式实现证据](#expr-evidence)） |
| G-ARCH-02 | **历史基线（已修复，见 A.5 AR-01 当前状态）**：原实现 `CompiledSchema`/`StructNode` 强持 `cls`、`StructRefNode` 强缓存对端 schema、Adapter 节点持 bound method，PyO3 类型未实现 `__traverse__`，`gc.is_tracked(schema)==False`，动态类/宏生成类/含 Adapter 的类泄漏。**当前**：`CompiledSchema { plan: Arc<ExecutionPlan>, cls: WeakClass }`，计划不持类、无 Clone/内部可变性，计划实现 GC 遍历协议（`gc.is_tracked(schema)==True`），动态/嵌套/自互引用/Adapter 类与任意对象回指环均可回收（`tests/unit/test_gc_class_reclamation.py`）；未实现 `__clear__`（保护共享计划）；`ExecutionPlan`/`SchemaResolver` 已落地，`StructRefNode` 不再使用 `OnceLock` | DEC-05：计划不持类、句柄弱引用/入口令牌、`SchemaResolver` 弱缓存，必要时 GC 协议；GC weakref 门禁（DEC-17） |
| G-ARCH-03 | 元数据镜像（主要已修复）：`Node::has_expressions`/`has_context_consumer`/`needs_frame` 树扫描、`ValueKind::classify`、`try_eval_simple_cmp` 已删除；单一 op 表、`NodeMeta`/`PlanSummary`/claims 已落地；`InitDefault` 改用命名字符串标签；`ExceptionClasses` 已改为 `ErrorClass`/`ERROR_CLASS_SPECS` 单表（AC-DESC-10）。仍存在：Python 收集器 `_EXPR_SLOT_NAMES` 镜像、以及 non-classify 节点元数据的后续清理；历史结构测量见 A.4 | DEC-07：节点元数据/`PlanSummary`/`ValuePolicy` 派生，单一 op 表，语义性通配消失 |
| G-ARCH-04 | （历史基线，分派部分已修复：按 `ConstructorId` 注册表分派、类名/`extract`/duck 分支删除、Adapter 以根类 `__constructor_id__` 识别、StructRef 按真实 PyType MRO 身份）原实现按 Python 简单类名字符串/duck typing 分派；仍存在：表达式参数为扁平键 + 全局槽位名，部分包装器透传 `&[]` 丢失已收集表达式；`_expr_params`、`_EXPR_SLOT_NAMES`、Python/Rust 两份 opcode 表并存（A.5 AR-03/AR-07） | DEC-03/04：`ConstructorId`/`ConstructorSpec` 注册表、显式 `ExprSite`/子槽位、按族拆分与单一 op 表（见[描述符实现证据](#descriptors-evidence)） |
| G-ARCH-05 | （历史快照，错误边界重设计已修复，见 A.5 AR-05/06）原实现仅少数回调点显式调用 `classify_user_pyerr`，且按精确类对象指针；`Checksum` hashfunc、`NamedTuple` factory、`EnumInteger`、`Hex*`、`getattr` 等直接 `map_err`；用户子类被吞/包装，`KeyboardInterrupt` 被吞或包装为 Generic，`__cause__` 丢失；`Select`/`Peek` 把非 Explicit 全部当候选失败、无候选链（A.5 AR-05/06） | DEC-06/09：统一 `call_user` + isinstance/子类 + BaseException 直通 + cause；错误分类学与 `Select`/`Peek` 容错策略 |
| G-ARCH-06 | 类型前向引用/lazy：公开语法没有前向引用入口，`compile_schema` 生产路径不产生 `UnresolvedReference`，lazy 桩只在 monkeypatch 测试可达；扩展缺失时并非半可用，而是在深栈以普通 `ConstructError` 失败（不是可操作的 `ImportError`），多处 `try/except ImportError` 是无效策略，`__all__` 无校验（A.5 AR-04、A.6） | 前向引用按 DEC-11 先决策（不支持则删除桩/测试，支持则先定义语法与单管线 AC）；扩展按 DEC-08 fail-fast；不得把 lazy 当既定目标 |
| G-ARCH-07 | **已修复（核心计划/解析层）**：独立不可变 `ExecutionPlan { root, summary, init_defaults }` 与 `SchemaResolver`（弱 `WeakClass` + `Weak<ExecutionPlan>` 条目、epoch 快路径、全量校验/prune、地址复用）已落地；`CompiledSchema` 为唯一 owner 句柄（`new_owner`），`StructRefNode` 删除 `OnceLock` 并统一经 resolver；直接改写 `_construct_compiled` 不属于受支持写点，不保证立即自愈（仓库编译/重编译/unpublish 写点发布 epoch）。`Context`（StructNode）通过 `begin_frame`/`set_field_at` 把实例 dict 作为**单向投影 sink** 直接写入（权威在 owned 槽位；历史基线为 `inject_fields`/`take_fields` 借用实例 dict 作第二权威，已修复；旧 helper 仅保留为兼容 API 与单元测试，无生产调用点）；按名引用编译期解析、Adapter context 为只读快照（已修复）；`_mixin.py` 仍承载 L1/L2a/表达式前端（描述符定义已按 10 族迁入 `constructors/`） | DEC-05/10 + 第 5–6 章：计划/解析器/运行时分层；Context 在边界同步实例 dict；语义环消除；按变化轴拆分 |
| G-ARCH-08 | 表达式能力：`ExprOp` 仅 i64 栈 + `GetInt`，无 `GetField` 对象站点；`Probe.into`/`Checksum.bytesfunc` 已在编译期解析为 `ResolvedRef::Frame(idx)`/`Local(name)`（历史基线为运行期按字段名查找，AR-10 已修复）；`Switch` 键为 `SwitchKey::IntExpr`/`ConstInt` 表达式程序（`FieldRef` 变体仅防御性保留、未暴露）；VM 栈槽上限已在类创建期由 `load_site_program` 检查并拒绝（32 操作数可编译，33/40 拒绝；历史基线只在运行期报错，AR-12 已修复）；常量参数已为静态路径（AR-16 已修复） | DEC-04/09/10/13 + [表达式实现证据](#expr-evidence) |
| G-ARCH-09 | 声明/接口/身份不一致（历史基线）：`sizeof` 无 GIL、嵌套 `StructRef` 恒 Err（已修复：`sizeof(py, ctx)` 支持静态嵌套，公共 API 仍按 DEC-15 不开放）；异常 `args` 有两条构造路径（低优先一致性债）；PyO3/非 abi3 已有 DEC-16。**历史快照：缺 `@dataclass`/`InitVar`/带参 `__post_init__`（AR-13）与 `EnumInteger*` 双定义（AR-15）已修复** | DEC-14（声明校验）、DEC-15（sizeof/GIL）、DEC-07（单一定义）、DEC-16（ABI/PyO3）；见[描述符实现证据](#descriptors-evidence)与[所有权实现证据](#ownership-evidence) |
| G-ARCH-10 | 质量治理：当前已有 GC weakref 类回收回归（`tests/unit/test_gc_class_reclamation.py`）与异常穿透参数化用例（`ExplicitError`/`CancelParsing` 子类、`KeyboardInterrupt`/`SystemExit`、普通异常 `__cause__`/`call_site`，`tests/errors/test_error_boundary_taxonomy.py`）；`gates.yml` 已有 boundary-gate 与 P0 回归 job。**计划共享/并发/重入与共享计划 GC 门禁已加入**（`tests/unit/test_plan_concurrency.py`、`test_plan_shared_gc.py`；仅 GIL 约束、随全量 `python-tests`，非独立 CI job）；**仍开放**：性能回归门禁的 CI 阻断 job 未激活（old→new 门禁脚本 `bench/perf_gate.py` 已落地，见[性能](performance.md)“性能回归门禁协议”；固定/专用 runner 与预算未决策）、parity 已知语义分歧无统一登记（A.5 AR-18） | DEC-17：各类门禁可执行且阻断回退；QA-01/02/03/05/06 的验证方式与 AC-ARCH-03/04/07/08/09；计划共享/重入纳入全量测试 |

<a id="arch-a3"></a>
### A.3 迁移阶段与出口标准

| 阶段 | 范围 | 出口标准 |
|------|------|----------|
| **A 安全与语义保真** | owned 槽位（已落地，保持）；统一 `call_user` 与错误分类学（DEC-06/09：isinstance 子类、BaseException 直通、cause、Select/Peek 仅重试 DataMismatch）；GC 强引用环已打破，`ExecutionPlan`/`SchemaResolver`/唯一 owner 句柄/`StructRef` 去 `OnceLock` 已落地（直接 setattr 不保证立即自愈；完整写点事务、入口令牌、并发与重入门禁已落地，仅 GIL 约束）；Context 权威/投影/回滚（DEC-10）；用户数据不触发 panic/重复查找 `expect`；同时按 DEC-17 建设 GC/异常/性能自动门禁 | 弱引用 GC 门禁、参数化异常穿透门禁、Context 回滚/一致性测试通过并进入 CI；所有权/错误边界不变量通过；性能无明显回退；当前失败基线见 A.5/A.6 |
| **B 单一元数据与声明/接口** | 引入 `ConstructorId`/`ConstructorSpec`、`ExprSite`/子槽位、`ExprEnv`/`GetField`/循环虚拟槽位；`has_expressions`/`ValueKind` 从元数据派生；`compile.rs` 与 Python 描述符按族拆分；按 DEC-11 决策前向引用（不支持则删机制，支持则先定义语法与单管线 AC）；常量参数边界（DEC-13）；声明协议校验（DEC-14）；`sizeof`/GIL 设计（DEC-15）；描述符独立执行明确不支持（DEC-12）；扩展导入 fail-fast | 新增构造器检查清单不再改全局镜像；注册表双向覆盖通过；旧路径按族删除；parity/system 测试不回归；声明/常量/尺寸接口的 AC 通过 |
| **C 结构与性能深化** | `ExecutionPlan` 用 `Arc` 共享并引入 `SchemaResolver`（已落地，Plan B 快路径 epoch+弱类身份）；可选 `EvalView`；op 表/注册表进一步生成或运行时校验；节点访问器可由宏派生；按 DEC-16 评估 ABI/PyO3 升级 | 性能达到[性能](performance.md)门槛并被自动门禁守住；无 GC 泄漏；热路径分配/引用计数不退化；升级有独立 DEC 与矩阵 |

质量门禁建设（DEC-17）应与阶段 A 并行启动：先用 A.5/A.6 的失败探针建立 GC/异常/性能基线，再随修复转绿；缺少可执行门禁的 QA 不能算完成。迁移方法：新注册表/新编译路径与旧分支并行引入，由一致性测试保证等价，每迁完一个族就删除旧分支；按族切换（先无表达式族，再表达式消费族，最后特殊值策略族）；每个阶段以不变量、parity、错误路径与性能门槛为出口。DEC-11 决策前不投入 lazy/延迟解析目标；当前实现的详细迁移记录见本文 B/C/D 各特性证据。

<a id="arch-a4"></a>
### A.4 测量与基线（非规范）

- 独立审视/交叉复核时的结构测量（属快照，不作规范常量，代码变化时重测）：`ConstructError` **34 个变体**（不是 35）；`Node` **61 个变体**；公共描述符类 **59 个**（55 个 Python 类 + 4 个 Rust pyclass）；`_descriptors.py` 内 48 个 `*Descriptor` 类；`compile.rs` 约 7,896 行（入口与全部 builder 混在一起；现位于 `src/compile/mod.rs`，内嵌测试已分至 `src/compile/tests.rs`）；`src/` 约 28 处 `unsafe {`；表达式 VM 运行期常量 `VM_STACK_SLOTS = 32`。
- owned 槽位落地后的 `set_field_at` 微基准约为 **8.5ns → 20.5ns**（引用计数成本）；该成本作为正确性代价接受，`EvalView` 不在该轮范围，后续按基准再评估。
- 审视时 CI 只有 3 个 job（`commitlint`、`rust-checks`、`python-tests`），**没有性能 job、GC weakref 门禁、回调异常穿透/子类/BaseException 参数化门禁**；测试中也没有 GC 弱引用回收、`ExplicitError`/`CancelParsing` 子类、`KeyboardInterrupt`/`SystemExit` 用例；线程/重入未验证；parity 无已知分歧登记表。目标门禁见 QA/AC/DEC-17。
- 当前完整的测试分层、环境与门槛见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)；性能数据与复现方法见[性能](performance.md)与[基准套件](../bench/README.md)。

<a id="arch-a5"></a>
### A.5 独立架构审视确认项（非规范）

> 来源：双模型独立架构审视 + 交叉复核 + Lead 裁决。ID 为本文档的确认项编号；证据为独立审视的静态核查/运行探针摘要（失败基线见 A.6.5），归属指回正文决策/需求/AC。严重度为本次审视判断，不是规范等级。

| ID | 确认项（证据摘要） | 严重度 | 归属（DEC/FR/AC） | 开放决策 |
|----|--------------------|--------|-------------------|----------|
| AR-01 | **GC 不可见强环（历史基线）**：原实现 `CompiledSchema`/`StructNode` 持 `cls`，`StructRef` 强缓存 schema，Adapter 节点持 bound method，无 `__traverse__`/`__clear__`；`gc.is_tracked(schema)==False`，动态类 weakref 经多次 `gc.collect()` 仍存活 | 严重（P0） | DEC-05；FR-OWN-05/06；AC-ARCH-03、AC-OWN-01 | **已修复并深化**：计划弱引用类、`CompiledSchema` 只持 `Arc<ExecutionPlan>` + `WeakClass` 并实现 `__traverse__`，动态/嵌套/自互引用/Adapter/任意对象回指环均可回收，`gc.is_tracked(schema)==True`；未加 `__clear__`；仅持 schema 时 `_parse_raw`/StructRef 抛 `UnresolvedReferenceError`；`tests/unit/test_gc_class_reclamation.py`、`test_plan_owner.py`、`test_plan_shared_gc.py`。`ExecutionPlan`/`SchemaResolver`/owner 唯一构造/StructRef 去 `OnceLock` 已落地；入口令牌、发布/重编译事务、并发/重入与共享计划 GC 门禁已落地（GIL 约束；`test_plan_concurrency.py`、`test_plan_shared_gc.py`；Rust `shared_plan_arc_adds_no_python_traversal_entries_during_structref_parse`、`shared_plan_arc_does_not_keep_structref_owner_class_alive`） |
| AR-02 | **类名字符串分派 + duck typing（历史基线）**：原实现按简单类名分派、`hasattr("_construct_compiled")`/`_decode/_encode` 猜 StructMixin/Adapter；无关同名类可被劫持，描述符子类反被拒 | 高 | DEC-03；FR-DESC-02；AC-DESC-02 | **已修复**：当前（已落地）：`ConstructorSpec`/`ConstructorId` 注册表 60 条、全部 builder 已就位（公开 57 个 + `_mixin` 的 `Tell`/`Computed`；`Renamed` 注册为 `struct.renamed`）；编译器按 ID 经注册表分派，旧的 60 个类名/`extract` 分支与整个类型名 `match` 已删除；Adapter 只接受 `Adapter` 子类（根类 `__constructor_id__="adapter.callback"`，`SymmetricAdapter`/`Validator`/`AdapterDescriptor`/用户子类经 MRO 继承），仅声明 `__constructor_id__` 的对象也可；无 ID 的 duck 对象 → `CompilationError`（未知描述符）；StructRef 只按真实 `StructMixin`/`BitStructMixin` PyType（MRO）身份，不再按属性/名称/module；重命名/别名/子类经继承 ID 仍分派，同名非子类不再被劫持；`Renamed` 按 ID/name 识别；`tests/unit/test_constructor_registry.py` |
| AR-03 | **表达式扁平键 + 透传不对称（历史基线）**：原实现 `expr_programs[field]["param"]` 同名冲突、六类包装器 inner 编译传 `&[]` 丢弃表达式 | 高 | DEC-04；FR-EXPR-03/05/15；AC-EXPR-03/15；[表达式实现证据](#expr-evidence) | **已修复**：程序按站点（消费者描述符身份 + `site_id`）归属，`Select(Bytes(a), Bytes(b))`/双 `Switch` 各自独立；包装器 inner 站点保留；旧扁平 `{param: ops}` 输入链与同名合并器已删除（`compile_schema` 只接受站点程序）；新增包装器局部名表达式（已命名的非本 Struct 字段引用）与 Switch 对象/常量键；[test_bl08_sites.py](../tests/unit/test_bl08_sites.py) |
| AR-04 | **类型前向引用/lazy 生产不可达**：`compile_schema` 生产路径不构造 `UnresolvedReference`，该错误只在运行期 `StructRefNode` 或手工篡改类属性时出现；公开语法无法表达前向引用（类体 `NameError`）；lazy 测试全靠 monkeypatch；代码/文档叙述却把它当能力 | 高（决策风险） | DEC-11（替换原“延迟解析”前提）；DEC-08 改写；A.2 G-ARCH-06；FR-DESC-12/AC-DESC-12 改为开放条款 | **待决策（DEC-11）** |
| AR-05 | **回调边界与异常语义（历史基线）**：原实现仅少数调用点按精确类指针分类；子类被吞/包装、`KeyboardInterrupt` 被吞或包装、`__cause__` 为 None | 高 | DEC-06/09；FR-OWN-08/09/13/16；AC-ARCH-04/11、AC-OWN-05/06/13/15 | **已修复（错误边界重设计）**：所有显式回调经 `call_user`、非精确值经归一化门（`_normalize`）；Explicit/Cancel 按 isinstance 子类保真、BaseException 直通、User 类带 `__cause__`/`call_site`/`path`；`CallSite` 收敛为 10 个显式站点 + `value_normalize`；`tests/errors/test_error_boundary_taxonomy.py`、`tests/errors/test_boundary_value_gate_regressions.py`、`tests/errors/test_normalize_contract.py` |
| AR-06 | **`Select`/`Peek` 吞非候选错误（历史基线）**：原实现除精确 Explicit 外一律回退 | 高 | DEC-09；FR-OWN-09/13；AC-OWN-06/13 | **已修复**：唯一 `ErrorCategory` 分类表；Select/Peek/GreedyRange 只重试 DataMismatch，其他类别传播；`SelectError` 按产品决定只含 base message/path/类别、无 `candidates` 属性；`tests/errors/test_error_boundary_taxonomy.py`、`tests/errors/test_select_error_contract.py` |
| AR-07 | **元数据镜像与双表（主要已修复）**：历史基线——`ValueKind::classify` 通配兜底、`has_expressions` 手写全变体 `match` + 节点级方法 + 两路 OR 合成、opcode 两份字符串表、`try_eval_simple_cmp` 复制 VM 语义、`InitDefault` 0/1/2 魔数、错误类指针数组；有漏项导致运行期失败的缺陷类（历史基线） | 中高 | DEC-07；FR-EXPR-11；FR-DESC-06；AC-EXPR-08；AC-DESC-06/10 | **主要修复**：`classify`/树扫描/`try_eval_simple_cmp` 已删，`NodeMeta`/`PlanSummary`/claims 与单一 op 表已落地，`InitDefault` 已命名标签，`ExceptionClasses` 已改为 `ErrorClass`/`ERROR_CLASS_SPECS` 单表（AC-DESC-10）；仍存在：Python 收集器 `_EXPR_SLOT_NAMES` 镜像；历史结构测量不再代表当前 |
| AR-08 | **Context 双权威 + Adapter context 三形态（历史基线）**：原实现字段 dict 与 owned 槽位可分叉，Adapter context 为 `None`/实例 `__dict__`/独立 dict 三形态 | 中高 | DEC-10；FR-OWN-03/14；AC-OWN-03/12、AC-ARCH-10 | **已修复**：owned 槽位唯一权威、实例/可见映射单向投影；Adapter context 四路径统一为只读 `MappingProxyType` 快照（`ContextView`），写入 `TypeError` 经 call_user 分类 User；`tests/unit/test_context_view.py` |
| AR-09 | **`Select` 失败只回滚流，不回滚 Context（历史基线）**：原实现失败候选改写的 dict/槽位保留，出现实例与表达式值不一致的对象 | 高 | DEC-10；FR-OWN-14；AC-OWN-11、AC-ARCH-10 | **已修复**：Select/Peek/GreedyRange 候选事务（UndoLog 覆盖槽位/sink/locals/index，嵌套事务合并）：DataMismatch 重试回滚、其它类别传播前回滚、Peek 成功亦回滚、StopField 语义明确；`tests/unit/test_context_transactions.py` |
| AR-10 | **包装器子 Context 按名读取看不到外层字段（历史基线）**：原实现 `Probe(into="x")`/`Checksum(bytesfunc=...)` 在子 Context 报 missing | 中 | DEC-10；FR-EXPR-14；AC-EXPR-13、AC-ARCH-10 | **已修复**：按名引用编译期解析为 Frame(idx)/Local(name)；宿主+局部可见、缺失/歧义/前向/WO → `CompilationError`、StructRef 隔离；`tests/unit/test_context_by_name_resolution.py` |
| AR-11 | **R6 仅部分隔离（历史基线）**：原实现节点直接对用户对象 `extract`/`getattr`/`call1`，协议散落在 L6 | 中高 | DEC-06/17/18；目标 L7；FR-OWN-08/16；A.6.4 清单 | **已修复（数据面值契约）**：L5b/L6 只对精确内置对象执行协议 API，非精确值经 L7 归一化门；无 `From<PyErr>` 隐式折叠；静态边界门 `scripts/check_boundary.py` 0 violations（2 条 allowlist）；`tests/errors/test_boundary_value_gate_regressions.py`。unsafe/私有 ABI/运行期 import 的集中（R6 其余部分）仍按 A.6.4 清单跟踪 |
| AR-12 | **VM 32 槽上限只在运行期检查（历史基线）**：40 层嵌套表达式可编译，parse 才抛 Generic `max_stack 41 exceeds VM_STACK_SLOTS 32`；31 层正常 | 中 | DEC-04；FR-EXPR-15；AC-EXPR-14 | **已修复（类创建期拒绝）**：`load_site_program` 检查 `max_stack > VM_STACK_SLOTS`，32 操作数可编译运行，33/40 操作数在类定义期抛带字段/站点的 `CompilationError`；左嵌套 64 操作数栈深浅仍通过；`tests/unit/test_bl08_sites.py` |
| AR-13 | **声明协议缺口（历史基线）**：原实现缺少 `@dataclass` 仍可静默编译/parse/build；`InitVar` + 带参 `__post_init__` 只在 parse 时 TypeError；无编译期校验 | 中 | DEC-14；FR-DESC-14；AC-DESC-14 | **已修复（声明协议校验）**：缺 `@dataclass` 在首次 parse/build 以带原因 `CompilationError` 拒绝（嵌套类在外层编译期）；`InitVar`（含字符串注解）、带必需参数的 `__post_init__`（含 staticmethod/classmethod）、`slots=True` 在类定义期拒绝；`tests/unit/test_declaration_protocol.py` |
| AR-14 | **`sizeof` 缺 GIL/嵌套恒 Err（历史基线）**：原实现 `Construct::sizeof` 无 Python 令牌，StructRef 恒 Unsupported | 中 | DEC-15；A.4；[所有权实现证据](#ownership-evidence) | **部分修复**：`Construct::sizeof(py, ctx)` 可访问 Python 上下文，静态嵌套 StructRef 可算，`Bytewise(StructRef)`/`Array(Const, StructRef)` 等由失败变可算；未知/动态/表达式/递归仍 Err；外层 `static_size` 为编译期缓存不随内层重编译刷新；公共 `sizeof` API 按 DEC-15 仍不开放 |
| AR-15 | **`EnumInteger*` 双定义（历史基线）**：原实现 `_internals.py` 与 `_descriptors.py` 各定义一套，类 identity 不一致 | 中低 | DEC-07；FR-DESC-15；AC-DESC-15；[描述符实现证据](#descriptors-evidence) | **已修复（内部类型单源化）**：`_internals` 单一定义、`_descriptors` 导入重导出，identity 相同；顶层 `__all__` 仍不导出；`tests/unit/test_enum_integer_identity.py`、`tests/integration/test_enum_integer_single_source.py` |
| AR-16 | **常量整型参数被编为 `Const` 程序（历史基线）**：原实现 `Bytes(2)` 字段显示 `kw_only=True, default=None`，整 Struct 走表达式路径 | 中 | DEC-13；FR-EXPR-13；FR-DESC-13；AC-EXPR-12、AC-DESC-13 | **已修复（常量整型参数静态化）**：`Bytes(2)`/`Array(2,X)`/`BitsInteger(8)` 等静态长度/计数不建站点、字段 Required；`Bytes(count)` 仍站点/Optional；spec 表达式型参数 `func/value/start/end/cond` 上的常量保留 `Const` 站点（Checksum 仍 Optional）；`Bytes(-1)` 运行期 `FieldLengthError`，`Bytes(±2**100)` 编译期 `CompilationError`；`tests/integration/test_constant_int_params.py` |
| AR-17 | **Adapter 独立/嵌入两套语义**：描述符/Adapter 无独立 `parse`/`build` 完整上下文；历史 docstring/示例给出不存在的 `d.parse()`；API 文档限制独立调用；嵌入 Struct 才可用 | 中 | DEC-12；FR-DESC-01/02 边界；[描述符实现证据](#descriptors-evidence) | **已实现**：`Adapter`/`SymmetricAdapter`/`Validator`/`AdapterDescriptor` 及其子类的独立 `parse`/`build` 无条件 `TypeError`（含类型名与嵌入示例）；`Int8ub`、`Hex(Int8ub)`、`Sequence(...)` 等非 Adapter 内置描述符本就没有 `parse`/`build` 属性（`AttributeError`）；嵌入路径为唯一入口（`tests/integration/test_adapter_standalone_rejected.py`；DEC-12） |
| AR-18 | **治理/质量门禁缺口**：CI 无性能 job、无 GC weakref、无回调子类/`BaseException` 参数化门禁；无弱引用/相关用例；线程/重入未验证；parity 已知语义分歧无统一登记（历史基线） | 中 | DEC-17；QA-01/02/03/05/06；AC-ARCH-03/04/07/08/09；A.4 | **部分修复**：`gates.yml` 的 `boundary-gate`（R-a..R-e/R-g）与 `p0-regression-gates` 具名 step 已覆盖 GC weakref、声明协议、EnumInteger 单源、常量参数、异常边界、Context 权威/回滚、执行计划 owner/token/recompile/并发重入/共享 GC（仅 GIL 约束）、Python 模块图/导出、表达式 VM 编译/op/对象栈语义；**部分修复（性能门禁）**：old→new 同语义普通路径的可执行门禁脚本 `bench/perf_gate.py` 已落地（固定用例、逐轮交替采样、几何平均点值与 log-ratio t 区间、点值 ≤1.05 为达标项、CI 上限 ≤1.10 为硬门禁；只有满足正式协议下限（轮次 ≥48 等）且环境一致/绑核生效的运行才是门禁证据，冒烟/诊断/错误一律退出码 2；JSON 记录完整 argv、两版本包身份与哈希、git 状态与全部轮次；决策/统计由 `tests/unit/test_perf_gate.py` 覆盖；见[性能](performance.md)“性能回归门禁协议”）；**仍开放**：CI 阻断 job 未激活（共享 runner 噪声未验证、无固定/专用 runner 与预算决策；手动对照与作者 A/B 见[性能](performance.md)与本文 D.5；独立 perf 未签）、free-threaded/非 GIL 并发安全；**已登记**：parity 已知分歧唯一登记表 [parity-divergences.md](api/parity-divergences.md)（有意差异/已知限制/待裁决/待核实 + parity 跳过口径），由 [test_parity_divergences.py](../tests/unit/test_parity_divergences.py) 校验（ID 唯一、状态合法、DEC/FR/AC 引用存在、链接与锚点存在、跳过集合覆盖）；**仍待裁决/核实**：PD-GAP-07（GreedyRange(Index) construct 侧未可靠实测）、PD-GAP-12（Checksum bytesfunc 形态） |
| AR-19 | **不列为缺陷的两项**：`Probe` 向 stdout 打印是已文档化契约（不算 bug；只需保持文档一致）；异常 `args` 有两条构造路径是低优先一致性债，不是稳定契约（异常类/path/`str(e)` 才是契约） | — / 低（一致性债） | 不新建缺陷；`args` 的一致性可在相关重构中统一；Probe 契约见 API 文档 | — |
| AR-20 | **CPython ABI/PyO3 策略缺决策**：非 abi3 + 每 CPython 小版本 wheel、PyO3 0.22 锁定、unsafe 热点收益未量化，之前仅有约束陈述 | 中低（治理） | DEC-16；C-01；A.6.4 | —（已接受基线；升级/转 abi3 需独立 DEC） |
| AR-21 | **as-built 依赖违反目标层规则**：Python 侧 `_conditional`↔`_mixin` 双向依赖、`_mixin` 同文件混合 L1/L2a/L4、`_descriptors` 定义分散；Rust 侧 `schema ↔ nodes(struct_ref)` 成环、`compile.rs` 入口与 builder 混居、节点直接使用 CPython | 中 | A.6.1–A.6.3；DEC-03/05；迁移阶段 B | **部分修复**：`_conditional`↔`_descriptors` 环已解；Rust builder 全在 `src/constructors/family_*`（含 `family_struct`/`shared`），`pilot` 删除，`compile/mod.rs` 约 478 行仅入口/校验/字段循环/分派/Plan/claims；Python 描述符按 family 迁入 `constructors/*.py`（10 族），`_descriptors`/`_conditional`/`_adapters` 为兼容重导出，模块图/导入顺序门禁启用；`_mixin` 仅允许 `readonly` 4 名兼容重导出 + 原生 `_neoconstruct_core` 叶子；仍存在：`_mixin` 表达式前端与 `_EXPR_SLOT_NAMES` 收集器镜像、`schema ↔ resolver`（及经 `nodes::struct_ref`）模块环、节点直连 CPython（后续） |
| AR-22 | **扩展缺失导入与导出校验**：`__init__.py`/`_mixin.py` 的 `try/except ImportError` 并未提供真实纯 Python 降级；缺扩展时首次类编译在深栈以普通 `ConstructError` 失败（不是可操作的 `ImportError`）；`__all__` 为手写且无覆盖校验，无法证明与真实导出一致（历史基线） | 中 | DEC-08；FR-OWN-11；AC-OWN-08；A.2 G-ARCH-06；A.6.5 | **部分修复**：导入对缺失扩展给出可操作诊断（`neoconstruct._neoconstruct_core`）；`__all__` 为 195 个顶层名并有导出一致性测试，`neoconstruct.lib` 为不计入 `__all__` 的兼容子包；CI 导出/导入门禁的持续执行仍属 AR-18 |

<a id="arch-a6"></a>
### A.6 as-built 依赖、违规边与失败证据（非规范）

<a id="arch-a6-1"></a>
#### A.6.1 Python 侧 as-built 模块依赖（摘要）

```text
__init__.py ──► _errors, _mixin, _descriptors, _conditional, _adapters, _macros, _hashalgo
_mixin ──► _errors, _normalize, _ops, _expr, _constructors, _neoconstruct_core；兼容重导出 constructors.readonly 的 4 个旧公开名
_constructors ──► spec 视图 + 私有预编译注册表（arrays 模块导入时注册 repeat_until）
constructors/family_* ──► _expr/_params/_errors/_normalize/core 与必需的 family/共享边
_descriptors ──► constructors/*（精确兼容重导出层）
_conditional ──► _expr, constructors.conditional/struct/wrappers（兼容重导出层）
_adapters ──► constructors.adapter（精确兼容重导出层）
_macros ──► constructors.wrappers/adapter, _errors（函数内按需）
_hashalgo ──► 标准库 enum
```

相对目标层的主要违规/耦合边（当前）：
- 描述符已按 10 个 family 模块迁入 `constructors/`；旧 `_descriptors`/`_conditional`/`_adapters` 只做精确兼容重导出，`_conditional` 不再依赖 `_mixin`，`_mixin` 不再依赖 `_descriptors`/`_conditional`/`__init__`。
- `_mixin` 仍承载 StructMixin/dataclass 集成与表达式前端/编译（含 `_EXPR_SLOT_NAMES` 收集器镜像）；它只允许原生 `_neoconstruct_core` 叶子和 `constructors.readonly` 的 4 个旧公开名（见 `test_module_graph.py` allowed-edge 表），其余具体族边禁止。
- `__init__.py` 的顶层导出为 195 项，已由 `test_public_exports.py` 与 `test_module_graph.py` 快照/导入顺序/identity 覆盖；`constructors` 是允许的公开子包但不在顶层 `__all__`。
- `_descriptors`/`_conditional` 的直接模块环已解除；Python 描述符 family 已拆分，仍保留旧兼容路径与 `_EXPR_SLOT_NAMES` 镜像（后续）。

<a id="arch-a6-2"></a>
#### A.6.2 Rust 侧 as-built 模块/类型依赖（摘要）

```text
lib.rs ──► compile, schema, descriptors, nodes::format_field, error（模块注册/初始化）
compile/mod.rs ──► 几乎全部 nodes::*；schema::CompiledSchema；error, expr, stream
schema.rs ──► context, error, nodes::{Construct, Node, struct_node::InitDefault}, path, stream
nodes/struct_ref.rs ──► resolver（弱解析到 Arc<ExecutionPlan>；无 OnceLock/强缓存）──► schema::CompiledSchema（唯一 owner 句柄）
nodes/* ──► context, error, expr, instance, path, stream；多数节点还直接 use pyo3 / 调用 CPython
```

相对目标层的违规/耦合边：
- **计划/解析层（已落地）**：`CompiledSchema { plan: Arc<ExecutionPlan>, cls: WeakClass }` 为唯一 owner 句柄；`ExecutionPlan` 不可变、不持用户类强引用；`SchemaResolver` 以 `WeakClass` + `Weak<ExecutionPlan>` 条目弱解析，StructRef 经 resolver/纪元快路径取得计划（Plan B：直接 setattr/置 None 不保证立即自愈；仓库编译/重编译/unpublish 写点发布 epoch）。历史基线：`schema.rs` 持 `Arc<Node>` 根、`StructRefNode` 以 `OnceLock<Weak<Node>>` 缓存并读取类属性；该缓存已删除。
- **编译入口与 builder 混居（已修复）**：历史基线为 `src/compile/mod.rs` 同时承载 `compile_schema` 入口与全部族 builder 并按类名分派；当前 builder 全部在 `src/constructors/family_*`，入口只做校验/字段循环/分派/Plan/claims，且 R-d/R-e 门禁启用。
- **`StructRefNode` 生命周期**：仅持 `WeakClass`；`resolve_cached_weak`→resolver 的 epoch/类弱身份快路径，未命中时回退当前类句柄并回填；目标类回收或地址复用时返回 `UnresolvedReferenceError`/新计划，不返回旧计划；无 `OnceLock`/强缓存。完整写点事务、入口令牌、并发/重入与共享计划 GC 门禁已落地（仅 GIL 约束；`tests/unit/test_plan_concurrency.py`、`test_plan_shared_gc.py`）。
- **节点直连 CPython/用户代码**：多数节点绕过目标 L7，直接 `call1`/`getattr`/`setattr`/创建 `PyLong`/`PyFloat`、读取 `__dict__` 或调用 Python 函数；L7 只是“应有职责+部分模块”，不是真实隔离层。

<a id="arch-a6-3"></a>
#### A.6.3 目标层 vs as-built 违规边（对照）

| 目标规则（5.5） | as-built 违反点（证据） | 处置 |
|-----------------|--------------------------|------|
| D-01/D-02：L1 只依赖声明的层；L3 不依赖 L2a/L4 | 历史基线 `_conditional`→`_mixin`→`_descriptors` 反向依赖；当前已按 10 个 family 迁入 `constructors/`，旧模块兼容重导出，模块图 allowed-edge/无环/导入顺序门禁启用；`_mixin` 仍保留表达式前端与只读兼容边 | 阶段 B 按族拆分并重导出；后续清理 `_EXPR_SLOT_NAMES` 镜像（收集器前端） |
| D-03/D-04：L5b 不依赖 Python 用户类；L5a/L5b 入口分离 | 历史基线 `src/compile/mod.rs` 入口+builder 同文件；当前 builder 已按族拆分、入口仅校验/字段/Plan/claims；`ExecutionPlan`/`SchemaResolver` 已落地，`CompiledSchema` 唯一 owner 句柄 + `WeakClass`，StructRef 去 `OnceLock`；入口令牌、完整写点事务、并发/重入与共享计划 GC 门禁已落地（GIL 约束） | DEC-03/05；拆分 `compile/` 完成，计划/解析层与共享生命周期门禁已落地 |
| D-05：L6 不依赖 CPython/Python 用户代码（经 L7） | 多数节点直接 PyO3/CPython/Python 调用；Private ABI 访问 | A.6.4 清单逐步集中到 L7；`call_user` 统一端口 |
| D-06：L7 不反向依赖节点/VM/编译 | 目前功能散落在节点与 `schema.rs`/`error.rs`/`instance.rs`；`instance.rs`/`error.rs` 只覆盖部分 | 迁移阶段 A 建立 `call_user`/错误分类表；A.6.4 证据 |
| D-09/D-10：计划只读、Context 权威、候选回滚 | 历史基线：Adapter context 曾是活 `__dict__`、Select 不回滚 Context；当前已修复（AR-08/09/10） | DEC-10；Context/Adapter 契约与回滚测试 |

<a id="arch-a6-4"></a>
#### A.6.4 CPython 互操作/隔离现状（R6 证据清单）

不以“`use pyo3` 的文件计数”作为隔离证据；以下三类清单作为迁移前 as-built 证据与迁移后 allowlist 基础：
- **unsafe / 私有/内部 ABI 访问**：`schema.rs` 直接按 `PyBytesObject.ob_sval`/`ob_size` 取输入 slice；`instance.rs` 使用 `_PyDict_SetItem_KnownHash`/`PyObject_GenericGetDict`；`error.rs` 用 `PyType_GenericAlloc` + 原生 SetAttr 构造异常 fast path；`src/` 约 28 处 `unsafe {`（A.4 测量）。这些访问只应为受审查热点，且目标集中在 L7/明确列出的辅助模块。
- **运行期 Python 调用/import**（示例，非穷尽）：`probe.rs` 调用 `builtins.print`；`hex.rs`/`hex_dump.rs` 构造 `neoconstruct.lib.hex` 对象；`enum_node.rs` 使用 `neoconstruct._internals`；`bytes_integer.rs` 调用 `int.from_bytes`/`to_bytes`；`named_tuple.rs` 调用 factory；`checksum.rs` 调用用户 hashfunc；`adapter_callback.rs` 调用 `_decode/_encode`；`struct_node.rs` 调用 `__post_init__` 与属性/dict；`varint.rs` 大整数回退等。
- **目标**：把 CPython 值辅助（类型转换、dict/attr、异常构造）、异常映射与用户回调调用集中到 L7；节点只使用安全辅助/`call_user`/`invoke`。KBI/子类/原因链的原缺口（AR-05）已由统一 `call_user`/`normalize` 边界修复；unsafe/私有 ABI/运行期 import 的集中未完成前不宣称 R6 已完成。

<a id="arch-a6-5"></a>
#### A.6.5 失败基线探针（独立审视复现）

> 下列为独立审视时的历史快照；标注“当前”的行已由实现转绿，以“当前”为准。

| 探针 | 结果（历史基线 → 当前） | 关联 |
|------|------------------|------|
| GC/weakref | 历史：动态 `StructMixin` 类经两次 `gc.collect()` 仍存活，`AlignedStruct`/含 Adapter 泄漏。当前：动态/嵌套/自互引用/Adapter/任意对象回指环均可回收，`gc.is_tracked(schema)==True`；仅持 schema 时 `_parse_raw` 抛 `UnresolvedReferenceError`（`tests/unit/test_gc_class_reclamation.py`）；共享计划弱引用、线程持有与重入回调回收见 `tests/unit/test_plan_shared_gc.py`；共享 Arc 不保留 owner class、不新增 Python GC referent 的 Rust 测试见 `struct_ref::tests::shared_plan_arc_does_not_keep_structref_owner_class_alive`、`struct_ref::tests::shared_plan_arc_adds_no_python_traversal_entries_during_structref_parse` | AR-01；AC-ARCH-03 |
| 嵌套表达式 40 层 | 编译成功；parse 抛 Generic：`expression max_stack 41 exceeds VM_STACK_SLOTS 32`；31 层正常 | AR-12；AC-EXPR-14 |
| 回调异常 | 历史：`ExplicitError` 子类在 Select 被吞、`KeyboardInterrupt` 被吞/包装、`__cause__ is None`。当前：子类保真、BaseException 直通、User 类带 cause/`call_site`（`tests/errors/test_error_boundary_taxonomy.py`） | AR-05；AC-OWN-05/06 |
| Context 形态 | 历史：三形态（`None`/实例 `__dict__`/独立 dict）且写穿分叉。当前：四路径均为只读 `MappingProxyType` 快照，写 → `TypeError`（User），与槽位一致（`tests/unit/test_context_view.py`） | AR-08；AC-OWN-03/12 |
| Select 回滚 | 历史：失败候选改写保留、实例与槽位分叉。当前：候选失败回滚流与 Context 副作用，Control/Host/User/Program 传播前亦回滚，Peek 成功亦回滚（`tests/unit/test_context_transactions.py`） | AR-09；AC-OWN-11 |
| 容错分类/SelectError 契约 | 历史：`Select`/`Peek` 吞非 Explicit 错误。当前：只重试 DataMismatch，其他类别传播；`SelectError` 只含 base message（parse `no subconstruct matched`）/path/类别，无 `candidates` 属性，空 `Select` 仍报错（`tests/errors/test_select_error_contract.py`） | AR-06；AC-OWN-06/13 |
| 值契约/边界门 | 历史：节点直接 `extract` 用户对象、`From<PyErr>` 隐式折叠、`Bytes(2)` 字段参数对象可触发协议。当前：`Bytes(object())` 构造器 `TypeError`、`__index__` 抛 KBI 原样穿出构造器、非精确字段值经 `_normalize`（`call_site="value_normalize"`）；`scripts/check_boundary.py` 0 violations / 7 allowlisted（R-a4、R-b1、R-d2、R-e0） | AR-11；AC-ARCH-11、AC-IFC-01–07 |
| 外层字段按名读取 | 历史：`Probe(into="x")` 在子 context 报 missing。当前：编译期解析宿主/局部字段，缺失/歧义/前向/WO → `CompilationError`（`tests/unit/test_context_by_name_resolution.py`） | AR-10；AC-EXPR-13 |
| 常量参数 | 历史：`Bytes(2)` 字段为 `kw_only=True, default=None`，整 Struct 走表达式路径。当前：`Bytes(2)`/`Array(2,X)`/`BitsInteger(8)` 为 Required、无表达式路径；`Bytes(count)` 为 Optional；`Default(Byte, 1)` 默认 `1`、`If(1, …)`/`Checksum(start/end)` 默认 `None`；`Bytes(-1)` 运行期 `FieldLengthError`，`Bytes(2**100)` 编译期 `CompilationError`（`tests/integration/test_constant_int_params.py`） | AR-16；AC-EXPR-12 |
| 声明协议 | 历史：缺 `@dataclass` 仍可编译/parse/build，`InitVar` + 带参 `__post_init__(scale)` 在 parse 抛 TypeError。当前：缺 `@dataclass` 在首次 parse/build 报带原因 `CompilationError`（嵌套在外层编译期）；`InitVar`/带必需参数 `__post_init__`/`slots=True` 在类定义期报 `CompilationError`（`tests/unit/test_declaration_protocol.py`） | AR-13；AC-DESC-14 |
| `sizeof` | 历史：StructRef sizeof Err、嵌套无 static_size。当前：静态嵌套可算（sizeof 带 py/ctx），外层 static_size 编译期缓存；无公共用户 `sizeof` | AR-14；DEC-15 |
| 身份/重复 | 历史：`_internals.EnumIntegerString` 与 `_descriptors` 使用的类型 `is` 为假。当前：`_descriptors` 重导出 `_internals` 的定义，`is` 为真，顶层不导出（`tests/unit/test_enum_integer_identity.py`）；异常 `args` 两条构造路径仍在 | AR-15/AR-19 |
| 门禁现状 | CI 无 bench/独立并发 job；测试已有弱引用回收与共享计划 GC 用例（`tests/unit/test_gc_class_reclamation.py`、`test_plan_shared_gc.py`）；GIL 约束的并发/重入与共享计划 GC 测试已加入（`test_plan_concurrency.py`、`test_plan_shared_gc.py`；随全量 pytest，非独立 job）；parity 无分歧登记 | AR-18；DEC-17 |
| 缺扩展导入/导出 | 无扩展时导入在模块加载期必然失败（`BitStructMixin` 类创建触发编译），但错误是深栈 `ConstructError`（非可操作 `ImportError`）；`__all__` 未校验 | AR-22；DEC-08 |

<a id="expr-evidence"></a>
## B. 表达式子系统证据（原 docs/design/expressions.md 附录 A）


> 本附录不属于规范性要求；记录当前实现、差距、迁移步骤与验证/测量。实现变化时同步本附录。

### B.1 已落地基线
- owned 槽位与内联/溢出存储（前 16 内联、超出 overflow；字段数不截断）；`GetInt` 从 owned 槽位取值；`set_expr_value_raw`/`expr_value_ptr` 等裸指针 setter 已删除。
- `RepeatUntil` 的 Index/Element 已使用 owned 槽位保活；>256 下标、`discard=True`、Adapter 改写 dict 后读槽位快照等场景已有回归测试。
- `Node::has_expressions` 已去掉通配并覆盖 `Bytes(Expr)`/`Computed` 等；`Sequence`/`Union`/`FocusedSeq` 已能读取外层字段。
- **已落地**（见 A.5 AR-09/10/16 当前状态）：常量参数为静态路径、按名引用编译期解析（与表达式同可见性）、Context 槽位单一权威/只读投影/候选事务回滚。
- **仍属目标设计**：显式 `ExprEnv`/`ExprSite` 类型与站点 ID、包装器透传策略元数据、`GetField` 对象站点、`RepeatUntil` 的显式循环虚拟槽位、`EvalView`、VM 资源上限的编译期校验。

### B.2 与规范正文的差距

| 差距 | 当前实现（已核实） | 规范落点/目标 |
|------|--------------------|----------------|
| AST 来源 | `_ExprMixin`/`_FieldDescriptor`/`_ExprRef` 运算符重载产生 Python 树；`_compile_expr_tree`/`_emit_expr_ops` 后序遍历成 tuple 列表（`_mixin.py`） | FR-EXPR-01/05；保留 AST 层，但站点由 L3 metadata 声明，不再递归猜属性 |
| 程序与站点（当前） | 程序是纯 `ExprOp` 列表，按站点（消费者描述符身份 + `site_id`）收集与读取；Python 收集器只产出站点程序，旧扁平 `{param: ops}` 链与同名合并器已删除；包装器 inner 站点保留；局部名以 `getlocal` 发射并在类创建期按按名消费者规则校验可见性（历史基线：扁平键同名冲突、六类包装器 `&[]` 丢表达式） | FR-EXPR-03/14；每站点一份程序，带 env/site；包装器按 spec 透传，不丢表达式/不误归因 |
| 作用域与 Context（当前实现） | Struct 槽位为字段索引；`Sequence`/`Union`/`FocusedSeq` 通过 `new_child` 共享宿主 frame 并叠加局部命名 locals（不复制父槽位；旧 `new_child_inherit_expr`/`inherit_expr` 仅为兼容 API/测试）；`RepeatUntil` 把 Index/Element 写进字段槽位（`src/context.rs`、`src/nodes/repeat_until.rs`）。Context 槽位为唯一权威，实例 dict/局部命名为单向投影 sink，Adapter context 为只读 `MappingProxyType` 快照，候选事务经 `UndoLog` 回滚，`Probe.into`/`Checksum` 按名引用编译期解析为 `Frame(idx)`/`Local(name)`。历史基线（双事实源/三形态/不回滚/按名看不到外层）见[架构层证据 A.5](#arch-a5) AR-08/09/10，已修复 | FR-EXPR-04/09/07/08 中已满足：槽位权威/只读投影/回滚、按名与表达式同可见性；剩余目标：显式 `ExprEnv` 父链类型 + 循环虚拟槽位 |
| 操作集与资源 | `ExprOp` 为 i64 栈 + `GetInt(usize)`，无 `GetField`；`Probe.into`/`Checksum` 按名引用编译期解析为 `ResolvedRef::Frame/Local`（历史基线为运行期按字段名查找，已修复）；`Switch` 键为 `SwitchKey::IntExpr`/`ConstInt` 表达式程序；VM 栈槽上限已在类创建期检查并拒绝（32 操作数可编译，33/40 拒绝；左嵌套 64 操作数仍通过；历史基线为运行期才失败）；常量整数参数已为静态路径（AR-16 已修复；历史测量见 B.4） | FR-EXPR-06/07/13/15；`GetField` 对象站点；VM 上限类创建期拒绝（已落地）；常量不是 `ExprSite` |
| 槽位所有权 | **已落地**：`Context` 槽位为 owned `Option<Py<PyAny>>`，内联 16 + overflow；`GetInt` 从 owned 槽位取对象；裸指针 setter 已删除 | FR-EXPR-08 的槽位部分已满足；不要退回 borrowed 槽位；只读投影与候选回滚已落地 |
| 元数据（部分已修复） | 仍存在：`Node::has_expressions` 是手写全变体 `match` + 节点级方法；`ValueKind::classify` 仍被 `SequenceField::new_*` 生产调用；历史基线：编译路径曾按 `expr_programs` 与树扫描两路合成并调用 `classify`（现已由 builder 直接返回 `ValueKind`；结构测量见 B.4；`src/nodes/mod.rs`、`src/nodes/struct_node.rs`、`src/compile/mod.rs`） | FR-EXPR-11；构造期元数据/`PlanSummary`；`has_expressions` 派生；移除 `ValueKind` 通配与两路合成 |
| 校验 | 同层前向/WO 引用/运算符支持检查在 Python（`_check_forward_reference`、`_check_wo_reference`、`_emit_expr_ops`）；程序解析与运行期槽位检查在 Rust | FR-EXPR-02/04/12；源码级校验归 L4，IR/栈/类型校验归 L5b；类型前向引用按 DEC-11 开放，不属于表达式同层引用 |
| 原生对象路径（历史基线） | 原实现 `Probe`/`Checksum` 各有一套运行期按名路径且不沿父环境（`Switch` 键走表达式程序）；当前 `Probe.into`/`Checksum.bytesfunc` 已改为编译期解析 `Frame(idx)`/`Local(name)`（AR-10 已修复） | FR-EXPR-07/14；统一为对象站点（`GetField`/等价声明式访问）；按名可见性统一（已实现） |
| 常量参数（已修复，常量整型参数静态化） | 历史基线：`Bytes(2)` 生成 `Const` 程序、字段 `kw_only/default=None`。当前：静态长度/计数不生成程序、字段 Required；`Bytes(count)` 仍站点；spec 表达式型参数（func/value/start/end/cond）上的常量保留 `Const` 站点（`tests/integration/test_constant_int_params.py`） | FR-EXPR-13；常量参数为静态路径、不产生站点、不改变默认值/表达式路径 |

### B.3 迁移步骤与出口标准

| 阶段 | 内容 | 出口标准 |
|------|------|----------|
| 1（已落地，保持） | owned 槽位/内联溢出/裸指针 setter 删除；RepeatUntil owned；清槽；Sequence/Union/FocusedSeq 的 clone_ref 继承；has_expressions 穷尽 | 现有生命周期/快照/循环测试通过 |
| 2（元数据与站点，部分落地） | 已落地：站点化程序收集（消费描述符 + `site_id`）、删除扁平参数合并与旧扁平输入链、包装器 inner 站点透传、局部名表达式、常量参数静态路径（DEC-13）；待做：描述符 spec 的 `ExprSite`/`ExprEnv` 显式站点表与 SiteTable 程序表 | 站点测试、双 Switch、六类包装器内嵌表达式、局部名前向/歧义负例、常量/字段引用默认值矩阵、编译期拒绝测试 |
| 3（对象站点、循环槽位与可见性） | 引入受约束 `GetField`；RepeatUntil 声明 Element/Index 虚拟槽位并改为循环帧绑定；Switch/Probe/Checksum 对象与按名消费者迁移；作用域父链替代快照；按名读取与表达式同可见性（DEC-10）；VM 栈槽上限编译期校验 | 对象站点测试、循环 >256/非缓存对象测试、按名外层字段测试、深层表达式编译期拒绝测试；作用域测试 |
| 4（元数据派生与错误） | `has_expressions` 改为构造时元数据/`PlanSummary`；移除 `ValueKind` 通配与双路合成；L4/L5b 校验/错误带站点；覆盖测试保证每个 Node/站点登记 | 新节点/构造器漏登记即失败；错误 path/site 测试 |
| 5（性能可选） | 仅当基准显示 owned 写入成本是瓶颈时实现 `EvalView`；op 表如继续由 Python 侧生成则单表/生成校验 | 有/无 overlay 均满足安全/兼容测试；性能门槛 |

**迁移测试最低集合**：编译期拒绝同层后序/WO/不可见字段/错误站点；同名字段站点与六类包装器内嵌表达式；嵌套包装器与外层字段；`Probe.into`/`Checksum` 按名与表达式同可见性；RepeatUntil 的 Index/Element 在 >256 与非缓存对象下 parse/build；常量 `Bytes(2)` 的默认值/路径与 `Bytes(count)` 的差异；VM 栈槽上限编译期拒绝；Adapter 只读 context 不改变槽位、`Select` 候选回滚由所有权设计覆盖；GC/丢弃后无悬空；现有 parity/system 用例不回归，已知分歧登记。详细测试分层见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)。

### B.4 验证与测量记录
- 结构/行为测量（独立审视快照，不作规范常量）：表达式 VM 运行期栈槽上限为 32；40 层嵌套表达式可编译并在 parse 抛 Generic（`max_stack 41 exceeds VM_STACK_SLOTS 32`），31 层正常；`has_expressions` 为手写全变体 `match` + 节点级方法（具体计数见[架构层证据 A.4](#arch-a4)）；Python/Rust 两份 opcode 名称表；存在包装器 `&[]` 丢表达式的探针；常量 `Bytes(2)` 变为 `kw_only/default=None` 的探针为历史快照（已由常量整型参数静态化修复）。
- owned 槽位的 `set_field_at` 微基准约为 **8.5ns → 20.5ns**（引用计数成本，详见[所有权实现证据](#ownership-evidence)）；作为正确性代价接受。
- 当前测试/验收状态见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)；性能数据见[性能](performance.md)。表达式相关的新门禁（VM 编译期上限、包装器透传、常量路径、按名可见性、Context 只读/回滚）当前均未建立，属差距与路线。

<a id="ownership-evidence"></a>
## C. 所有权、GC 与 FFI 边界证据（原 docs/design/ownership-and-ffi.md 附录 A）


> 本附录不属于规范性要求；记录当前实现、差距、迁移步骤与验证/测量。实现变化时同步本附录。

### C.1 已落地基线
- owned 表达式槽位（`Option<Py<PyAny>>`，内联 16 + overflow，不截断）；`set_expr_value_raw`/`expr_value_ptr` 等裸指针 setter 已删除；`RepeatUntil` 的 Index/Element 使用 owned 写入；`inject_fields`/`take_fields`/`init_expr_values` 清空旧槽；生产包装器（`Sequence`/`Union`/`FocusedSeq`）通过 `new_child` 共享宿主 frame + locals（不复制父槽位；`new_child_inherit_expr` 仅为兼容 API/测试）；实例 dict/局部命名为单向投影 sink，候选事务以 `UndoLog` 回滚，Adapter 可见映射为 `MappingProxyType` 快照。
- `__post_init__`/Adapter 回调错误已统一分类（子类/BaseException/原因链，见 C.2、架构层证据 A.5 AR-05）；`Union::build` 已移除重复查找的 `expect`。
- 详细测试基线见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)。

### C.2 与规范正文的差距

| 差距 | 当前证据 | 目标 |
|------|----------|------|
| GC 不可见强环（历史基线） | 原实现 `CompiledSchema { root, cls: Py<PyType>, … }`；`StructNode` 另持 `cls`；`StructRefNode { cls, schema_cache: OnceLock<Py<CompiledSchema>> }`；用户类 `_construct_compiled` 强引用句柄；Adapter 节点持 bound method；无 `__traverse__`/`__clear__` 接入。**历史（独立审视失败基线）**：`gc.is_tracked(schema)==False`，动态类 weakref 经多次 `gc.collect()` 仍存活，`AlignedStruct`/含 Adapter 的类同样泄漏（架构层证据 A.5 AR-01、架构层证据 A.6.5）。**当前（已修复）**：计划以 `WeakClass` 弱引用类并实现 `__traverse__`，类可回收；仅持 schema 而类已回收时抛 `UnresolvedReferenceError`；无 `__clear__`（见 AR-01） | FR-OWN-05/06：计划不持类、句柄弱引用/入口类令牌、`SchemaResolver` 弱缓存；必要时 GC 协议；CI weakref 门禁（DEC-17） |
| Context 双权威/实例耦合（历史基线，已修复） | 原实现 Context 的 `fields: Option<Bound<'py, PyDict>>`；StructNode parse 用 `inject_fields` 借用实例 dict；表达式 owned 槽位与 dict 可合法分叉；Adapter context 在无表达式/parse/build 三路径分别是 `None`、实例 `__dict__`、独立 dict；后序回调写 `a=99` 时实例为 99 而 `Bytes(a)` 仍读旧槽位；`Select` 失败候选不回滚 Context、实例与表达式值可不一致；包装器子 Context 的按名读取看不到外层字段（`src/context.rs`、`src/nodes/struct_node.rs`、`select.rs` 等；架构层证据 A.5 AR-08/09/10、架构层证据 A.6.5） | FR-OWN-02/03/14：owned 槽位权威、只读投影、Adapter context 单形态、候选回滚（槽位+流+投影）、按名与表达式同可见性（DEC-10） |
| 错误分类只在部分回调点/按精确类（历史基线，已修复：统一 `call_user`/`normalize` 边界与分类表） | 原实现仅 `adapter_callback.rs` 与 `struct_node.rs` 的 `__post_init__` 调用 `classify_user_pyerr`，且按精确类对象指针比较；`checksum.rs`、`named_tuple.rs`、`enum_node.rs`、`hex.rs` 等直接 `map_err`；`From<PyErr>` 把非精确控制流异常降为 Generic。独立探针：`ExplicitError` 子类在 Select 被吞/在 `__post_init__` 被包；`KeyboardInterrupt` 被吞/包；普通异常 `__cause__ is None`；hashfunc 抛 `CancelParsing` 变成 `ChecksumError`；`Select`/`Peek` 把除精确 Explicit 外的所有错误（含 Program/Control/Host）当候选失败（架构层证据 A.5 AR-05/06） | FR-OWN-08/09/13：所有回调经 `call_user`；`isinstance` 子类、BaseException 直通、cause、错误分类学、只重试 DataMismatch、`SelectError` 默认 base message/path/类别（DEC-06/09） |
| `Select` 回滚/Context 形态（历史基线，已修复） | 原实现候选失败只恢复流位置、不回滚 dict/槽位；Adapter context 三形态与只读/写穿契约不一致 | FR-OWN-03/14：Context 单权威/投影、单向上下文回滚（DEC-10）；AC-OWN-11/12 |
| EvalView 尚未实现 | owned 槽位已落地且安全；无 overlay 类型；包装器已共享宿主 frame + locals（不复制父槽位） | FR-OWN-04：可选 overlay（显式父环境/循环虚拟槽位见表达式证据） |
| 类型前向引用/lazy 与导入 | `compile_schema` 生产路径不产生 `UnresolvedReference`，公开语法没有前向引用入口；lazy 桩/`_retry_compile` 只用 `_cached_descriptors` 重跑并被 monkeypatch 测试；扩展缺失时在深栈以 `ConstructError` 失败（不是可操作 `ImportError`），`__init__.py`/`_mixin.py` 多处 `try/except ImportError` 实际未提供降级路径，`__all__` 未校验（架构层证据 A.5 AR-04/AR-11、架构层证据 A.6.5） | FR-OWN-11 扩展硬依赖/fail-fast；类型前向引用按 DEC-11 待决策（不把 lazy 当目标；不支持则删机制并修文档） |
| 模块与缓存边（当前） | `schema.rs` 构造 `ExecutionPlan`/唯一 `CompiledSchema` owner；`resolver.rs` 持弱条目（`WeakClass` + `Weak<ExecutionPlan>`）并按 epoch 快路径/全量校验解析；`StructRefNode` 不再读 `cls._construct_compiled` 或持 `OnceLock`，parse/build/sizeof 统一经 resolver；仓库发布写点调用 `publish_schema`/`unpublish_schema` | FR-OWN-05/06：计划/解析器/运行时分层；解析通过 `SchemaResolver`，不通过用户类属性 |
| `sizeof`/质量门禁 | 历史：`Construct::sizeof` 无 Python 令牌、StructRef 恒 Err（已修复，见 AR-14；公共 API 仍不开放）；审视时 CI 无性能/GC/异常穿透门禁且无弱引用/子类/KBI 用例。当前：`gates.yml` 已有 boundary-gate 与 P0 回归（GC weakref、声明协议、EnumInteger 单源、常量参数），错误边界参数化测试（子类/KBI/cause）随全量 `python-tests` 运行；计划共享/并发/重入与共享计划 GC 门禁已加入（仅 GIL 约束，随全量 pytest）；性能门禁脚本 `bench/perf_gate.py` 已落地但 CI 阻断 job 未激活；具名异常边界 step 已加入 `gates.yml`；parity 分歧见唯一登记表（架构层证据 A.5 AR-14/AR-18） | FR-OWN-15（DEC-15）；DEC-17 自动门禁与 QA/AC；当前缺口见架构层证据 A.4/A.5 |

### C.3 迁移步骤与出口标准

| 阶段 | 内容 | 出口标准 |
|------|------|----------|
| A 安全与语义（进行中；owned 槽已落地） | owned 槽位保持；统一 `call_user` 并建立错误分类学（isinstance 子类、BaseException 直通、cause、Select/Peek 只重试 DataMismatch）；打破 GC 环并补弱引用门禁（GC 环已拆、弱引用回归已建；CI 门禁待建）；Context 单权威/只读投影/候选回滚；迁移所有回调点；消除用户数据触发的 `expect`/panic；按 DEC-17 建门禁 | GC weakref、参数化异常穿透、Context 回滚/一致性门禁通过并进入 CI；不变量测试通过；无性能明显回退；架构层证据 A.5/A.6 失败基线转绿 |
| B 计划/类生命周期与接口 | `CompiledSchema`/`StructNode` 类所有权解耦（入口类令牌/弱引用）；Context 不再长期借用实例 dict；`SchemaResolver` 规划；`sizeof` 带 GIL 或 plan 级大小（DEC-15，已落地；公共 API 仍不开放）；扩展导入 fail-fast；类型前向引用按 DEC-11 决策（不支持则删 lazy 机制，支持则先定义语法与单管线 AC） | 动态类弱引用可回收；嵌套解析正确；类型前向引用行为符合决策；`sizeof`/导入 AC 通过；热路径无类属性查询；旧路径删除 |
| C 资源与性能深化 | 可选 `EvalView`（若基准支持）；`Arc<ExecutionPlan>` 共享与 `SchemaResolver` 已落地；`StructRefNode` 已删除 `OnceLock`/旧 `root_cache`；按 DEC-17 建立稳定性能/GC/并发门禁 | 性能门槛通过（执行计划共享 A/B raw +4.00%/public +2.11%、classdef +0.92%；入口令牌 A/B raw +2.97%/public +3.15%；均为作者本地 A/B，独立 perf 未签/待复测）；无 GC 泄漏；并发/重入与共享计划 GC 门禁已加入（仅 GIL 约束）；不引入新的借用逃逸路径 |

**主要风险**：owned 槽位/回滚的引用计数或复制成本（以正确性优先，仅当基准支持时做 `EvalView`，overlay 不得逃逸；候选回滚按失败路径成本设计）；`__clear__` 与共享计划的清理语义（优先拆环/弱引用；必须 GC 时明确边界并测试多持有者）；错误语义按 DEC-06/09 收敛会改变既有行为/上游差异，必须 API 评审与 parity 登记；类型前向引用在 DEC-11 决策前不得当承诺；fail-fast 导入是契约变化，需要 API/安装文档说明（见[验收标准](acceptance-criteria.md)）。

### C.4 验证与测量记录
- owned 槽位落地后 `set_field_at` 微基准约为 **8.5ns → 20.5ns**（引用计数成本）；该成本作为正确性代价接受，`EvalView` 不在该轮范围，后续按基准再评估。
- 独立审视失败基线（非规范，详见架构层证据 A.6.5）：动态类 weakref 经多次 `gc.collect()` 仍存活，`AlignedStruct` 200/200、含 Adapter 50/50 泄漏；`ExplicitError` 子类/`KeyboardInterrupt` 在 Select 被吞；`KeyboardInterrupt` 在字段根/`__post_init__` 被包成 Generic；普通异常包装后 `__cause__ is None`；hashfunc 的 `CancelParsing` 变为 `ChecksumError`；Adapter context 三形态；Select 失败候选导致 `x=99` 而槽位/尾部长度仍为 7；`sizeof`/StructRef 恒 Err。
- 当前测试/验收状态见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)；性能数据/复现见[性能](performance.md)与[基准套件](../bench/README.md)。上述失败基线尚无对应自动门禁/用例，是 DEC-17 的差距项。

<a id="descriptors-evidence"></a>
## D. 描述符与可扩展性证据（原 docs/design/descriptors-and-extensibility.md 附录 A）


> 本附录不属于规范性要求；记录当前实现、差距、迁移步骤与验证/测量。实现变化时同步本附录。

### D.1 已落地基线
- `Node::has_expressions`/`has_context_consumer`/`needs_frame` 树扫描、`ValueKind::classify`、`try_eval_simple_cmp` 已删除；`NodeMeta`/`PlanSummary`/claims 与单一 op 表、`ExprEnv` 站点程序/局部名已落地；`Sequence`/`Union`/`FocusedSeq` 可读取外层字段。
- `_descriptors` ↔ `_conditional` 的循环导入已通过移动 `Renamed` 解除；`__post_init__`/Adapter 的错误分类已有参考实现；owned 表达式槽位已落地（详见[所有权实现证据](#ownership-evidence)）。
- `ConstructorSpec`/`ConstructorId` 注册表已落地（60 条、全 builder），builder 已按族拆分（`family_c1..c4`/`family_struct`/`shared`），`pilot` 与 `compile/mod.rs` 的 builder 已移除；`SiteTable`/站点程序/局部名/`NodeMeta`/`PlanSummary`/claims 与单一 op 表已落地；R-a..R-e 动态与静态门禁、R-g（`CompiledSchema {` 仅 `new_owner` 函数体）已启用；Python 描述符按 10 族迁入 `constructors/`，旧 `_descriptors`/`_conditional`/`_adapters` 兼容重导出，模块图/导入顺序门禁启用；不可变 `ExecutionPlan`、唯一 owner `CompiledSchema` 句柄、`SchemaResolver`（弱解析/epoch/prune/地址复用）与 StructRef 去 `OnceLock` 已落地；入口令牌、发布/重编译事务、并发/重入与共享计划 GC 门禁已落地（仅 GIL 约束）；仍待：`_EXPR_SLOT_NAMES` 收集器镜像清理与独立 perf 复测。常量参数、声明协议、内部类型单一 identity、描述符独立调用拒绝均已落地。

### D.2 与规范正文的差距

| 差距 | 当前实现（已核实） | 目标 |
|------|--------------------|------|
| 无单一注册表（历史基线，已修复） | 原实现按 Python 简单类名字符串分派（4 个 Rust pyclass 走 `extract`）、以 `hasattr`/`_decode/_encode` 做 duck typing、同名类可被劫持。当前：按 `ConstructorId` 注册表分派（60 条全 builder），Adapter 以 `__constructor_id__` 识别，StructRef 按 PyType MRO 身份（`tests/unit/test_constructor_registry.py`）；`_descriptors`/`_conditional`/`_mixin` 分散定义仍在 | `ConstructorId`/`ConstructorSpec` 注册表 + 族 builder；类名仅作元数据；描述符按族拆分、旧路径重导出 |
| 编译分派集中且庞大（已修复） | 族 builder 已拆至 `src/constructors/family_*`；`pilot` 已删除；`build_node_from_descriptor`/legacy builder 已删；`compile/mod.rs` 478 行，入口只做校验/字段循环/constructor 分派/Plan/claims；`Node::Struct`/`StructRef` 经 family helper；R-d（compile/constructors 名称分派与 Descriptor extract）与 R-e（family-only Node 构造，allow=0）门禁启用；`compile/tests.rs` 测试保持。 | 按族拆分，入口只做校验/调度/汇总 |
| 表达式收集靠协议猜测（部分已修复） | 已修复：扁平 `{param: ops}`/同名合并删除（站点程序）、包装器 inner 站点保留、单一 op 表由 `op_table.rs`/`_ops.py` 驱动、Python 描述符按 10 族迁入 `constructors/` 并保留兼容重导出；仍存在：Python 收集器 `_expr_params`/`_EXPR_SLOT_NAMES` 镜像 | `ExprSiteSpec`/`ChildSlotSpec` 显式声明；站点唯一；包装器按 spec 透传；单一 op 表/生成校验 |
| 节点元数据镜像（主要已修复） | 已删除 `Node::has_expressions`/`has_context_consumer`/`needs_frame` 树扫描、`ValueKind::classify`、`try_eval_simple_cmp`；`NodeMeta`/`PlanSummary`/claims 与单一 op 表已落地，`InitDefault` 使用命名标签，`ExceptionClasses` 已改为 `ErrorClass`/`ERROR_CLASS_SPECS` 单表（AC-DESC-10）。历史基线：`compile_schema` 曾按 `expr_programs` 与树扫描合成并调用 `classify`（已删除）；仍存在：Python 侧收集器镜像 | builder 产出 `NodeMeta`；`PlanSummary`/`ValuePolicy` 从 spec 派生；语义性 `_` 分支/镜像消失 |
| 新构造器成本高（部分已修复） | 当前：新增构造器需在 Python 描述符声明 `__constructor_id__`、注册 `ConstructorSpec` + 族 builder、节点与测试；`NodeMeta`/`PlanSummary`/`InitDefault`/op 表已从声明/构造派生，节点 `has_expressions` 与 `classify` 已删除；仍需同步 Python 收集器 `_EXPR_SLOT_NAMES`（Python 侧收集器镜像待清理）；历史基线：从现有构造器反推、跨多处同步点（测量见 D.4） | 按 7.7 清单只改“声明 + 族 builder + 节点 + 门面 + 测试”；不改全局镜像 |
| 覆盖测试部分缺失 | 已有：`tests/unit/test_constructor_registry.py` 的 60 条 ID ↔ spec 双向覆盖与各 family 覆盖；尚缺“注册表 ↔ 节点 ↔ op”全链覆盖与按公开构造器枚举的冒烟测试 | 先建立这些覆盖；新增项漏登记即失败 |
| 模块导入的隐性依赖 | `_descriptors` ↔ `_conditional` 循环已解；但描述符类仍分散在多个模块，加载顺序与 `__all__` 需要人工保持同步 | 注册/导出从清单派生或校验；模块只做门面分组，不再决定协议 |
| 类型前向引用/lazy | `compile_schema` 生产路径不产生 `UnresolvedReference`；公开语法无前向引用入口；lazy 桩/`_retry_compile` 只用 `_cached_descriptors` 重跑且测试靠 monkeypatch；`__init__.py` 多处 `try/except ImportError` 不构成真实降级，扩展缺失在深栈以 `ConstructError` 失败 | DEC-11 先决策；不支持则删机制/测试并修文档，支持则先定义语法与单管线 AC；扩展按 DEC-08 fail-fast |
| 常量参数副作用（已修复，常量整型参数静态化） | 历史基线见架构层证据 A.5 AR-16；当前 `Bytes(2)` 等静态长度/计数为静态路径、字段 Required，spec 表达式型参数保留 `Const` 站点 | FR-DESC-13/DEC-13：常量参数为静态路径，不是 `ExprSite`，不改变默认值/表达式路径 |
| 声明协议缺口（已修复，声明协议校验） | 历史基线见架构层证据 A.5 AR-13；当前缺 `@dataclass` 在首次 parse/build 拒绝，`InitVar`/带必需参数 `__post_init__`/`slots=True` 在类定义期拒绝 | FR-DESC-14/DEC-14：编译或首次使用前校验并明确拒绝；parse 只调用无参 `__post_init__` |
| 内部类型重复（已修复，内部类型单源化） | 历史基线见架构层证据 A.5 AR-15；当前 `_internals` 单一定义、`_descriptors` 重导出，identity 相同 | FR-DESC-15：单一类型定义/identity；映射与文档一致 |
| 独立执行语义 | 描述符/Adapter 无完整独立 `parse`/`build` 上下文；历史 docstring/示例给出不存在的 `d.parse()`；API 文档限制独立调用；嵌入 Struct 才可用 | FR-DESC-16/DEC-12：本基线明确不支持独立调用，清理 docstring/示例/错误信息，统一到 StructMixin + 嵌入 Adapter |

### D.3 迁移步骤与出口标准

1. **盘点与防漂移先行（不改行为）**：把当前隐式的描述符 → builder → Node 关系整理成机读清单（可先放测试辅助）；建立注册表双向覆盖测试、`__all__` 覆盖测试、op 名称一致性测试。此时旧分派仍是执行路径；清单只让“新增/漏接”可测。
2. **并行引入 ConstructorId/ConstructorSpec**——已落地：注册表 60 条全 builder，旧类名/`extract` 分支与整个 `match` 已删除，无回落路径。
3. **表达式元数据接入**——Rust 站点程序/局部名/`ExprEnv` 读取已落地；Python `constructors/` 10 族与兼容重导出已落地，模块图门禁启用；仍待 `_expr_params`/`_EXPR_SLOT_NAMES` 收集器镜像清理；与[表达式设计](design/expressions.md)的 `ExprEnv` 迁移协同（站点优先、作用域其次）。
4. **派生元数据取代镜像**——已落地：`NodeMeta`/`PlanSummary`/claims 单一来源，`has_expressions`/`has_context_consumer`/`needs_frame` 树扫描与 `ValueKind::classify` 删除，`SequenceField` 显式 `ValueKind`，`InitDefault` 命名标签，`ExceptionClasses`/`ErrorClass` 单表。
5. **拆分 `src/compile/mod.rs` 与 Python 描述符模块**——Rust 已拆：`compile/mod.rs` 入口/字段/Plan/claims（478 行）、`expr_load.rs`/`sites.rs` 与 `constructors/family_*`/`family_struct`/`shared`；`pilot` 删除、`Node::Struct`/`StructRef` 经 family helper；Python 描述符已按 10 族迁入 `constructors/`，`_descriptors.py`/`_conditional.py`/`_adapters.py` 兼容重导出，模块图/导入顺序门禁已启用；公共 API/错误字段/站点信息保持不变。
6. **单一 op 表/可选 codegen**——已落地：`src/expr/op_table.rs` 为唯一 `OpSpec` 表（23 运行期 op + compile-only GetLoop），名称/arity/stack_effect/type rule/对象栈 eval 均由表驱动，Python `_ops.py` 经 `op_table()` 取表；不再有手写第二名称表/第二解析器；`try_eval_simple_cmp` 已删（U1 比较快路径共享 `compare_ints`，If/StopIf 相对基线 ≤+2%）。
7. **类型前向引用、单管线与 fail-fast 导入**：按 DEC-11 先决策（不支持则删除 lazy 桩/测试并修文档，支持则先定义语法与单管线 AC）；扩展/异常类初始化失败在导入时明确报错（与[所有权设计](design/ownership-and-ffi.md)协同）。
8. **常量参数、声明协议、内部类型与独立调用**：按 DEC-13 将常量整型参数改为静态路径（不建站点、不改默认值）——已落地（常量整型参数静态化）；按 DEC-14 加 `@dataclass`/`InitVar`/`__post_init__`/slots 校验——已落地（声明协议校验）；按 FR-DESC-15 单源化 `EnumInteger*` 等内部类型——已落地（内部类型单源化）；按 DEC-12 明确不支持独立调用并清理 docstring/示例——待做。
9. **门禁与覆盖**：DEC-17 的注册表/站点/声明/默认值/独立调用覆盖测试与错误映射测试必须在 CI 执行；未建立门禁不算验证（见[验收标准](acceptance-criteria.md)）。

**顺序与依赖**：第 1 步可立即做；第 2–4 步依赖[所有权设计](design/ownership-and-ffi.md)的阶段 A（错误边界与槽位所有权稳定）；第 5 步是纯结构重构，可与前几步并行但不要跨越未迁移族；第 6–9 步分别服务表达式、导入契约、声明/常量与治理。DEC-11/12/13/14 的决策/变更须先评审再实现；每阶段出口是覆盖测试 + 现有 parity/system 测试 + 基准无回退；测试导航见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)。

### D.4 验证与测量记录
- 结构/行为测量（**修复前历史快照**，不作规范常量）：描述符类 59 个（55 个 Python 类 + 4 个 Rust pyclass）；`_descriptors.py` 内 48 个 `*Descriptor` 类；`compile.rs` 约 7,896 行（含内嵌测试；现为 `src/compile/mod.rs` + `src/compile/tests.rs`）；`Node` 61 个变体；`Node::has_expressions` 为 61 臂全变体 match + 24 个节点级方法（加汇总共 25 个实现）；`ConstructError` 34 个变体；新增带表达式构造器的经验改动面约 7–9 个文件/十余处同步点；`src/compile/mod.rs` 4 个 `extract` 分支 + 55 个类名字符串分支。当前 Rust：`compile/mod.rs` 约 478 行、builder 全部在 `constructors/family_*`、pilot 已删、R-d/R-e 门禁启用。
- 独立审视探针（历史失败基线；前四项已由声明协议校验、常量整型参数静态化与内部类型单源化修复，GC 由最小 GC 生命周期修复，见 A.5 各 AR 当前状态）：原 `Bytes(2)` 字段为 `kw_only=True, default=None`；缺 `@dataclass` 仍可编译/parse/build；`InitVar` + 带参 `__post_init__` 在 parse 抛 TypeError；`_internals.EnumIntegerString` 与 `_descriptors` 使用类型 `is` 为假；`Select/Enum/FocusedSeq/Hex(...).parse` 无独立执行（仍成立）；类型前向引用只有在手工篡改类属性/monkeypatch 时才出现 `UnresolvedReference`；错误分类/GC/Context 证据见[架构层证据 A.5](#arch-a5) / [A.6](#arch-a6)。
- 当前测试/验收状态见[测试策略](testing.md)与[验收标准](acceptance-criteria.md)；owned 槽位微基准 `set_field_at` 约 8.5ns → 20.5ns 的记录见[所有权实现证据](#ownership-evidence)。性能数据见[性能](performance.md)与[基准套件](../bench/README.md)。声明协议、常量参数、内部类型 identity、GC 回收的回归测试已建立（`tests/unit/test_declaration_protocol.py`、`tests/integration/test_constant_int_params.py`、`tests/unit/test_enum_integer_identity.py`、`tests/unit/test_gc_class_reclamation.py`）；注册表覆盖测试已建；性能门禁脚本 `bench/perf_gate.py` 已落地、CI 阻断 job 未激活；GC/异常门禁见 A.5 AR-18，属差距与路线。
- 当前验证基线（最近一次本地复核）：`pytest` **2343 passed / 15 skipped**；`cargo test --release --locked` **1518 passed**（1 ignored bench、1 ignored doctest）；`scripts/check_boundary.py` **0 violations / 7 allowlisted**（R-a4、R-b1、R-d2、R-e0；R-g clean）；`cargo fmt --check` 与 `cargo clippy --release --locked --all-targets -- -D warnings` 通过；手动性能对照见 D.5。历史快照：早期错误边界改造后 `pytest` 1840 passed / 8 skipped、`cargo` 1456 passed；改造前 `pytest` 1429 passed / 8 skipped、`cargo` 1449 passed；更早 `pytest` 1854/8、cargo 1455–1456 与 gate 0/2 亦为历史快照。这些数字是验证快照，不是规范常量。

### D.5 阶段 A 性能证据（手动对照，非门禁）

- 对照：基线 `f194b56`（GC 生命周期/声明协议/常量参数/错误边界/Context 事务改造前）→ 最终验证提交 `3fa1f18`；i7-14700F 绑 P 核、CPython 3.13.17、release；修复版 harness、34 用例、16 轮交错、每轮新进程，MAD ≤1.0%、漂移 ≤1.7%。完整数据、口径与成本分类见[性能](performance.md)“阶段 A 性能回归对照”。
- 更正：此前报告的“扁平 10–100 字段 Struct ≈ +17%”系 harness 延迟绑定 bug（实际测到 `StreamError` 错误路径），已撤回；修正后 flat10 +0.7%、flat100 −0.7%。
- 结论：同语义普通路径 −3.5%～+6.3%，CI 上限全部 ≤1.07，点值 ≤1.05 达标 9/13（其余 4 项为 +16–22 ns 固定开销：WeakClass 升级、If/Aligned frame、build 入口）；旧“深层嵌套 1.12–1.13 / 每层 +54 ns”读数在最终提交上不再成立（nested_5x2 1.000、nested_2x5 1.011）。
- 新语义成本单列：Adapter 只读快照每回调 +97–134 ns（adapter 1.312、expr+adapter 1.225、3 Adapter 1.437；按每回调绝对成本评价/记录，不按比值，当前尚无自动阈值/CI 阻断门禁）；Select 试错 ≤1.055（默认无候选链，旧“Select 全失败 2.7–2.9× 候选链成本”已随候选链删除而消失）；协议归一化 IntEnum 1.34×、int 子类 1.66×、生成器 1.39×、Enum 成员 build +130 ns/字段；错误路径 type mismatch 0.918、stream 1.22、adapter 异常 1.27、int 越界 1.14、数组短 1.06；bytes-like build 0.90–0.92、bytearray parse 0.495 为改善。
- 状态：CI 性能回归阻断门禁仍未建立（AR-18）；原始结果文件在本地 `bench/results/`，不入库。

## E. 使用与维护规则（非规范）

- 先读目标文档（架构/设计）；本证据只用于评估实现与目标的差距、迁移顺序和验证缺口，不能反推规范。目标文档变更后再同步本文；不得用本文的现状描述替代 DEC/评审。
- 证据里出现的 AR/G-ARCH/源码符号/探针与测量都是实现的证据标签，不是规范性需求编号；目标需求编号见架构与设计正文。
- 本文含独立审视/复核的失败基线和未验证项；这些不是已修复证明。持续自动门禁、第三方认证与实现一致性仍未验证时，必须保留“未验证/失败/待评估”的状态。
- 迁移以架构/设计的 DEC、阶段与验收标准为准；完成一批实现/测试后更新对应证据和状态，而不是修改目标文档来迁就实现。
