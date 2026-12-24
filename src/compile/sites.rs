//! 表达式站点表 `SiteTable`、`take_site` 决策契约、旧 `{param: ops}` 过渡适配器与
//! L5b 程序加载校验（op 合法/空程序/`max_stack ≤ 32`/栈类型走查/站点期望类型兼容）。
//!
//! - **必需站点推导**：按 spec 前序遍历字段描述符树（先根 `expr_sites`，再递归 `children`），
//!   为每个 `ExprSiteSpec` 分配 `ordinal`；Python 收集器用同一规则。
//! - **过渡适配器**：旧 `expr_programs[field] = {param: ops}` → 该 `(consumer, param)` 仅一个必需站点时
//!   映射 `ordinal 0`；多个 → `CompilationError("ambiguous …")`。
//! - 本模块在字段编译前对每个站点程序执行 [`load_site_program`]
//!   （编译期拒绝非法 op/空/超栈/类型错误）。
//! - 新 op（`GetLocal`/`GetField`/`GetLoop`/`ToBool`）在此做加载与类型走查；运行期已接入求值。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::nodes::{PyTraverseError, PyVisit};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};

use crate::constructors::spec::{ChildShape, ExprTypeRef, ParamKind};
use crate::constructors::{id_of_type, lookup_with, ConstructorId};
use crate::error::ConstructError;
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
    /// `ExprSiteSpec.site_id`（程序键；旧 `{param: ops}` 字典以 **site_id** 为键，如 Computed 的 `func`）。
    pub site_id: &'static str,
    /// 取自 `ParamKind::StaticOrExprSite { int_literal_is_expr }`。
    pub int_literal_is_expr: bool,
    pub ty: SiteType,
}

/// builder 取到的站点值。
#[derive(Debug, Clone)]
pub enum SiteProgram {
    Expr(ExprProgram),
    Static,
}

/// builder 对站点的事实需求（由描述符参数值精确类型决定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteDemand {
    /// 参数值为精确 bool（bool 恒静态）。
    StaticBool,
    /// 参数值为精确 int 且站点 `int_literal_is_expr == false`。
    StaticInt,
    /// 参数值为 FieldRef/ExprRef/预编译 ops，或 true 站点的精确 int。
    Expr,
}

fn compilation(msg: String) -> ConstructError {
    ConstructError::Compilation { message: msg }
}

/// 每字段站点表。
#[derive(Debug, Default)]
pub struct SiteTable {
    pub field: u32,
    pub required: Vec<RequiredSite>,
    pub programs: HashMap<SiteKey, ExprProgram>,
    cursor: HashMap<(ConstructorId, &'static str), u16>,
    claimed: HashSet<SiteKey>,
    /// 按**消费描述符对象身份**（指针）+ site_id 直取程序（builder/helper 消费入口；
    /// 同字段同名多站点由描述符身份消歧）。
    by_desc: HashMap<(usize, String), ExprProgram>,
    /// 按消费描述符身份 + site_id 的站点要求（局部名类型走查：要求类型 + 错误标签）。
    by_desc_req: HashMap<(usize, String), RequiredSite>,
    /// 本字段站点程序中出现的局部名（去重，首次出现顺序 = `GetLocal(i)` 下标）。
    pub local_names: Vec<String>,
}

impl SiteTable {
    pub fn new(field: u32, required: Vec<RequiredSite>) -> Self {
        Self {
            field,
            required,
            ..Default::default()
        }
    }

    /// 加载站点程序（收集器/适配器入口）：`consumer/param` 不在必需集合、`field` 越界、`ordinal` 重复或
    /// ≥ 声明数 → CompilationError。
    pub fn insert_program(&mut self, key: SiteKey, ops: Vec<ExprOp>) -> Result<(), ConstructError> {
        if key.field != self.field {
            return Err(compilation(format!(
                "site program field {} does not belong to field {}",
                key.field, self.field
            )));
        }
        let Some(req) = self.required.iter().find(|r| r.key == key) else {
            return Err(compilation(format!("unknown site program: {}", key)));
        };
        let _ = req;
        if self.programs.contains_key(&key) {
            return Err(compilation(format!("duplicate site program: {}", key)));
        }
        self.programs.insert(key, ExprProgram::new(ops));
        Ok(())
    }

