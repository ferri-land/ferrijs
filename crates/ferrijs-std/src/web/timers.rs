//! `setTimeout` / `setInterval` / `clearTimeout` / `clearInterval` /
//! `setImmediate` / `clearImmediate` / `queueMicrotask`.
//!
//! The timers of a realm wait in one line, ordered by when they are due and then by when
//! they were set, and one future on the realm's loop sleeps until the first and fires all
//! that are due. A timer is only an entry there: clearing one takes it out at once, and
//! sets nothing going when it is not the first. There are two lines, each with its future:
//! those that keep the realm busy, and those that were `unref`'d, whose future is in the
//! [background](crate::background). Whichever wakes fires what is due in both, in order.
//!
//! The delay follows the HTML spec rather than Node. A `setTimeout(fn,
//! 0)` runs on the next turn of the event loop, after the microtask
//! checkpoint, instead of waiting out Node's unconditional one
//! millisecond -- for a script that polls with `await sleep(0)` that is
//! the difference between microseconds and milliseconds per turn. What
//! keeps that from starving the loop is the spec's own guard, the timer
//! NESTING LEVEL: a timeout armed from inside a timer callback is one
//! level deeper than the callback's own, and past level five a delay
//! under 4ms is raised to 4ms. `setInterval` deepens a level per
//! repeat, so a zero-delay interval free-runs a few times and then
//! settles at 4ms, which is what a browser does.
//!
//! A callback runs in the `AsyncLocalStorage` frame it was given in.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use rquickjs::atom::PredefinedAtom;
use rquickjs::class::{JsClass, Readable, Trace, Tracer};
use rquickjs::function::Constructor;
use rquickjs::object::Property;
use rquickjs::{Array, Class, Coerced, Ctx, Function, JsLifetime, Object, Result, Value};
use tokio::time::Instant;

use crate::node::{async_context, check};
use crate::utils::native::{Call, class, methods, native};
use crate::utils::primordials::original;

/// Past this nesting depth the HTML spec raises a sub-4ms delay to 4ms.
/// It is what stops `setTimeout(f, 0)` recursion from spinning the loop
/// now that the first level really does fire on the next turn.
const MAX_FREE_NESTING: u32 = 5;

/// How many are fired before the loop looks at anything else.
const BATCH: usize = 64;

/// When a timer is due, and its number among all that were ever set.
type Turn = (Instant, u64);

/// A timer, which is what `setTimeout` and its like return. It has its callback for as
/// long as the script has it, since `refresh` starts one that has fired again.
pub struct Timeout<'js> {
  callback: Function<'js>,
  args: Option<Array<'js>>,
  /// Of the asynchronous context, `undefined` for none.
  frame: Value<'js>,
  repeats: bool,
  /// In whole milliseconds, as the script asked.
  requested: u64,
  /// The nesting level its callback runs at.
  level: Cell<u32>,
  /// Its place in line, while it waits.
  turn: Cell<Option<Turn>>,
  /// Whether it keeps the realm busy.
  is_kept: Cell<bool>,
  is_cleared: Cell<bool>,
  /// The number it is known by, once the script has asked for one.
  number: Cell<u32>,
}

impl<'js> Trace<'js> for Timeout<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    self.callback.trace(tracer);
    self.args.trace(tracer);
    self.frame.trace(tracer);
  }
}

// SAFETY: `Changed` only renames the lifetime of the values, which are of the context the
// object is in.
#[allow(unsafe_code)]
unsafe impl<'js> JsLifetime<'js> for Timeout<'js> {
  type Changed<'to> = Timeout<'to>;
}

type Timer<'js> = Class<'js, Timeout<'js>>;

