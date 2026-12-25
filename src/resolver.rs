//! 层/职责：L5a 计划注册/解析 —— 类 → 当前 `ExecutionPlan` 的派生缓存与权威校验
//! （L6b StructRef 运行期经此查询）。
//!
//! 注册表只持 `Weak<ExecutionPlan>` 和类的弱引用；不成为类或计划的强根。
//! 快路径要求条目纪元与注册表纪元一致且类弱引用仍指向同一地址；命中直接返回
//! 计划。它不观察绕过写点的直接 setattr/置 None；仓内写点必须 publish/unpublish。
//! 未命中或条目失效时以类当前 `_construct_compiled` 为权威回填；类回收、地址复用
//! 由类弱引用失效处理。`prune` 仍按当前句柄/计划身份做全量失效校验。

// pyo3 0.22 的 #[pyfunction] 宏在展开 PyResult<()> 包装时会产生冗余转换。
#![allow(clippy::useless_conversion)]

use crate::error::ConstructError;
use crate::lifecycle::{WeakClass, WeakPy};
use crate::plan::ExecutionPlan;
use crate::schema::CompiledSchema;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyString, PyType};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, Weak};

pub(crate) type TypeKey = usize;

#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _bytes: &[u8]) {
        unreachable!("resolver keys are usize addresses");
    }

    fn write_usize(&mut self, value: usize) {
        self.0 = (value as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type AddressMap = HashMap<TypeKey, Entry, BuildHasherDefault<AddressHasher>>;

struct Entry {
    cls_weak: Arc<WeakPy>,
    plan: Weak<ExecutionPlan>,
    epoch: u64,
}

struct ResolverState {
    entries: AddressMap,
    last_prune_len: usize,
}

static RESOLVER: LazyLock<Mutex<ResolverState>> = LazyLock::new(|| {
    Mutex::new(ResolverState {
        entries: AddressMap::with_hasher(BuildHasherDefault::default()),
        last_prune_len: 0,
    })
});
static PUBLISH_EPOCH: AtomicU64 = AtomicU64::new(0);

fn lock_state() -> MutexGuard<'static, ResolverState> {
    RESOLVER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn class_name(cls: &Bound<'_, PyType>) -> String {
    cls.name()
        .map(|name| name.to_string())
        .unwrap_or_else(|_| "<unknown>".to_string())
}

#[inline(always)]
fn compiled_attr_key<'py>(py: Python<'py>) -> &'py Bound<'py, PyString> {
    static KEY: OnceLock<Py<PyString>> = OnceLock::new();
    let key = KEY.get_or_init(|| PyString::intern_bound(py, "_construct_compiled").unbind());
    key.bind(py)
}

/// 读取类自身 `tp_dict` 中的当前 `_construct_compiled`（不触发描述符/元类）。
#[inline(always)]
pub(crate) fn current_handle_ptr<'py>(
    py: Python<'py>,
    cls: &Bound<'py, PyType>,
) -> *mut pyo3::ffi::PyObject {
    let tp_dict = unsafe { (*cls.as_type_ptr()).tp_dict };
    if tp_dict.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { pyo3::ffi::PyDict_GetItem(tp_dict, compiled_attr_key(py).as_ptr()) }
}

/// 读取类自身 `tp_dict` 中的当前 `_construct_compiled`（不触发描述符/元类）。
pub(crate) fn current_handle<'py>(
    py: Python<'py>,
    cls: &Bound<'py, PyType>,
) -> Option<Bound<'py, CompiledSchema>> {
    let value_ptr = current_handle_ptr(py, cls);
    if value_ptr.is_null() {
        return None;
    }
    let value = unsafe { Bound::from_borrowed_ptr(py, value_ptr) };
    value.downcast_into::<CompiledSchema>().ok()
}

