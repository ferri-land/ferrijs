//! `closed` and `ready`: promises a stream keeps for whoever looks.
//!
//! Hardly anything does, so what is kept is where such a promise would stand, and
//! it is made when it is first asked for.

use std::cell::Cell;

use rquickjs::{Result, qjs};

use super::W;
use crate::utils::kept::Slot;
use crate::utils::raw::{Own, Ref};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Phase {
  #[default]
  Open,
  Kept,
  Broken,
}

#[derive(Default)]
pub(super) struct Promised {
  phase: Cell<Phase>,
  promise: Slot,
  reason: Slot,
}

impl Promised {
  pub fn each(&self, visit: &mut dyn FnMut(qjs::JSValue)) {
    for slot in [&self.promise, &self.reason] {
      visit(slot.raw());
    }
  }

  pub fn is_open(&self) -> bool {
    self.phase.get() == Phase::Open
  }

  pub fn get<'a>(&self, w: W<'a, '_>) -> Result<Own<'a>> {
    let engine = w.engine();
    if self.promise.is_empty() {
      let promise = match self.phase.get() {
        Phase::Open => engine.pending()?,
        Phase::Kept => w.kept()?,
        Phase::Broken => w.broken(self.reason.get(engine).by_ref())?,
      };
      // The standard sets its [[PromiseIsHandled]]: nobody need listen.
      promise.by_ref().mark_handled();
      self.promise.put(promise);
    }
    Ok(self.promise.get(engine))
  }

  pub fn keep(&self, w: W<'_, '_>) -> Result<()> {
    if self.is_open() {
      self.phase.set(Phase::Kept);
      self.tell(w, true, w.undefined().by_ref());
    }
    Ok(())
  }

  pub fn fail(&self, w: W<'_, '_>, reason: Ref<'_, '_>) -> Result<()> {
    if self.is_open() {
      self.phase.set(Phase::Broken);
      self.reason.put(w.own(reason));
      self.tell(w, false, reason);
    }
    Ok(())
  }

  fn tell(&self, w: W<'_, '_>, kept: bool, value: Ref<'_, '_>) {
    if !self.promise.is_empty() {
      self.promise.get(w.engine()).by_ref().settle(kept, value);
    }
  }

  /// Put another promise in its place.
  pub fn renew(&self, w: W<'_, '_>, phase: Phase) {
    self.phase.set(phase);
    for slot in [&self.promise, &self.reason] {
      slot.clear(w.engine());
    }
  }

  /// See to it that it is broken: this one if it is open, or another.
  pub fn ensure_broken(&self, w: W<'_, '_>, reason: Ref<'_, '_>) -> Result<()> {
    if !self.is_open() {
      self.renew(w, Phase::Open);
    }
    self.fail(w, reason)
  }
}

/// A promise a script was given, until it is settled and after.
#[derive(Default)]
pub(super) struct Deferred {
  promise: Slot,
  is_settled: Cell<bool>,
}

impl Deferred {
  pub fn each(&self, visit: &mut dyn FnMut(qjs::JSValue)) {
    visit(self.promise.raw());
  }

  pub fn is_there(&self) -> bool {
    !self.promise.is_empty()
  }

  /// Make the promise, or answer with the one that was made.
  pub fn make<'a>(&self, w: W<'a, '_>) -> Result<Own<'a>> {
    if self.promise.is_empty() {
      self.promise.put(w.engine().pending()?);
      self.is_settled.set(false);
    }
    Ok(self.promise.get(w.engine()))
  }

  pub fn keep(&self, w: W<'_, '_>, value: Ref<'_, '_>) -> Result<()> {
    self.settle(w, true, value);
    Ok(())
  }

  pub fn fail(&self, w: W<'_, '_>, reason: Ref<'_, '_>) -> Result<()> {
    self.settle(w, false, reason);
    Ok(())
  }

  fn settle(&self, w: W<'_, '_>, kept: bool, value: Ref<'_, '_>) {
    if self.is_there() && !self.is_settled.replace(true) {
      self.promise.get(w.engine()).by_ref().settle(kept, value);
    }
  }

  pub fn clear(&self, w: W<'_, '_>) {
    self.promise.clear(w.engine());
  }
}
