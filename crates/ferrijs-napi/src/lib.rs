//! Node-API (N-API v1–v10) host engine over `QuickJS` for `ferrijs`.
//!
//! The engine has the functions of `js_native_api.h` itself. Here is what
//! `node_api.h` adds, which takes a loop, threads and Node's `Buffer`, and the
//! loader of addons.
//!
//! Exports the full Node-API v1–v10 C ABI (`napi_*` / `node_api_*`) so
//! compiled `.node` addons — including addons built with `napi-rs` v2 and v3
//! as well as C/C++ Node-API addons — load and run directly inside a `ferrijs`
//! realm under the realm's `ffi` permission grant.

#![allow(
  clippy::missing_errors_doc,
  clippy::missing_panics_doc,
  clippy::missing_safety_doc,
  clippy::must_use_candidate,
  clippy::module_name_repetitions,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::too_many_lines,
  clippy::doc_markdown,
  clippy::wildcard_imports,
  clippy::similar_names,
  clippy::struct_excessive_bools
)]

pub mod async_work;
pub mod buffer;
pub mod callback;
pub mod env;
pub mod loader;
pub mod sys;

pub use env::{keeps_busy, take_env_created, teardown_env};
pub use loader::{declare_addon_module, dlopen, ensure_symbols_exported, load_addon, load_addon_value};
