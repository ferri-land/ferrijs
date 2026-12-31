//! What a realm keeps for each addon beside the engine's own environment: its
//! hooks, the work and the functions it has on other threads, and the way back
//! from them to the realm's loop.

#![allow(unsafe_code)]

use std::cell::{Cell, UnsafeCell};
use std::ffi::{CString, c_void};
use std::marker::PhantomPinned;
use std::ptr;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak as SyncWeak};

use rquickjs::{Ctx, JsLifetime, qjs};
use tokio::sync::mpsc;

use crate::async_work::{NapiAsyncWork, NapiTsfn};
use crate::sys::{self, Status, napi_async_cleanup_hook, napi_cleanup_hook, napi_env, napi_status, napi_value};

#[inline]
pub(crate) const fn js_undefined() -> qjs::JSValue {
  qjs::JS_UNDEFINED
}

#[inline]
pub(crate) fn js_is_exception(v: qjs::JSValue) -> bool {
  unsafe { qjs::JS_VALUE_GET_NORM_TAG(v) == qjs::JS_TAG_EXCEPTION }
}

pub(crate) enum NapiLoopEvent {
  AsyncWorkComplete { id: u64, status: napi_status },
  TsfnDrain(Arc<NapiTsfn>),
}

pub(crate) struct CleanupHook {
  pub(crate) fun: napi_cleanup_hook,
  pub(crate) arg: *mut c_void,
}

pub(crate) struct AsyncCleanupHook {
  pub(crate) id: usize,
  pub(crate) hook: napi_async_cleanup_hook,
  pub(crate) arg: *mut c_void,
  pub(crate) removed: bool,
}

pub(crate) struct AsyncCleanupHandle {
  pub(crate) env: Arc<NapiEnvBox>,
  pub(crate) id: usize,
}

/// An addon loaded twice into a realm has two of these, as in Node.
pub(crate) struct NapiEnv {
  /// The engine's half, which the addon holds. Null until it is made.
  raw: napi_env,
  pub(crate) ctx: *mut qjs::JSContext,
  pub(crate) rt: *mut qjs::JSRuntime,
  pub(crate) self_weak: SyncWeak<NapiEnvBox>,
  pub(crate) cleanup_hooks: Vec<CleanupHook>,
  pub(crate) async_cleanup_hooks: Vec<AsyncCleanupHook>,
  pub(crate) next_async_cleanup_id: usize,
  pub(crate) tsfns: Vec<SyncWeak<NapiTsfn>>,
  pub(crate) loop_tx: mpsc::UnboundedSender<NapiLoopEvent>,
  pub(crate) module_filename: Option<CString>,
  pub(crate) torn_down: AtomicBool,
  /// Work that was queued and not completed yet, by the number of its run.
  pub(crate) works: rustc_hash::FxHashMap<u64, *mut NapiAsyncWork>,
  pub(crate) next_work_id: u64,
  pub(crate) open_callback_scopes: usize,
  _shared: PhantomPinned,
}

pub(crate) struct NapiEnvBox {
  inner: UnsafeCell<NapiEnv>,
}

// SAFETY: worker threads hold it only to pass its pointer back; everything in
// it but `torn_down` is touched on the realm's thread alone.
unsafe impl Send for NapiEnvBox {}
unsafe impl Sync for NapiEnvBox {}

impl NapiEnvBox {
  /// # Safety
  ///
  /// On the realm's thread, for no longer than nothing else borrows it.
  #[inline]
  #[allow(clippy::mut_from_ref)] // Node-API is entered again from within its own callbacks.
  pub(crate) unsafe fn get_mut(&self) -> &mut NapiEnv {
    unsafe { &mut *self.inner.get() }
  }

  /// What the addon has for its environment.
  #[inline]
  pub(crate) fn as_napi_env(&self) -> napi_env {
    unsafe { (*self.inner.get()).raw }
  }

