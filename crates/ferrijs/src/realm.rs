//! What a realm looks like before any script runs: which globals exist,
//! and whether the language's own escape hatches are open.
//!
//! Whether a script may compile source is asked where the engine would do
//! so, which every way there comes by: `eval`, and the constructors that
//! are reachable from any function. The host's own evaluation is not asked.

use std::ffi::{c_int, c_void};
use std::ptr::NonNull;

use ferrijs_std::utils::harden::{harden, harden_classes};
use ferrijs_std::utils::native::{Call, Native, native};
use rquickjs::{Ctx, Function, Object, Value, function::Constructor, object::Property, qjs};

/// How the realm is shaped after the extensions install.
// Four independent boolean toggles; turning each into a two-variant enum
// would add caller boilerplate without ruling out any invalid state.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct RealmOptions {
  /// Whether `eval`, `new Function` and the async / generator function
  /// constructors compile source. Off, each throws an `EvalError`;
  /// modules and the host's own evaluation are unaffected.
  pub eval: bool,
  /// Freeze what the language has (`Object.prototype`, `Math`, the
  /// prototype of a generator, ...) and every class and function among the
  /// globals, those of the web and of a host included, so a script cannot
  /// change what another script in the same realm sees. A global that is a
  /// plain object (`process`, `console`, one of the host's) stays as it is:
  /// see [`freeze`](crate::value::freeze) for that. Off by default: it breaks
  /// code that patches a prototype, which some libraries do on load.
  pub freeze_intrinsics: bool,
  /// Globals to delete after everything installed, by name: a host that
  /// wants no `fetch`, or no `WeakRef`, names it here rather than
  /// re-implementing the install that added it.
  pub remove_globals: Vec<String>,
  /// The globals there are beside those of the language itself (`Object`, `Map`,
  /// `Math`, ...), by name. Every other one is deleted after everything installed,
  /// so that one a later version adds is not there until a host names it.
  ///
  /// `None` leaves all there are. `Some(vec![])` leaves the language alone.
  pub only_globals: Option<Vec<String>>,
  /// Quantise every clock a script can read (`Date.now()`, `new Date()`,
  /// `performance.now()`, `process.hrtime()`) to this resolution. A
  /// high-resolution clock is the instrument of a timing side channel;
  /// coarsening it is what browsers and workerd do for code they do not
  /// trust. `None` leaves the clocks precise.
  pub clock_resolution: Option<std::time::Duration>,
  /// Install the heavier standard-library globals (the streams, `Buffer`,
  /// `crypto`, `URL`, the text codecs, `performance`, `FormData`) on
  /// first read instead of at build: see [`ferrijs_std::init_lazy`]. A
  /// realm that runs one short script pays only for what it touches.
  ///
  /// Off, everything installs at build, before any script runs. The
  /// difference a script can see: until first read, each such global is
  /// an accessor rather than a data property, and an install that runs
  /// late sees whatever the script did to the realm by then.
  pub lazy_globals: bool,
}

impl RealmOptions {
  /// Minimal-footprint realm configuration (`lazy_globals: true`) for high-density micro-realms.
  #[must_use]
  pub fn minimal() -> Self {
    Self {
      lazy_globals: true,
      ..Self::default()
    }
  }
}

impl RealmOptions {
  /// The language alone, as it is: `eval` refused, the intrinsics frozen and the clocks
  /// in whole milliseconds. See [`Builder::strict`](crate::Builder::strict).
  #[must_use]
  pub fn strict() -> Self {
    Self {
      eval: false,
      freeze_intrinsics: true,
      clock_resolution: Some(std::time::Duration::from_millis(1)),
      ..Self::default()
    }
  }
}

impl Default for RealmOptions {
  fn default() -> Self {
    Self {
      eval: true,
      freeze_intrinsics: false,
      remove_globals: Vec::new(),
      only_globals: None,
      clock_resolution: None,
      lazy_globals: true,
    }
  }
}

/// A property as the language's own are: there, but not listed.
fn hidden<T>(value: T) -> Property<T> {
  Property::from(value).writable().configurable()
}