    /// `take_site` 契约（设计 §2.1）：每个声明站点必须调用一次（含静态）；所有分支 claimed 并推进游标。
    pub fn take_site(
        &mut self,
        consumer: ConstructorId,
        param: &'static str,
        demand: SiteDemand,
    ) -> Result<SiteProgram, ConstructError> {
        // 1. 游标取下一个 RequiredSite；+1；claimed。
        let ord = *self.cursor.get(&(consumer, param)).unwrap_or(&0);
        let next = ord
            .checked_add(1)
            .ok_or_else(|| compilation("site cursor overflow".into()))?;
        self.cursor.insert((consumer, param), next);
        let req = self
            .required
            .iter()
            .find(|r| r.key.consumer == consumer && r.key.param == param && r.key.ordinal == ord)
            .ok_or_else(|| {
                compilation(format!(
                    "builder requested undeclared site: field {} / {} / {} #{}",
                    self.field,
                    consumer.as_str(),
                    param,
                    ord
                ))
            })?;
        self.claimed.insert(req.key);
        // 2. demand 匹配校验。
        if demand == SiteDemand::StaticInt && req.int_literal_is_expr {
            return Err(compilation(format!(
                "site requires an expression program; use SiteDemand::Expr: {}",
                req.key
            )));
        }
        // 3. 决策表。
        let has = self.programs.contains_key(&req.key);
        match (demand, has) {
            (SiteDemand::StaticBool, false) => Ok(SiteProgram::Static),
            (SiteDemand::StaticBool, true) => Err(compilation(format!(
                "bool constant site must not have an expression program, {}",
                req.key
            ))),
            (SiteDemand::StaticInt, false) => Ok(SiteProgram::Static),
            (SiteDemand::StaticInt, true) | (SiteDemand::Expr, true) => {
                Ok(SiteProgram::Expr(self.programs[&req.key].clone()))
            }
            (SiteDemand::Expr, false) => Err(compilation(format!(
                "missing expression program for site {}",
                req.key
            ))),
        }
    }

    /// `Static` 返回后 builder 校验描述符静态值的精确类型。
    pub fn check_static_value(
        demand: SiteDemand,
        is_exact: bool,
        key: &SiteKey,
    ) -> Result<(), ConstructError> {
        if is_exact {
            Ok(())
        } else {
            Err(compilation(match demand {
                SiteDemand::StaticBool => {
                    format!("expected static bool but no site program: {}", key)
                }
                _ => format!("expected static value but no site program: {}", key),
            }))
        }
    }

    /// 字段结束期双向校验：`programs − claimed` → orphan；`required − claimed` → unclaimed。
    /// 字段构建结束：成员类型已全部回填，对**每个**站点程序按其站点要求统一重新走查一次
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