impl<'js> JsClass<'js> for Timeout<'js> {
  const NAME: &'static str = "Timeout";
  type Mutable = Readable;

  fn prototype(ctx: &Ctx<'js>) -> Result<Option<Object<'js>>> {
    let prototype = prototype_of(ctx, Self::NAME)?;
    methods(
      &prototype,
      false,
      &[
        ("refresh", 0, |call| {
          // Also one that has fired, but not one that was cleared.
          let (timer, timers) = this_timer(&call)?;
          if !timer.borrow().is_cleared.get() {
            timers.disarm(&timer);
            let due = Instant::now() + timer.borrow().delay();
            timers.arm(call.ctx(), &timer, due);
          }
          Ok(timer.into_value())
        }),
        ("close", 0, |call| {
          let (timer, timers) = this_timer(&call)?;
          timers.clear(&timer);
          Ok(timer.into_value())
        }),
      ],
    )?;
    let number = native(ctx, "[Symbol.toPrimitive]", 0, &[], |call| {
      let (timer, timers) = this_timer(&call)?;
      call.answer(timers.number(&timer))
    })?;
    prototype.prop(
      PredefinedAtom::SymbolToPrimitive,
      Property::from(number).configurable().writable(),
    )?;
    Ok(Some(prototype))
  }

  fn constructor(_ctx: &Ctx<'js>) -> Result<Option<Constructor<'js>>> {
    Ok(None)
  }
}

fn this_timer<'js>(call: &Call<'_, 'js>) -> Result<(Timer<'js>, Timers<'js>)> {
  Ok((Class::from_value(&call.this())?, timers_of(call.ctx())))
}

/// What a `Timeout` and an `Immediate` both have.
fn prototype_of<'js>(ctx: &Ctx<'js>, name: &str) -> Result<Object<'js>> {
  let prototype = Object::new(ctx.clone())?;
  class(ctx, name, 0, &prototype, &[], |call| {
    Err(rquickjs::Exception::throw_type(call.ctx(), "Illegal constructor"))
  })?;
  methods(
    &prototype,
    false,
    &[
      ("ref", 0, |call| {
        // Keep the realm running until this timer fires, as a new timer does.
        let (timer, timers) = this_timer(&call)?;
        timers.keep_realm(call.ctx(), &timer, true);
        Ok(timer.into_value())
      }),
      ("unref", 0, |call| {
        let (timer, timers) = this_timer(&call)?;
        timers.keep_realm(call.ctx(), &timer, false);
        Ok(timer.into_value())
      }),
      ("hasRef", 0, |call| {
        let is_kept = this_timer(&call)?.0.borrow().is_kept.get();
        call.answer(is_kept)
      }),
    ],
  )?;
  let dispose = native(ctx, "[Symbol.dispose]", 0, &[], |call| {
    let (timer, timers) = this_timer(&call)?;
    timers.clear(&timer);
    call.undefined()
  })?;
  let symbol: Value<'js> = original::<Object<'js>>(ctx, "Symbol")?.get("dispose")?;
  prototype.prop(symbol, Property::from(dispose).configurable().writable())?;
  Ok(prototype)
}

impl Timeout<'_> {
  /// The spec's clamp: past [`MAX_FREE_NESTING`], anything under 4ms
  /// becomes 4ms.
  fn delay(&self) -> Duration {
    if self.level.get() > MAX_FREE_NESTING && self.requested < 4 {
      Duration::from_millis(4)
    } else {
      Duration::from_millis(self.requested)
    }
  }
}

/// What waits, and the future that waits for the first of it.
#[derive(Default)]
struct Line<'js> {
  waiting: RefCell<BTreeMap<Turn, Timer<'js>>>,
  is_driven: Cell<bool>,
  /// Of the future, while it sleeps.
  driver: Cell<Option<Waker>>,
}

impl Line<'_> {
  fn first(&self) -> Option<Turn> {
    self.waiting.borrow().first_key_value().map(|(turn, _)| *turn)
  }

  /// Have the future look again.
  fn wake(&self) {
    if let Some(driver) = self.driver.take() {
      driver.wake();
    }
  }
}

/// The timers of a realm.
#[derive(Default)]
struct Shared<'js> {
  kept: Line<'js>,
  /// What was `unref`'d.
  aside: Line<'js>,
  armed: Cell<u64>,
  /// The HTML nesting level in force: that of the timer whose callback runs, or zero.
  nesting: Cell<u32>,
  /// Those that wait and that a script has turned into numbers, by that number.
  numbered: RefCell<BTreeMap<u32, Timer<'js>>>,
  last_number: Cell<u32>,
  /// The prototype of what `setImmediate` returns, once one was.
  immediate: RefCell<Option<Object<'js>>>,
}

#[derive(Clone, Default)]
struct Timers<'js>(Rc<Shared<'js>>);

impl<'js> std::ops::Deref for Timers<'js> {
  type Target = Shared<'js>;

  fn deref(&self) -> &Shared<'js> {
    &self.0
  }
}

// SAFETY: as of `Timeout`.
#[allow(unsafe_code)]
unsafe impl<'js> JsLifetime<'js> for Timers<'js> {
  type Changed<'to> = Timers<'to>;
}