/// 解析类的当前计划；快路径按纪元与类弱引用地址命中，未命中时回填当前句柄。
pub(crate) fn resolve(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
) -> Result<Arc<ExecutionPlan>, ConstructError> {
    let key = cls.as_ptr() as usize;
    let hit = {
        let state = lock_state();
        state
            .entries
            .get(&key)
            .map(|entry| (entry.cls_weak.clone(), entry.plan.clone(), entry.epoch))
    };
    if let Some((cls_weak, plan, epoch)) = hit {
        let same_epoch = epoch == PUBLISH_EPOCH.load(Ordering::Acquire);
        let same_class = cls_weak.target_ptr() == Some(key);
        if same_epoch && same_class {
            if let Some(cached) = plan.upgrade() {
                return Ok(cached);
            }
        }
        lock_state().entries.remove(&key);
    }

    match current_handle(py, cls) {
        Some(handle) => {
            let plan = handle.get().plan().clone();
            publish_schema(py, cls, &handle).map_err(|error| {
                ConstructError::UnresolvedReference {
                    message: format!(
                        "class '{}' has a current CompiledSchema but could not publish it: {}",
                        class_name(cls),
                        error
                    ),
                }
            })?;
            Ok(plan)
        }
        None => Err(ConstructError::UnresolvedReference {
            message: format!(
                "class '{}' is not compiled (no current CompiledSchema; lazy stub or unresolved reference)",
                class_name(cls)
            ),
        }),
    }
}

/// 注册表快路径：调用方已有类弱引用，直接按类地址命中条目；
/// 要求条目纪元等于当前纪元且目标弱引用仍指向同一地址。
pub(crate) fn resolve_cached_weak(cls: &WeakClass) -> Option<Arc<ExecutionPlan>> {
    let key = cls.target_ptr()?;
    let hit = {
        let state = lock_state();
        state
            .entries
            .get(&key)
            .map(|entry| (entry.cls_weak.clone(), entry.plan.clone(), entry.epoch))
    }?;
    let (cls_weak, plan, epoch) = hit;
    if epoch == PUBLISH_EPOCH.load(Ordering::Acquire) && cls_weak.target_ptr() == Some(key) {
        return plan.upgrade();
    }
    None
}

/// 登记已有句柄；不创建计划或句柄。`handle` 必须属于 `cls`。
pub(crate) fn publish_schema(
    py: Python<'_>,
    cls: &Bound<'_, PyType>,
    handle: &Bound<'_, CompiledSchema>,
) -> PyResult<()> {
    let owner = handle.get().cls().upgrade(py);
    if owner.as_ref().map(|owner| owner.as_ptr()) != Some(cls.as_ptr()) {
        return Err(PyTypeError::new_err(
            "publish_schema: handle does not belong to class",
        ));
    }
    let weak = Arc::new(WeakPy::new(py, cls.as_any())?);
    let epoch = PUBLISH_EPOCH.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let should_prune = {
        let mut state = lock_state();
        let threshold = 2 * state.last_prune_len.max(32);
        state.entries.insert(
            cls.as_ptr() as usize,
            Entry {
                cls_weak: weak,
                plan: Arc::downgrade(handle.get().plan()),
                epoch,
            },
        );
        // 注册表快路径以纪元相等作为“未被失效”的标志；发布新句柄
        // 只改变该类的条目，其它仍存活的条目继续有效，刷新到同一纪元。
        for entry in state.entries.values_mut() {
            entry.epoch = epoch;
        }
        state.entries.len() >= threshold
    };
    if should_prune {
        prune(py);
    }
    Ok(())
}

/// 删除登记项并清空 `cls._construct_compiled`（经 `type.__setattr__` 直调）。
pub(crate) fn unpublish_schema(py: Python<'_>, cls: &Bound<'_, PyType>) -> PyResult<()> {
    let key = cls.as_ptr() as usize;
    lock_state().entries.remove(&key);
    let epoch = PUBLISH_EPOCH.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    {
        let mut state = lock_state();
        for entry in state.entries.values_mut() {
            entry.epoch = epoch;
        }
    }
    let type_setattr = py.get_type_bound::<PyType>().getattr("__setattr__")?;
    type_setattr.call1((cls, "_construct_compiled", py.None()))?;
    Ok(())
}

