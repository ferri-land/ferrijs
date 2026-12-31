//! The `fetch` global, and the way of a request to the backend and back.

use std::sync::Arc;

use ferrijs_fetch::{Credentials, NetGuard, RedirectMode};
use ferrijs_std::abort::AbortSignal;
use rquickjs::function::Opt;
use rquickjs::promise::Promised;
use rquickjs::{Class, Ctx, IntoJs, Result, Value};

use super::message::settled;
use super::{
  Client, FetchBackend, FetchRequest, FetchRequestJs, FetchResponseJs, Taken, define_classes, streams, websocket,
};

/// Install `globalThis.fetch` over `backend`, with the classes it speaks, and
/// `WebSocket`, which connects through it as well. A realm's `net` grant applies to every request it sends.
///
/// # Errors
///
/// Propagates the global writes.
pub fn install(ctx: &Ctx<'_>, backend: Arc<dyn FetchBackend>) -> Result<()> {
  define_classes(ctx)?;
  let f = function(ctx, Arc::clone(&backend))?;
  ctx.globals().set("fetch", f)?;
  ferrijs_std::web::websocket::install(ctx, std::rc::Rc::new(websocket::Through(backend)))
}

/// Register `fetch`, `Headers`, `Request`, `Response` and `WebSocket` behind lazy global
/// accessors so a realm that never touches Fetch skips constructing the three
/// class prototypes and closure at startup.
///
/// # Errors
///
/// Propagates the accessor definitions.
pub fn install_lazy(ctx: &Ctx<'_>, backend: Arc<dyn FetchBackend>) -> Result<()> {
  let names = ["fetch", "Headers", "Request", "Response", "WebSocket"];
  ferrijs_std::lazy::define_platform(ctx, &names, move |ctx| install(ctx, backend))
}

/// A `fetch` function over `backend`, not installed anywhere: for a
/// host handing a caller an attenuated capability rather than the
/// global.
///
/// # Errors
///
/// Propagates the function creation.
pub fn function<'js>(ctx: &Ctx<'js>, backend: Arc<dyn FetchBackend>) -> Result<rquickjs::Function<'js>> {
  // Forward into a generic fn so `Ctx`/`Value`/return share one `'js`
  // (an inline closure gives each arg its own lifetime and the returned
  // promise Value cannot be proven to outlive them).
  rquickjs::Function::new(ctx.clone(), move |ctx, input, init| {
    do_fetch(ctx, input, init, backend.clone())
  })
}

/// The realm's `fetch` as an [`crate::Extension`], over `backend`.
pub struct FetchExtension {
  backend: Arc<dyn FetchBackend>,
}

impl FetchExtension {
  #[must_use]
  pub fn new(backend: Arc<dyn FetchBackend>) -> Self {
    Self { backend }
  }
}

impl Default for FetchExtension {
  fn default() -> Self {
    Self::new(Arc::new(Client::new()))
  }
}

impl crate::extension::Extension for FetchExtension {
  fn name(&self) -> &'static str {
    "fetch"
  }

  fn install(&self, ctx: &Ctx<'_>) -> Result<()> {
    install(ctx, Arc::clone(&self.backend))
  }
}

fn do_fetch<'js>(
  ctx: Ctx<'js>,
  input: Value<'js>,
  init: Opt<Value<'js>>,
  backend: Arc<dyn FetchBackend>,
) -> Result<Value<'js>> {
  let answer = send(&ctx, &input, init.0, backend).and_then(|answer| answer.into_js(&ctx));
  match answer {
    Ok(answer) => Ok(answer),
    Err(error) => settled(&ctx, Err(error)),
  }
}

type Answer<'js, F> = Result<Promised<F>>;

