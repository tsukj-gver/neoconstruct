//! 层/职责：L5b Schema 编译（同文件含 L5a 的 `compile_schema` 入口与类声明校验）—— 描述符 → Node 执行树。
//! 单元测试位于同目录 `tests.rs`（`#[cfg(test)] mod tests;`）；站点表见 `sites.rs`。
//!
//! ## 一次 FFI 穿越
//!
//! `compile_schema` 是 Python→Rust 的编译期 FFI 入口，在 `__init_subclass__`
//! 中调用一次。Rust 内部遍历描述符列表，识别描述符种类并读取参数，构建对应的
//! 执行树节点（[`crate::nodes::Node`]），最终组装为
//! [`crate::schema::CompiledSchema`] 返回。编译期参数只接受精确内置对象
//! （经 [`crate::value_gate`] 的 `compile_*` 读取；非精确对象是 `CompilationError`）。
//!
//! ## 描述符类型识别策略
//!
//! 见 `build_node_with_meta`：
//! 1. 类型 MRO 上的 `__constructor_id__` → 构造器注册表 → 族 builder
//!    （builder 位于 `constructors/family_c1..c4`；参数/站点共享辅助位于 `constructors/shared`）
//! 2. 未声明构造器 ID 的唯一例外：StructMixin 类引用 → [`Node::StructRef`]
//! 3. 其余 → `ConstructError::Compilation`
//!
//! ## 前向引用处理
//!
//! 当描述符是 StructMixin 子类但尚未完成编译（延迟桩），编译器仍构建
//! [`Node::StructRef`](crate::nodes::struct_ref::StructRefNode)（存类引用）。
//! 运行时通过 `cls._construct_compiled` 动态解析。
// pyo3 0.22 的 #[pyfunction] 宏在展开返回 PyResult<T> 的包装代码时，
// 会生成 `PyErr.into()` 形式的冗余转换，触发 clippy::useless_conversion。
// 这是宏的已知行为（不是用户代码问题），在此模块级别抑制该 lint。
// 后续升级 pyo3 版本后若修复，可移除此属性。
#![allow(clippy::useless_conversion)]
// clippy 对带文档注释的 thread_local! 宏误报 missing_const_for_thread_local（初始化器已是 const）。
#![allow(clippy::missing_const_for_thread_local)]

use crate::constructors::{BuilderFrame, BuiltNode, NodeMeta};
use crate::error::ConstructError;
use crate::nodes::struct_node::{FieldMode, InitDefault, StructField, ValueKind};
use crate::nodes::struct_ref::StructRefNode;
use crate::nodes::{Construct, Node};
use crate::schema::CompiledSchema;
use crate::value_gate::{repr_user, type_dict_lookup};
use pyo3::prelude::*;
use pyo3::types::PyType;

/// 单个字段的编译期摘要（`PlanSummary` 的聚合来源）。
pub(crate) struct FieldSummary {
    pub(crate) uses_expr: bool,
    pub(crate) needs_frame: bool,
    pub(crate) claimed_sites: Vec<crate::compile::sites::ClaimedSite>,
    pub(crate) value: ValueKind,
}

/// 编译 Schema 为执行树（一次 FFI 穿越）。
///
/// Python 可见签名：
///
/// ```python
/// compile_schema(
///     cls: type,
///     field_names: list[str],
///     descriptors: list,
///     modes: list[str] | None = None,             # ["rw", "ro", "wo", ...]
///     bitwise: bool = False,                       # BitStructMixin 传 True
///     site_programs: list | None = None,           # 每字段的站点程序 [(consumer, site_id, ops), ...]
/// ) -> CompiledSchema
/// ```
///
/// # 参数
///
/// - `cls`：用户类对象（StructMixin 子类）。用于关联编译产物与错误信息中报类名。
/// - `field_names`：字段名列表，按字段声明顺序排列。
/// - `descriptors`：字段描述符列表，与 `field_names` 按位置对应。
/// - `modes`：可选的字段模式列表（`"rw"` / `"ro"` / `"wo"`）。`None` 时所有字段
///   默认为 `"rw"`。
/// - `bitwise`：`true` 时根 `StructNode` 被包入 `BitwiseNode`
///   （对应 Python `BitStructMixin`，等价于 `Bitwise(Struct(...))`）。
///   字段树在 `bitwise=true` 上下文下编译（影响 `Padding` 描述符的选择，
///   详见 [`build_node_with_meta`]）。
/// - `site_programs`：可选的每字段站点程序列表。长度与 `field_names` 一致，每个元素为 `None`
///   （该字段无表达式站点）或 `[(consumer_descriptor, site_id, [expr_ops]), ...]`（由收集器按站点输出）。
///
/// # 返回
///
/// 编译产物 [`CompiledSchema`]（不可变的执行树，关联到 `cls`）。
///
/// # 错误
///
/// - [`ConstructError::Compilation`]：`field_names` 与 `descriptors` 长度不一致、
///   未知 mode 字符串、描述符类型未知、`cls` 不是类型、或类定义了 `__slots__`。
///
/// Rust 侧入口（cargo 单测/内部调用）：等价于 `compile_schema_py(.., site_programs=None)`。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn compile_schema(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    bitwise: bool,
) -> PyResult<CompiledSchema> {
    compile_schema_py(py, cls, field_names, descriptors, modes, bitwise, None)
}

