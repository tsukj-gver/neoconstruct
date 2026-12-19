# 架构整改 Backlog（目标 → 实现）

> **非规范规划文档。** 目标规范在 [architecture.md](architecture.md) 与三篇[特性设计](design/expressions.md)；当前差距与证据在 [architecture-evidence.md](architecture-evidence.md)；验证方法见 [testing.md](testing.md) 与 [acceptance-criteria.md](acceptance-criteria.md)。本页只把差距变成可执行、可验收的工作项，不新增或改变规范。

- **目标基线**：architecture v2.7（目标架构）；`AR-01–AR-22` 为 evidence 的差距编号。
- **已落地基线**：owned 表达式槽位（见 evidence A.1）；不在本清单重复领取。
- **Backlog 编号**：`BL-xx` 仅用于本清单；`AR-xx` 是证据，`DEC/FR/AC` 是规范与验收；不要把 BL 当作规范 ID。

## 维护约定

- **状态**：`TODO` 未开始；`IN PROGRESS` 进行中；`BLOCKED` 等待决策/依赖；`DONE` 完成（须更新 evidence 并通过 AC）。
- **完成定义**：对应 AC 通过并进入自动测试（或明确的人工审查）；[architecture-evidence.md](architecture-evidence.md) 的 AR 状态/证据更新；不得只改文档不改实现。
- **目标不变**：实现按本文目标做；如果目标本身要改，先走 DEC/评审修改目标文档，再刷新 evidence。
- **Issue 策略**：短期（预计一两个版本内可处理）只在本页跟踪；长期/跨版本重构或需要产品决策的项，才建 GitHub issue。Issue 是长期跟踪，不代替规范或验收。
- **优先级**：P0 = 安全/语义正确性；P1 = 单一元数据/扩展性/显式契约；P2 = 结构深化/性能/ABI（长期）。

## 阶段总览

| 阶段 | 目标 | 工作项 | 出口 |
|------|------|--------|------|
| **A 安全与语义保真（P0）** | 先消除内存安全/公开语义/状态一致性的缺陷，并建立能阻断回归的门禁 | BL-01、BL-02、BL-03、BL-04 | GC weakref、异常穿透、Context 回滚/一致性测试通过并进入 CI；失败基线转绿；性能不明显退化 |
| **B 单一元数据与接口（P1）** | 消除类名/属性猜测与手写镜像；表达式站点化；声明/扩展契约清理 | BL-05、BL-06、BL-07、BL-08、BL-09 | 新增构造器/op 不再改全局镜像；覆盖/穷举测试建立；AC-DESC/AC-EXPR 对应项通过 |
| **C 结构与性能深化（P2 / 长期）** | 独立不可变计划、解析器、长期生命周期与 ABI 策略 | BL-10、BL-11 | 计划/类生命周期可证明；共享/回收测试通过；ABI 升级/策略有 DEC 与矩阵 |
| **决策（长期）** | 决定是否支持类型前向引用/lazy 机制 | BL-12 | DEC-11 更新；代码/测试/文档与决策一致 |

## 工作项总览

