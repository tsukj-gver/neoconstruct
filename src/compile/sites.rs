//! 表达式站点表 `SiteTable` 与 L5b 程序加载校验
//! （op 合法/空程序/`max_stack ≤ 32`/栈类型走查/站点期望类型兼容）。
//!
//! - **必需站点推导**：按 spec 前序遍历字段描述符树（先根 `expr_sites`，再递归 `children`），
//!   为每个 `ExprSiteSpec` 分配 `ordinal`；Python 收集器用同一规则。
//! - **站点程序装载**：收集器按 `(consumer_desc, site_id)` 输出程序；[`build_site_table`] 匹配必需站点并
//!   对每个程序执行 [`load_site_program`]（编译期拒绝非法 op/空/超栈/类型错误）。
//! - 新 op（`GetLocal`/`GetField`/`GetLoop`/`ToBool`）在此做加载与类型走查；运行期已接入求值。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::nodes::{PyTraverseError, PyVisit};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};

use crate::constructors::spec::{ChildShape, ConstructorSpec, ExprTypeRef, ParamKind};
use crate::constructors::{id_of_type, lookup_with, ConstructorId};
use crate::error::ConstructError;
use crate::expr::op_table::{walk_types, TypeEnv};
use crate::expr::{ExprOp, ExprProgram};

/// 站点期望类型（`ExprTypeRef` 同一枚举）。
pub type SiteType = ExprTypeRef;

/// 站点身份：字段 × 消费者构造器 × 参数 × 前序序号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SiteKey {
    pub field: u32,
    pub consumer: ConstructorId,
    pub param: &'static str,
    pub ordinal: u16,
}

impl std::fmt::Display for SiteKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "field {} / {} / {} #{}",
            self.field,
            self.consumer.as_str(),
            self.param,
            self.ordinal
        )
    }
}

/// 由 spec 推导的必需站点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequiredSite {
    pub key: SiteKey,
    /// `ExprSiteSpec.site_id`（程序键；如 Computed 的 `func`）。
    pub site_id: &'static str,
    /// 取自 `ParamKind::StaticOrExprSite { int_literal_is_expr }`。
    pub int_literal_is_expr: bool,
    pub ty: SiteType,
}

/// 一个由 builder 直接认领的站点。
///
/// `is_expr` 为真 ⇔ 该站点有表达式程序（`by_desc` 命中）；Static/StaticBool 无程序 → false。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClaimedSite {
    pub key: SiteKey,
    pub is_expr: bool,
}

/// 必需站点目录项：`RequiredSite` + 消费描述符对象身份（认领时按实例匹配）。
#[derive(Debug, Clone, Copy)]
struct CatalogEntry {
    req: RequiredSite,
    consumer_ptr: usize,
}

fn compilation(msg: String) -> ConstructError {
    ConstructError::Compilation { message: msg }
}

fn invariant(msg: String) -> ConstructError {
    ConstructError::Invariant { message: msg }
}

/// 每字段站点表。
#[derive(Debug, Default)]
pub struct SiteTable {
    pub field: u32,
    /// 按**消费描述符对象身份**（指针）+ site_id 直取程序（builder/helper 消费入口；
    /// 同字段同名多站点由描述符身份消歧）。
    by_desc: HashMap<(usize, String), ExprProgram>,
    /// 按消费描述符身份 + site_id 的站点要求（局部名类型走查：要求类型 + 错误标签）。
    by_desc_req: HashMap<(usize, String), RequiredSite>,
    /// 有表达式程序的 `(consumer_ptr, site_id)` 集合（认领时无分配查询 `is_expr`）。
    expr_keys: HashSet<(usize, &'static str)>,
    /// 按声明顺序（spec 前序）的必需站点目录，含静态站点；认领与 finish_field 校验的唯一顺序源。
    catalog: Vec<CatalogEntry>,
    /// 已认领的 key 集合（重复 / 伪造认领校验）。
    claimed: HashSet<SiteKey>,
    /// 按认领顺序拼接的站点（根 builder 先于其子 builder）；FieldSummary/PlanSummary 复用它。
    claimed_log: Vec<ClaimedSite>,
    /// 本字段站点程序中出现的局部名（去重，首次出现顺序 = `GetLocal(i)` 下标）。
    pub local_names: Vec<String>,
}

impl SiteTable {
    pub fn new(field: u32) -> Self {
        Self {
            field,
            ..Default::default()
        }
    }

    /// 字段构建结束：成员类型已全部回填，对每个站点程序按其站点要求统一重新走查一次
    /// （消费者读取时已校验过的程序在此幂等重查；未经 `current_site_program` 读取的站点由此覆盖）。
    pub fn rewalk_all_sites(&self, field_index: usize) -> Result<(), ConstructError> {
        let _count = set_pending_local_count(self.local_names.len());
        let entries: Vec<(RequiredSite, ExprProgram)> = self
            .by_desc_req
            .iter()
            .filter_map(|(k, req)| self.by_desc.get(k).map(|p| (*req, p.clone())))
            .collect();
        for (req, prog) in entries {
            check_program_types_for(&req, prog.ops(), field_index)?;
        }
        Ok(())
    }