fn timers_of<'js>(ctx: &Ctx<'js>) -> Timers<'js> {
  if let Some(timers) = ctx.userdata::<Timers<'js>>() {
    return timers.clone();
  }
  let timers = Timers::default();
  crate::utils::userdata::keep(ctx, timers.clone());
  timers
}

/// Fire what is due before anything from outside is told, and not what that sets itself.
/// Whether there was any.
pub(crate) fn fire_waiting(ctx: &Ctx<'_>) -> bool {
  let Some(timers) = ctx.userdata::<Timers<'_>>().map(|timers| timers.clone()) else {
    return false;
  };
  let first = [&timers.kept, &timers.aside].into_iter().filter_map(Line::first).min();
  let is_due = first.is_some_and(|first| first.0 <= Instant::now());
  if is_due {
    timers.fire_due(ctx);
  }
  is_due
}

/// Let go of them all, for the end of the realm.
pub(crate) fn stop<'js>(ctx: &Ctx<'js>) {
  let Some(timers) = ctx.userdata::<Timers<'js>>().map(|timers| timers.clone()) else {
    return;
  };
  let left = (
    timers.kept.waiting.take(),
    timers.aside.waiting.take(),
    timers.numbered.take(),
    timers.immediate.take(),
  );
  drop(left);
}

impl<'js> Timers<'js> {
  fn number(&self, timer: &Timer<'js>) -> u32 {
    let known = timer.borrow();
    if known.number.get() == 0 {
      self.last_number.set(self.last_number.get() + 1);
      known.number.set(self.last_number.get());
      if known.turn.get().is_some() {
        self.numbered.borrow_mut().insert(known.number.get(), timer.clone());
      }
    }
    known.number.get()
  }

  fn immediate(&self, ctx: &Ctx<'js>) -> Result<Object<'js>> {
    if let Some(known) = &*self.immediate.borrow() {
      return Ok(known.clone());
    }
    let made = prototype_of(ctx, "Immediate")?;
    *self.immediate.borrow_mut() = Some(made.clone());
    Ok(made)
  }

  fn line(&self, is_kept: bool) -> &Line<'js> {
    if is_kept { &self.kept } else { &self.aside }
  }

  fn arm(&self, ctx: &Ctx<'js>, timer: &Timer<'js>, due: Instant) {
    let turn = (due, self.armed.get());
    self.armed.set(turn.1 + 1);
    self.enter(ctx, timer, turn);
    let number = timer.borrow().number.get();
    if number != 0 {
      self.numbered.borrow_mut().insert(number, timer.clone());
    }
  }

  fn enter(&self, ctx: &Ctx<'js>, timer: &Timer<'js>, turn: Turn) {
    let known = timer.borrow();
    let is_kept = known.is_kept.get();
    known.turn.set(Some(turn));
    let line = self.line(is_kept);
    let is_first = line.first().is_none_or(|first| turn < first);
    line.waiting.borrow_mut().insert(turn, timer.clone());
    if !line.is_driven.replace(true) {
      let drive = self.clone().drive(ctx.clone(), is_kept);
      if is_kept {
        ctx.spawn(drive);
      } else {
        crate::background::spawn(ctx, drive);
      }
    } else if is_first {
      line.wake();
    }
  }

  /// Take one that waits out of its line.
  fn leave(&self, timer: &Timer<'js>) -> Option<Turn> {
    let known = timer.borrow();
    let turn = known.turn.take()?;
    let line = self.line(known.is_kept.get());
    let entry = line.waiting.borrow_mut().remove(&turn);
    drop(entry);
    // One that sleeps for what is gone does no harm, but with nothing to wait for the
    // realm is done.
    if line.waiting.borrow().is_empty() {
      line.wake();
    }
    Some(turn)
  }

  fn disarm(&self, timer: &Timer<'js>) {
    self.leave(timer);
    self.forget_number(timer);
  }

  fn forget_number(&self, timer: &Timer<'js>) {
    let number = timer.borrow().number.get();
    if number != 0 {
      let known = self.numbered.borrow_mut().remove(&number);
      drop(known);
    }
  }

  fn clear(&self, timer: &Timer<'js>) {
    timer.borrow().is_cleared.set(true);
    self.disarm(timer);
  }