  #[inline]
  pub(crate) fn is_torn_down(&self) -> bool {
    unsafe { (*self.inner.get()).torn_down.load(Ordering::Acquire) }
  }
}

impl NapiEnv {
  /// The host's half of what an addon passes.
  #[inline]
  pub(crate) unsafe fn from_raw<'a>(env: napi_env) -> Option<&'a mut Self> {
    if env.is_null() {
      return None;
    }
    // SAFETY: the engine made it, with the pointer that `NapiRealm` keeps alive.
    unsafe { qjs::JS_GetNapiOpaque(env).cast::<NapiEnvBox>().as_ref() }.map(|env| unsafe { env.get_mut() })
  }

  #[inline]
  pub(crate) fn arc(&self) -> Option<Arc<NapiEnvBox>> {
    self.self_weak.upgrade()
  }

  #[inline]
  pub(crate) fn as_napi_env(&self) -> napi_env {
    self.raw
  }

  #[inline]
  pub(crate) fn is_torn_down(&self) -> bool {
    self.torn_down.load(Ordering::Acquire)
  }

  /// Leave `code` for `napi_get_last_error_info`, and answer with it.
  #[inline]
  pub(crate) fn set_last_error(&self, code: napi_status) -> napi_status {
    unsafe { qjs::JS_SetNapiError(self.raw, code) }
  }

  /// Hand `val` to the addon, in the scope that is open.
  #[inline]
  pub(crate) fn push_value(&self, val: qjs::JSValue) -> napi_value {
    unsafe { qjs::JS_NewNapiValue(self.raw, val) }
  }

  /// End what the host keeps: cleanup hooks, thread-safe functions, async work.
  /// The finalizers are the engine's to run after it. `ctx` is `None` when the
  /// context is already gone.
  unsafe fn teardown(&mut self, ctx: Option<&Ctx<'_>>) {
    if self.is_torn_down() {
      return;
    }

    while let Some(hook) = self.cleanup_hooks.pop() {
      if let Some(fun) = hook.fun {
        unsafe { fun(hook.arg) };
      }
    }
    let async_hooks: Vec<AsyncCleanupHook> = std::mem::take(&mut self.async_cleanup_hooks);
    for hook in async_hooks.into_iter().rev() {
      if !hook.removed
        && let Some(fun) = hook.hook
        && let Some(env_arc) = self.arc()
      {
        let handle = Box::into_raw(Box::new(AsyncCleanupHandle {
          env: env_arc,
          id: hook.id,
        }))
        .cast::<sys::napi_async_cleanup_hook_handle__>();
        unsafe { fun(handle, hook.arg) };
      }
    }

    self.torn_down.store(true, Ordering::Release);
    for weak in std::mem::take(&mut self.tsfns) {
      if let Some(tsfn) = weak.upgrade() {
        unsafe { tsfn.teardown_on_env_exit(self, ctx.is_some()) };
      }
    }
    unsafe { crate::async_work::finish_outstanding(self, ctx) };
  }
}

/// All the environments of a realm, and the addons it has loaded.
struct NapiRealm {
  ctx: *mut qjs::JSContext,
  rt: *mut qjs::JSRuntime,
  /// Kept until the realm is gone, since what an addon holds points here.
  envs: Vec<Arc<NapiEnvBox>>,
  loaded: rustc_hash::FxHashMap<std::path::PathBuf, qjs::JSValue>,
  canonical: rustc_hash::FxHashMap<std::path::PathBuf, std::path::PathBuf>,
  torn_down: bool,
}

impl NapiRealm {
  unsafe fn teardown(&mut self, ctx: Option<&Ctx<'_>>) {
    if std::mem::replace(&mut self.torn_down, true) {
      return;
    }
    for env in self.envs.iter().rev() {
      unsafe { env.get_mut().teardown(ctx) };
    }
    for (_, exports) in self.loaded.drain() {
      unsafe { qjs::JS_FreeValueRT(self.rt, exports) };
    }
    if ctx.is_some() {
      unsafe { qjs::JS_FreeNapiEnvs(self.ctx) };
    }
  }
}