#[pyfunction(name = "compile_schema")]
#[pyo3(signature = (cls, field_names, descriptors, modes=None, bitwise=false, site_programs=None))]
#[allow(clippy::too_many_arguments)]
pub fn compile_schema_py(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
    field_names: Vec<String>,
    descriptors: Vec<Py<PyAny>>,
    modes: Option<Vec<String>>,
    bitwise: bool,
    site_programs: Option<Vec<Option<Py<PyAny>>>>,
) -> PyResult<CompiledSchema> {
    // 1. 校验 field_names 与 descriptors 长度一致
    if field_names.len() != descriptors.len() {
        return Err(ConstructError::Compilation {
            message: format!(
                "field_names ({}) 与 descriptors ({}) 长度不一致",
                field_names.len(),
                descriptors.len()
            ),
        }
        .into());
    }

    // 1b. 解析 modes：None → 全 Rw；Some → 逐字段解析为 FieldMode。
    //     长度必须与 field_names 一致。
    let modes_resolved: Vec<FieldMode> = match &modes {
        None => vec![FieldMode::Rw; field_names.len()],
        Some(m) => {
            if m.len() != field_names.len() {
                return Err(ConstructError::Compilation {
                    message: format!(
                        "modes ({}) 与 field_names ({}) 长度不一致",
                        m.len(),
                        field_names.len()
                    ),
                }
                .into());
            }
            m.iter()
                .map(|s| match s.as_str() {
                    "rw" => Ok(FieldMode::Rw),
                    "ro" => Ok(FieldMode::Ro),
                    "wo" => Ok(FieldMode::Wo),
                    other => Err(ConstructError::Compilation {
                        message: format!("unknown field mode: {}", other),
                    }),
                })
                .collect::<Result<_, _>>()?
        }
    };

    // 2. 检测 __slots__
    //    手写 __slots__ 在 __init_subclass__ 时已可见，编译期报错（fail fast）。
    //    @dataclass(slots=True) 会通过元类重建类并再次触发 __init_subclass__
    //    （新类带 __slots__），同样在类定义时被这里拒绝。
    if check_has_slots(cls)? {
        let cls_name = cls
            .name()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| "<unknown>".to_string());
        return Err(ConstructError::Compilation {
            message: format!(
                "类 {} 使用了 __slots__（含 @dataclass(slots=True)），不支持：\
                 StructMixin 的 parse 需要实例 __dict__ 注入字段。\
                 请移除 __slots__ 或使用普通 @dataclass（不要传 slots=True）。",
                cls_name
            ),
        }
        .into());
    }

    // 3. 编译期检测 __post_init__
    let has_post_init = check_has_post_init(cls);

    // 4. 逐字段构建节点（FieldName 含 interned PyString）
    let site_programs_slice: &[Option<Py<PyAny>>] = site_programs.as_deref().unwrap_or(&[]);
    // 按站点程序（收集器 `[(consumer_desc, site_id, ops)]`）构建每字段 SiteTable，
    // 在构建该字段之前填入（前序字段根 SiteType 已知 → GetInt→GetField 改写可用），
    // 并安装到 thread_local 供 builder/helper 消费。
    let _sites_guard =
        sites::FieldSitesGuard::install((0..field_names.len()).map(|_| None).collect());
    // 宿主字段表 guard（RAII：成功 / `?` 早退 / panic 均弹出）。
    let _host_guard = crate::constructors::shared::HostGuard::push(&field_names, &modes_resolved);
    let field_names_slice: &[String] = field_names.as_slice();
    let mut fields: Vec<StructField> = Vec::with_capacity(field_names.len());
    let wo: Vec<bool> = modes_resolved
        .iter()
        .map(|m| matches!(m, FieldMode::Wo))
        .collect();
    let mut plan_uses_expr = false;
    let mut plan_needs_frame = false;
    let mut plan_claimed: Vec<crate::compile::sites::ClaimedSite> = Vec::new();
    for (i, (name, desc)) in field_names.iter().zip(descriptors.iter()).enumerate() {
        let desc_bound = desc.bind(py);
        let sp_opt = site_programs_slice
            .get(i)
            .and_then(Option::as_ref)
            .map(|p| p.bind(py));
        let table = sites::build_site_table(py, i as u32, i, desc_bound, sp_opt, &wo)
            .map_err(|e| with_field_context(e, name))?;
        let field_has_sites = table.has_sites();
        if field_has_sites {
            sites::set_field_table(i, Some(table));
        }
        sites::set_current_field(i);
        let built = build_node_with_meta(py, desc_bound, i, field_names_slice, bitwise)
            .map_err(|e| with_field_context(e, name))?;
        let claimed_sites = if field_has_sites {
            // 成员类型已全部回填：对本字段每个站点程序按站点要求统一重新走查一次。
            sites::rewalk_field_sites(i).map_err(|e| with_field_context(e, name))?;
            sites::finish_field_claims(i).map_err(|e| with_field_context(e, name))?
        } else {
            Vec::new()
        };
        let BuiltNode { node, meta } = built;
        let field_uses_expr = meta.uses_expr();
        let field_needs_frame = meta.needs_frame();
        // 值来源分类：全部由 builder 的 NodeMeta 返回（值策略单一源）；StructRef（唯一非 builder
        // 路径）按字段是否有表达式程序回填 Instance.expr_derived。
        let expr_derived = sites::field_has_expr_program(i);
        let kind = meta.value;
        let kind = match kind {
            ValueKind::Instance { .. } => ValueKind::Instance { expr_derived },
            other => other,
        };
        let summary = FieldSummary {
            uses_expr: field_uses_expr,
            needs_frame: field_needs_frame,
            claimed_sites,
            value: kind,
        };
        plan_uses_expr |= summary.uses_expr;
        plan_needs_frame |= summary.needs_frame;
        plan_claimed.extend(summary.claimed_sites.iter().copied());
        let kind = summary.value;
        // 记录根 SiteType（Switch 字段键 Int/Object、GetLoop 改写用）。
        sites::push_field_site_type(node.field_root_value_type(py));
        // FieldName::new 创建 interned PyString 缓存。
        // mode 从解析后的 modes_resolved 取。
        let field = StructField {
            name: crate::nodes::struct_node::FieldName::new(py, name.clone()),
            node,
            mode: modes_resolved[i],
            kind,
        };
        fields.push(field);
    }

    // 4b. 实例化默认值派生（I 点，单一事实源＝ValueKind 分类；冷路径一次）。
    let init_defaults: Vec<InitDefault> = fields.iter().map(|f| f.kind.init_default(py)).collect();

    // 按字段索引的 locals 表（GetLocal(i) 名字；StructNode 持有，不扩大热路径 StructField）。
    let locals_by_field: Vec<Option<std::sync::Arc<sites::LocalTable>>> = (0..field_names.len())
        .map(sites::field_local_table)
        .collect();
    // root StructNode（含 bitwise 包装）由 family helper 构造。
    let root = crate::constructors::family_struct::build_struct_root(
        crate::constructors::family_struct::StructRootInput {
            py,
            fields,
            cls: cls.clone().unbind(),
            has_post_init,
            plan_needs_frame,
            plan_uses_expr,
            locals_by_field,
            bitwise,
        },
    );

    // 7. 计划快照：纯 Rust 数据（无 Py），随 CompiledSchema 生命周期。
    let static_size = if !plan_uses_expr {
        root.sizeof(py, &crate::context::Context::placeholder(py))
            .ok()
    } else {
        None
    };
    let plan = crate::schema::PlanSummary {
        uses_expr: plan_uses_expr,
        needs_frame: plan_needs_frame,
        claimed_sites: plan_claimed.into(),
        static_size,
    };
    Ok(CompiledSchema::new(
        root,
        cls.clone().unbind(),
        init_defaults,
        plan,
    ))
}

