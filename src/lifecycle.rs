//! 层/职责：L7 —— GC 弱引用辅助（`WeakClass`/`WeakPy`），打破类↔计划强环。
//! GC 生命周期辅助：弱类引用与弱 schema 缓存。
//!
//! ## 背景
//!
//! 动态定义的 `StructMixin` 子类持有 `_construct_compiled -> CompiledSchema`。
//! 执行树节点若再强持有 `Py<PyType>` 用户类（`StructNode.cls`、`StructRefNode.cls`）
//! 或强缓存嵌套 `CompiledSchema`，就会形成 `类 -> CompiledSchema -> Node -> 类`
//! 的强引用环。`CompiledSchema` 是未接 GC 协议的 pyclass，CPython GC 看不到这些
//! Rust 侧强引用，环上的类/计划无法回收。
//!
//! ## 方案（直接类边弱化 + 完整 GC 遍历）
//!
//! - 节点/计划只持[`WeakClass`]（Python weakref 对象；不增加对类的强引用）。
//! - 用户类仍强持 `_construct_compiled`（`CompiledSchema`）。
//! - `StructRefNode` 的 schema 缓存改为[`WeakPy`]（弱引用），不是强根。
//!
//! **计划仍然拥有任意 Python 对象强引用**：`Const` 值、`Switch` key、
//! `Enum`/`OneOf` 映射、Adapter 的 `_decode`/`_encode` bound method（可经
//! Adapter 实例→subcon 回指用户类）、`init_defaults` 默认值等。这些对象都可能
//! 间接回指用户类；只弱化直接类边不足以回收这类环。因此 `CompiledSchema` 另
//! 实现完整的 `__traverse__`（见 schema.rs）：穷尽执行树与 `init_defaults` 的
//! 全部 owning Py 引用（包括本模块 WeakPy/WeakClass 持有的 weakref 对象本身）。
//! CPython GC 因而能看见「计划→任意对象→…→类→计划」的环并回收。
//!
//! 仅有 `类 → CompiledSchema → Node → 类` 直接边时，弱引用已足以让引用计数
//! 直接回收；含任意对象回指时由 GC 识别不可达环，并借环中其它 Python 对象
//! （用户类 `__dict__`、adapter 实例、容器等）的 tp_clear 断开。
//! 类被回收后其 `_construct_compiled` 计划随之释放；存在可用实例/引用时，弱类
//! 引用仍能 upgrade，类与计划不会提前死。
//!
//! 嵌套/互引用类的“活性”由 Python 侧 `_cached_descriptors`（描述符树）保持：
//! 外层类强持其描述符，描述符强持内层类；这属于可被 CPython GC 遍历的普通 Python
//! 对象边（不再藏在 Rust plan 内）。因此只要外层类/实例仍被引用，内层类就仍可用。
//!
//! `CompiledSchema` 不可变、可被共享/并发使用，**不实现 `__clear__`**，也不
//! 提供清空共享计划的操作；GC 只通过 `__traverse__` 观察这些引用。

use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::pyclass::{PyTraverseError, PyVisit};
use pyo3::types::{PyAny, PyType};

/// 一个 Python 对象的弱引用包装。
///
/// 自身是普通的 Python `weakref.ref` 对象（强持有该 weakref 对象），不增加对
/// 被引用目标的强引用计数。
#[derive(Debug)]
pub(crate) struct WeakPy {
    /// `weakref.ref` 对象本身（owned 强引用）。
    weak: Py<PyAny>,
}