struct NapiRealmUd {
  realm: Rc<UnsafeCell<NapiRealm>>,
}

// SAFETY: holds raw values that its teardown frees, and no borrowed one.
unsafe impl JsLifetime<'_> for NapiRealmUd {
  type Changed<'to> = NapiRealmUd;
}

impl Drop for NapiRealmUd {
  fn drop(&mut self) {
    // A realm whose loop ended without tearing it down.
    unsafe { (*self.realm.get()).teardown(None) };
  }
}

thread_local! {
  static ENV_CREATED: Cell<bool> = const { Cell::new(false) };
}

/// Whether a realm created its Node-API environment on this thread since
/// the last call. The VM loop asks after each poll: an environment belongs
/// to the thread that made it, so that is when the loop has to stop moving.
#[must_use]
pub fn take_env_created() -> bool {
  ENV_CREATED.replace(false)
}

/// The realm's Node-API state, created on the first use.
fn realm_of(ctx: &Ctx<'_>) -> Rc<UnsafeCell<NapiRealm>> {
  if let Some(ud) = ctx.userdata::<NapiRealmUd>() {
    return Rc::clone(&ud.realm);
  }
  let raw_ctx = ctx.as_raw().as_ptr();
  let realm = Rc::new(UnsafeCell::new(NapiRealm {
    ctx: raw_ctx,
    rt: unsafe { qjs::JS_GetRuntime(raw_ctx) },
    envs: Vec::new(),
    loaded: rustc_hash::FxHashMap::default(),
    canonical: rustc_hash::FxHashMap::default(),
    torn_down: false,
  }));
  let _ = ctx.store_userdata(NapiRealmUd {
    realm: Rc::clone(&realm),
  });
  ENV_CREATED.set(true);
  realm
}

unsafe extern "C" fn env_made(opaque: *mut c_void, env: napi_env) {
  unsafe { (*opaque.cast::<NapiEnvBox>()).get_mut().raw = env };
}

/// The canonical form of `path`, remembered for the realm's life as Node
/// remembers what a specifier resolved to.
pub(crate) fn canonical_path(ctx: &Ctx<'_>, path: &std::path::Path) -> rquickjs::Result<std::path::PathBuf> {
  let realm = realm_of(ctx);
  // SAFETY: one thread, and nothing below runs JS while the borrow lasts.
  let known = unsafe { &mut (*realm.get()).canonical };
  if let Some(found) = known.get(path) {
    return Ok(found.clone());
  }
  let canonical = std::fs::canonicalize(path).map_err(|e| {
    rquickjs::Exception::throw_message(ctx, &format!("cannot resolve native addon {}: {e}", path.display()))
  })?;
  if path.is_absolute() {
    known.insert(path.to_path_buf(), canonical.clone());
  }
  Ok(canonical)
}

/// The exports of the addon at `canonical`, when this realm has loaded it.
pub(crate) fn loaded_exports<'js>(ctx: &Ctx<'js>, canonical: &std::path::Path) -> Option<rquickjs::Value<'js>> {
  let realm = realm_of(ctx);
  let found = unsafe { (*realm.get()).loaded.get(canonical).copied() };
  found.map(|exports| unsafe {
    let dup = qjs::JS_DupValue(ctx.as_raw().as_ptr(), exports);
    rquickjs::Value::from_raw(ctx.clone(), dup)
  })
}

pub(crate) fn remember_exports<'js>(ctx: &Ctx<'js>, canonical: std::path::PathBuf, exports: &rquickjs::Value<'js>) {
  let realm = realm_of(ctx);
  let dup = unsafe { qjs::JS_DupValue(ctx.as_raw().as_ptr(), exports.as_raw()) };
  let replaced = unsafe { (*realm.get()).loaded.insert(canonical, dup) };
  if let Some(old) = replaced {
    unsafe { qjs::JS_FreeValue(ctx.as_raw().as_ptr(), old) };
  }
}

