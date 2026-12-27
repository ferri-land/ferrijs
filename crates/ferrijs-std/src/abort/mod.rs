// Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::new_without_default)]
use crate::utils::primordials::{BasePrimordials, Primordial};
use rquickjs::atom::PredefinedAtom;
use rquickjs::{Class, Ctx, Object, Result};

pub use self::{abort_controller::AbortController, abort_signal::AbortSignal};

mod abort_controller;
mod abort_signal;
mod passed;
mod waiting;

pub(crate) use abort_signal::listened_to;
pub use passed::CallSignal;
pub use waiting::Signal;

pub fn init(ctx: &Ctx<'_>) -> Result<()> {
  BasePrimordials::init(ctx)?;

  crate::lazy::define_class::<AbortController<'_>>(ctx)?;
  crate::lazy::define_class::<AbortSignal<'_>>(ctx)?;

  // Its own methods as well as those it inherits: its listeners are kept in it.
  if let (Some(prototype), Some(target)) = (
    Class::<AbortSignal<'_>>::prototype(ctx)?,
    Class::<crate::events::EventTarget<'_>>::prototype(ctx)?,
  ) {
    prototype.set_prototype(Some(&target))?;
    // As does the class itself.
    let class: Object<'_> = prototype.get(PredefinedAtom::Constructor)?;
    class.set_prototype(Some(&target.get(PredefinedAtom::Constructor)?))?;
  }

  Ok(())
}

/// `new AbortController()`, whatever a script made of that name.
pub(crate) fn controller<'js>(ctx: &Ctx<'js>) -> Result<Object<'js>> {
  let controller = AbortController::new(ctx.clone())?;
  Class::instance(ctx.clone(), controller)?.into_value().get()
}