/// 清理失效条目：类已回收、地址不再匹配、当前句柄缺失/被替换。
pub(crate) fn prune(py: Python<'_>) -> usize {
    #[cfg(test)]
    PRUNE_CALLS.fetch_add(1, Ordering::Relaxed);

    let snapshot: Vec<(TypeKey, Arc<WeakPy>, Weak<ExecutionPlan>, u64)> = {
        let state = lock_state();
        state
            .entries
            .iter()
            .map(|(key, entry)| {
                (
                    *key,
                    entry.cls_weak.clone(),
                    entry.plan.clone(),
                    entry.epoch,
                )
            })
            .collect()
    };
    let mut stale = Vec::new();
    for (key, cls_weak, plan, epoch) in snapshot {
        let valid = match cls_weak.upgrade(py) {
            Some(target) if target.as_ptr() as usize == key => match target.downcast::<PyType>() {
                Ok(cls) => match current_handle(py, cls) {
                    Some(handle) => plan
                        .upgrade()
                        .is_some_and(|cached| Arc::ptr_eq(&cached, handle.get().plan())),
                    None => false,
                },
                Err(_) => false,
            },
            _ => false,
        };
        if !valid {
            stale.push((key, epoch));
        }
    }

    let mut state = lock_state();
    let mut removed = 0;
    for (key, epoch) in stale {
        if state.entries.get(&key).map(|entry| entry.epoch) == Some(epoch) {
            state.entries.remove(&key);
            removed += 1;
        }
    }
    state.last_prune_len = state.entries.len();
    #[cfg(test)]
    LAST_PRUNE_REMOVED.store(removed, Ordering::Relaxed);
    removed
}

#[pyfunction(name = "publish_schema")]
pub fn publish_schema_py<'py>(
    py: Python<'py>,
    cls: &Bound<'py, PyType>,
    handle: &Bound<'py, CompiledSchema>,
) -> PyResult<()> {
    publish_schema(py, cls, handle)
}

#[pyfunction(name = "unpublish_schema")]
pub fn unpublish_schema_py<'py>(py: Python<'py>, cls: &Bound<'py, PyType>) -> PyResult<()> {
    unpublish_schema(py, cls)
}

#[pyfunction(name = "_prune_resolver")]
pub fn prune_resolver_py(py: Python<'_>) -> usize {
    prune(py)
}

#[cfg(test)]
static PRUNE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
static RESOLVER_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn test_lock() -> MutexGuard<'static, ()> {
    RESOLVER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