/// 检查类是否定义了 `__slots__`（含 MRO 查找）。
///
/// 编译期检测，命中返回 true。
///
/// # 错误
///
/// `hasattr` 内部抛出异常时返回 [`ConstructError::Generic`]。
fn check_has_slots(cls: &Bound<'_, PyType>) -> Result<bool, ConstructError> {
    // 沿 MRO 的 tp_dict 查找，不对用户类做 getattr（可能触发 __getattribute__）。
    Ok(type_dict_lookup(cls, "__slots__").is_some_and(|v| !v.is_none()))
}

/// 检查类是否定义了 `__post_init__`（含 MRO 查找）。
///
/// 编译期检测，决定 StructNode.parse 是否在构造实例后调用
/// `instance.__post_init__()`。
fn check_has_post_init(cls: &Bound<'_, PyType>) -> bool {
    // 只读类型命名空间（不派发描述符 / 不触发 __getattribute__）。
    type_dict_lookup(cls, "__post_init__").is_some()
}
/// 子槽位递归编译回调（供 constructors::Compiler 的 builder 使用）。
/// 沿用当前字段的 field_index 与 field_names；bitwise 由 builder 显式给出。
fn compile_child_from_compiler(
    c: &mut crate::constructors::Compiler<'_>,
    desc: &Bound<'_, PyAny>,
    bitwise: bool,
) -> Result<BuiltNode, ConstructError> {
    let built = build_node_with_meta(c.py, desc, c.field_index, c.field_names, bitwise)?;
    let frame = c
        .meta_stack
        .last_mut()
        .expect("builder frame must exist while compiling children");
    frame.child_uses_expr |= built.meta.uses_expr();
    frame.child_needs_frame |= built.meta.needs_frame();
    Ok(built)
}

