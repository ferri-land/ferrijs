//! `fetch`, `Headers`, `Request` and `Response`, after the Fetch Standard and as
//! Node has them. They are a surface over the `ferrijs-fetch` engine, reached through
//! a `FetchBackend` the host chooses: one HTTP stack, and one place where the net
//! policy applies.
//!
//! A body is on its connection until it is read. `Response.body` pulls it from there
//! a chunk at a time, `text()` and the others read it to its end, and `clone()` has
//! two readers of one connection. Everything that takes a body takes it through
//! [`body_init`], and `Headers` is a view of the list the engine sends, so neither
//! can differ between a script and the host.
//!
//! A host makes and reads these objects through [`crate::web`]. One whose scripts
//! answer requests and send none has the classes alone, by the `fetch-classes`
//! feature: the global, the client and `WebSocket` come with `fetch`.
//!
//! Net policy: `fetch` hands the realm's container to the engine as the
//! request's `NetGuard`, which checks the initial URL and every
//! redirect hop against it. The container only ever narrows, so a check
//! made later in the request is never looser than one made at the call.
//! A refusal is thrown as the `PermissionDeniedError` it is.

#[cfg(feature = "fetch")]
pub mod backend;
pub mod body_init;
#[cfg(feature = "fetch")]
mod client;
mod headers;
mod members;
mod message;
pub mod multipart;
mod request;
mod response;
pub mod streams;
#[cfg(feature = "fetch")]
mod websocket;

#[cfg(feature = "fetch")]
pub use backend::{Client, FetchBackend, FetchFuture, FetchRequest};
#[cfg(feature = "fetch")]
pub use client::{FetchExtension, function, install, install_lazy};
/// The engine underneath, for a host implementing its own backend.
pub use ferrijs_fetch as engine;

use rquickjs::class::JsClass;
use rquickjs::object::Property;
use rquickjs::{Class, Ctx, Result, Value};

use crate::host;

pub(crate) use self::headers::{HeadersJs, combined, list_of};
pub(crate) use self::message::{Body, Taken};
pub(crate) use self::request::FetchRequestJs;
pub(crate) use self::response::{FetchResponseJs, Init, Parts, json_bytes, redirect_status};

/// That the classes are complete in this realm.
struct Ready;

/// Complete the classes, so that there can be objects of them. They need not be on
/// `globalThis` for that.
pub(crate) fn ready(ctx: &Ctx<'_>) -> Result<()> {
  if host::with(ctx, |_: &mut Ready| ()).is_some() {
    return Ok(());
  }
  host::set(ctx, Ready);
  headers::define(ctx)?;
  response::define(ctx)?;
  request::define(ctx)
}

/// The constructor of one of the classes.
pub(crate) fn constructor<'js, C: JsClass<'js>>(ctx: &Ctx<'js>) -> Result<Value<'js>> {
  ready(ctx)?;
  match Class::<C>::prototype(ctx)? {
    Some(prototype) => prototype.get("constructor"),
    None => Ok(Value::new_undefined(ctx.clone())),
  }
}

/// Put `Headers`, `Request` and `Response` on `globalThis`, without `fetch`: for a host
/// whose scripts answer requests and may not send any.
///
/// # Errors
///
/// Propagates the class definitions.
pub fn define_classes(ctx: &Ctx<'_>) -> Result<()> {
  let globals = ctx.globals();
  let put = |name, class| globals.prop(name, Property::from(class).writable().configurable());
  put("Headers", constructor::<HeadersJs>(ctx)?)?;
  put("Request", constructor::<FetchRequestJs<'_>>(ctx)?)?;
  put("Response", constructor::<FetchResponseJs<'_>>(ctx)?)
}

/// Install only the WHATWG `Headers` class on `globalThis`, without installing
/// `fetch`, `Request`, or `Response` (useful for hosts like mock servers that
/// disable outbound `fetch` while still speaking standard `Headers`).
///
/// # Errors
///
/// Propagates the class definition.
pub fn install_headers(ctx: &Ctx<'_>) -> Result<()> {
  let headers = Property::from(constructor::<HeadersJs>(ctx)?);
  ctx.globals().prop("Headers", headers.writable().configurable())
}