| ID | 工作项 | 优先级 | 阶段 | 状态 | 证据（AR） | 主要规范依据 | 跟踪 |
|----|--------|--------|------|------|------------|--------------|------|
| BL-01 | 建立质量门禁与失败基线回归 | P0 | A | TODO | AR-18 | DEC-17；QA-01/02/03/05/06；AC-ARCH-03/04/07/08/09 | 本页清单 |
| BL-02 | GC 生命周期：计划不持用户类强引用、弱引用/解析器、可回收 | P0 | A | TODO | AR-01、AR-21 | DEC-05；FR-OWN-05/06；AC-OWN-01；AC-ARCH-03 | 本页清单 |
| BL-03 | 统一用户回调边界与错误分类学，收口 L7 宿主适配 | P0 | A | TODO | AR-05、AR-06、AR-11 | DEC-06/09；FR-OWN-08/09/13；AC-OWN-05/06/13；AC-ARCH-04 | 本页清单 |
| BL-04 | Context 单权威、只读投影、候选回滚与父环境可见性 | P0 | A | TODO | AR-08、AR-09、AR-10 | DEC-10；FR-OWN-03/14；FR-EXPR-07/14；AC-OWN-03/11/12；AC-EXPR-13；AC-ARCH-10 | 本页清单 |
| BL-05 | 声明协议、常量参数与内部类型单源 | P1 | B | TODO | AR-13、AR-15、AR-16 | DEC-13/14/07；FR-DESC-13/14/15；FR-EXPR-13；AC-EXPR-12；AC-DESC-13/14/15 | 本页清单 |
| BL-06 | 扩展/实例接口收口：Adapter 独立调用、`sizeof`、导入与导出 | P1 | B | TODO | AR-14、AR-17、AR-22 | DEC-08/12/15；FR-OWN-11/15；FR-DESC-16；AC-OWN-08/14；AC-DESC-16 | 本页清单 |
| BL-07 | ConstructorSpec 注册表与 ID 分派 | P1 | B | TODO | AR-02、AR-21 | DEC-03；FR-DESC-01/02/03/04/05/10/11；AC-DESC-01/02/03/04/05/10/11 | GitHub issue（长期） |
| BL-08 | 表达式站点、显式作用域与 VM 资源校验 | P1 | B | TODO | AR-03、AR-07、AR-10、AR-12 | DEC-04；FR-EXPR-03/04/05/07/09/11/14/15；AC-EXPR-03/08/09/13/14/15 | GitHub issue（长期） |
| BL-09 | 元数据单源、单一 op 表、编译与描述符分族 | P1 | B | TODO | AR-07、AR-21 | DEC-07；FR-DESC-06/07/08/09/10；FR-EXPR-11；AC-DESC-06/07/08/09/10；AC-EXPR-08 | GitHub issue（长期） |
| BL-10 | 完整 ExecutionPlan / SchemaResolver / 共享计划生命周期 | P2 | C | TODO | AR-01、AR-21 | DEC-01/05；FR-OWN-05/06；AC-OWN-01/09；AC-ARCH-03 | GitHub issue（长期） |
| BL-11 | CPython ABI / PyO3 / Python 版本策略 | P2 | C | TODO（待评估） | AR-20 | DEC-16；C-01；QA-08 | GitHub issue（长期） |
| BL-12 | 类型前向引用/lazy 机制产品决策 | P1（决策） | 决策 | BLOCKED（待 DEC-11） | AR-04 | DEC-11；FR-DESC-12；AC-DESC-12 | GitHub issue（长期） |

## 详细工作项

### BL-01 建立质量门禁与失败基线回归（P0 · 阶段 A）
- **目标**：把已确认的失败基线转成自动测试/CI 门禁，先用红→绿证明修复，不再依赖手工探针或“测试文档里写了”。
- **证据**：AR-18；同时承接 AR-01/05/06/08/09/12/13/16 的回归用例。
- **规范依据**：DEC-17；QA-01/02/03/05/06；AC-ARCH-03/04/07/08/09；AC-OWN-01/05/06/11/13；AC-EXPR-14；AC-DESC-14。
- **工作**：GC weakref 回归；回调异常参数化（`ExplicitError`/`CancelParsing` 子类、`BaseException`、cause、`Select`/`Peek` 候选链）；Context 快照/回滚/可见性；VM 32 槽编译期拒绝；声明协议/常量参数负例；bench CI/nightly 预算与已知 parity 分歧登记。
- **验收**：上述门禁存在于 CI（或明确的 nightly/人工步骤），在修复前失败、修复后通过；缺失门禁必须在 evidence 中列明；不得用“引用测试文档”代替通过证据。
- **依赖 / 并行**：与方法项 BL-02/03/04 并行；BL-02/03/04 完成的定义包括对应门禁通过。

