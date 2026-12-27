// Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::events::{Event, Listeners, Wanted};
use crate::exceptions::{DOMException, DOMExceptionName};
use crate::node::{check, coded};
use crate::utils::instance::instance;
use rquickjs::{
  Class, Ctx, Error, FromJs, Function, JsIterator, JsLifetime, Object, Result, Value, WeakObject,
  atom::PredefinedAtom,
  class::{Trace, Tracer},
  function::OnceFn,
  prelude::{Opt, This},
};

#[rquickjs::class]
pub struct AbortSignal<'js> {
  listeners: Listeners<'js>,
  pub aborted: bool,
  reason: Option<Value<'js>>,
  /// Rust-side abort notification holding NO JS values, so host
  /// futures can await abort without attaching a JS listener that captures a
  /// `Persistent<Object>` of the signal (which would form an uncollectable GC cycle).
  native_tx: Option<Arc<tokio::sync::watch::Sender<bool>>>,
  joined: Option<Box<Joined<'js>>>,
}

/// What `AbortSignal.any` ties together.
#[derive(Default)]
struct Joined<'js> {
  /// Which of the followers of another this one is.
  id: u64,
  /// The signals this one aborts with, of which none follows another.
  sources: Vec<WeakObject<'js>>,
  /// Those that abort with this one, the oldest first.
  followers: BTreeMap<u64, Follower<'js>>,
  /// With how many followers those that are gone are looked for.
  sweep_at: usize,
}

/// A signal that lives as long as a server is followed by one for each request, so that it
/// keeps only those that somebody would miss.
enum Follower<'js> {
  Seen(WeakObject<'js>),
  /// Somebody listens to it, who may have nothing else of it.
  Heard(Class<'js, AbortSignal<'js>>),
}

impl<'js> Follower<'js> {
  fn signal(&self) -> Option<Class<'js, AbortSignal<'js>>> {
    match self {
      Self::Seen(signal) => signal.upgrade().and_then(|signal| Class::from_object(&signal)),
      Self::Heard(signal) => Some(signal.clone()),
    }
  }
}

const FEW_FOLLOWERS: usize = 32;

impl Joined<'_> {
  fn sweep(&mut self) {
    if self.followers.len() < self.sweep_at.max(FEW_FOLLOWERS) {
      return;
    }
    self.followers.retain(|_, follower| match follower {
      Follower::Seen(signal) => signal.upgrade().is_some(),
      Follower::Heard(signal) => {
        if !signal.borrow().listeners.has("abort")
          && let Ok(seen) = signal.downgrade()
        {
          *follower = Follower::Seen(seen);
        }
        true
      },
    });
    self.sweep_at = self.followers.len() * 2;
  }
}

unsafe impl<'js> JsLifetime<'js> for AbortSignal<'js> {
  type Changed<'to> = AbortSignal<'to>;
}

impl<'js> Trace<'js> for AbortSignal<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    if let Some(reason) = &self.reason {
      tracer.mark(reason);
    }
    self.listeners.trace(tracer);
    let Some(joined) = &self.joined else {
      return;
    };
    for source in &joined.sources {
      source.trace(tracer);
    }
    for follower in joined.followers.values() {
      match follower {
        Follower::Seen(signal) => signal.trace(tracer),
        Follower::Heard(signal) => signal.trace(tracer),
      }
    }
  }
}

impl<'js> AbortSignal<'js> {
  #[must_use]
  pub fn new() -> Self {
    Self {
      listeners: Listeners::default(),
      aborted: false,
      reason: None,
      native_tx: None,
      joined: None,
    }
  }