fn send<'js>(
  ctx: &Ctx<'js>,
  input: &Value<'js>,
  init: Option<Value<'js>>,
  backend: Arc<dyn FetchBackend>,
) -> Answer<'js, impl Future<Output = Result<FetchResponseJs<'js>>> + use<'js>> {
  // An address that is none by itself is the backend's to refuse, or to put after
  // the one it has for its base.
  let resolve = |_: &Ctx<'js>, given: &str| Ok(url::Url::parse(given).map_or_else(|_| given.to_owned(), Into::into));
  let mut request = FetchRequestJs::made(ctx, input, init, resolve)?;
  if let Some(signal) = &request.signal
    && signal.borrow().aborted()
  {
    return Err(reason_of(ctx, signal));
  }
  let body = match request.body.take(ctx)? {
    Taken::Bytes(bytes) if bytes.is_empty() => ferrijs_fetch::Body::empty(),
    Taken::Bytes(bytes) => ferrijs_fetch::Body::from_bytes(bytes),
    // Pumped onto the socket a chunk at a time, so it need not fit in memory. Only
    // this thread may read the stream, so the pump is made here.
    Taken::Stream(stream) => ferrijs_fetch::Body::from_stream(streams::to_byte_stream(ctx, &stream)?),
    Taken::Net(net) => {
      let stream = streams::from_net(ctx, net)?;
      ferrijs_fetch::Body::from_stream(streams::to_byte_stream(ctx, &stream)?)
    },
  };
  let net_guard = guard(ctx, &*backend);
  let wire = FetchRequest {
    headers: request.headers.take().into_pairs(),
    body,
    // "manual" answers with the 3xx itself, readable, as Node, Deno and Bun do. A
    // browser hides it because a page must not read what another origin answers;
    // here is no such origin.
    redirect: match request.redirect() {
      "manual" => RedirectMode::Manual,
      "error" => RedirectMode::Error,
      _ => RedirectMode::Follow,
    },
    credentials: match request.credentials() {
      "omit" => Credentials::Omit,
      "include" => Credentials::Include,
      _ => Credentials::SameOrigin,
    },
    url: request.url,
    method: request.method,
    net_guard,
    timeout: None,
  };
  let signal = request.signal;
  let ctx = ctx.clone();
  Ok(Promised::from(async move {
    let answer = backend.fetch(wire);
    let answer = match &signal {
      None => answer.await,
      Some(signal) => {
        let mut heard = signal.borrow_mut().subscribe();
        tokio::select! {
          answer = answer => answer,
          // It ends without having aborted only with the signal, which is held here.
          Ok(_) = heard.wait_for(|aborted| *aborted) => return Err(reason_of(&ctx, signal)),
        }
      },
    };
    answer
      .map(FetchResponseJs::answered)
      .map_err(|error| fetch_failure(&ctx, error))
  }))
}

/// The realm's container with whatever the backend adds, taken inside the call so that
/// the backend sees the caller's context. The metadata endpoints of the clouds are closed
/// to a script whatever it was granted; loopback is not, for the servers of one's own.
pub(super) fn guard(ctx: &Ctx<'_>, backend: &dyn FetchBackend) -> Option<NetGuard> {
  ferrijs_std::permissions::container(ctx).map(|container| NetGuard {
    policy: Some(backend.net_policy(ctx, container)),
    block_metadata: true,
    block_private: false,
  })
}

/// The reason a signal aborted for, thrown.
fn reason_of<'js>(ctx: &Ctx<'js>, signal: &Class<'js, AbortSignal<'js>>) -> rquickjs::Error {
  let reason = signal.borrow().reason();
  ctx.throw(reason.unwrap_or_else(|| Value::new_undefined(ctx.clone())))
}

/// The realm's own `DOMException` named `AbortError`. Not
/// `Exception::throw_dom`, which builds the engine's intrinsic one, and
/// the realm is made without it.
fn abort_error(ctx: &Ctx<'_>, message: String) -> rquickjs::Error {
  use ferrijs_std::exceptions::{DOMException, DOMExceptionName};
  match DOMException::new_with_name(ctx, DOMExceptionName::AbortError, message).and_then(|e| e.into_js(ctx)) {
    Ok(error) => ctx.throw(error),
    Err(error) => error,
  }
}

/// An engine failure on its way to JS: a permission refusal stays the
/// `PermissionDeniedError` it is, an abort is an `AbortError`, and
/// anything else is the WHATWG `TypeError`.
pub(super) fn fetch_failure(ctx: &Ctx<'_>, error: ferrijs_fetch::FetchError) -> rquickjs::Error {
  match error {
    ferrijs_fetch::FetchError::Denied(denied) => ferrijs_std::permissions::throw_denied(ctx, &denied),
    ferrijs_fetch::FetchError::Abort(reason) => abort_error(ctx, reason),
    other => crate::value::type_error(ctx, other.to_string()),
  }
}
