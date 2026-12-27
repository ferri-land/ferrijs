//! A promise that Rust settles.

use rquickjs::{Ctx, Promise, Result, Value};

use super::native::caught;

/// The one who is to settle a promise, which takes it.
pub struct Pending<'js>(Promise<'js>);

impl<'js> Pending<'js> {
  /// The promise, and what settles it.
  ///
  /// # Errors
  ///
  /// When the engine is out of memory.
  pub fn new(ctx: &Ctx<'js>) -> Result<(Value<'js>, Self)> {
    let promise = Promise::pending(ctx)?;
    Ok((promise.clone().into_value(), Self(promise)))
  }

  pub fn keep(self, value: Value<'js>) {
    self.0.settle(Ok(value));
  }

  pub fn fail(self, reason: Value<'js>) {
    self.0.settle(Err(reason));
  }

  /// Settle it with what some work came to. What was thrown is the reason.
  pub fn settle(self, done: Result<Value<'js>>) {
    let ctx = self.0.ctx().clone();
    match done.map_err(|error| caught(&ctx, error)) {
      Ok(value) => self.keep(value),
      Err(Ok(reason)) => self.fail(reason),
      Err(Err(error)) => crate::uncaught::report_error(&ctx, &error),
    }
  }
}