/// Run `register` in a new environment for the addon at `file`. Answers with what
/// the addon exports.
pub(crate) fn run_addon<'js>(
  ctx: &Ctx<'js>,
  file: &std::path::Path,
  api_version: i32,
  register: qjs::JSNapiInitFunc,
  exports: &rquickjs::Value<'js>,
) -> rquickjs::Result<rquickjs::Value<'js>> {
  let env = new_env(ctx, file);
  let options = qjs::JSNapiAddonOptions {
    api_version,
    opaque: Arc::as_ptr(&env).cast_mut().cast(),
    created: Some(env_made),
  };
  // SAFETY: the realm keeps `env` for as long as the engine's half is there.
  unsafe {
    let returned = qjs::JS_NewNapiAddon2(ctx.as_raw().as_ptr(), register, exports.as_raw(), &raw const options);
    if js_is_exception(returned) {
      return Err(rquickjs::Error::Exception);
    }
    Ok(rquickjs::Value::from_raw(ctx.clone(), returned))
  }
}

fn new_env(ctx: &Ctx<'_>, file: &std::path::Path) -> Arc<NapiEnvBox> {
  let realm = realm_of(ctx);
  let (raw_ctx, rt) = unsafe { ((*realm.get()).ctx, (*realm.get()).rt) };
  let (loop_tx, mut loop_rx) = mpsc::unbounded_channel::<NapiLoopEvent>();
  let env_arc = Arc::new_cyclic(|weak| NapiEnvBox {
    inner: UnsafeCell::new(NapiEnv {
      raw: ptr::null_mut(),
      ctx: raw_ctx,
      rt,
      self_weak: weak.clone(),
      cleanup_hooks: Vec::new(),
      async_cleanup_hooks: Vec::new(),
      next_async_cleanup_id: 1,
      tsfns: Vec::new(),
      loop_tx,
      module_filename: url::Url::from_file_path(file)
        .ok()
        .and_then(|url| CString::new(url.as_str()).ok()),
      torn_down: AtomicBool::new(false),
      works: rustc_hash::FxHashMap::default(),
      next_work_id: 0,
      open_callback_scopes: 0,
      _shared: PhantomPinned,
    }),
  });

  // Start one lightweight persistent pump on the realm's VM loop to handle
  // AsyncWork completions and ThreadsafeFunction calls.
  let pump_env = Arc::clone(&env_arc);
  let pump_ctx = ctx.clone();
  // In the background, since what an addon still owes is asked of `keeps_busy`.
  ferrijs_std::background::listen(ctx, async move {
    while let Some(first) = loop_rx.recv().await {
      if pump_env.is_torn_down() {
        break;
      }
      // Drain pending JS microtasks before entering a native macrotask
      // completion (matching Node/libuv's microtask checkpoint discipline,
      // which `napi-rs` v3 thenable promises rely on so `then(resolve, reject)`
      // registers resolvers before a fast background completion settles).
      ferrijs_std::uncaught::drain(&pump_ctx);
      process_loop_event(&pump_ctx, &pump_env, first);
      ferrijs_std::uncaught::drain(&pump_ctx);
      // Batch-drain any queued events under the same runtime lock acquisition.
      while let Ok(next) = loop_rx.try_recv() {
        if pump_env.is_torn_down() {
          break;
        }
        process_loop_event(&pump_ctx, &pump_env, next);
        ferrijs_std::uncaught::drain(&pump_ctx);
      }
    }
  });

  unsafe { (*realm.get()).envs.push(Arc::clone(&env_arc)) };
  env_arc
}

fn process_loop_event(ctx: &Ctx<'_>, env_box: &Arc<NapiEnvBox>, event: NapiLoopEvent) {
  let env = unsafe { env_box.get_mut() };
  match event {
    NapiLoopEvent::AsyncWorkComplete { id, status } => {
      if let Some(work) = env.works.remove(&id) {
        unsafe { crate::async_work::complete_async_work(ctx, env, work, status) };
      }
    },
    NapiLoopEvent::TsfnDrain(tsfn) => {
      unsafe { tsfn.drain_on_js_thread(ctx, env) };
    },
  }
}