/// `ConstructorId` 分派——类型 MRO 读 `__constructor_id__` → `lookup_with(overlay)` →
/// builder。未声明 `__constructor_id__` 的描述符返回 `None`，交给 StructRef/未知描述符窄路径。
/// 返回 builder 的 `BuiltNode`；直接站点在 builder 入口按必需目录认领，子节点只聚合标志。
fn build_node_by_constructor_id(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
    bitwise: bool,
) -> Result<Option<BuiltNode>, ConstructError> {
    let cls = desc.get_type();
    let Some(id) = crate::constructors::id_of_type(&cls) else {
        return Ok(None);
    };
    let overlay = crate::constructors::current_overlay();
    let entry = match crate::constructors::lookup_with(overlay, &id) {
        Some(e) => e,
        None => {
            // 有 ID 但未登记：视为显式声明了未知构造器 → 编译错误。
            return Err(ConstructError::Compilation {
                message: format!(
                    "descriptor type '{}' declares unknown __constructor_id__ '{}' (field index {})",
                    cls.name().map(|n| n.to_string()).unwrap_or_default(),
                    id,
                    field_index
                ),
            });
        }
    };
    let Some(builder) = entry.builder else {
        return Err(ConstructError::Compilation {
            message: format!(
                "constructor '{}' has no builder (not migrated; field index {})",
                id, field_index
            ),
        });
    };
    let direct_claims = if entry.spec.expr_sites.is_empty() {
        Vec::new()
    } else {
        sites::claim_builder_sites(desc, &entry.spec)?
    };
    let mut compiler = crate::constructors::Compiler {
        py,
        field_index,
        field_names,
        bitwise,
        compile_child: compile_child_from_compiler,
        meta_stack: vec![BuilderFrame {
            sites: direct_claims,
            ..Default::default()
        }],
    };
    let input = crate::constructors::DescriptorInput { desc };
    let mut built = builder(&mut compiler, &input)?;
    let frame = compiler.meta_stack.pop().expect("builder frame");
    debug_assert!(
        compiler.meta_stack.is_empty(),
        "builder left a nested metadata frame"
    );
    built.meta.sites = frame.sites;
    built.meta.child_uses_expr = frame.child_uses_expr;
    built.meta.child_needs_frame = frame.child_needs_frame;
    let expr_derived = sites::field_has_expr_program(field_index);
    let built = crate::constructors::shared::finish_meta(built, expr_derived);
    Ok(Some(built))
}

/// 带值策略的节点构建：注册表族直接用 builder 返回的 `ValueKind`（值策略单一源），
/// 非 builder 路径（StructRef 窄例外）由调用方按字段站点程序回填 `expr_derived`。
fn build_node_with_meta(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    field_index: usize,
    field_names: &[String],
    bitwise: bool,
) -> Result<BuiltNode, ConstructError> {
    if let Some(built) = build_node_by_constructor_id(py, desc, field_index, field_names, bitwise)?
    {
        return Ok(built);
    }
    build_node_struct_ref_or_unknown(py, desc, field_index)
}

