// Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0
use rquickjs::{
  Class, Ctx, JsLifetime, Result, Value,
  atom::PredefinedAtom,
  prelude::{Opt, This},
};

use super::AbortSignal;

#[rquickjs::class]
#[derive(rquickjs::class::Trace)]
pub struct AbortController<'js> {
  signal: Class<'js, AbortSignal<'js>>,
}

unsafe impl<'js> JsLifetime<'js> for AbortController<'js> {
  type Changed<'to> = AbortController<'to>;
}

#[rquickjs::methods(enumerable)]
impl<'js> AbortController<'js> {
  #[qjs(constructor)]
  pub fn new(ctx: Ctx<'js>) -> Result<Self> {
    Ok(Self {
      signal: Class::instance(ctx, AbortSignal::new())?,
    })
  }

  #[qjs(get)]
  #[must_use]
  pub fn signal(&self) -> Class<'js, AbortSignal<'js>> {
    self.signal.clone()
  }

  #[qjs(prop, rename = PredefinedAtom::SymbolToStringTag, configurable)]
  #[must_use]
  pub fn to_string_tag() -> &'static str {
    stringify!(AbortController)
  }

  pub fn abort(this: This<Class<'js, Self>>, reason: Opt<Value<'js>>) -> Result<()> {
    let signal = this.0.borrow().signal.clone();
    AbortSignal::abort_for(&signal, reason.0)
  }
}