/// Apply the lockdown. Runs last at realm creation, after every
/// extension, so nothing installed afterwards can undo it.
///
/// # Errors
///
/// Propagates the property writes.
pub fn lockdown(ctx: &Ctx<'_>, options: &RealmOptions) -> rquickjs::Result<()> {
  if let Some(resolution) = options.clock_resolution {
    tame_clocks(ctx, resolution.as_secs_f64() * 1000.0)?;
  }
  if !options.eval {
    refuse_eval(ctx);
  }
  for name in &options.remove_globals {
    let globals = ctx.globals();
    if globals.contains_key(name.as_str())? {
      globals.remove(name.as_str())?;
    }
  }
  if options.freeze_intrinsics {
    freeze_intrinsics(ctx)?;
  }
  Ok(())
}

/// The names on the global object.
pub(crate) fn own_names(ctx: &Ctx<'_>) -> rquickjs::Result<Vec<String>> {
  let all = rquickjs::Filter::new().string();
  ctx.globals().own_keys::<String>(all).collect()
}

/// Delete each global that is neither one of `language` nor of `only`.
pub(crate) fn keep_only(ctx: &Ctx<'_>, language: &[String], only: &[String]) -> rquickjs::Result<()> {
  // The engine has it, and the language does not.
  const OF_THE_WEB: &str = "queueMicrotask";
  for name in own_names(ctx)? {
    let is_kept = only.contains(&name) || (language.contains(&name) && name != OF_THE_WEB);
    if !is_kept {
      ctx.globals().remove(name.as_str())?;
    }
  }
  Ok(())
}

/// Have the engine ask before a script compiles source, by whatever way it came to do so,
/// and answer no.
#[allow(unsafe_code)]
fn refuse_eval(ctx: &Ctx<'_>) {
  unsafe extern "C" fn refuse(raw: *mut qjs::JSContext, info: *const qjs::JSCompileInfo, _: *mut c_void) -> c_int {
    let refused = std::panic::catch_unwind(|| {
      // SAFETY: the engine passes a live context, and what is to be compiled.
      let (ctx, kind) = unsafe { (Ctx::from_raw(NonNull::new_unchecked(raw)), (*info).type_) };
      let what = if kind == qjs::JSCompileType_JS_COMPILE_FUNCTION {
        "Function"
      } else {
        "eval"
      };
      let message = format!("{what} is not available: this realm was created without eval");
      let made = ctx.globals().get::<_, Constructor<'_>>("EvalError");
      if let Ok(error) = made.and_then(|class| class.construct::<_, Value<'_>>((message,))) {
        ctx.throw(error);
      }
    });
    if refused.is_err() {
      // SAFETY: as above. Something has to be pending.
      unsafe { qjs::JS_ThrowOutOfMemory(raw) };
    }
    -1
  }
  let hooks = qjs::JSDynamicCodeHooks {
    get_code_for_eval: None,
    ensure_can_compile: Some(refuse),
  };
  // SAFETY: a live runtime, which copies the hooks.
  unsafe {
    let runtime = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
    qjs::JS_SetDynamicCodeHooks(runtime, &raw const hooks, std::ptr::null_mut());
  }
}

/// `ms`, in whole multiples of the resolution.
fn floored(ms: f64, resolution: f64) -> f64 {
  (ms / resolution).floor() * resolution
}

/// `owner.now`, by way of `floor`.
fn tamed<'js>(owner: &Object<'js>, resolution: &Value<'js>, floor: Native) -> rquickjs::Result<Function<'js>> {
  let held = [owner.get("now")?, owner.clone().into_value(), resolution.clone()];
  native(owner.ctx(), "now", 0, &held, floor)
}

/// `process.hrtime.bigint()` in multiples of the resolution: whole nanoseconds, of
/// which there are fewer than 2^63 for 292 years. The function holds the clock and
/// the resolution.
fn tamed_nanos(call: &Call<'_, '_>) -> rquickjs::Result<i64> {
  let now = call.held_ref(0).call(call.engine().undefined().by_ref(), &[])?;
  let now = now.into_value(call.ctx());
  let now = now.into_big_int().ok_or(rquickjs::Error::Unknown)?.to_i64()?;
  #[allow(clippy::cast_possible_truncation)] // A resolution past 292 years stops the clock.
  let step = ((call.held_as::<f64>(1)? * 1e6).round() as i64).max(1);
  Ok(now - now % step)
}