  fn keep_realm(&self, ctx: &Ctx<'js>, timer: &Timer<'js>, is_kept: bool) {
    if timer.borrow().is_kept.get() == is_kept {
      return;
    }
    let turn = self.leave(timer);
    timer.borrow().is_kept.set(is_kept);
    if let Some(turn) = turn {
      self.enter(ctx, timer, turn);
    }
  }

  /// Fire what is due, until nothing is in the line.
  async fn drive(self, ctx: Ctx<'js>, is_kept: bool) {
    let line = self.line(is_kept);
    while let Some(first) = line.first() {
      if first.0 <= Instant::now() {
        // Not a timer at all: going round the loop lets the microtasks and what else
        // waits come first. The clock of Tokio would take a millisecond.
        tokio::task::yield_now().await;
      } else if !self.sleep(line, first).await {
        continue;
      }
      crate::background::settled(&ctx).await;
      self.fire_due(&ctx);
    }
    line.is_driven.set(false);
  }

  /// Sleep until `first` is due. Answers `false` when it is not the first any longer.
  async fn sleep(&self, line: &Line<'js>, first: Turn) -> bool {
    let mut sleep = pin!(tokio::time::sleep_until(first.0));
    std::future::poll_fn(|cx: &mut Context<'_>| {
      if line.first() != Some(first) {
        return Poll::Ready(false);
      }
      if sleep.as_mut().poll(cx).is_ready() {
        return Poll::Ready(true);
      }
      line.driver.set(Some(cx.waker().clone()));
      Poll::Pending
    })
    .await
  }

  /// Fire those that were due when this began, and not what they set themselves.
  fn fire_due(&self, ctx: &Ctx<'js>) {
    let (now, set) = (Instant::now(), self.armed.get());
    for _ in 0..BATCH {
      let first = [&self.kept, &self.aside]
        .into_iter()
        .filter_map(|line| Some((line.first()?, line)))
        .min_by_key(|(turn, _)| *turn)
        .filter(|(turn, _)| turn.0 <= now && turn.1 < set);
      let Some((turn, line)) = first else {
        return;
      };
      let timer = line.waiting.borrow_mut().remove(&turn);
      if let Some(timer) = timer {
        timer.borrow().turn.set(None);
        self.fire(ctx, &timer, turn.0);
      }
    }
  }

  /// Call a timer back. The nesting level is published for the duration of the call, so a
  /// timer the callback arms sees itself as one level deeper, and is
  /// restored afterwards even when the callback throws.
  fn fire(&self, ctx: &Ctx<'js>, timer: &Timer<'js>, due: Instant) {
    let known = timer.borrow();
    let outer = self.nesting.replace(known.level.get());
    let called = if known.frame.is_undefined() {
      known.call(timer)
    } else {
      async_context::within(ctx, known.frame.clone(), || known.call(timer))
    };
    self.nesting.set(outer);
    if let Err(error) = &called {
      crate::uncaught::report_error(ctx, error);
    }
    // The microtask checkpoint after a task: what this callback queued
    // runs before the next timer. A job that throws has its own report.
    crate::uncaught::drain(ctx);
    if known.turn.get().is_some() {
      return;
    }
    if !known.repeats || known.is_cleared.get() || called.is_err() {
      self.forget_number(timer);
      return;
    }
    // An interval deepens a level per repeat, so its delay is recomputed
    // each time round rather than fixed at arm time. The deadline is
    // carried forward instead of restarted after the callback, so the
    // period does not drift by however long the callback took; a
    // callback that overruns its own period skips the ticks it missed
    // rather than firing them back to back.
    known.level.set(known.level.get().saturating_add(1));
    let (period, now) = (known.delay(), Instant::now());
    let next = due + period;
    self.arm(ctx, timer, if next <= now { now + period } else { next });
  }
}

impl<'js> Timeout<'js> {
  /// What stands after the delay is passed on to every call, and `this` is the timer.
  fn call(&self, timer: &Timer<'js>) -> Result<()> {
    let args = match &self.args {
      Some(args) => args.iter().collect::<Result<Vec<Value<'js>>>>()?,
      None => Vec::new(),
    };
    let mut call = rquickjs::function::Args::new(self.callback.ctx().clone(), args.len());
    call.this(timer.clone())?;
    call.push_args(args)?;
    self.callback.call_arg(call)
  }
}

/// What sets a timer going.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
  Timeout,
  Interval,
  Immediate,
}