impl WeakPy {
    /// 为 `obj` 创建一个弱引用。
    ///
    /// Python 类型对象（`type` 的实例/用户类）恒支持弱引用；普通用户对象也需
    /// 支持 weakref（否则返回 `TypeError`）。
    pub fn new(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Self> {
        // SAFETY: obj 是有效 PyObject；PyWeakref_NewRef 成功返回 new reference，
        // 失败返回 null 并设置异常。
        let ptr = unsafe { ffi::PyWeakref_NewRef(obj.as_ptr(), std::ptr::null_mut()) };
        if ptr.is_null() {
            return Err(PyErr::fetch(py));
        }
        // SAFETY: ptr 是 PyWeakref_NewRef 返回的 owned new reference。
        let weak = unsafe { Bound::from_owned_ptr(py, ptr) };
        Ok(Self {
            weak: weak.unbind(),
        })
    }

    /// 升级为 owned 强引用；目标已被回收时返回 `None`。
    ///
    /// 返回的 `Bound` 持有一次新的 INCREF：即使目标在调用后失去其它引用，
    /// 这个返回值的生命周期内对象仍有效。
    #[allow(deprecated)] // PyWeakref_GetObject 在 3.13 标记 deprecated；项目支持 3.10–3.13
    pub fn upgrade<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyAny>> {
        // SAFETY: self.weak 由本模块创建并持有强引用，是有效 weakref 对象；
        // PyWeakref_GetObject 返回 borrowed 引用（目标存活时为对象，否则 Py_None）。
        let obj_ptr = unsafe { ffi::PyWeakref_GetObject(self.weak.as_ptr()) };
        if obj_ptr.is_null() {
            return None;
        }
        // SAFETY: 持 GIL；Py_None 是有效单例指针。
        if obj_ptr == unsafe { ffi::Py_None() } {
            return None;
        }
        // SAFETY: obj_ptr 指向存活对象；from_borrowed_ptr 会新建 owned 引用（INCREF），
        // 返回的 Bound 独立于 weakref 目标之后的存活状态。
        Some(unsafe { Bound::from_borrowed_ptr(py, obj_ptr) })
    }

    /// 目标对象地址（无新引用；调用方必须已有目标强引用或只需瞬时判定）。
    #[inline(always)]
    pub(crate) fn target_ptr(&self) -> Option<usize> {
        // SAFETY: weak 由本模块经 PyWeakref_NewRef 创建；CPython 3.10–3.13 的
        // weakref 对象布局以 wr_object 保存目标（目标回收时由 GC 清为 NULL/None）。
        let obj_ptr = unsafe { (*(self.weak.as_ptr() as *const ffi::_PyWeakReference)).wr_object };
        if obj_ptr.is_null() || obj_ptr == unsafe { ffi::Py_None() } {
            None
        } else {
            Some(obj_ptr as usize)
        }
    }

    /// GC traverse：访问本对象强持有的 Python `weakref` 对象本身。
    ///
    /// 注意 visit 的是 weakref 对象（我们拥有它的强引用），不是被弱引用的目标；
    /// 目标不计入本计划的强引用边（这是弱引用的定义）。
    #[inline]
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self { weak } = self;
        visit.call(weak)
    }
}

/// 对用户类（`StructMixin` 子类）的弱引用 + 类名快照。
///
/// 类名快照用于错误/调试消息，不持类引用。`StructNode` / `StructRefNode` 用本
/// 类型替代 `Py<PyType>` 强引用，从而打断 GC 不可见的 `类 -> plan -> 类` 强环。
#[derive(Debug)]
pub(crate) struct WeakClass {
    /// 弱引用；`None` 表示弱引用创建失败（对 Python 类对象理论上不会发生），
    /// 此时永远无法 upgrade，但也不引入强引用。
    weak: Option<WeakPy>,
    /// 类名快照。
    name: String,
}

impl WeakClass {
    /// 创建用户类的弱引用。
    pub fn new(py: Python<'_>, cls: &Bound<'_, PyType>) -> PyResult<Self> {
        let name = cls.name()?.to_string();
        let weak = WeakPy::new(py, cls.as_any())?;
        Ok(Self {
            weak: Some(weak),
            name,
        })
    }