    pub fn finish_field(&self) -> Result<(), ConstructError> {
        let orphans: Vec<&SiteKey> = self
            .programs
            .keys()
            .filter(|k| !self.claimed.contains(*k))
            .collect();
        if !orphans.is_empty() {
            return Err(compilation(format!(
                "orphan site program (no builder claimed it): {}",
                orphans
                    .iter()
                    .map(|k| k.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        let unclaimed: Vec<&SiteKey> = self
            .required
            .iter()
            .map(|r| &r.key)
            .filter(|k| !self.claimed.contains(*k))
            .collect();
        if !unclaimed.is_empty() {
            return Err(compilation(format!(
                "unclaimed site: {}",
                unclaimed
                    .iter()
                    .map(|k| k.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        Ok(())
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

/// 同 [`derive_required_sites`]，并返回每个站点的**消费描述符**（旧适配器按参数值精确类型判定程序归属）。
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

/// RepeatUntil 预编译程序字典中的非站点元数据键（`set_compiled_expr_params` 注入）。
pub const LEGACY_METADATA_KEYS: &[&str] = &["element_field_idx", "index_field_indices"];

/// 旧 `{param: ops}` 过渡适配器：映射为站点程序。
///
/// 每个键映射到该 `param` 的唯一必需站点（`consumer` 任意、ordinal 0）；同参数多个必需站点而仅一份程序
/// → `CompilationError("ambiguous …")`；未知参数 → `unknown site program`。随后对每个程序执行
/// [`load_site_program`]（op/空/栈上限/类型走查/期望类型）。
#[allow(clippy::too_many_arguments)]
pub fn adapt_legacy_programs(
    py: Python<'_>,
    field: u32,
    field_index: usize,
    root: &Bound<'_, PyAny>,
    programs: &Bound<'_, PyAny>,
    wo: &[bool],
) -> Result<SiteTable, ConstructError> {
    let pairs = derive_required_sites_with_descs(py, field, root)?;
    let required: Vec<RequiredSite> = pairs.iter().map(|(r, _)| *r).collect();
    if required.is_empty() {
        // 字段根不是已注册构造器（StructRef 窄例外 / 测试桩）：不做站点校验（收集器按站点输出后不可达）。
        return Ok(SiteTable::new(field, Vec::new()));
    }
    let mut table = SiteTable::new(field, required);
    let dict = programs
        .downcast::<PyDict>()
        .map_err(|_| compilation("expression program must be a dict".to_string()))?;
    for (k, v) in dict.iter() {
        let param: String = crate::value_gate::compile_str(&k)
            .map_err(|e| compilation(format!("expression program key must be str: {}", e)))?;
        if LEGACY_METADATA_KEYS.contains(&param.as_str()) {
            continue;
        }
        // 旧字典键 = site_id。归属判定：同 site_id 的多个站点中，只有**参数值非精确 int/bool**（即需要程序）
        // 的站点才可能拥有程序：恰好一个 → 映射到该站点；零个 → 未知；多个 → 歧义。
        let cands: Vec<(RequiredSite, &Bound<'_, PyAny>)> = pairs
            .iter()
            .filter(|(r, _)| r.site_id == param)
            .map(|(r, d)| (*r, d))
            .collect();
        if cands.is_empty() {
            return Err(compilation(format!(
                "unknown site program: no site for param '{}' (field {})",
                param, field
            )));
        }
        let needing: Vec<(RequiredSite, &Bound<'_, PyAny>)> = cands
            .iter()
            .filter(|(r, d)| site_needs_program(r, d))
            .map(|(r, d)| (*r, *d))
            .collect();
        if needing.is_empty() {
            return Err(compilation(format!(
                "unknown site program: no site for param '{}' needs a program (all {} candidates are static constants) (field {})",
                param,
                cands.len(),
                field
            )));
        }
        if needing.len() > 1 {
            return Err(compilation(format!(
                "ambiguous site program: param '{}' has {} required sites needing a program but one legacy program (field {}); \
                 BL-08b collector emits per-site programs",
                param,
                needing.len(),
                field
            )));
        }
        let req = needing[0].0;
        let needing_desc_ptr = needing[0].1.as_ptr() as usize;
        let ops = crate::compile::parse_expr_ops_from_py(&v)?;
        let prog = load_site_program(&req, &ops, field_index, wo, None)?;
        table
            .by_desc
            .insert((needing_desc_ptr, req.site_id.to_string()), prog.clone());
        table.programs.insert(req.key, prog);
    }
    Ok(table)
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
/// 未知消费者/站点 → `CompilationError`；随后 `load_site_program` 校验。旧扁平 `{param: ops}` 字典
/// 仍传入（过渡回退）：其中能被站点表唯一归属的程序用于校验，不能再归属的键报 unknown。
#[allow(clippy::too_many_arguments)]
pub fn build_site_table(
    py: Python<'_>,
    field: u32,
    field_index: usize,
    root: &Bound<'_, PyAny>,
    site_programs: Option<&Bound<'_, PyAny>>,
    legacy: Option<&Bound<'_, PyAny>>,
    wo: &[bool],
) -> Result<SiteTable, ConstructError> {
    let pairs = derive_required_sites_with_descs(py, field, root)?;
    let required: Vec<RequiredSite> = pairs.iter().map(|(r, _)| *r).collect();
    if required.is_empty() {
        return Ok(SiteTable::new(field, Vec::new()));
    }
    let mut table = SiteTable::new(field, required);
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
            // **不变量**：同一描述符实例（同 ptr + site_id）在树中出现多次（Sequence/Select 复用同实例）时，
            // 各 ordinal 的必需站点共享同一份程序（Python 收集器按 id 去重只发一条；程序来自同一实例的
            // 同一参数值，恒相同）。programs 对每个 RequiredSite.key 填满，保证 take_site 不缺。
            for req in &matches {
                let prog = load_site_program(req, &ops, field_index, wo, None)?;
                table
                    .by_desc
                    .insert((cptr, req.site_id.to_string()), prog.clone());
                table
                    .by_desc_req
                    .insert((cptr, req.site_id.to_string()), *req);
                table.programs.insert(req.key, prog);
            }
        }
    }
    if let Some(legacy) = legacy {
        if let Ok(dict) = legacy.downcast::<PyDict>() {
            for (k, v) in dict.iter() {
                let param: String = crate::value_gate::compile_str(&k).map_err(|e| {
                    compilation(format!("expression program key must be str: {}", e))
                })?;
                if LEGACY_METADATA_KEYS.contains(&param.as_str()) {
                    continue;
                }
                // 该 site_id 的全部必需站点已由站点表覆盖 → 跳过旧扁平键。
                // 旧扁平键归属（严格规则：0 → unknown；>1 → ambiguous；bool/int_literal_is_expr 纳入判定）。
                let cands: Vec<(RequiredSite, &Bound<'_, PyAny>)> = pairs
                    .iter()
                    .filter(|(r, _)| r.site_id == param)
                    .map(|(r, d)| (*r, d))
                    .collect();
                if cands.is_empty() {
                    return Err(compilation(format!(
                        "unknown site program: no site for param '{}' (field {})",
                        param, field
                    )));
                }
                // 该 site_id 的全部必需站点已由站点表覆盖 → 跳过旧扁平键。
                if cands
                    .iter()
                    .all(|(r, _)| table.programs.contains_key(&r.key))
                {
                    continue;
                }
                trace_legacy_fallback(field, &param);
                let needing: Vec<(RequiredSite, &Bound<'_, PyAny>)> = cands
                    .iter()
                    .filter(|(r, d)| site_needs_program(r, d))
                    .map(|(r, d)| (*r, *d))
                    .collect();
                if needing.is_empty() {
                    return Err(compilation(format!(
                        "unknown site program: no site for param '{}' needs a program (all {} candidates are static constants) (field {})",
                        param,
                        cands.len(),
                        field
                    )));
                }
                if needing.len() > 1 {
                    return Err(compilation(format!(
                        "ambiguous site program: param '{}' has {} required sites needing a program but one legacy program (field {}); \
                         BL-08b collector emits per-site programs",
                        param,
                        needing.len(),
                        field
                    )));
                }
                let (req, desc) = needing[0];
                let v = normalize_getlocal(py, &v, &mut table)?;
                let _count_guard = set_pending_local_count(table.local_names.len());
                let ops = crate::compile::parse_expr_ops_from_py(&v)?;
                let prog = load_site_program(&req, &ops, field_index, wo, None)?;
                table.by_desc.insert(
                    (desc.as_ptr() as usize, req.site_id.to_string()),
                    prog.clone(),
                );
                table
                    .by_desc_req
                    .insert((desc.as_ptr() as usize, req.site_id.to_string()), req);
                table.programs.insert(req.key, prog);
            }
        }
    }
    Ok(table)
}

/// 旧扁平键归属判定：参数值为精确 bool（恒静态），或精确 int 且站点 `int_literal_is_expr == false`
/// → 不需要程序；否则需要。
fn site_needs_program(r: &RequiredSite, d: &Bound<'_, PyAny>) -> bool {
    d.getattr(r.key.param)
        .map(|v| {
            !(crate::value_gate::compile_bool(&v).is_ok()
                || (crate::value_gate::compile_int(&v).is_ok() && !r.int_literal_is_expr))
        })
        .unwrap_or(true)
}

/// 旧扁平回退命中时的诊断（设置 `NEOCONSTRUCT_TRACE_SITES=1` 时输出）。
fn trace_legacy_fallback(field: u32, param: &str) {
    if std::env::var_os("NEOCONSTRUCT_TRACE_SITES").is_some() {
        eprintln!(
            "[sites] field {}: legacy flat program '{}' used (site table did not cover it)",
            field, param
        );
    }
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
/// 内层 guard 退出后外层必须继续使用自己的站点表，不得回退到旧扁平程序。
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
    // 类型走查：栈元素为 SiteType。
    let mut stack: Vec<SiteType> = Vec::new();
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
                // 引用 Bytes/Object 根类型字段的 GetInt 在加载时改写为 GetField（对象读取）；
                // 类型按 Object/Bytes 走查 → 对象参与算术在编译期拒绝。
                stack.push(match field_site_type(*idx) {
                    Some(t @ (SiteType::Bytes | SiteType::Object)) => t,
                    _ => SiteType::Int,
                });
            }
            ExprOp::Const(_) => stack.push(SiteType::Int),
            ExprOp::GetLocal(i) => {
                // 下标须在字段局部名范围内；类型取消费者读取时记录的成员根类型（首次加载时尚未记录 → Any，
                // 消费者读取时按站点要求类型重新走查）。
                if (*i as usize) >= pending_local_count() {
                    return Err(type_err(
                        format!(
                            "GetLocal({}) index out of range (field locals: {})",
                            i,
                            pending_local_count()
                        ),
                        req,
                    ));
                }
                stack.push(local_type(field_index, *i as usize).unwrap_or(SiteType::Any));
            }
            ExprOp::GetField(idx) => {
                if *idx >= field_index {
                    return Err(type_err(
                        format!("GetField({}) must reference an earlier field", idx),
                        req,
                    ));
                }
                stack.push(SiteType::Object);
            }
            ExprOp::GetLoop(slot) => {
                if *slot > 1 {
                    return Err(type_err(
                        format!("GetLoop({}) slot must be 0 (Index) or 1 (Element)", slot),
                        req,
                    ));
                }
                // Index 恒 Int；Element 类型由 RepeatUntil inner 决定（builder 改写时按 inner 根类型
                // 选 GetInt/GetField 并复校验），加载期按 Any 放行。
                stack.push(if *slot == 0 {
                    SiteType::Int
                } else {
                    SiteType::Any
                });
            }
            ExprOp::ToBool => {
                if stack.pop().is_none() {
                    return Err(type_err("ToBool: stack underflow".into(), req));
                }
                stack.push(SiteType::Bool);
            }
            ExprOp::Neg | ExprOp::Not => {
                let a = stack
                    .pop()
                    .ok_or_else(|| type_err("unary op: stack underflow".into(), req))?;
                if !matches!(a, SiteType::Int | SiteType::Any) {
                    return Err(type_err(
                        format!(
                            "object value cannot participate in arithmetic: {:?} operand",
                            a
                        ),
                        req,
                    ));
                }
                stack.push(SiteType::Int);
            }
            _ => {
                let b = stack
                    .pop()
                    .ok_or_else(|| type_err("binary op: stack underflow".into(), req))?;
                let a = stack
                    .pop()
                    .ok_or_else(|| type_err("binary op: stack underflow".into(), req))?;
                for t in [a, b] {
                    if !matches!(t, SiteType::Int | SiteType::Any) {
                        return Err(type_err(
                            format!(
                                "object value cannot participate in arithmetic: {:?} operand",
                                t
                            ),
                            req,
                        ));
                    }
                }
                stack.push(SiteType::Int);
            }
        }
    }
    if stack.len() != 1 {
        return Err(type_err(
            format!(
                "expression leaves {} values on the stack (expected 1)",
                stack.len()
            ),
            req,
        ));
    }
    let result = stack[0];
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

/// 程序结果类型（`Computed(prog)` 的 `site_type()`）：按 §2.2 走查；需 locals/越界等错误返回 `None`
///（调用方退化为 Any；完整校验由 `load_site_program` 承担）。
pub fn program_result_type(ops: &[ExprOp]) -> Option<SiteType> {
    let mut stack: Vec<SiteType> = Vec::new();
    for op in ops {
        match op {
            ExprOp::GetInt(_) | ExprOp::Const(_) => stack.push(SiteType::Int),
            ExprOp::GetLocal(_) => return None,
            ExprOp::GetField(_) => stack.push(SiteType::Object),
            ExprOp::GetLoop(s) => {
                if *s > 1 {
                    return None;
                }
                stack.push(if *s == 0 {
                    SiteType::Int
                } else {
                    SiteType::Object
                });
            }
            ExprOp::ToBool => {
                stack.pop()?;
                stack.push(SiteType::Bool);
            }
            ExprOp::Neg | ExprOp::Not => {
                stack.pop()?;
                stack.push(SiteType::Int);
            }
            _ => {
                stack.pop()?;
                stack.pop()?;
                stack.push(SiteType::Int);
            }
        }
    }
    (stack.len() == 1).then(|| stack[0])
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

    fn table(required: Vec<RequiredSite>) -> SiteTable {
        SiteTable::new(0, required)
    }

    #[test]
    fn decision_table_all_branches() {
        // StaticBool 无程序 → Static；有程序 → 错误（已 claimed）。
        let k = key(0, "a.x", "p", 0);
        let mut t = table(vec![req(k, true, SiteType::Bool)]);
        assert!(matches!(
            t.take_site(ConstructorId("a.x"), "p", SiteDemand::StaticBool),
            Ok(SiteProgram::Static)
        ));
        assert!(t.finish_field().is_ok());
        let mut t = table(vec![req(k, true, SiteType::Bool)]);
        t.insert_program(k, vec![ExprOp::Const(1)]).unwrap();
        let e = t
            .take_site(ConstructorId("a.x"), "p", SiteDemand::StaticBool)
            .unwrap_err();
        assert!(matches!(e, ConstructError::Compilation { .. }));
        assert!(
            t.finish_field().is_ok(),
            "claimed on error; finish_field must not double-report"
        );

        // StaticInt 无程序 → Static；有程序 → Expr；true 站点传 StaticInt → 匹配错误。
        let mut t = table(vec![req(k, false, SiteType::Int)]);
        assert!(matches!(
            t.take_site(ConstructorId("a.x"), "p", SiteDemand::StaticInt),
            Ok(SiteProgram::Static)
        ));
        let mut t = table(vec![req(k, false, SiteType::Int)]);
        t.insert_program(k, vec![ExprOp::Const(2)]).unwrap();
        assert!(matches!(
            t.take_site(ConstructorId("a.x"), "p", SiteDemand::StaticInt),
            Ok(SiteProgram::Expr(_))
        ));
        let mut t = table(vec![req(k, true, SiteType::Int)]);
        let e = t
            .take_site(ConstructorId("a.x"), "p", SiteDemand::StaticInt)
            .unwrap_err();
        assert!(e
            .to_string()
            .contains("site requires an expression program"));

        // Expr 无程序 → missing；有程序 → Expr。
        let mut t = table(vec![req(k, true, SiteType::Int)]);
        let e = t
            .take_site(ConstructorId("a.x"), "p", SiteDemand::Expr)
            .unwrap_err();
        assert!(e.to_string().contains("missing expression program"));
        let mut t = table(vec![req(k, true, SiteType::Int)]);
        t.insert_program(k, vec![ExprOp::Const(1)]).unwrap();
        assert!(matches!(
            t.take_site(ConstructorId("a.x"), "p", SiteDemand::Expr),
            Ok(SiteProgram::Expr(_))
        ));
        assert!(t.finish_field().is_ok());
    }

    #[test]
    fn cursor_undeclared_orphan_unclaimed_and_load_time_validation() {
        let mut t = table(vec![]);
        let e = t
            .take_site(ConstructorId("a.x"), "p", SiteDemand::Expr)
            .unwrap_err();
        assert!(e.to_string().contains("undeclared site"));
        // 两个同参数站点：两次 take 各自认领；第三次 → undeclared。
        let mut t = table(vec![
            req(key(0, "a.x", "p", 0), false, SiteType::Int),
            req(key(0, "a.x", "p", 1), false, SiteType::Int),
        ]);
        assert!(matches!(
            t.take_site(ConstructorId("a.x"), "p", SiteDemand::StaticInt),
            Ok(SiteProgram::Static)
        ));
        assert!(matches!(
            t.take_site(ConstructorId("a.x"), "p", SiteDemand::StaticInt),
            Ok(SiteProgram::Static)
        ));
        assert!(t
            .take_site(ConstructorId("a.x"), "p", SiteDemand::StaticInt)
            .is_err());
        assert!(t.finish_field().is_ok());
        // orphan：带程序但未 take。
        let k = key(0, "a.x", "p", 0);
        let mut t = table(vec![req(k, false, SiteType::Int)]);
        t.insert_program(k, vec![ExprOp::Const(1)]).unwrap();
        assert!(t
            .finish_field()
            .unwrap_err()
            .to_string()
            .contains("orphan site program"));
        // unclaimed：声明但未 take（含 false/静态站点）。
        let t = table(vec![req(k, false, SiteType::Int)]);
        assert!(t
            .finish_field()
            .unwrap_err()
            .to_string()
            .contains("unclaimed site"));
        // 加载期：未知/重复/越界。
        let mut t = table(vec![req(k, false, SiteType::Int)]);
        assert!(t
            .insert_program(key(0, "a.x", "q", 0), vec![ExprOp::Const(1)])
            .unwrap_err()
            .to_string()
            .contains("unknown site program"));
        assert!(t
            .insert_program(key(1, "a.x", "p", 0), vec![ExprOp::Const(1)])
            .unwrap_err()
            .to_string()
            .contains("does not belong"));
        t.insert_program(k, vec![ExprOp::Const(1)]).unwrap();
        assert!(t
            .insert_program(k, vec![ExprOp::Const(1)])
            .unwrap_err()
            .to_string()
            .contains("duplicate site program"));
    }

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
}