### BL-02 GC 生命周期与计划/类解耦（P0 · 阶段 A）
- **目标**：删除用户类与编译计划之间的 GC 不可见强引用环；动态定义/丢弃的结构类可被回收。
- **证据**：AR-01（当前 weakref 经多次 `gc.collect()` 仍存活；`AlignedStruct`/含 Adapter 的类也泄漏）；AR-21 的 `schema ↔ nodes(struct_ref)` 耦合。
- **规范依据**：DEC-05；FR-OWN-05/06；AC-OWN-01；AC-ARCH-03；NFR-OWN-02；QA-03。
- **工作**：消除 `CompiledSchema`/`StructNode`/`StructRef` 的不必要强类引用；类→句柄强、句柄→类弱或入口类令牌；`SchemaResolver` 弱解析/可清理缓存；共享不可变计划不参与危险 `__clear__`；仅在无法拆环时实现 GC 协议。
- **验收**：AC-OWN-01 覆盖动态类、`AlignedStruct`、含 Adapter/嵌套 `StructRef` 的类；多次 `gc.collect()` 后弱引用失效；无泄漏回归；计划共享语义不被破坏。
- **依赖**：BL-01 的回归；完整计划/解析器结构见 BL-10。

### BL-03 统一用户回调边界与错误分类学（P0 · 阶段 A）
- **目标**：所有用户 Python 回调经统一 `call_user`；错误分类、控制流保真、原因链可诊断；把散落的 CPython/回调访问收口到 L7。
- **证据**：AR-05（精确类指针、子类失语义、`KeyboardInterrupt` 被吞/包装、`__cause__` 丢失）；AR-06（`Select`/`Peek` 吞程序错误、无候选链）；AR-11（L7 仅部分隔离）。
- **规范依据**：DEC-06/09；FR-OWN-08/09/13；AC-OWN-05/06/13；AC-ARCH-04。
- **工作**：唯一 `call_user(py, site, path, f)`；DataMismatch/Program/Control/Host/User 分类表；`isinstance`/子类语义识别 `ExplicitError`/`CancelParsing`；`BaseException` 原样传播；普通异常带 `CallSite`/path 并保留 `__cause__`；`Select`/`Peek` 仅对 DataMismatch 重试，`SelectError` 带候选错误链；把节点内散落的 CPython 调用/局部 `map_err` 收口到 L7 并建 allowlist。
- **验收**：AC-OWN-05/06/13 参数化门禁通过；新增回调点遗漏分类会被覆盖测试/审查发现；L7 互操作清单与 allowlist 更新。

### BL-04 Context 单权威、只读投影、回滚与可见性（P0 · 阶段 A）
- **目标**：消除“实例 dict / 表达式槽位双权威”；回调 context 形态一致且只读；候选失败事务化；按名读取与表达式同可见性。
- **证据**：AR-08（三形态、快照与 dict 分叉）；AR-09（`Select` 不回滚 Context，`x=99` 与槽位 7 矛盾）；AR-10（子 Context 按名读不到外层字段）。
- **规范依据**：DEC-10；FR-OWN-03/14；FR-EXPR-07/14；AC-OWN-03/11/12；AC-EXPR-13；AC-ARCH-10。
- **工作**：owned 槽位唯一权威，可见 dict 为只读投影；Adapter context 统一形态；候选失败回滚 Stream + Context（槽位/投影）；`Probe.into`/`Checksum` 按名读取沿父环境，与表达式一致。
- **验收**：AC-OWN-03/11/12、AC-EXPR-13 与 AC-ARCH-10 通过；与上游 construct 的 `context` 行为差异进入 parity 登记与 API/限制文档。

### BL-05 声明协议、常量参数与内部类型单源（P1 · 阶段 B）
- **目标**：声明错误在编译期/首次使用前明确暴露；常量整型参数不变成表达式站点；同一内部类型只有一处定义。
- **证据**：AR-13（缺 `@dataclass` 静默可编译、`InitVar`/带参 `__post_init__` 运行期才错）；AR-15（`EnumInteger*` 双定义）；AR-16（`Bytes(2)` 被当 `Const` 程序，`kw_only/default=None`）。
- **规范依据**：DEC-13/14/07；FR-DESC-13/14/15；FR-EXPR-13；AC-EXPR-12；AC-DESC-13/14/15。
- **工作**：声明协议校验（`@dataclass`、`InitVar`、带参 `__post_init__`、`slots=True`）；常量整型参数走静态参数路径（不生成 `ExprProgram`、不置 `uses_expr`、不改默认值）；统一 `EnumInteger`/`EnumIntegerString` 定义并保持导入 identity。
- **验收**：AC-EXPR-12、AC-DESC-13/14/15 通过；相关负例与默认值矩阵进入测试。