    /// 容错构造：弱引用创建失败时清掉异常并退化为“仅名字”的死弱引用。
    ///
    /// `StructNode::new` 等既有构造器返回 `Self`（不返回 `PyResult`），
    /// 因此这里不让弱引用失败冒泡/panic；失败即 upgrade 永远 `None`，后续
    /// parse 会返回结构化错误，不会 UB，也不会偷偷改回强引用形成泄漏环。
    pub fn new_lossy(py: Python<'_>, cls: &Bound<'_, PyType>) -> Self {
        match Self::new(py, cls) {
            Ok(value) => value,
            Err(_) => {
                // 清除已设置的 Python 异常（不能把本失败传播给无关调用）。
                let _ = PyErr::take(py);
                let name = cls.name().map(|n| n.to_string()).unwrap_or_default();
                Self { weak: None, name }
            }
        }
    }

    /// 升级为 owned 用户类引用；类已被回收时返回 `None`。
    pub fn upgrade<'py>(&self, py: Python<'py>) -> Option<Py<PyType>> {
        Some(self.upgrade_bound(py)?.unbind())
    }

    /// 升级为 `Bound<PyType>`（热路径：不做 unbind/rebind 与重复类型检查）。
    ///
    /// `WeakClass::new` 只接受 `&Bound<PyType>`，弱引用目标恒为类型对象；用
    /// `downcast_unchecked` 跳过 `PyType_Check`。仍 INCREF 保活：返回的 `Bound`
    /// 存活期间类不会被回收（持 GIL，期间 GC 亦安全）。
    #[inline]
    pub fn upgrade_bound<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyType>> {
        let bound = self.weak.as_ref()?.upgrade(py)?;
        // SAFETY: 目标由 `new` 保证是 PyType（见文档）；downcast_unchecked 仅重解释。
        Some(unsafe { bound.downcast_unchecked::<PyType>().to_owned() })
    }

    /// 升级为一个可 `name()`/`is_instance()` 的 `Bound<PyType>`（测试/调试访问器）。
    ///
    /// 目标已回收时 panic——生产路径必须先 [`Self::upgrade`] 并处理 `None`
    /// （返回结构化错误），不得用本方法。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn bind<'py>(&self, py: Python<'py>) -> Bound<'py, PyType> {
        self.upgrade(py)
            .unwrap_or_else(|| panic!("weak class reference '{}' is no longer alive", self.name))
            .into_bound(py)
    }

    /// 类名快照。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 目标类当前地址（不新建强引用；已回收返回 None）。
    #[inline(always)]
    pub(crate) fn target_ptr(&self) -> Option<usize> {
        self.weak.as_ref()?.target_ptr()
    }

    /// GC traverse：访问本对象强持有的 weakref 对象（若存在）；不访问目标类。
    #[inline]
    pub(crate) fn visit_py(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        let Self { weak, name: _ } = self;
        if let Some(weak) = weak {
            weak.visit_py(visit)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_py<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        use std::sync::Once;
        static INIT: Once = Once::new();
        INIT.call_once(pyo3::prepare_freethreaded_python);
        Python::with_gil(f)
    }

    #[test]
    fn weak_class_upgrade_tracks_class_lifetime() {
        with_py(|py| {
            let cls: Py<PyType> = py
                .eval_bound("type('Temp', (), {})", None, None)
                .expect("create type")
                .extract::<Py<PyType>>()
                .expect("extract PyType");
            let weak = WeakClass::new(py, cls.bind(py)).expect("create weak ref");
            assert_eq!(weak.name(), "Temp");
            assert!(weak.upgrade(py).expect("class alive").is(&cls));

            // 只有 WeakClass 弱引用：丢弃唯一强引用并 GC 后 upgrade 必须返回 None，
            // 且不残留强引用根（否则升级仍会成功）。
            drop(cls);
            py.run_bound("import gc; gc.collect()", None, None)
                .expect("gc");
            assert!(
                weak.upgrade(py).is_none(),
                "class weak reference must be dead after last strong reference dropped"
            );
        });
    }
}