static LAST_PRUNE_REMOVED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn test_reset_resolver() {
    let mut state = lock_state();
    state.entries.clear();
    state.last_prune_len = 0;
    PRUNE_CALLS.store(0, Ordering::Relaxed);
    LAST_PRUNE_REMOVED.store(0, Ordering::Relaxed);
    PUBLISH_EPOCH.store(0, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn test_stats() -> (usize, usize, usize, usize) {
    let state = lock_state();
    (
        state.entries.len(),
        state.last_prune_len,
        PRUNE_CALLS.load(Ordering::Relaxed),
        LAST_PRUNE_REMOVED.load(Ordering::Relaxed),
    )
}

#[cfg(test)]
pub(crate) fn test_inject_entry(
    key: TypeKey,
    cls_weak: Arc<WeakPy>,
    plan: Weak<ExecutionPlan>,
    epoch: u64,
) {
    lock_state().entries.insert(
        key,
        Entry {
            cls_weak,
            plan,
            epoch,
        },
    );
}

#[cfg(test)]
pub(crate) fn test_current_epoch() -> u64 {
    PUBLISH_EPOCH.load(Ordering::Acquire)
}

#[cfg(test)]
pub(crate) fn test_entry_plan_ptr(key: TypeKey) -> Option<usize> {
    let state = lock_state();
    state
        .entries
        .get(&key)
        .and_then(|entry| entry.plan.upgrade())
        .map(|plan| Arc::as_ptr(&plan) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::struct_node::StructNode;
    use crate::nodes::Node;
    use crate::schema::PlanSummary;
    use pyo3::exceptions::PyTypeError;
    use std::sync::Weak;

    fn with_py<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        let _lock = test_lock();
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(pyo3::prepare_freethreaded_python);
        Python::with_gil(f)
    }

    fn make_class(py: Python<'_>, name: &str) -> Py<PyType> {
        py.eval_bound(&format!("type('{}', (), {{}})", name), None, None)
            .expect("create class")
            .extract::<Py<PyType>>()
            .expect("extract class")
    }

    fn test_summary() -> PlanSummary {
        PlanSummary {
            uses_expr: false,
            needs_frame: false,
            claimed_sites: std::sync::Arc::from([]),
            static_size: None,
        }
    }

    fn make_schema(py: Python<'_>, cls: &Py<PyType>, root_cls: &Py<PyType>) -> Py<CompiledSchema> {
        let root = Node::Struct(StructNode::new(
            py,
            Vec::new(),
            root_cls.clone_ref(py),
            false,
            false,
        ));
        CompiledSchema::new_owner(py, cls.bind(py), root, Vec::new(), test_summary())
            .expect("new_owner")
    }

    fn install_and_publish(
        py: Python<'_>,
        cls: &Py<PyType>,
        root_cls: &Py<PyType>,
    ) -> Py<CompiledSchema> {
        let handle = make_schema(py, cls, root_cls);
        cls.bind(py)
            .setattr("_construct_compiled", handle.clone_ref(py))
            .expect("set current handle");
        publish_schema(py, cls.bind(py), handle.bind(py)).expect("publish");
        handle
    }

    fn plan_ptr(py: Python<'_>, handle: &Py<CompiledSchema>) -> usize {
        let plan = handle.bind(py).get().plan();
        std::sync::Arc::as_ptr(plan) as usize
    }

    #[test]
    fn new_owner_has_distinct_plans_and_publish_rejects_foreign_handle() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "OwnerRoot");
            let class_a = make_class(py, "OwnerA");
            let class_b = make_class(py, "OwnerB");
            let a1 = make_schema(py, &class_a, &root_cls);
            let a2 = make_schema(py, &class_a, &root_cls);
            assert_ne!(plan_ptr(py, &a1), plan_ptr(py, &a2));
            assert_eq!(std::sync::Arc::strong_count(a1.bind(py).get().plan()), 1);
            publish_schema(py, class_a.bind(py), a1.bind(py)).expect("publish A");
            assert_eq!(std::sync::Arc::strong_count(a1.bind(py).get().plan()), 1);
            let error = publish_schema(py, class_b.bind(py), a1.bind(py))
                .expect_err("foreign owner must be rejected");
            assert!(error.is_instance_of::<PyTypeError>(py));
            assert!(error.to_string().contains("does not belong to class"));
            assert_eq!(test_stats().0, 1);
        });
    }

    #[test]
    fn resolve_fallback_publishes_and_publish_updates_handle() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "ResolveRoot");
            let cls = make_class(py, "ResolveClass");
            let first = make_schema(py, &cls, &root_cls);
            cls.bind(py)
                .setattr("_construct_compiled", first.clone_ref(py))
                .expect("install first handle");
            let resolved = resolve(py, cls.bind(py)).expect("fallback resolve");
            assert!(Arc::ptr_eq(&resolved, first.bind(py).get().plan()));
            assert_eq!(test_stats().0, 1);

            let second = make_schema(py, &cls, &root_cls);
            cls.bind(py)
                .setattr("_construct_compiled", second.clone_ref(py))
                .expect("install second handle");
            publish_schema(py, cls.bind(py), second.bind(py)).expect("publish second");
            let resolved = resolve(py, cls.bind(py)).expect("published resolve");
            assert!(Arc::ptr_eq(&resolved, second.bind(py).get().plan()));
            assert_eq!(test_stats().0, 1);

            unpublish_schema(py, cls.bind(py)).expect("unpublish");
            let error = resolve(py, cls.bind(py)).expect_err("unpublished must be unresolved");
            assert!(matches!(error, ConstructError::UnresolvedReference { .. }));
            assert_eq!(test_stats().0, 0);
        });
    }

    #[test]
    fn direct_setattr_is_not_observed_but_publish_is() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "PlanBRoot");
            let cls = make_class(py, "PlanBClass");
            let first = install_and_publish(py, &cls, &root_cls);
            let second = make_schema(py, &cls, &root_cls);
            cls.bind(py)
                .setattr("_construct_compiled", second.clone_ref(py))
                .expect("direct setattr");
            let cached = resolve(py, cls.bind(py)).expect("cached resolve");
            assert!(
                Arc::ptr_eq(&cached, first.bind(py).get().plan()),
                "fast path deliberately does not observe direct setattr"
            );
            publish_schema(py, cls.bind(py), second.bind(py)).expect("publish new handle");
            let published = resolve(py, cls.bind(py)).expect("published resolve");
            assert!(Arc::ptr_eq(&published, second.bind(py).get().plan()));
        });
    }

    #[test]
    fn prune_removes_dead_entries_and_unpublish_clears_handle() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "PruneRoot");
            let cls = make_class(py, "PruneClass");
            let handle = install_and_publish(py, &cls, &root_cls);
            unpublish_schema(py, cls.bind(py)).expect("unpublish");
            assert!(cls
                .bind(py)
                .getattr("_construct_compiled")
                .unwrap()
                .is_none());
            assert_eq!(test_stats().0, 0);
            let error = resolve(py, cls.bind(py)).expect_err("unpublished class unresolved");
            assert!(matches!(error, ConstructError::UnresolvedReference { .. }));

            let old = make_class(py, "PruneDead");
            let old_weak = WeakPy::new(py, old.bind(py).as_any()).expect("weak old class");
            drop(old);
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("collect dead class");
            assert!(old_weak.upgrade(py).is_none());
            let new_cls = make_class(py, "PruneNew");
            let new_handle = make_schema(py, &new_cls, &root_cls);
            new_cls
                .bind(py)
                .setattr("_construct_compiled", new_handle.clone_ref(py))
                .expect("install new handle");
            test_inject_entry(
                new_cls.as_ptr() as usize,
                Arc::new(old_weak),
                Weak::<ExecutionPlan>::new(),
                test_current_epoch(),
            );
            let resolved = resolve(py, new_cls.bind(py)).expect("stale entry fallback");
            assert!(Arc::ptr_eq(&resolved, new_handle.bind(py).get().plan()));
            assert_eq!(test_stats().0, 1);
            let _ = handle;
        });
    }

    #[test]
    fn unpublish_uses_type_setattr_without_calling_the_metaclass() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "MetaRoot");
            let globals = pyo3::types::PyDict::new_bound(py);
            py.run_bound(
                r#"
class Meta(type):
    def __setattr__(cls, name, value):
        raise RuntimeError('metaclass __setattr__ must not be called')
class MetaClass(metaclass=Meta):
    pass
"#,
                Some(&globals),
                None,
            )
            .expect("define custom metaclass class");
            let cls = globals
                .get_item("MetaClass")
                .expect("get item")
                .expect("MetaClass exists")
                .extract::<Py<PyType>>()
                .expect("extract MetaClass");
            let handle = make_schema(py, &cls, &root_cls);
            py.get_type_bound::<PyType>()
                .getattr("__setattr__")
                .expect("type.__setattr__")
                .call1((cls.bind(py), "_construct_compiled", handle.clone_ref(py)))
                .expect("install via type.__setattr__");
            publish_schema(py, cls.bind(py), handle.bind(py)).expect("publish");
            unpublish_schema(py, cls.bind(py)).expect("unpublish bypasses metaclass");
            assert!(cls
                .bind(py)
                .getattr("_construct_compiled")
                .unwrap()
                .is_none());
        });
    }

    #[test]
    fn poison_recovery_and_unpublish_does_not_touch_last_prune_len() {
        with_py(|py| {
            test_reset_resolver();
            let poison = std::panic::catch_unwind(|| {
                let _guard = lock_state();
                panic!("intentional resolver poison");
            });
            assert!(poison.is_err());
            test_reset_resolver();

            let root_cls = make_class(py, "ThresholdRoot");
            let mut classes = Vec::new();
            for index in 0..64 {
                let cls = make_class(py, &format!("Threshold{index}"));
                install_and_publish(py, &cls, &root_cls);
                classes.push(cls);
            }
            assert_eq!(test_stats(), (64, 64, 1, 0));
            unpublish_schema(py, classes[0].bind(py)).expect("unpublish one");
            let stats = test_stats();
            assert_eq!((stats.0, stats.1), (63, 64));
        });
    }

    #[test]
    fn prune_threshold_sequence_keeps_the_defined_bound() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "SequenceRoot");
            let mut classes = Vec::new();
            for index in 0..1000 {
                let cls = make_class(py, &format!("Sequence{index}"));
                install_and_publish(py, &cls, &root_cls);
                classes.push(cls);
            }
            assert_eq!(test_stats(), (1000, 512, 4, 0));
            // Pre-create the next classes while the old ones are alive so their
            // object addresses cannot reuse the stale entry keys dropped below.
            let next_classes: Vec<_> = (1000..1024)
                .map(|index| make_class(py, &format!("Sequence{index}")))
                .collect();
            classes.drain(..990);
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("collect stale classes");
            for cls in next_classes {
                install_and_publish(py, &cls, &root_cls);
                classes.push(cls);
            }
            assert_eq!(test_stats(), (34, 34, 5, 990));
        });
    }

    #[test]
    fn address_reuse_dead_entry_is_replaced_by_current_handle() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "ReuseDeadRoot");
            let old = make_class(py, "ReuseDeadOld");
            let old_weak = WeakPy::new(py, old.bind(py).as_any()).expect("weak old class");
            drop(old);
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("collect dead old class");
            assert!(old_weak.upgrade(py).is_none());

            let new_cls = make_class(py, "ReuseDeadNew");
            let new_handle = make_schema(py, &new_cls, &root_cls);
            new_cls
                .bind(py)
                .setattr("_construct_compiled", new_handle.clone_ref(py))
                .expect("install current handle");
            let key = new_cls.as_ptr() as usize;
            test_inject_entry(
                key,
                Arc::new(old_weak),
                Weak::<ExecutionPlan>::new(),
                test_current_epoch(),
            );
            assert!(test_entry_plan_ptr(key).is_none());
            let resolved = resolve(py, new_cls.bind(py)).expect("stale entry fallback");
            let new_plan_ptr = Arc::as_ptr(new_handle.bind(py).get().plan()) as usize;
            assert_eq!(Arc::as_ptr(&resolved) as usize, new_plan_ptr);
            assert_eq!(test_entry_plan_ptr(key), Some(new_plan_ptr));
            assert_eq!(test_stats().0, 1);
        });
    }

    #[test]
    fn address_identity_mismatch_does_not_return_a_live_entry_plan() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "IdentityRoot");
            let class_a = make_class(py, "IdentityA");
            let handle_a = install_and_publish(py, &class_a, &root_cls);
            let class_c = make_class(py, "IdentityC");
            let handle_c = make_schema(py, &class_c, &root_cls);
            class_c
                .bind(py)
                .setattr("_construct_compiled", handle_c.clone_ref(py))
                .expect("install C handle");
            let plan_a = Arc::downgrade(handle_a.bind(py).get().plan());
            let weak_a = Arc::new(WeakPy::new(py, class_a.bind(py).as_any()).expect("weak A"));
            let key_c = class_c.as_ptr() as usize;
            test_inject_entry(key_c, weak_a, plan_a, test_current_epoch());

            let resolved = resolve(py, class_c.bind(py)).expect("C must resolve to C");
            let plan_c_ptr = Arc::as_ptr(handle_c.bind(py).get().plan()) as usize;
            let plan_a_ptr = Arc::as_ptr(handle_a.bind(py).get().plan()) as usize;
            assert_eq!(Arc::as_ptr(&resolved) as usize, plan_c_ptr);
            assert_ne!(Arc::as_ptr(&resolved) as usize, plan_a_ptr);
            assert_eq!(test_entry_plan_ptr(key_c), Some(plan_c_ptr));
            assert_eq!(
                test_entry_plan_ptr(class_a.as_ptr() as usize),
                Some(plan_a_ptr)
            );
            assert_eq!(test_stats().0, 2);
        });
    }

    #[test]
    fn actual_address_reuse_is_not_served_from_the_old_entry() {
        with_py(|py| {
            test_reset_resolver();
            let root_cls = make_class(py, "RealReuseRoot");
            let old_cls = make_class(py, "RealReuseOld");
            let old_address = old_cls.as_ptr() as usize;
            let old_handle = install_and_publish(py, &old_cls, &root_cls);
            let old_plan_ptr = Arc::as_ptr(old_handle.bind(py).get().plan()) as usize;
            drop(old_handle);
            drop(old_cls);
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("collect old class");
            assert_eq!(test_stats().0, 1);

            const ADDRESS_REUSE_LIMIT: usize = 2000;
            let mut reused = None;
            for index in 0..ADDRESS_REUSE_LIMIT {
                let candidate = make_class(py, &format!("RealReuseNew{index}"));
                if candidate.as_ptr() as usize == old_address {
                    reused = Some(candidate);
                    break;
                }
            }
            let Some(new_cls) = reused else {
                eprintln!(
                    "address reuse not observed within {} allocations; skipping",
                    ADDRESS_REUSE_LIMIT
                );
                return;
            };
            let new_handle = make_schema(py, &new_cls, &root_cls);
            new_cls
                .bind(py)
                .setattr("_construct_compiled", new_handle.clone_ref(py))
                .expect("install new handle at old address");
            let resolved = resolve(py, new_cls.bind(py)).expect("new class must resolve");
            let new_plan_ptr = Arc::as_ptr(new_handle.bind(py).get().plan()) as usize;
            assert_eq!(Arc::as_ptr(&resolved) as usize, new_plan_ptr);
            assert_ne!(Arc::as_ptr(&resolved) as usize, old_plan_ptr);
            assert_eq!(test_entry_plan_ptr(old_address), Some(new_plan_ptr));
        });
    }
}