  #[must_use]
  pub fn listeners(&self) -> Listeners<'js> {
    self.listeners.clone()
  }

  /// Have `callback` called, once, when it aborts.
  pub fn on_abort(signal: &Class<'js, Self>, callback: Function<'js>) {
    let once = Wanted {
      once: true,
      always: true,
      ..Wanted::default()
    };
    signal.borrow().listeners.add("abort", callback.into_value(), once);
    Self::heard(signal);
  }

  /// Somebody listens to it now, so that the signals it follows have to keep it.
  pub(crate) fn heard(signal: &Class<'js, Self>) {
    for (id, source) in Self::sources(signal) {
      if let Some(joined) = &mut source.borrow_mut().joined
        && let Some(follower) = joined.followers.get_mut(&id)
      {
        *follower = Follower::Heard(signal.clone());
      }
    }
  }

  /// Those it follows that are still there, with what it is known by to them.
  fn sources(signal: &Class<'js, Self>) -> Vec<(u64, Class<'js, Self>)> {
    let signal = signal.borrow();
    let Some(joined) = &signal.joined else {
      return Vec::new();
    };
    let there = joined.sources.iter().filter_map(WeakObject::upgrade);
    there
      .filter_map(|source| Some((joined.id, Class::from_object(&source)?)))
      .collect()
  }

  /// Subscribe to this signal from Rust (`Send + Sync + 'static`)
  /// without retaining any JS value or creating a GC cycle. The receiver
  /// transitions `false -> true` when the signal aborts (or starts `true` if
  /// already aborted).
  pub fn subscribe(&mut self) -> tokio::sync::watch::Receiver<bool> {
    if let Some(tx) = &self.native_tx {
      return tx.subscribe();
    }
    let (tx, rx) = tokio::sync::watch::channel(self.aborted);
    self.native_tx = Some(Arc::new(tx));
    rx
  }

  /// `AbortSignal.any(signals)`
  ///
  /// # Errors
  ///
  /// When the engine is out of memory.
  pub fn any_of(ctx: &Ctx<'js>, signals: &[Class<'js, Self>]) -> Result<Class<'js, Self>> {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let mut made = Self::new();
    if let Some(aborted) = signals.iter().find(|signal| signal.borrow().aborted) {
      made.aborted = true;
      made.reason.clone_from(&aborted.borrow().reason);
      return Class::instance(ctx.clone(), made);
    }
    let mut sources: Vec<Class<'js, Self>> = Vec::with_capacity(signals.len());
    for signal in signals {
      let known = signal.borrow().joined.as_ref().map(|joined| !joined.sources.is_empty());
      let own = if known == Some(true) {
        Self::sources(signal).into_iter().map(|(_, source)| source).collect()
      } else {
        vec![signal.clone()]
      };
      for source in own {
        if !sources.contains(&source) {
          sources.push(source);
        }
      }
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    made.joined = Some(Box::new(Joined {
      id,
      sources: sources.iter().map(|source| source.downgrade()).collect::<Result<_>>()?,
      ..Joined::default()
    }));
    let made = Class::instance(ctx.clone(), made)?;
    for source in sources {
      let follower = Follower::Seen(made.downgrade()?);
      let mut source = source.borrow_mut();
      let joined = source.joined.get_or_insert_default();
      joined.sweep();
      joined.followers.insert(id, follower);
    }
    Ok(made)
  }

  /// Abort it for `reason`, or an `AbortError`, and then those that follow it. All of them
  /// have aborted by the time the first listener is told.
  ///
  /// # Errors
  ///
  /// When the engine is out of memory. What a listener throws is uncaught.
  pub fn abort_for(signal: &Class<'js, Self>, reason: Option<Value<'js>>) -> Result<()> {
    let ctx = signal.ctx();
    if signal.borrow().aborted {
      return Ok(());
    }
    let reason = match reason.filter(|reason| !reason.is_undefined()) {
      Some(reason) => reason,
      None => error(ctx, DOMExceptionName::AbortError, "This operation was aborted")?,
    };
    let followers = {
      let mut signal = signal.borrow_mut();
      signal.mark(&reason);
      signal.joined.take().map(|joined| joined.followers)
    };
    let followers: Vec<_> = followers
      .iter()
      .flat_map(BTreeMap::values)
      .filter_map(Follower::signal)
      .filter(|follower| !follower.borrow().aborted)
      .collect();
    for follower in &followers {
      for (id, source) in Self::sources(follower) {
        if let Some(joined) = &mut source.borrow_mut().joined {
          joined.followers.remove(&id);
        }
      }
      follower.borrow_mut().mark(&reason);
      follower.borrow_mut().joined = None;
    }
    Self::tell(signal)?;
    followers.iter().try_for_each(Self::tell)
  }

  fn mark(&mut self, reason: &Value<'js>) {
    self.aborted = true;
    self.reason = Some(reason.clone());
    if let Some(tx) = &self.native_tx {
      let _ = tx.send(true);
    }
  }

  fn tell(signal: &Class<'js, Self>) -> Result<()> {
    let listeners = signal.borrow().listeners();
    if !listeners.has("abort") {
      return Ok(());
    }
    let ctx = signal.ctx();
    let event = Class::instance(ctx.clone(), Event::trusted("abort"))?;
    listeners.dispatch(ctx, signal.as_value(), &event)
  }
}

/// The signals of any iterable.
fn listed<'js>(ctx: &Ctx<'js>, signals: Option<Value<'js>>) -> Result<Vec<Class<'js, AbortSignal<'js>>>> {
  let wrong = |message: &str| coded(ctx, "TypeError", "ERR_INVALID_ARG_TYPE", message);
  let signals = signals.filter(|signals| {
    let object = signals.as_object();
    object.is_some_and(|object| object.contains_key(PredefinedAtom::SymbolIterator).unwrap_or(false))
  });
  let Some(signals) = signals else {
    return Err(wrong("signals cannot be converted to sequence."));
  };
  let given = JsIterator::<Value<'js>>::from_js(ctx, signals)?;
  let mut all = Vec::new();
  for (index, signal) in given.enumerate() {
    match instance(&signal?) {
      Some(signal) => all.push(signal),
      None => return Err(wrong(&format!("signals[{index}] is not of type AbortSignal."))),
    }
  }
  Ok(all)
}

