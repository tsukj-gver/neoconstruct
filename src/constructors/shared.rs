//! 层/职责：L4b 共享编译辅助——属性读取、宿主/局部名解析、局部作用域栈与 meta 收尾。

use super::spec::ConstructorSpec;
use crate::constructors::{BuiltNode, Compiler};
use crate::error::ConstructError;
use crate::expr::ExprProgram;
use crate::nodes::strings::encoding::Encoding;
use crate::nodes::struct_node::{FieldMode, ValueKind};
use crate::value_gate::{compile_bool, compile_bytes, compile_str, type_dict_lookup};
use pyo3::prelude::*;

/// 构造编译期错误使用的字段路径字符串（"field {index}"）。
///
/// BitsInteger 编译期错误使用此路径（不含父 Struct 字段名上下文，
/// 后者由 `with_field_context` 在上层附加）。
pub(crate) fn path_for_field(field_index: usize) -> String {
    format!("field {}", field_index)
}
/// 从 Python 描述符对象读取 `encoding` 属性并解析为 [`Encoding`]。
///
/// 编译期一次调用，运行时零开销。
///
/// # 错误
///
/// [`ConstructError::Compilation`]：encoding 缺失、非字符串、或 [`Encoding::from_user_str`]
/// 失败（未识别 / 无后缀编码，携带编码引导文本）。
pub(crate) fn parse_encoding_attr(
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<Encoding, ConstructError> {
    let encoding_obj = desc
        .getattr("encoding")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "String descriptor missing 'encoding' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    let encoding_str: String =
        compile_str(&encoding_obj).map_err(|_| ConstructError::Compilation {
            message: format!(
                "String descriptor 'encoding' attribute must be a str (field index {})",
                field_index
            ),
        })?;
    Encoding::from_user_str(&encoding_str).map_err(|e| match e {
        // from_user_str 失败时已是 Compilation 变体；附加 field_index 上下文。
        ConstructError::Compilation { message } => ConstructError::Compilation {
            message: format!("{} (field index {})", message, field_index),
        },
        other => other,
    })
}
/// 从 Python 描述符对象读取可选的 `term` 字节串属性。
///
/// 用于 [`CStringDescriptor`] / [`NullTerminatedDescriptor`]。
///
/// # 参数
///
/// - `desc`：Python 描述符。
/// - `encoding`：已解析的编码（用于生成默认 term）。
/// - `field_index`：字段索引（错误信息用）。
///
/// # 返回
///
/// `term` 字节串。若 Python 侧 `term=None`，返回 `encoding.default_term()`
/// （即编码单元的全零字节串）。
pub(crate) fn parse_term_attr(
    desc: &Bound<'_, PyAny>,
    encoding: Encoding,
    field_index: usize,
) -> Result<Vec<u8>, ConstructError> {
    let term_obj = desc
        .getattr("term")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "String descriptor missing 'term' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    // None → 默认 term（编码单元全零字节串）
    if term_obj.is_none() {
        return Ok(encoding.default_term());
    }
    compile_bytes(&term_obj).map_err(|_| ConstructError::Compilation {
        message: format!(
            "String descriptor 'term' attribute must be bytes or None (field index {})",
            field_index
        ),
    })
}
/// 从 Python 描述符对象读取 `pad` 字节串属性。
///
/// 用于 [`NullStrippedDescriptor`]。Python 侧默认 `pad=b"\x00"`。
pub(crate) fn parse_pad_attr(
    desc: &Bound<'_, PyAny>,
    field_index: usize,
) -> Result<Vec<u8>, ConstructError> {
    let pad_obj = desc
        .getattr("pad")
        .map_err(|e| ConstructError::Compilation {
            message: format!(
                "String descriptor missing 'pad' attribute: {} (field index {})",
                e, field_index
            ),
        })?;
    compile_bytes(&pad_obj).map_err(|_| ConstructError::Compilation {
        message: format!(
            "String descriptor 'pad' attribute must be bytes (field index {})",
            field_index
        ),
    })
}
/// 从 Python 描述符对象读取 bool 属性（带默认值）。
pub(crate) fn parse_bool_attr(
    desc: &Bound<'_, PyAny>,
    name: &str,
    default: bool,
    field_index: usize,
) -> Result<bool, ConstructError> {
    match desc.getattr(name) {
        Ok(v) => compile_bool(&v).map_err(|_| ConstructError::Compilation {
            message: format!(
                "String descriptor '{}' attribute must be bool (field index {})",
                name, field_index
            ),
        }),
        Err(_) => Ok(default),
    }
}
/// 编译期解析按名引用：先同时收集 host + locals 命中，再判定（§4.1）。
pub(crate) fn resolve_context_name(
    py: Python<'_>,
    name: &str,
    consumer_index: usize,
) -> Result<crate::site_types::ResolvedRef, ConstructError> {
    let compile_err = |msg: String| ConstructError::Compilation { message: msg };
    let host = current_host_fields().and_then(|fields| {
        fields
            .iter()
            .enumerate()
            .find(|(_, (n, _))| n == name)
            .map(|(idx, (_, wo))| (idx, *wo))
    });
    let local_hits: Vec<usize> = LOCALS_STACK.with(|s| {
        s.borrow()
            .iter()
            .enumerate()
            .filter(|(_, names)| names.iter().any(|n| n.name == name))
            .map(|(level, _)| level)
            .collect()
    });
    // 同层只可引用前序成员：名字所在成员序 ≥ 当前编译中的消费者成员序 → 前向引用。
    // 同层只可引用前序成员：名字**声明层**的成员序 ≥ 该层当前正在编译的消费者成员序 → 前向引用。
    // 按层比较（嵌套包装器各有自己的成员序），外层已声明成员对内层可见。
    let forward = LOCALS_STACK.with(|s| {
        let stack = s.borrow();
        let consumer = MEMBER_INDEX_STACK.with(|m| m.borrow().clone());
        stack
            .iter()
            .enumerate()
            .rev()
            .find_map(|(level, names)| {
                let n = names.iter().find(|n| n.name == name)?;
                let c = consumer.get(level).copied()?;
                Some((n.member_index, c))
            })
            .filter(|(declared, c)| *declared >= *c)
    });
    if let Some((m, c)) = forward {
        return Err(compile_err(format!(
            "forward local reference '{}': wrapper member index {} is not declared before the consumer (member index {})",
            name, m, c
        )));
    }
    if host.is_some() && !local_hits.is_empty() {
        return Err(compile_err(format!(
            "ambiguous context reference '{}': struct field and wrapper-local name",
            name
        )));
    }
    if local_hits.len() >= 2 {
        return Err(compile_err(format!(
            "ambiguous context reference '{}': multiple wrapper-local names",
            name
        )));
    }
    if let Some((idx, wo)) = host {
        if wo {
            return Err(compile_err(format!(
                "context reference '{}' refers to a WO (write-only) field",
                name
            )));
        }
        if idx >= consumer_index {
            return Err(compile_err(format!(
                "forward context reference '{}' (field index {} declared after the consumer at index {})",
                name, idx, consumer_index
            )));
        }
        return Ok(crate::site_types::ResolvedRef::Frame(idx));
    }
    if !local_hits.is_empty() {
        return Ok(crate::site_types::ResolvedRef::Local(
            pyo3::types::PyString::new_bound(py, name).unbind(),
        ));
    }
    Err(compile_err(format!(
        "unresolved context reference '{}': not a struct field or wrapper-local name \
         (nested Struct classes are isolated; Probe/Checksum/bytesfunc cannot reference outer fields)",
        name
    )))
}
/// 表达式 `GetLocal(name)` 的可见性校验——与按名消费者 `resolve_context_name` 同规则
/// （宿主字段与局部名同名 → 歧义；不可见 → unresolved；解析到宿主字段也拒绝：Python 收集器只对
/// 非宿主字段的命名引用发射 getlocal，到这里说明作用域不一致）。
pub(crate) fn resolve_local_name(
    name: &str,
    consumer_index: usize,
) -> Result<crate::site_types::SiteType, ConstructError> {
    Python::with_gil(|py| -> Result<_, ConstructError> {
        match resolve_context_name(py, name, consumer_index)? {
            crate::site_types::ResolvedRef::Local(_) => {
                let ty = LOCALS_STACK.with(|s| {
                    s.borrow()
                        .iter()
                        .rev()
                        .flat_map(|names| names.iter())
                        .find(|n| n.name == name)
                        .and_then(|n| n.ty.get())
                });
                Ok(ty.unwrap_or(crate::site_types::SiteType::Any))
            }
            crate::site_types::ResolvedRef::Frame(_) => Err(ConstructError::Compilation {
                message: format!(
                    "local-name reference '{}' resolves to a struct field; use the field reference directly",
                    name
                ),
            }),
        }
    })
}
/// 收集包装器局部名（wrapper-local）：`Renamed(name, subcon)`（`struct.renamed`）成员的 name，
/// 以及**已注册构造器**（内部描述符，按 `__constructor_id__` 判定）自带的 `name` 属性。
///
/// 不再按类型名 `"Renamed"` / `__module__` 元数据判定。`getattr("name")` 只对
/// `struct.renamed` 或 MRO 中**未定义 `__getattr__`** 的已注册构造器执行（避免触发用户子类的
/// `__getattr__` 副作用）；仅接受精确 str（C 级 to_cow）。
pub(crate) fn collect_local_names(subcons: &Bound<'_, pyo3::types::PyList>) -> Vec<LocalScopeName> {
    let mut names = Vec::new();
    for (member_index, sub) in subcons.iter().enumerate() {
        let ty = sub.get_type();
        let id = crate::constructors::id_of_type(&ty);
        let is_renamed = id.as_deref() == Some(STRUCT_RENAMED_ID);
        let registered = crate::constructors::lookup_with(
            crate::constructors::current_overlay(),
            &id.unwrap_or_default(),
        )
        .is_some();
        if !is_renamed && !(registered && type_dict_lookup(&ty, "__getattr__").is_none()) {
            continue;
        }
        if let Ok(name_obj) = sub.getattr("name") {
            if let Ok(s) = name_obj.downcast::<pyo3::types::PyString>() {
                names.push(LocalScopeName::named(
                    s.to_cow().map(|c| c.to_string()).unwrap_or_default(),
                    member_index,
                ));
            }
        }
    }
    names
}

thread_local! {
    /// 编译期包装器局部名作用域栈（Sequence/Union/FocusedSeq 进入时 push，退出 pop）。
    /// 编译在 GIL 下单线程执行；用 thread_local 避免给 ~40 个 build_* 透传新参数。
    static LOCALS_STACK: std::cell::RefCell<Vec<Vec<LocalScopeName>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// 每层包装器作用域当前正在编译的成员序（与 LOCALS_STACK 同层同步 push/pop；usize::MAX = 尚未进入成员）。
    static MEMBER_INDEX_STACK: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    /// 宿主字段名 → (idx, is_wo)，`compile_schema` 入口设置。
    /// 宿主字段表栈（每层 compile 一个条目；RAII `HostGuard` push/pop，成功/Err/panic 均恢复）。
    static HOST_STACK: std::cell::RefCell<Vec<Vec<(String, bool)>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 单次编译的宿主字段表 guard：push 当前 `(name, is_wo)`，Drop 弹出——`compile_schema`
/// 任意 `?` 早退或 panic（pyo3 边界转 PanicException，栈展开）都恢复外层状态；可重入
/// 编译（内层 compile）只看到内层表，退出后外层表原样。locals 栈由 `LocalsGuard` 独立
/// 管理，二者互不清理。
pub(crate) struct HostGuard;

impl HostGuard {
    pub(crate) fn push(field_names: &[String], modes: &[FieldMode]) -> Self {
        let table: Vec<(String, bool)> = field_names
            .iter()
            .zip(modes.iter())
            .map(|(n, m)| (n.clone(), matches!(m, FieldMode::Wo)))
            .collect();
        HOST_STACK.with(|s| s.borrow_mut().push(table));
        HostGuard
    }
}

impl Drop for HostGuard {
    fn drop(&mut self) {
        HOST_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// 当前编译层的宿主字段表（无编译进行中为 None）。
fn current_host_fields() -> Option<Vec<(String, bool)>> {
    HOST_STACK.with(|s| s.borrow().last().cloned())
}

/// 包装器局部作用域中的一个名字：成员序（前向引用判定：消费者只能引用成员序更小的名字）与
/// 该成员编译完成后记录的根值类型（供表达式 `GetLocal` 做类型走查；未记录前为 None）。
#[derive(Debug)]
pub(crate) struct LocalScopeName {
    pub name: String,
    pub member_index: usize,
    pub ty: std::cell::Cell<Option<crate::site_types::SiteType>>,
}

impl LocalScopeName {
    pub(crate) fn named(name: impl Into<String>, member_index: usize) -> Self {
        Self {
            name: name.into(),
            member_index,
            ty: std::cell::Cell::new(None),
        }
    }
}

/// 设置当前（最内层）成员序的 guard（Drop 恢复；无包装器作用域时为空操作）。
pub(crate) struct MemberIndexGuard(Option<usize>);

pub(crate) fn enter_member(idx: usize) -> MemberIndexGuard {
    MemberIndexGuard(MEMBER_INDEX_STACK.with(|s| {
        let mut stack = s.borrow_mut();
        if stack.is_empty() {
            None
        } else {
            Some(std::mem::replace(stack.last_mut().unwrap(), idx))
        }
    }))
}

impl Drop for MemberIndexGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.0 {
            MEMBER_INDEX_STACK.with(|s| {
                if let Some(top) = s.borrow_mut().last_mut() {
                    *top = prev;
                }
            });
        }
    }
}

/// 记录刚编译完成的成员的根值类型（顶层作用域内同名条目）。
pub(crate) fn record_member_type(name: &str, ty: crate::site_types::SiteType) {
    LOCALS_STACK.with(|s| {
        if let Some(top) = s.borrow().last() {
            for e in top.iter() {
                if e.name == name {
                    e.ty.set(Some(ty));
                }
            }
        }
    });
}

/// 进入包装器局部作用域（RAII guard，Drop pop）。
pub(crate) struct LocalsGuard;

impl LocalsGuard {
    pub(crate) fn push(names: Vec<LocalScopeName>) -> Self {
        LOCALS_STACK.with(|s| s.borrow_mut().push(names));
        MEMBER_INDEX_STACK.with(|s| s.borrow_mut().push(usize::MAX));
        LocalsGuard
    }
}

impl Drop for LocalsGuard {
    fn drop(&mut self) {
        LOCALS_STACK.with(|s| {
            s.borrow_mut().pop();
        });
        MEMBER_INDEX_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// `struct.renamed`（`Renamed(name, subcon)` 包装器）的 ConstructorId 字面量。
pub(crate) const STRUCT_RENAMED_ID: &str = "struct.renamed";

/// 读取 `Static` / `StaticOrExprSite` 参数的描述符属性。
/// - 必填缺失 → `Compilation("{owner} missing '{name}' attribute: {e} (field index {i})")`；
/// - 可选缺失 → `None`（调用方按默认值处理，不报错）。
pub(crate) fn required_attr<'a>(
    c: &Compiler<'a>,
    desc: &'a Bound<'a, PyAny>,
    owner: &str,
    name: &str,
) -> Result<Bound<'a, PyAny>, ConstructError> {
    let spec_owner = owner;
    let _ = spec_owner;
    match desc.getattr(name) {
        Ok(v) => Ok(v),
        Err(e) => Err(ConstructError::Compilation {
            message: format!(
                "{} missing '{}' attribute: {} (field index {})",
                owner, name, e, c.field_index
            ),
        }),
    }
}
pub(crate) fn param_attr<'a>(
    c: &Compiler<'a>,
    desc: &'a Bound<'a, PyAny>,
    spec: &ConstructorSpec,
    owner: &str,
    name: &str,
) -> Result<Option<Bound<'a, PyAny>>, ConstructError> {
    let p = spec
        .params
        .iter()
        .find(|p| p.name == name)
        .expect("param declared in spec");
    match desc.getattr(name) {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            if p.required {
                Err(ConstructError::Compilation {
                    message: format!(
                        "{} missing '{}' attribute: {} (field index {})",
                        owner, name, e, c.field_index
                    ),
                })
            } else {
                Ok(None)
            }
        }
    }
}
/// `StaticOrExprSite` 站点程序：按消费描述符身份 + site_id 直取；缺失即为编译错误。
pub(crate) fn site_program(
    c: &Compiler<'_>,
    desc: &Bound<'_, PyAny>,
    spec: &ConstructorSpec,
    site_id: &str,
    msgs: &SiteMessages,
) -> Result<ExprProgram, ConstructError> {
    // 按站点程序直取（消费描述符身份 + site_id）。
    if let Some(prog) = crate::compile::sites::current_site_program(desc, site_id)? {
        return Ok(prog);
    }
    let site = spec
        .expr_sites
        .iter()
        .find(|s| s.site_id == site_id)
        .expect("site declared in spec");
    Err(ConstructError::Compilation {
        message: format!(
            "{} field has non-constant {} but no expression program was provided (field index {})",
            msgs.what, site.param, c.field_index
        ),
    })
}
/// 编译器按 spec 填充 `expr_derived`（站点程序非空 ⇔ 实例化默认值降为 Optional）。
pub(crate) fn finish_meta(mut built: BuiltNode, expr_derived: bool) -> BuiltNode {
    if let ValueKind::Instance { expr_derived: e } = &mut built.meta.value {
        *e = expr_derived;
    }
    built
}