### BL-06 扩展/实例接口收口：Adapter、`sizeof`、导入与导出（P1 · 阶段 B）
- **目标**：公开扩展/实例接口与目标一致；不再存在描述符独立调用的模糊承诺；`sizeof` 语义自洽；导入 fail-fast，导出可验证。
- **证据**：AR-14（`sizeof` 无 GIL、嵌套恒 Err、无公共 API）；AR-17（Adapter 独立/嵌入双语义）；AR-22（宽松导入实际不可用、`__all__` 无校验）。
- **规范依据**：DEC-08/12/15；FR-OWN-11/15；FR-DESC-16；AC-OWN-08/14；AC-DESC-16。
- **工作**：描述符独立 `parse`/`build` 明确不支持（清晰错误、docstring/示例清理，仅 StructMixin 入口 + 嵌入 Adapter）；`sizeof` 接受 `py`/Context 或计划级解析，未知大小明确放弃预分配，公共 API 未决前不开放；扩展/异常类初始化失败时导入失败并给出可操作提示；`__all__`/公开导出覆盖校验。
- **验收**：AC-OWN-08/14、AC-DESC-16 通过；API/限制/用法文档与实现一致。

### BL-07 ConstructorSpec 注册表与 ID 分派（P1 · 长期）
- **目标**：每个构造器只有一个 `ConstructorSpec`，编译按稳定 `ConstructorId` 分派，不再依赖 Python 类名/duck typing。
- **证据**：AR-02、AR-21。
- **规范依据**：DEC-03；FR-DESC-01/02/03/04/05/10/11；AC-DESC-01/02/03/04/05/10/11；QA-04/07；AC-ARCH-05。
- **工作**：`ConstructorSpec`/`ConstructorId`、参数、站点、子槽位、值策略、builder/门面元数据；注册表分派与不变量；移除简单类名 `match`/`getattr` 猜测；双向覆盖测试；按族迁移并在每族完成后删除旧分支。
- **验收**：AC-DESC 对应项通过；描述符重命名/移动不改变行为；新增构造器不修改全局镜像清单。

### BL-08 表达式站点、显式作用域与 VM 资源校验（P1 · 长期）
- **目标**：表达式按 `ExprSite` 唯一化、`ExprEnv` 显式作用域；消灭扁平参数合并和包装器透传不对称；VM 资源上限在编译期校验。
- **证据**：AR-03、AR-07、AR-10、AR-12。
- **规范依据**：DEC-04；FR-EXPR-03/04/05/07/09/11/14/15；AC-EXPR-03/08/09/13/14/15。
- **工作**：每字段/站点唯一程序，消除 `{param: ops}` 合并；显式父环境/循环虚拟槽位；`GetField` 站点；六类包装器 inner 表达式修复（或按规范明确拒绝）；VM `max_stack` 编译期校验；`has_expressions` 改由 `PlanSummary` 派生。
- **验收**：同名双站点、六类包装器、40 层表达式编译期拒绝、虚槽位/父可见性等 AC 通过；旧扁平收集路径删除。

### BL-09 元数据单源、单一 op 表、编译/描述符分族（P1 · 长期）
- **目标**：消除手写镜像与双表；编译入口与 builder 分族；Python 描述符定义按族拆分且无循环。
- **证据**：AR-07、AR-21。
- **规范依据**：DEC-07；FR-DESC-06/07/08/09/10；FR-EXPR-11；AC-DESC-06/07/08/09/10；AC-EXPR-08。
- **工作**：`NodeMeta`/`PlanSummary`/`ValuePolicy` 由构造派生；删除 `has_expressions`、`ValueKind` 通配与双路合成；op 表单一化（编译/降级/求值同源）；`compile.rs` 按族拆分；`_descriptors.py` 分族 + 兼容重导出；无循环依赖、无 `_EXPR_SLOT_NAMES` 等全局镜像。
- **验收**：AC-EXPR-08、AC-DESC-06/07/08/09/10 通过；新增节点/op 未登记即测试失败；as-built 依赖违规边消除。