/// The delay a script asked for, in whole milliseconds. A negative,
/// NaN or out-of-range value is zero, which the spec treats as "as soon
/// as the loop gets to it".
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // It is within an `i32`.
fn requested_ms(delay: &Value<'_>) -> Result<u64> {
  let ms = match delay.as_number() {
    Some(ms) => ms,
    None if delay.is_undefined() => 0.0,
    None => delay.get::<Coerced<f64>>()?.0,
  };
  Ok(if ms >= 1.0 && ms < f64::from(i32::MAX) {
    ms as u64
  } else {
    0
  })
}

fn set<'js>(call: &Call<'_, 'js>, kind: Kind) -> Result<Value<'js>> {
  let ctx = call.ctx();
  let callback = call.arg(0);
  let Some(callback) = callback.as_function() else {
    return Err(check::invalid_type(ctx, "callback", "of type function", &callback));
  };
  let (requested, skip) = match kind {
    Kind::Immediate => (0, 1),
    Kind::Timeout | Kind::Interval => (requested_ms(&call.arg(1))?, 2),
  };
  let timers = timers_of(ctx);
  // A timer armed inside a callback is one level below it. An immediate is not clamped:
  // yielding is what a script calls it to do.
  let level = if kind == Kind::Immediate {
    0
  } else {
    timers.nesting.get().saturating_add(1)
  };
  let args = if call.count() > skip {
    let list = Array::new(ctx.clone())?;
    for (index, value) in call.args(skip).into_iter().enumerate() {
      list.set(index, value)?;
    }
    Some(list)
  } else {
    None
  };
  let timeout = Timeout {
    callback: callback.clone(),
    args,
    frame: async_context::frame(ctx),
    repeats: kind == Kind::Interval,
    requested,
    level: Cell::new(level),
    turn: Cell::new(None),
    is_kept: Cell::new(true),
    is_cleared: Cell::new(false),
    number: Cell::new(0),
  };
  let due = Instant::now() + timeout.delay();
  let timer = if kind == Kind::Immediate {
    Class::instance_proto(timeout, timers.immediate(ctx)?)?
  } else {
    Class::instance(ctx.clone(), timeout)?
  };
  timers.arm(ctx, &timer, due);
  Ok(timer.into_value())
}

/// `clearTimeout(timer?)` and its like, also by the number a timer converts to. Node
/// ignores anything that is no live timer.
fn clear<'js>(call: &Call<'_, 'js>) -> Result<Value<'js>> {
  let value = call.arg(0);
  if let Ok(timer) = Timer::from_value(&value) {
    timers_of(call.ctx()).clear(&timer);
    return call.undefined();
  }
  let number = match value.as_string() {
    Some(text) => text.to_string().ok().and_then(|text| text.parse().ok()),
    None => value.as_number(),
  };
  if let Some(number) = number {
    let timers = timers_of(call.ctx());
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // No number of ours is out of range.
    let timer = timers.numbered.borrow().get(&(number as u32)).cloned();
    if let Some(timer) = timer {
      timers.clear(&timer);
    }
  }
  call.undefined()
}

/// Install the timer globals.
///
/// # Errors
///
/// Propagates the global writes.
pub fn install(ctx: &Ctx<'_>) -> Result<()> {
  // One set per realm: a `setInterval` armed inside a `setTimeout` callback is nested too,
  // and takes its turn among the timeouts.
  crate::utils::userdata::keep(ctx, Timers::default());
  let globals = ctx.globals();
  methods(
    &globals,
    true,
    &[
      ("setTimeout", 2, |call| set(&call, Kind::Timeout)),
      ("clearTimeout", 1, |call| clear(&call)),
      ("setInterval", 2, |call| set(&call, Kind::Interval)),
      ("clearInterval", 1, |call| clear(&call)),
      ("setImmediate", 1, |call| set(&call, Kind::Immediate)),
      ("clearImmediate", 1, |call| clear(&call)),
      // The engine has one of its own, which is hidden.
      ("queueMicrotask", 1, |call| {
        let callback = call.arg(0);
        let Some(callback) = callback.as_function() else {
          return Err(check::invalid_type(
            call.ctx(),
            "callback",
            "of type function",
            &callback,
          ));
        };
        // The engine carries the asynchronous context.
        crate::uncaught::queue(call.ctx(), callback, &[])?;
        call.undefined()
      }),
    ],
  )?;
  let timers = crate::node::timers::TIMERS_MEMBERS;
  crate::lazy::keep(ctx, timers.iter().filter(|name| **name != "promises"))
}