/// Replace every clock with one that answers in multiples of the resolution, in
/// milliseconds: `Date`, `performance.now` and `process.hrtime`.
fn tame_clocks(ctx: &Ctx<'_>, resolution: f64) -> rquickjs::Result<()> {
  // The clock, what it is called on and the resolution.
  const FLOORED: Native = |call| {
    let now = call.held_ref(0).call(call.held_ref(1), &[])?;
    let now = now.by_ref().as_number().unwrap_or(f64::NAN);
    call.answer(floored(now, call.held_as(2)?))
  };
  #[allow(clippy::cast_possible_truncation)] // A resolution past 292 years stops the clock.
  let nanos = (resolution * 1e6).round() as i64;
  // SAFETY: a live runtime. `Date` is the engine's, and coarse from here on.
  #[allow(unsafe_code)]
  unsafe {
    qjs::JS_SetClockResolution(qjs::JS_GetRuntime(ctx.as_raw().as_ptr()), nanos);
  }
  let globals = ctx.globals();
  let resolution = Value::new_number(ctx.clone(), resolution);
  let performance: Value<'_> = globals.get("performance")?;
  if let Some(performance) = performance.as_object()
    && performance.get::<_, Value<'_>>("now")?.is_function()
  {
    performance.prop("now", hidden(tamed(performance, &resolution, FLOORED)?))?;
  }
  let process: Value<'_> = globals.get("process")?;
  let Some(process) = process.as_object() else {
    return Ok(());
  };
  let real: Value<'_> = process.get("hrtime")?;
  if !real.is_function() {
    return Ok(());
  }
  let held = [real.get::<Object<'_>>()?.get("bigint")?, resolution.clone()];
  let tamed = native(ctx, "hrtime", 1, &held, |call| {
    const SECOND: i64 = 1_000_000_000;
    let now = tamed_nanos(&call)?;
    let (mut seconds, mut nanos) = (now / SECOND, now % SECOND);
    let before: Value<'_> = call.arg(0);
    if let Some(before) = before.as_array() {
      seconds -= before.get::<i64>(0)?;
      nanos -= before.get::<i64>(1)?;
      if nanos < 0 {
        seconds -= 1;
        nanos += SECOND;
      }
    }
    call.answer(vec![seconds, nanos])
  })?;
  let whole = native(ctx, "bigint", 0, &held, |call| {
    let now = tamed_nanos(&call)?;
    call.answer(rquickjs::BigInt::from_i64(call.ctx().clone(), now)?)
  })?;
  tamed.set("bigint", whole)?;
  process.prop("hrtime", hidden(tamed))
}

/// Freeze what the language has, by name or by syntax only, and the classes and
/// functions beside it.
fn freeze_intrinsics(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
  const NAMESPACES: [&str; 5] = ["Math", "JSON", "Reflect", "Atomics", "Intl"];
  // No name leads to these.
  let unnamed: Vec<Value<'_>> = ctx.eval(
    "[async function () {}, function* () {}, async function* () {}, [].values(), new Map().values(),
      new Set().values(), ''[Symbol.iterator](), ''.matchAll(/a/g), [].values().map((one) => one),
      Iterator.from({ next() {} })].map(Object.getPrototypeOf)",
  )?;
  let globals = ctx.globals();
  let namespaces = NAMESPACES.iter().map(|name| globals.get::<_, Value<'_>>(*name));
  harden(
    ctx,
    unnamed
      .into_iter()
      .chain(namespaces.collect::<rquickjs::Result<Vec<_>>>()?),
  )?;
  harden_classes(ctx)
}

/// Whether `globalThis` has a property called `name`.
pub fn has_global(ctx: &Ctx<'_>, name: &str) -> bool {
  ctx.globals().get::<_, Value<'_>>(name).is_ok_and(|v| !v.is_undefined())
}

/// `globalThis` as an object, for callers that want to inspect it.
#[must_use]
pub fn globals<'js>(ctx: &Ctx<'js>) -> Object<'js> {
  ctx.globals()
}