    /// 认领一个 builder 描述符实例的直接站点（按该构造器 `expr_sites` 的声明顺序取目录中
    /// 对应该实例的下一个未认领项）。同一实例复用多次时，每次 builder 调用依次认领一个 occurrence。
    fn claim_direct(
        &mut self,
        consumer_ptr: usize,
        spec: &ConstructorSpec,
    ) -> Result<Vec<ClaimedSite>, ConstructError> {
        let mut claimed = Vec::new();
        for site in spec.expr_sites {
            let found = self.catalog.iter().position(|e| {
                e.consumer_ptr == consumer_ptr
                    && e.req.site_id == site.site_id
                    && e.req.key.consumer == spec.id
                    && !self.claimed.contains(&e.req.key)
            });
            let Some(entry) = found.map(|i| self.catalog[i]) else {
                return Err(invariant(format!(
                    "no unclaimed catalog site for consumer '{}' site '{}' (field {})",
                    spec.id.0, site.site_id, self.field
                )));
            };
            let is_expr = self.expr_keys.contains(&(consumer_ptr, site.site_id));
            let claim = ClaimedSite {
                key: entry.req.key,
                is_expr,
            };
            self.claimed.insert(entry.req.key);
            self.claimed_log.push(claim);
            claimed.push(claim);
        }
        Ok(claimed)
    }