/// Tear down the environments of the realm's addons while `ctx` is still live.
///
/// Called by the VM loop right before `AsyncContext` drops so `napi_add_env_cleanup_hook`
/// callbacks and finalizers run while the engine is still valid.
pub fn teardown_env(ctx: &Ctx<'_>) {
  let realm = ctx.userdata::<NapiRealmUd>().map(|ud| Rc::clone(&ud.realm));
  if let Some(realm) = realm {
    unsafe { (*realm.get()).teardown(Some(ctx)) };
  }
}

/// Whether an addon of this realm still has something to report to it.
#[must_use]
pub fn keeps_busy(ctx: &Ctx<'_>) -> bool {
  let realm = ctx.userdata::<NapiRealmUd>().map(|ud| Rc::clone(&ud.realm));
  // SAFETY: on the realm's own thread, under the engine lock, with no addon
  // call in progress.
  realm.is_some_and(|realm| {
    unsafe { &*realm.get() }
      .envs
      .iter()
      .any(|env| crate::async_work::keeps_busy(unsafe { env.get_mut() }))
  })
}

/// Report what an addon's callback threw, which no script can catch.
pub(crate) unsafe fn report_pending_exception(ctx: &Ctx<'_>, raw_ctx: *mut qjs::JSContext) {
  if unsafe { qjs::JS_HasException(raw_ctx) } {
    let thrown = unsafe { rquickjs::Value::from_raw(ctx.clone(), qjs::JS_GetException(raw_ctx)) };
    ferrijs_std::uncaught::report(ctx, thrown);
  }
}

/// Run a closure with a fresh handle scope, which ends with it.
pub(crate) unsafe fn with_handle_scope<R>(env: &mut NapiEnv, f: impl FnOnce(&mut NapiEnv) -> R) -> R {
  let raw = env.raw;
  let mut scope = ptr::null_mut();
  let opened = unsafe { sys::napi_open_handle_scope(raw, &raw mut scope) };
  let result = f(env);
  if opened == Status::napi_ok {
    unsafe { sys::napi_close_handle_scope(raw, scope) };
  }
  result
}

/// Validates `env`, clears the last error, and returns `napi_invalid_arg` on a null one.
macro_rules! check_env {
  ($env:expr) => {{
    let Some(e) = (unsafe { $crate::env::NapiEnv::from_raw($env) }) else {
      return $crate::sys::Status::napi_invalid_arg;
    };
    e.set_last_error($crate::sys::Status::napi_ok);
    e
  }};
}
pub(crate) use check_env;

/// [`check_env`] for what can run JS, which Node refuses while an exception is
/// pending. The last error is left alone then, bar the refusal itself.
macro_rules! preamble {
  ($env:expr) => {{
    let Some(e) = (unsafe { $crate::env::NapiEnv::from_raw($env) }) else {
      return $crate::sys::Status::napi_invalid_arg;
    };
    if unsafe { rquickjs::qjs::JS_HasException(e.ctx) } {
      return e.set_last_error($crate::sys::Status::napi_pending_exception);
    }
    e.set_last_error($crate::sys::Status::napi_ok);
    e
  }};
}
pub(crate) use preamble;

macro_rules! check_arg {
  ($env:expr, $ptr:expr) => {{
    if ($ptr).is_null() {
      return ($env).set_last_error($crate::sys::Status::napi_invalid_arg);
    }
  }};
}
pub(crate) use check_arg;

macro_rules! read_val {
  ($env:expr, $val:expr) => {{
    if ($val).is_null() {
      return ($env).set_last_error($crate::sys::Status::napi_invalid_arg);
    }
    unsafe { rquickjs::qjs::JS_GetNapiValue($val) }
  }};
}
pub(crate) use read_val;