### BL-10 完整 ExecutionPlan / SchemaResolver / 共享计划生命周期（P2 · 长期）
- **目标**：在 BL-02 的最小生命周期修复之上，完成独立不可变 `ExecutionPlan` 与 `SchemaResolver`；计划共享/回收/嵌套解析语义完整。
- **证据**：AR-01、AR-21。
- **规范依据**：DEC-01/05；FR-OWN-05/06；AC-OWN-01/09；AC-ARCH-03。
- **工作**：`ExecutionPlan` 用 `Arc` 共享；计划不持用户类强引用；`SchemaResolver` 在计划发布前/解析期完成类型链接；移除节点强持类/`OnceLock<Py<CompiledSchema>>` 强缓存；多调用/重入隔离验证；`EvalView` 仅在有基准依据时作为可选优化（不属于本项必做）。
- **验收**：AC-OWN-01/09 通过；嵌套/共享/重入/回收测试；运行期计划不可变且不依赖类属性可变状态。

### BL-11 CPython ABI / PyO3 / Python 版本策略（P2 · 长期）
- **目标**：对非 abi3、PyO3 0.22、CPython 3.10–3.13 的现状做可验证的产品/架构决策，覆盖升级与支持范围。
- **证据**：AR-20。
- **规范依据**：DEC-16；C-01；QA-08。
- **工作**：评估非 abi3 的收益/成本与 unsafe/私有 ABI 暴露度；评估升级 PyO3/支持 Python 3.14 等工作量、wheel 矩阵与风险；支持范围（如 3.10 已 EOL）纳入决策；形成新 DEC 或“保持现状 + 复评触发条件”。
- **验收**：DEC + 支持矩阵 + 迁移/回滚方案；未决策前不得在基线中暗示支持新版本。

### BL-12 类型前向引用/lazy 机制产品决策（P1 · 决策）
- **目标**：关闭 DEC-11 的开放状态；让代码/测试/文档与决定一致。
- **证据**：AR-04（`compile_schema` 生产不产生 `UnresolvedReference`，lazy 测试靠 monkeypatch，公开语法无法表达前向引用）。
- **规范依据**：DEC-11；FR-DESC-12；AC-DESC-12。
- **选项**：**不支持**：删除 lazy 桩/锁/对应 monkeypatch 测试，修正错误文案与文档（并明确限制）。**支持**：先定义用户可表达的惰性引用语法、编译/解析/发布时间语义、单管线与失败不发布 AC，再实现。
- **验收**：DEC-11 状态不再“待决策”；代码/测试/文档/API 限制保持一致；不得保留不可达机制当承诺。

## AR → 工作项覆盖表

| AR | 工作项 |
|----|--------|
| AR-01 | BL-02、BL-10 |
| AR-02 | BL-07 |
| AR-03 | BL-08 |
| AR-04 | BL-12 |
| AR-05 | BL-03 |
| AR-06 | BL-03 |
| AR-07 | BL-08、BL-09 |
| AR-08 | BL-04 |
| AR-09 | BL-04 |
| AR-10 | BL-04、BL-08 |
| AR-11 | BL-03 |
| AR-12 | BL-08 |
| AR-13 | BL-05 |
| AR-14 | BL-06 |
| AR-15 | BL-05 |
| AR-16 | BL-05 |
| AR-17 | BL-06 |
| AR-18 | BL-01 |
| AR-19 | 非缺陷（文档化契约/低优先一致性说明；不建任务） |
| AR-20 | BL-11 |
| AR-21 | BL-02、BL-07、BL-09 |
| AR-22 | BL-06 |

## 长期项 GitHub Issue 跟踪

> 只为长期/跨版本或需产品决策的项建 issue；短期工作项继续在本页清单里勾选，避免 issue 噪音。

| 工作项 | GitHub issue | 备注 |
|--------|--------------|------|
| BL-07 ConstructorSpec 注册表与 ID 分派 | 待创建 | 长期架构重构 |
| BL-08 表达式站点、显式作用域与 VM 资源校验 | 待创建 | 长期架构重构 |
| BL-09 元数据单源、单一 op 表、编译/描述符分族 | 待创建 | 长期架构重构 |
| BL-10 完整 ExecutionPlan / SchemaResolver / 共享计划生命周期 | 待创建 | 长期结构深化 |
| BL-11 CPython ABI / PyO3 / Python 版本策略 | 待创建 | 长期决策/评估 |
| BL-12 类型前向引用/lazy 机制产品决策 | 待创建 | 待决策（DEC-11） |