    /// 双向校验：声称 key 必须全部在必需目录中、不得重复，且目录中不能有未认领项。
    pub fn validate_claims(&self, claimed: &[ClaimedSite]) -> Result<(), ConstructError> {
        let required: HashMap<SiteKey, (usize, &'static str)> = self
            .catalog
            .iter()
            .map(|e| (e.req.key, (e.consumer_ptr, e.req.site_id)))
            .collect();
        let mut seen: HashSet<SiteKey> = HashSet::with_capacity(claimed.len());
        for site in claimed {
            let Some(&(consumer_ptr, site_id)) = required.get(&site.key) else {
                return Err(invariant(format!(
                    "claimed site is not required in this field: {}",
                    site.key
                )));
            };
            let expected_is_expr = self.expr_keys.contains(&(consumer_ptr, site_id));
            if site.is_expr != expected_is_expr {
                return Err(invariant(format!(
                    "claimed site is_expr mismatch: {} (claimed {}, expected {})",
                    site.key, site.is_expr, expected_is_expr
                )));
            }
            if !seen.insert(site.key) {
                return Err(invariant(format!("duplicate site claim: {}", site.key)));
            }
        }
        if seen.len() != required.len() {
            let mut unclaimed: Vec<&SiteKey> =
                required.keys().filter(|key| !seen.contains(*key)).collect();
            unclaimed.sort();
            let list = unclaimed
                .iter()
                .map(|k| k.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(compilation(format!("unclaimed site: {}", list)));
        }
        Ok(())
    }

    /// 本字段按认领顺序记录的站点。
    pub fn claimed_sites(&self) -> &[ClaimedSite] {
        &self.claimed_log
    }

    /// 该字段是否有声明的表达式站点（静态布尔声明也算）。
    pub fn has_sites(&self) -> bool {
        !self.catalog.is_empty()
    }
}

// ---------------------------------------------------------------------------
// 必需站点推导（spec 前序）
// ---------------------------------------------------------------------------

fn int_literal_is_expr(spec: &crate::constructors::ConstructorSpec, param: &str) -> Option<bool> {
    spec.params
        .iter()
        .find(|p| p.name == param)
        .map(|p| match p.kind {
            ParamKind::StaticOrExprSite {
                int_literal_is_expr,
            } => int_literal_is_expr,
            _ => false,
        })
}

/// 前序遍历描述符树，收集 `field` 的全部必需站点（先根 `expr_sites`，再递归 `children`）。
pub fn derive_required_sites(
    py: Python<'_>,
    field: u32,
    root: &Bound<'_, PyAny>,
) -> Result<Vec<RequiredSite>, ConstructError> {
    Ok(derive_required_sites_with_descs(py, field, root)?
        .into_iter()
        .map(|(r, _)| r)
        .collect())
}

/// 同 [`derive_required_sites`]，并返回每个站点的**消费描述符**（按对象身份匹配程序）。
fn derive_required_sites_with_descs<'py>(
    py: Python<'py>,
    field: u32,
    root: &Bound<'py, PyAny>,
) -> Result<Vec<(RequiredSite, Bound<'py, PyAny>)>, ConstructError> {
    let mut out: Vec<(RequiredSite, Bound<'py, PyAny>)> = Vec::new();
    let mut stack: Vec<Bound<'py, PyAny>> = vec![root.clone()];
    while let Some(desc) = stack.pop() {
        let ty = desc.get_type();
        let Some(id) = id_of_type(&ty) else { continue };
        let Some(entry) = lookup_with(crate::constructors::current_overlay(), &id) else {
            continue;
        };
        let spec = &entry.spec;
        for s in spec.expr_sites {
            let ordinal = out
                .iter()
                .filter(|(r, _)| r.key.consumer == spec.id && r.key.param == s.param)
                .count() as u16;
            out.push((
                RequiredSite {
                    key: SiteKey {
                        field,
                        consumer: spec.id,
                        param: s.param,
                        ordinal,
                    },
                    site_id: s.site_id,
                    int_literal_is_expr: int_literal_is_expr(spec, s.param).unwrap_or(false),
                    ty: s.expected_type,
                },
                desc.clone(),
            ));
        }
        // 子槽位：按声明顺序入栈（反向 pop 保持前序）。
        let mut children: Vec<Bound<'py, PyAny>> = Vec::new();
        for slot in spec.children {
            let Ok(attr) = desc.getattr(slot.attr) else {
                continue;
            };
            match slot.shape {
                ChildShape::Single => children.push(attr),
                ChildShape::List => {
                    if let Ok(list) = attr.downcast::<PyList>() {
                        children.extend(list.iter());
                    }
                }
                ChildShape::ListOfPairs => {
                    // `{key: subcon}`（Switch.cases 经 to_mapping 为 dict）或 `[(key, subcon)]`：取子构造器。
                    if let Ok(dict) = attr.downcast::<PyDict>() {
                        children.extend(dict.iter().map(|(_, v)| v));
                    } else if let Ok(list) = attr.downcast::<PyList>() {
                        for pair in list.iter() {
                            if let Ok(t) = pair.downcast::<PyTuple>() {
                                if let Ok(v) = t.get_item(1) {
                                    children.push(v);
                                }
                            }
                        }
                    }
                }
            }
        }
        let _ = py;
        for c in children.into_iter().rev() {
            stack.push(c);
        }
    }
    Ok(out)
}

/// `("getlocal", "<name>")` → `("getlocal", idx)`：收集字段局部名（去重，首次出现顺序 = 下标），
/// 把 ops 列表中的名字参数改写为下标（ExprProgram 无 Py 载荷；LocalTable 由 StructNode 持有）。
fn normalize_getlocal<'py>(
    py: Python<'py>,
    ops_obj: &Bound<'py, PyAny>,
    table: &mut SiteTable,
) -> Result<Bound<'py, PyAny>, ConstructError> {
    let Ok(list) = ops_obj.downcast::<PyList>() else {
        return Ok(ops_obj.clone());
    };
    let mut out: Vec<Bound<'py, PyAny>> = Vec::with_capacity(list.len());
    for item in list.iter() {
        let Ok(tup) = item.downcast::<PyTuple>() else {
            out.push(item);
            continue;
        };
        let tup = tup.clone();
        let Ok(name) = tup
            .get_item(0)
            .and_then(|n| crate::value_gate::compile_str(&n))
        else {
            out.push(tup.into_any());
            continue;
        };
        if name != "getlocal" || tup.len() < 2 {
            out.push(tup.into_any());
            continue;
        }
        let arg = tup
            .get_item(1)
            .map_err(|e| compilation(format!("getlocal missing argument: {}", e)))?;
        if let Ok(s) = crate::value_gate::compile_str(&arg) {
            let idx = match table.local_names.iter().position(|n| n == &s) {
                Some(i) => i,
                None => {
                    table.local_names.push(s);
                    table.local_names.len() - 1
                }
            };
            let new_tup = PyTuple::new_bound(
                py,
                vec![
                    tup.get_item(0).unwrap().into_any(),
                    (idx as u32).into_py(py).into_any().bind(py).clone(),
                ],
            );
            out.push(new_tup.into_any());
        } else {
            out.push(tup.into_any());
        }
    }
    Ok(PyList::new_bound(py, out).into_any())
}

/// 从 Python 收集器的**按站点**输出 `[(consumer_desc, site_id, ops), …]` 构建 `SiteTable`。
///
/// 每条按 `(consumer_desc 对象身份, site_id)` 匹配前序推导的必需站点（无需 Python 侧复刻 ordinal）；
/// 未知消费者/站点 → `CompilationError`；随后 `load_site_program` 校验。
pub fn build_site_table(
    py: Python<'_>,
    field: u32,
    field_index: usize,
    root: &Bound<'_, PyAny>,
    site_programs: Option<&Bound<'_, PyAny>>,
    wo: &[bool],
) -> Result<SiteTable, ConstructError> {
    let pairs = derive_required_sites_with_descs(py, field, root)?;
    let mut table = SiteTable::new(field);
    table.catalog = pairs
        .iter()
        .map(|(req, desc)| CatalogEntry {
            req: *req,
            consumer_ptr: desc.as_ptr() as usize,
        })
        .collect();
    // 没有任何声明站点的字段（如 BitsInteger/Padding 的表达式长度由 builder 自行拒绝）沿用
    // 既有口径：不校验收集器多余的站点程序，让 builder 给出其专用错误。
    if table.catalog.is_empty() {
        return Ok(table);
    }
    let _count_guard0 = set_pending_local_count(0);
    // 局部名类型按字段独立：同一字段索引的先前编译记录不得残留。
    LOCAL_TYPES.with(|s| {
        let mut all = s.borrow_mut();
        if all.len() > field_index {
            all[field_index] = Vec::new();
        }
    });
    if let Some(sp) = site_programs {
        let list = sp
            .downcast::<PyList>()
            .map_err(|_| compilation("site_programs must be a list".to_string()))?;
        for item in list.iter() {
            let tup = item.downcast::<PyTuple>().map_err(|_| {
                compilation(
                    "site program entry must be a (consumer_desc, site_id, ops) tuple".to_string(),
                )
            })?;
            let consumer = tup
                .get_item(0)
                .map_err(|e| compilation(format!("site program entry missing consumer: {}", e)))?;
            let site_id: String =
                crate::value_gate::compile_str(&tup.get_item(1).map_err(|e| {
                    compilation(format!("site program entry missing site_id: {}", e))
                })?)
                .map_err(|e| compilation(format!("site program site_id must be str: {}", e)))?;
            let ops_obj = tup
                .get_item(2)
                .map_err(|e| compilation(format!("site program entry missing ops: {}", e)))?;
            let cptr = consumer.as_ptr() as usize;
            let matches: Vec<RequiredSite> = pairs
                .iter()
                .filter(|(r, d)| d.as_ptr() as usize == cptr && r.site_id == site_id)
                .map(|(r, _)| *r)
                .collect();
            if matches.is_empty() {
                return Err(compilation(format!(
                    "unknown site program: no site '{}' on this consumer (field {})",
                    site_id, field
                )));
            }
            let ops_obj = normalize_getlocal(py, &ops_obj, &mut table)?;
            let _count_guard = set_pending_local_count(table.local_names.len());
            let ops = crate::compile::parse_expr_ops_from_py(&ops_obj)?;
            // 同一描述符实例（同 ptr + site_id）在树中出现多次（Sequence/Select 复用同实例）时，
            // 各 ordinal 的必需站点共享这一份程序（Python 收集器按实例去重只发一条）。
            for req in &matches {
                let prog = load_site_program(req, &ops, field_index, wo, None)?;
                table.by_desc.insert((cptr, req.site_id.to_string()), prog);
                table.expr_keys.insert((cptr, req.site_id));
                table
                    .by_desc_req
                    .insert((cptr, req.site_id.to_string()), *req);
            }
        }
    }
    Ok(table)
}

impl SiteTable {
    /// 构建共享 locals 表：名字按下标顺序，类型取消费者读取时记录的成员根类型（未经消费者校验的
    /// 名字——不会出现在已加载程序中——按 Any）。
    pub fn clone_locals_arc(&self, field_index: usize) -> Option<SharedLocalTable> {
        if self.local_names.is_empty() {
            return None;
        }
        let types = LOCAL_TYPES
            .with(|s| s.borrow().get(field_index).cloned())
            .unwrap_or_default();
        let entries: Vec<LocalEntry> = Python::with_gil(|py| {
            self.local_names
                .iter()
                .enumerate()
                .map(|(i, n)| LocalEntry {
                    name: pyo3::types::PyString::new_bound(py, n).unbind(),
                    ty: types.get(i).copied().unwrap_or(SiteType::Any),
                })
                .collect()
        });
        Some(Arc::new(LocalTable {
            entries: entries.into(),
        }))
    }