/// 缺少站点程序时的错误文案前缀。
pub(crate) struct SiteMessages {
    /// 无程序文案里的对象名（"Bytes"/"Array"）。
    pub(crate) what: &'static str,
}

#[cfg(test)]
mod host_scope_tests {
    use super::*;

    fn modes(n: usize) -> Vec<FieldMode> {
        vec![FieldMode::Rw; n]
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn host_guard_is_raii_and_reentrant() {
        assert!(current_host_fields().is_none());
        pyo3::prepare_freethreaded_python();
        Python::with_gil(|py| {
            let outer_names = names(&["a", "b"]);
            let outer = HostGuard::push(&outer_names, &modes(2));
            // 消费者在字段 1：只能引用更早的字段 0（自身/更后 = 前向引用）。
            assert!(matches!(
                resolve_context_name(py, "a", 1),
                Ok(crate::site_types::ResolvedRef::Frame(0))
            ));
            assert!(resolve_context_name(py, "b", 1).is_err());
            // 可重入：内层编译只看到内层表；外层名字在内层不可见。
            let inner_names = names(&["x"]);
            let inner = HostGuard::push(&inner_names, &modes(1));
            assert!(resolve_context_name(py, "b", 0).is_err());
            // 内层字段 x 对位于其后（index 1）的消费者可见。
            assert!(matches!(
                resolve_context_name(py, "x", 1),
                Ok(crate::site_types::ResolvedRef::Frame(0))
            ));
            // 内层 locals 与 host 独立：内层 push 的 locals 不影响 host 表。
            let _lg = LocalsGuard::push(vec![LocalScopeName::named("l", 0)]);
            assert!(matches!(
                resolve_context_name(py, "l", 0),
                Ok(crate::site_types::ResolvedRef::Local(_))
            ));
            drop(inner); // 模拟内层 Err 早退（guard Drop）
            assert!(matches!(
                resolve_context_name(py, "a", 1),
                Ok(crate::site_types::ResolvedRef::Frame(0))
            ));
            drop(_lg);
            drop(outer);
            assert!(current_host_fields().is_none());
            assert!(LOCALS_STACK.with(|s| s.borrow().is_empty()));
        });
    }
}
