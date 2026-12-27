//! Web-platform globals: `atob` / `btoa`,
//! `structuredClone`, `performance`, `FormData`, the compression streams
//! and the timers.
//!
//! The timers are not installed by [`init`]: a host may go without them.

pub mod blob_bytes;
pub(crate) mod clone;
mod common;
pub mod compression;
pub mod form_data;
pub mod js_iterator;
pub mod messaging;
mod near;
pub mod performance;
pub mod performance_observer;
pub(crate) mod post;
pub mod shared;
pub mod timers;
#[cfg(feature = "urlpattern")]
pub mod url_pattern;
pub mod websocket;
pub(crate) mod wire;

use base64_simd::AsOut as _;
use rquickjs::function::Func;
use rquickjs::object::Property;
use rquickjs::{Ctx, Value};

use crate::exceptions::DOMException;
use crate::utils::chars::{Text, Units};
use crate::utils::native::{Call, Native, native};
use crate::utils::raw::Ref;

/// Install `atob`, `btoa`, `structuredClone`, `reportError`, `performance`,
/// `FormData`, `CompressionStream` / `DecompressionStream`, `MessageChannel`
/// with the message and error events, and `URLPattern`.
///
/// # Errors
///
/// Propagates the global writes.
pub fn init(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
  init_base(ctx)?;
  performance::init(ctx)?;
  init_form_data(ctx)?;
  compression::install(ctx)?;
  messaging::install(ctx)?;
  #[cfg(feature = "urlpattern")]
  url_pattern::install(ctx)?;
  Ok(())
}

/// `atob`, `btoa`, `structuredClone` and `reportError`: the part of [`init`]
/// that is four functions, which a lazy realm installs eagerly.
///
/// # Errors
///
/// Propagates the global writes.
pub fn init_base(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
  let globals = ctx.globals();

  for (name, body) in [("btoa", btoa as Native), ("atob", atob)] {
    let function = native(ctx, name, 1, &[], body)?;
    globals.prop(name, Property::from(function).writable().enumerable().configurable())?;
  }

  globals.set("structuredClone", Func::from(clone::structured_clone))?;
  globals.set("reportError", Func::from(messaging::report_error))?;
  shared::install_atomics(ctx)?;
  Ok(())
}

/// The `FormData` constructor.
///
/// # Errors
///
/// Propagates the global write.
pub fn init_form_data(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
  rquickjs::Class::<form_data::FormDataJs>::define(&ctx.globals())
}

/// `String(data)`, which has to be given.
fn data<'a>(call: &'a Call<'_, '_>) -> rquickjs::Result<Ref<'a, 'a>> {
  if call.count() == 0 {
    return Err(crate::node::check::missing(call.ctx(), &["input"]));
  }
  Ok(call.arg_ref(0))
}

/// `btoa(data)`: a character of the string is a byte.
fn btoa<'js>(call: Call<'_, 'js>) -> rquickjs::Result<Value<'js>> {
  let data = data(&call)?;
  let encode = |bytes: &[u8]| {
    let encoder = base64_simd::STANDARD;
    let made = call.engine().latin1(encoder.encoded_length(bytes.len()), |room| {
      let _ = encoder.encode(bytes, room.as_out());
    })?;
    Ok(call.give(made))
  };
  let text = Text::of(data)?;
  if text.bytes().is_ascii() {
    return encode(text.bytes());
  }
  let units: Result<Vec<u8>, _> = Units::of(data)?.all().iter().copied().map(u8::try_from).collect();
  match units {
    Ok(bytes) => encode(&bytes),
    Err(_) => Err(DOMException::invalid_character_error(call.ctx(), "Invalid character")),
  }
}

/// `atob(data)`: <https://infra.spec.whatwg.org/#forgiving-base64-decode>
fn atob<'js>(call: Call<'_, 'js>) -> rquickjs::Result<Value<'js>> {
  let text = Text::of(data(&call)?)?;
  if let Ok(bytes) = base64_simd::forgiving_decode_to_vec(text.bytes()) {
    let made = call.engine().latin1(bytes.len(), |room| room.copy_from_slice(&bytes))?;
    return Ok(call.give(made));
  }
  let is_of_base64 = |byte: &u8| byte.is_ascii_alphanumeric() || b"+/\t\n\x0C\r ".contains(byte);
  let message = if text.bytes().iter().all(is_of_base64) {
    "The string to be decoded is not correctly encoded."
  } else {
    "Invalid character"
  };
  Err(DOMException::invalid_character_error(call.ctx(), message))
}