    /// 按消费描述符身份 + site_id 的站点要求。
    pub fn required_site_for_desc(
        &self,
        desc: &Bound<'_, PyAny>,
        site_id: &str,
    ) -> Option<RequiredSite> {
        self.by_desc_req
            .get(&(desc.as_ptr() as usize, site_id.to_string()))
            .copied()
    }

    /// 按消费描述符身份 + site_id 直取程序（builder/helper 消费入口）。
    pub fn program_for_desc(&self, desc: &Bound<'_, PyAny>, site_id: &str) -> Option<&ExprProgram> {
        self.by_desc
            .get(&(desc.as_ptr() as usize, site_id.to_string()))
    }
}

// ---------------------------------------------------------------------------
// 编译期"当前字段站点表"（thread_local，避免给 ~30 个递归调用点透传新参数）
// ---------------------------------------------------------------------------

thread_local! {
    static FIELD_SITES: std::cell::RefCell<Vec<Option<SiteTable>>> = const { std::cell::RefCell::new(Vec::new()) };
    static CURRENT_FIELD: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// RAII：安装本 schema 的全部字段站点表；**栈式**——保存调用前的表与当前字段索引，Drop 时恢复旧值
/// （不是清空）。用户 Adapter `__getattribute__` 可在编译中途重入 `compile_schema`（内层类编译），
/// 内层 guard 退出后外层必须继续使用自己的站点表。
pub struct FieldSitesGuard {
    prev_tables: Vec<Option<SiteTable>>,
    prev_field: usize,
    prev_site_types: std::cell::Cell<Option<Vec<SiteType>>>,
    prev_local_types: std::cell::Cell<Option<Vec<Vec<SiteType>>>>,
}

impl FieldSitesGuard {
    pub fn install(tables: Vec<Option<SiteTable>>) -> Self {
        let prev_tables = FIELD_SITES.with(|s| std::mem::replace(&mut *s.borrow_mut(), tables));
        let prev_field = CURRENT_FIELD.with(|c| c.replace(usize::MAX));
        let prev_site_types = std::cell::Cell::new(Some(
            FIELD_SITE_TYPES.with(|s| std::mem::take(&mut *s.borrow_mut())),
        ));
        let prev_local_types = std::cell::Cell::new(Some(
            LOCAL_TYPES.with(|s| std::mem::take(&mut *s.borrow_mut())),
        ));
        Self {
            prev_tables,
            prev_field,
            prev_site_types,
            prev_local_types,
        }
    }
}

impl Drop for FieldSitesGuard {
    fn drop(&mut self) {
        let prev_tables = std::mem::take(&mut self.prev_tables);
        FIELD_SITES.with(|s| *s.borrow_mut() = prev_tables);
        CURRENT_FIELD.with(|c| c.set(self.prev_field));
        let prev_site_types = self.prev_site_types.take().unwrap_or_default();
        FIELD_SITE_TYPES.with(|s| *s.borrow_mut() = prev_site_types);
        let prev_local_types = self.prev_local_types.take().unwrap_or_default();
        LOCAL_TYPES.with(|s| *s.borrow_mut() = prev_local_types);
    }
}

thread_local! {
    /// 本 schema 已编译字段的根 SiteType（按字段索引；Switch 字段键 Int/Object 判定、GetLoop 改写用）。
    static FIELD_SITE_TYPES: std::cell::RefCell<Vec<SiteType>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 记录字段 `idx` 的根 SiteType（compile_schema 每字段构建后调用；与 guard 同生命周期）。
pub fn push_field_site_type(ty: SiteType) {
    FIELD_SITE_TYPES.with(|s| s.borrow_mut().push(ty));
}

/// 已编译字段 `idx` 的根 SiteType（越界 → None）。
pub fn field_site_type(idx: usize) -> Option<SiteType> {
    FIELD_SITE_TYPES.with(|s| s.borrow().get(idx).copied())
}

/// 当前是否已安装站点表（内层重入编译时为 true）。
pub fn field_sites_installed() -> bool {
    !FIELD_SITES.with(|s| s.borrow().is_empty())
}

/// 填入字段 `idx` 的站点表（compile_schema 在构建该字段**之前**调用，此时前序字段的根 SiteType 已知，
/// 使 Bytes/Object 字段的 GetInt→GetField 改写可用）。
pub fn set_field_table(idx: usize, table: Option<SiteTable>) {
    FIELD_SITES.with(|s| {
        let mut v = s.borrow_mut();
        while v.len() <= idx {
            v.push(None);
        }
        v[idx] = table;
    });
}

/// 设置正在编译的字段索引。
pub fn set_current_field(idx: usize) {
    CURRENT_FIELD.with(|c| c.set(idx));
}

/// 当前字段站点表中按消费描述符身份取程序（含 GetLocal 名字可见性校验；错误为编译期 Compilation）。
pub fn current_site_program(
    desc: &Bound<'_, PyAny>,
    site_id: &str,
) -> Result<Option<ExprProgram>, ConstructError> {
    let idx = CURRENT_FIELD.with(|c| c.get());
    if idx == usize::MAX {
        return Ok(None);
    }
    let prog: Option<ExprProgram> = FIELD_SITES.with(|s| {
        s.borrow()
            .get(idx)
            .and_then(|t| t.as_ref())
            .and_then(|t| t.program_for_desc(desc, site_id))
            .cloned()
    });
    let Some(prog) = prog else { return Ok(None) };
    // 消费者读取时校验 GetLocal 名字在当前包装器作用域可见且为前序成员（与 Probe.into 同规则）。
    validate_program_locals(&prog, idx, site_id, desc)?;
    Ok(Some(prog))
}

// ---------------------------------------------------------------------------
// ExprEnv / LocalTable / LoopScope（结构定义）
// ---------------------------------------------------------------------------

/// 局部名（wrapper-local）：类型来自被引用名字根节点的 `site_type()`。
#[derive(Debug)]
pub struct LocalName {
    pub name: Py<PyString>,
    pub ty: SiteType,
}

impl Clone for LocalName {
    fn clone(&self) -> Self {
        Python::with_gil(|py| Self {
            name: self.name.clone_ref(py),
            ty: self.ty,
        })
    }
}

/// `LocalTable` 条目：局部名 + 推导类型（`GetLocal(i)` 的下标即此表的索引；类型来自成员根节点，
/// 由运行期值决定——算术/比较在运行期要求精确 int）。
#[derive(Debug)]
pub struct LocalEntry {
    pub name: Py<PyString>,
    pub ty: SiteType,
}

/// 字段级 locals 表（`GetLocal(i)` 的 `i` 即本表下标）。由 `StructNode.locals_by_field` 强持有（owner），
/// 同一字段内多个站点/包装器子节点共享同一 `Arc`；`ExprProgram` 本身无 Py 载荷。
/// 运行期 `GetLocal(i)` → `entries[i].name` → `ctx.get_resolved(ResolvedRef::Local(name))`
/// （沿包装器 locals 栈自顶向下取首个命中，与 Probe.into/Checksum.bytesfunc 同一读取路径）。
#[derive(Debug, Default)]
pub struct LocalTable {
    pub entries: Box<[LocalEntry]>,
}

impl LocalTable {
    pub fn get(&self, i: u32) -> Option<&LocalEntry> {
        self.entries.get(i as usize)
    }
    pub fn len(&self) -> u32 {
        self.entries.len() as u32
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// GC：遍历名字（Arc 共享时重复 traverse 安全）。
    pub fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        for e in self.entries.iter() {
            visit.call(&e.name)?
        }
        Ok(())
    }
}

/// 编译期循环作用域：绑定集合 + 宿主帧中 Index/Element 字段索引。
#[derive(Debug, Clone, Default)]
pub struct LoopScope {
    pub slots: Vec<crate::constructors::spec::LoopSlot>,
    pub index_field_indices: Vec<usize>,
    pub element_field_idx: Option<usize>,
}

/// 编译期表达式环境。
#[derive(Debug, Clone, Default)]
pub struct ExprEnv {
    pub frame: u32,
    pub parent: Option<u32>,
    pub loop_stack: Vec<LoopScope>,
    pub locals: Vec<LocalName>,
}

impl ExprEnv {
    pub fn local_ty(&self, i: u32) -> Option<SiteType> {
        self.locals.get(i as usize).map(|l| l.ty)
    }
}

// ---------------------------------------------------------------------------
// L5b 程序加载校验
// ---------------------------------------------------------------------------

fn type_err(msg: String, req: &RequiredSite) -> ConstructError {
    compilation(format!("{} (site {})", msg, req.key))
}

/// 把引用 **Bytes/Object 根类型字段** 的 `GetInt(idx)` 改写为 `GetField(idx)`（对象读取；
/// 已编译的前序字段根 SiteType 经 `field_site_type` 可知）。Int/Bool 字段与未知（越界/StructRef）保持 GetInt。
pub fn rewrite_object_getints(ops: &[ExprOp]) -> Vec<ExprOp> {
    ops.iter()
        .map(|op| match op {
            ExprOp::GetInt(idx) => match field_site_type(*idx) {
                Some(SiteType::Bytes) | Some(SiteType::Object) => ExprOp::GetField(*idx),
                _ => *op,
            },
            other => *other,
        })
        .collect()
}

/// `load_site_program`：① 空程序 → 错误；② `max_stack > VM_STACK_SLOTS(32)` → 编译期错误（右嵌套 33/40 在
/// 类定义期拒绝）；③ 栈类型走查；④ 站点期望类型兼容。返回可直接存入节点的 `ExprProgram`。
pub fn load_site_program(
    req: &RequiredSite,
    ops: &[ExprOp],
    field_index: usize,
    wo: &[bool],
    _env: Option<&ExprEnv>,
) -> Result<ExprProgram, ConstructError> {
    if ops.is_empty() {
        return Err(type_err("empty expression program".into(), req));
    }
    let prog = ExprProgram::new(ops.to_vec());
    if prog.max_stack() > crate::expr::VM_STACK_SLOTS {
        return Err(compilation(format!(
            "expression needs {} stack slots (limit {}) (field {}, site {})",
            prog.max_stack(),
            crate::expr::VM_STACK_SLOTS,
            field_index,
            req.key
        )));
    }
    // 站点级前提：字段引用只可指向前序字段，GetInt 不得引用只写字段。
    for op in ops {
        match op {
            ExprOp::GetInt(idx) => {
                if *idx >= field_index {
                    return Err(type_err(
                        format!(
                            "GetInt({}) must reference an earlier field (consumer field index {})",
                            idx, field_index
                        ),
                        req,
                    ));
                }
                if wo.get(*idx).copied().unwrap_or(false) {
                    return Err(type_err(
                        format!("GetInt({}) references a write-only field", idx),
                        req,
                    ));
                }
            }
            ExprOp::GetField(idx) if *idx >= field_index => {
                return Err(type_err(
                    format!("GetField({}) must reference an earlier field", idx),
                    req,
                ));
            }
            _ => {}
        }
    }
    // 编译期类型规则取自 op 表（GetInt 读取前序字段根类型、GetLocal 取字段局部名类型、
    // GetLoop 加载期按 Any 放行，待 RepeatUntil builder 改写后复校验）。
    let fields: Vec<SiteType> = (0..field_index)
        .map(|i| field_site_type(i).unwrap_or(SiteType::Int))
        .collect();
    let locals: Vec<SiteType> = (0..pending_local_count())
        .map(|i| local_type(field_index, i).unwrap_or(SiteType::Any))
        .collect();
    let env = TypeEnv {
        fields: &fields,
        locals: &locals,
        loop_element: SiteType::Any,
    };
    let result = walk_types(ops, &env).map_err(|message| type_err(message, req))?;
    let prog = ExprProgram::new(rewrite_object_getints(ops));
    let prog = &prog;
    if !site_type_compatible(req.ty, result) {
        return Err(type_err(
            format!("site expects {:?} but program yields {:?}", req.ty, result),
            req,
        ));
    }
    Ok(prog.clone())
}

/// 程序结果类型（`Computed(prog)` 的 `site_type()`）：按 op 表走查；需 locals/越界等错误
/// 返回 `None`（调用方退化为 Any；完整校验由 `load_site_program` 承担）。
pub fn program_result_type(ops: &[ExprOp]) -> Option<SiteType> {
    let env = TypeEnv {
        fields: &[],
        locals: &[],
        loop_element: SiteType::Object,
    };
    walk_types(ops, &env).ok()
}

/// 对（已改写的）程序做类型走查（与 `load_site_program` 同规则）。
/// RepeatUntil builder 在 GetLoop 改写后调用；对象元素参与算术在此拒绝。
pub fn check_program_types(
    ops: &[ExprOp],
    field_index: usize,
    wo: &[bool],
) -> Result<(), ConstructError> {
    let _count = set_pending_local_count(field_local_count(field_index));
    let req = RequiredSite {
        key: SiteKey {
            field: field_index as u32,
            consumer: ConstructorId("arrays.repeat_until"),
            param: "terminator",
            ordinal: 0,
        },
        site_id: "terminator",
        int_literal_is_expr: true,
        ty: SiteType::Any,
    };
    load_site_program(&req, ops, field_index, wo, None).map(|_| ())
}

/// 按站点要求做程序类型走查（局部名类型取消费者读取时记录的成员根类型；WO/前序校验仅对
/// GetInt 有意义，已由加载期完成，这里传空表）。
pub fn check_program_types_for(
    req: &RequiredSite,
    ops: &[ExprOp],
    field_index: usize,
) -> Result<(), ConstructError> {
    load_site_program(req, ops, field_index, &[], None).map(|_| ())
}

/// 站点期望类型兼容：Int 接受 Int；Bool 接受 Int/Bool；Bytes 接受 Bytes/Any；Object/Any 接受任意。
pub fn site_type_compatible(expected: SiteType, actual: SiteType) -> bool {
    match expected {
        SiteType::Any | SiteType::Object => true,
        SiteType::Int => matches!(actual, SiteType::Int | SiteType::Any),
        SiteType::Bool => matches!(actual, SiteType::Int | SiteType::Bool | SiteType::Any),
        SiteType::Bytes => matches!(actual, SiteType::Bytes | SiteType::Any),
    }
}

/// 共享 locals 表句柄（分发给同字段多个节点）。
pub type SharedLocalTable = Arc<LocalTable>;
/// 按字段索引取该字段已构建的共享 locals 表（compile_schema 构建 StructField 时调用）。
pub fn field_local_table(field_index: usize) -> Option<SharedLocalTable> {
    FIELD_SITES.with(|s| {
        s.borrow()
            .get(field_index)
            .and_then(|t| t.as_ref())
            .and_then(|t| t.clone_locals_arc(field_index))
    })
}

thread_local! {
    /// 每字段的局部名类型（下标 = `GetLocal(i)`；消费者读取站点程序时按成员根类型记录）。
    static LOCAL_TYPES: std::cell::RefCell<Vec<Vec<SiteType>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// 加载站点程序时可见的局部名数量（`GetLocal(i)` 的 `i < count` 校验）。
    static PENDING_LOCAL_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 设置加载期局部名数量，返回恢复旧值的 guard（Drop 时恢复；错误/早退不残留）。
pub fn set_pending_local_count(n: usize) -> PendingLocalCountGuard {
    let prev = PENDING_LOCAL_COUNT.with(|c| c.replace(n));
    PendingLocalCountGuard(prev)
}

/// 恢复加载期局部名数量的 guard。
pub struct PendingLocalCountGuard(usize);

impl Drop for PendingLocalCountGuard {
    fn drop(&mut self) {
        PENDING_LOCAL_COUNT.with(|c| c.set(self.0));
    }
}

/// 当前加载期局部名数量。
pub fn pending_local_count() -> usize {
    PENDING_LOCAL_COUNT.with(|c| c.get())
}

/// 记录字段 `field_index` 局部名 `i` 的推导类型（成员根 `site_type`）。
pub fn set_local_type(field_index: usize, i: usize, ty: SiteType) {
    LOCAL_TYPES.with(|s| {
        let mut all = s.borrow_mut();
        if all.len() <= field_index {
            all.resize(field_index + 1, Vec::new());
        }
        let v = &mut all[field_index];
        if v.len() <= i {
            v.resize(i + 1, SiteType::Any);
        }
        v[i] = ty;
    });
}

/// 字段 `field_index` 局部名 `i` 已记录的类型（未记录 → None → 按 Any）。
pub fn local_type(field_index: usize, i: usize) -> Option<SiteType> {
    LOCAL_TYPES.with(|s| s.borrow().get(field_index).and_then(|v| v.get(i)).copied())
}

/// 消费者读取站点程序时校验其中 `GetLocal(i)`：
/// 1. 名字在**当前**（消费者所在包装器作用域）可见、且是前序成员——与按名消费者
///    （`resolve_context_name`）同一规则：宿主字段同名 → 歧义；不可见 → unresolved；成员序 ≥ 消费者 → 前向引用；
/// 2. 记录该名字的成员根类型，并按站点的**要求类型**重新走查程序——局部值为 Object/Bytes 却参与算术、
///    或 Bytes/Object 用于 Int 站点，在类定义期拒绝（与字段引用的口径一致）。
fn validate_program_locals(
    program: &ExprProgram,
    field_index: usize,
    site_id: &str,
    desc: &Bound<'_, PyAny>,
) -> Result<(), ConstructError> {
    let info = FIELD_SITES.with(|s| {
        s.borrow()
            .get(field_index)
            .and_then(|t| t.as_ref())
            .map(|t| {
                (
                    t.local_names.clone(),
                    t.required_site_for_desc(desc, site_id),
                )
            })
    });
    let Some((local_names, req)) = info else {
        return Ok(());
    };
    for op in program.ops() {
        if let ExprOp::GetLocal(i) = op {
            let name = local_names
                .get(*i as usize)
                .ok_or_else(|| compilation(format!("GetLocal({}) index out of range", i)))?;
            let ty = crate::compile::resolve_local_name(name, field_index)?;
            set_local_type(field_index, *i as usize, ty);
        }
    }
    let Some(req) = req else { return Ok(()) };
    let _count = set_pending_local_count(local_names.len());
    check_program_types_for(&req, program.ops(), field_index)
}

/// 当前 builder 认领其描述符实例的直接站点（由 `build_node_by_constructor_id` 在 builder 入口调用）。
pub fn claim_builder_sites(
    desc: &Bound<'_, PyAny>,
    spec: &ConstructorSpec,
) -> Result<Vec<ClaimedSite>, ConstructError> {
    let idx = CURRENT_FIELD.with(|c| c.get());
    if idx == usize::MAX {
        return Ok(Vec::new());
    }
    let ptr = desc.as_ptr() as usize;
    FIELD_SITES.with(|s| {
        let mut tables = s.borrow_mut();
        let Some(table) = tables.get_mut(idx).and_then(Option::as_mut) else {
            return Ok(Vec::new());
        };
        table.claim_direct(ptr, spec)
    })
}

/// 字段构建结束：校验认领集合与必需目录双向相等，并返回按认领顺序的站点列表。
pub fn finish_field_claims(field_index: usize) -> Result<Vec<ClaimedSite>, ConstructError> {
    FIELD_SITES.with(|s| {
        let tables = s.borrow();
        let Some(table) = tables.get(field_index).and_then(Option::as_ref) else {
            return Ok(Vec::new());
        };
        let claimed = table.claimed_sites().to_vec();
        table.validate_claims(&claimed)?;
        Ok(claimed)
    })
}

/// 字段是否至少有一个表达式程序（收集器为该字段输出了表达式站点）。
pub fn field_has_expr_program(field_index: usize) -> bool {
    FIELD_SITES.with(|s| {
        s.borrow()
            .get(field_index)
            .and_then(|t| t.as_ref())
            .is_some_and(|t| !t.by_desc.is_empty())
    })
}

/// 对字段 `field_index` 的全部站点程序做统一重新走查（字段构建完成后调用）。
pub fn rewalk_field_sites(field_index: usize) -> Result<(), ConstructError> {
    FIELD_SITES.with(|s| {
        s.borrow()
            .get(field_index)
            .and_then(|t| t.as_ref())
            .map(|t| t.rewalk_all_sites(field_index))
            .unwrap_or(Ok(()))
    })
}

/// 字段 `field_index` 的局部名数量（无站点表 → 0）。
pub fn field_local_count(field_index: usize) -> usize {
    FIELD_SITES.with(|s| {
        s.borrow()
            .get(field_index)
            .and_then(|t| t.as_ref())
            .map(|t| t.local_names.len())
            .unwrap_or(0)
    })
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    pub fn key(field: u32, consumer: &'static str, param: &'static str, ordinal: u16) -> SiteKey {
        SiteKey {
            field,
            consumer: ConstructorId(consumer),
            param,
            ordinal,
        }
    }
    pub fn req(key: SiteKey, ile: bool, ty: SiteType) -> RequiredSite {
        RequiredSite {
            key,
            site_id: key.param,
            int_literal_is_expr: ile,
            ty,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{key, req};
    use super::*;

    #[test]
    fn load_site_program_stack_limit_and_types() {
        pyo3::prepare_freethreaded_python();
        let r = req(key(0, "a.x", "p", 0), false, SiteType::Int);
        // 空程序。
        assert!(load_site_program(&r, &[], 1, &[], None)
            .unwrap_err()
            .to_string()
            .contains("empty expression program"));
        // 右嵌套 f0 + (f1 + (…)) k 个操作数：32 通过，33 编译期 CompilationError。
        fn right_nested(k: usize) -> Vec<ExprOp> {
            let mut ops = vec![ExprOp::GetInt(0)];
            for i in 1..k {
                ops.push(ExprOp::GetInt(i % 100));
                ops.push(ExprOp::Add);
            }
            // 构造为右嵌套：先压全部操作数再连续 add（max_stack = k）。
            ops.clear();
            for i in 0..k {
                ops.push(ExprOp::GetInt(i));
            }
            for _ in 1..k {
                ops.push(ExprOp::Add);
            }
            ops
        }
        let wo = vec![false; 64];
        assert!(load_site_program(&r, &right_nested(32), 40, &wo, None).is_ok());
        let e = load_site_program(&r, &right_nested(33), 40, &wo, None).unwrap_err();
        assert!(
            matches!(e, ConstructError::Compilation { .. })
                && e.to_string().contains("needs 33 stack slots")
        );
        let e = load_site_program(&r, &right_nested(40), 40, &wo, None).unwrap_err();
        assert!(e.to_string().contains("limit 32"));
        // 类型：Const 终值 Int ✓；Bool 站点接受 Int；Bytes 站点拒绝 Int；GetField 仅 Object/Any；GetLocal 需 env；
        // 对象算术拒绝；GetInt 引用后置/WO 字段拒绝。
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Bool),
            &[ExprOp::Const(1), ExprOp::Const(2), ExprOp::Lt],
            1,
            &[],
            None
        )
        .is_ok());
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Bytes),
            &[ExprOp::Const(1)],
            1,
            &[],
            None
        )
        .is_err());
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Object),
            &[ExprOp::GetField(0)],
            1,
            &[],
            None
        )
        .is_ok());
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Int),
            &[ExprOp::GetField(0)],
            1,
            &[],
            None
        )
        .is_err());
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Any),
            &[ExprOp::GetField(0), ExprOp::Const(1), ExprOp::Add],
            1,
            &[],
            None
        )
        .unwrap_err()
        .to_string()
        .contains("object value cannot participate in arithmetic"));
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Any),
            &[ExprOp::GetField(0), ExprOp::ToBool],
            1,
            &[],
            None
        )
        .is_ok());
        // GetLocal(i) 下标须 < 字段局部名数量（pending_local_count）；类型取消费者读取时记录的成员根类型
        // （局部值类型由运行期决定；Bytes/Object 值参与算术在运行期防御，不在加载期拒绝）。
        let _count_guard0 = set_pending_local_count(0);
        let e = load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Int),
            &[ExprOp::GetLocal(0), ExprOp::Const(1), ExprOp::Add],
            1,
            &[],
            None,
        )
        .unwrap_err();
        assert!(e.to_string().contains("index out of range"), "{}", e);
        let _count_guard1 = set_pending_local_count(1);
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Int),
            &[ExprOp::GetLocal(0), ExprOp::Const(1), ExprOp::Add],
            1,
            &[],
            None
        )
        .is_ok());
        assert!(load_site_program(
            &req(key(0, "a", "p", 0), false, SiteType::Any),
            &[ExprOp::GetLocal(0), ExprOp::ToBool],
            1,
            &[],
            None
        )
        .is_ok());
        let _count_guard0 = set_pending_local_count(0);
        assert!(load_site_program(&r, &[ExprOp::GetInt(1)], 1, &[], None).is_err());
        assert!(
            load_site_program(&r, &[ExprOp::GetInt(0)], 1, &[true], None)
                .unwrap_err()
                .to_string()
                .contains("write-only")
        );
        assert!(
            load_site_program(&r, &[ExprOp::Const(1), ExprOp::Const(2)], 1, &[], None)
                .unwrap_err()
                .to_string()
                .contains("leaves 2 values")
        );
    }

    #[test]
    fn getloop_slot_above_one_is_rejected_and_result_type_none() {
        pyo3::prepare_freethreaded_python();
        let r = req(key(0, "a", "p", 0), false, SiteType::Any);
        let e = load_site_program(&r, &[ExprOp::GetLoop(2)], 1, &[], None).unwrap_err();
        assert!(e
            .to_string()
            .contains("slot must be 0 (Index) or 1 (Element)"));
        assert!(load_site_program(&r, &[ExprOp::GetLoop(1), ExprOp::ToBool], 1, &[], None).is_ok());
        assert_eq!(program_result_type(&[ExprOp::GetLoop(2)]), None);
    }

    #[test]
    fn claim_validation_rejects_forged_duplicate_and_unclaimed() {
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let _ = crate::constructors::ensure_type_ids(py);
            let desc = Py::new(
                py,
                crate::descriptors::BytesDescriptor::new(2i64.into_py(py)),
            )
            .unwrap()
            .into_any();
            let table =
                build_site_table(py, 0, 0, desc.bind(py), None, &[false]).expect("site table");
            let key = table.catalog[0].req.key;
            let good = ClaimedSite {
                key,
                is_expr: false,
            };
            assert!(table.validate_claims(&[good]).is_ok());
            let unclaimed = table.validate_claims(&[]).unwrap_err();
            assert!(
                unclaimed.to_string().contains("unclaimed site"),
                "{}",
                unclaimed
            );
            let forged = ClaimedSite {
                key: SiteKey {
                    field: 0,
                    consumer: ConstructorId("a.x"),
                    param: "p",
                    ordinal: 0,
                },
                is_expr: false,
            };
            assert!(matches!(
                table.validate_claims(&[forged]),
                Err(ConstructError::Invariant { .. })
            ));
            assert!(matches!(
                table.validate_claims(&[good, good]),
                Err(ConstructError::Invariant { .. })
            ));
            let wrong_flag = ClaimedSite { key, is_expr: true };
            let err = table.validate_claims(&[wrong_flag]).unwrap_err();
            assert!(matches!(err, ConstructError::Invariant { .. }));
            assert!(err.to_string().contains("is_expr mismatch"));
        });
    }
}