#[rquickjs::methods(rename_all = "camelCase", enumerable)]
impl<'js> AbortSignal<'js> {
  #[qjs(constructor)]
  pub fn construct(ctx: Ctx<'js>) -> Result<Self> {
    Err(coded(
      &ctx,
      "TypeError",
      "ERR_ILLEGAL_CONSTRUCTOR",
      "Illegal constructor",
    ))
  }

  #[qjs(get, rename = "onabort")]
  #[must_use]
  pub fn get_on_abort(&self, ctx: Ctx<'js>) -> Value<'js> {
    self.listeners.handler("abort").unwrap_or_else(|| Value::new_null(ctx))
  }

  #[qjs(set, rename = "onabort")]
  pub fn set_on_abort(this: This<Class<'js, Self>>, listener: Value<'js>) {
    this.0.borrow().listeners.set_handler("abort", listener);
    Self::heard(&this.0);
  }

  pub fn throw_if_aborted(&self, ctx: Ctx<'js>) -> Result<()> {
    match &self.reason {
      Some(reason) if self.aborted => Err(ctx.throw(reason.clone())),
      _ => Ok(()),
    }
  }

  #[qjs(static, length = 1)]
  pub fn any(ctx: Ctx<'js>, signals: Opt<Value<'js>>) -> Result<Class<'js, Self>> {
    Self::any_of(&ctx, &listed(&ctx, signals.0)?)
  }

  #[qjs(get)]
  #[must_use]
  pub fn aborted(&self) -> bool {
    self.aborted
  }

  #[qjs(prop, rename = PredefinedAtom::SymbolToStringTag, configurable)]
  #[must_use]
  pub fn to_string_tag() -> &'static str {
    stringify!(AbortSignal)
  }

  #[qjs(get, enumerable = false)]
  #[must_use]
  pub fn reason(&self) -> Option<Value<'js>> {
    self.reason.clone()
  }

  #[qjs(static)]
  pub fn abort(ctx: Ctx<'js>, reason: Opt<Value<'js>>) -> Result<Class<'js, Self>> {
    let signal = Class::instance(ctx, Self::new())?;
    Self::abort_for(&signal, reason.0)?;
    Ok(signal)
  }

  #[qjs(static, length = 1)]
  pub fn timeout(ctx: Ctx<'js>, delay: Opt<Value<'js>>) -> Result<Class<'js, Self>> {
    let delay = delay.0.unwrap_or_else(|| Value::new_undefined(ctx.clone()));
    let delay = check::between(&ctx, &delay, "delay", 0.0, f64::from(u32::MAX))?;
    let signal = Class::instance(ctx.clone(), Self::new())?;
    let aborting = signal.clone();
    let abort = Function::new(
      ctx.clone(),
      OnceFn::from(move |ctx: Ctx<'js>| {
        let message = "The operation was aborted due to timeout";
        let reason = error(&ctx, DOMExceptionName::TimeoutError, message)?;
        Self::abort_for(&aborting, Some(reason))?;
        Ok::<_, Error>(())
      }),
    )?;

    crate::background::spawn(&ctx, async move {
      tokio::time::sleep(std::time::Duration::from_secs_f64(delay / 1000.0)).await;
      if let Err(error) = abort.call::<_, ()>(()) {
        crate::uncaught::report_error(abort.ctx(), &error);
      }
    });
    Ok(signal)
  }
}

fn error<'js>(ctx: &Ctx<'js>, name: DOMExceptionName, message: &str) -> Result<Value<'js>> {
  let error = DOMException::new_with_name(ctx, name, message.to_owned())?;
  Ok(Class::instance(ctx.clone(), error)?.into_value())
}

/// [`AbortSignal::heard`] of a target that got a listener, if it is a signal and the
/// listener is told of its abort.
pub(crate) fn listened_to(target: &Object<'_>, kind: &str) {
  if kind == "abort"
    && let Some(signal) = Class::<AbortSignal<'_>>::from_object(target)
  {
    AbortSignal::heard(&signal);
  }
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use crate::test::test_async_with;

  use super::*;

  #[tokio::test]
  async fn test_abort_signal() {
    test_async_with(|ctx| {
      crate::abort::init(&ctx).unwrap();
      Box::pin(async move {
        let signal = AbortSignal::timeout(ctx.clone(), Opt(Some(Value::new_int(ctx, 5)))).unwrap();

        assert!(!signal.borrow().aborted());

        tokio::time::sleep(Duration::from_millis(50)).await;

        assert!(signal.borrow().aborted());
        let reason = signal.borrow().reason().unwrap();
        let reason = Class::<DOMException>::from_value(&reason).unwrap();
        assert_eq!(reason.borrow().name(), "TimeoutError");
      })
    })
    .await;
  }
}