/// 唯一的非 ConstructorId 路径：StructMixin **类引用**窄例外 → `Node::StructRef`；
/// 其余一律 CompilationError（未知描述符）。无 `__constructor_id__` 的 `_decode`/`_encode`
/// 对象不被接受（见 tests）。
/// StructRef 对外不聚合内层计划/标志（独立 context）；值策略 `Instance{expr_derived:false}`。
fn build_node_struct_ref_or_unknown(
    py: Python<'_>,
    desc: &Bound<'_, PyAny>,
    _field_index: usize,
) -> Result<BuiltNode, ConstructError> {
    if let Ok(cls_type) = desc.downcast::<PyType>() {
        if is_structmixin_subclass(cls_type) {
            let cls: Py<PyType> = cls_type.clone().unbind();
            return Ok(BuiltNode {
                node: Node::StructRef(StructRefNode::new(cls)),
                meta: NodeMeta::from(crate::nodes::struct_node::ValueKind::Instance {
                    expr_derived: false,
                }),
            });
        }
    }
    // 全部失败 → Compilation error
    // 用户描述符 __repr__ 经 L7 边界（Repr）：Host/Control 原样、普通异常 → User.
    let repr_str = repr_user(py, desc, &crate::path::Path::new())?;
    Err(ConstructError::Compilation {
        message: format!("未知的字段描述符类型: {}", repr_str),
    })
}

/// 真实 `StructMixin` / `BitStructMixin` 类型对象（惰性导入 `neoconstruct._mixin`，GILOnceCell 缓存）。
///
/// `compile_schema` 只在 Python 包已加载后被调用（`#[pymodule]` 入口），故导入不会形成循环；
/// 导入失败（如 cargo 单测无包）返回 `None` → 一切类引用都不被识别为 StructRef。
fn structmixin_bases(py: Python<'_>) -> Option<(Bound<'_, PyType>, Bound<'_, PyType>)> {
    use pyo3::sync::GILOnceCell;
    static BASES: GILOnceCell<(Py<PyType>, Py<PyType>)> = GILOnceCell::new();
    #[cfg(test)]
    if let Some(b) = crate::compile::tests::structmixin_test_bases(py) {
        return Some(b);
    }
    let (s, b) = BASES
        .get_or_try_init(py, || -> PyResult<(Py<PyType>, Py<PyType>)> {
            let m = py.import_bound("neoconstruct._mixin")?;
            Ok((
                m.getattr("StructMixin")?
                    .downcast_into::<PyType>()?
                    .unbind(),
                m.getattr("BitStructMixin")?
                    .downcast_into::<PyType>()?
                    .unbind(),
            ))
        })
        .ok()?;
    Some((s.bind(py).clone(), b.bind(py).clone()))
}

/// StructMixin **类引用**识别（窄例外）：PyType 的 MRO 中含真实 `StructMixin` /
/// `BitStructMixin` 类型对象（**类型身份比较**，不按类名/`__module__`/`_construct_compiled` 属性——
/// 那些 spoof 一个 `__name__`/`__module__` 即可伪造）。
fn is_structmixin_subclass(cls: &Bound<'_, PyType>) -> bool {
    use pyo3::types::PyTypeMethods;
    let Some((sm, bsm)) = structmixin_bases(cls.py()) else {
        return false;
    };
    cls.mro().iter().any(|k| k.is(&sm) || k.is(&bsm))
}

/// 为编译期错误附加字段名上下文。
///
/// - [`ConstructError::Compilation`]：追加 `field '{name}': ` 消息前缀，
///   以便在多字段 schema 中定位出错的字段。
/// - 携带**空 path** 的错误（如 `BitPaddingNode::new` 编译期构造的
///   `Padding`——构造点尚无运行期路径）：注入字段名作为 path，
///   避免 Python 侧呈现 "Error in path \n..." 的空 path 消息形态。
/// - 其他（运行期错误，path 已有值）：原样传播。
fn with_field_context(err: ConstructError, field_name: &str) -> ConstructError {
    match err {
        ConstructError::Compilation { message } => ConstructError::Compilation {
            message: format!("field '{}': {}", field_name, message),
        },
        ConstructError::Padding { message, path } if path.is_empty() => ConstructError::Padding {
            message,
            path: field_name.to_string(),
        },
        other => other,
    }
}

pub(crate) mod expr_load;
pub(crate) mod sites;
#[cfg(test)]
mod tests;
