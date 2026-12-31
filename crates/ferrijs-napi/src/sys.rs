//! The types and constants of Node-API that the host's part of it uses, and the
//! functions of the engine's part that it calls.
//!
//! Layout and numeric values match Node.js's `js_native_api_types.h` and
//! `node_api_types.h` (and `napi-sys` v3) verbatim so compiled `.node`
//! libraries link directly against the exported `napi_*` / `node_api_*`
//! entry points.

#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case, dead_code, unsafe_code)]

use std::ffi::{c_char, c_int, c_uint, c_void};

pub use rquickjs::qjs::{napi_env__, napi_value__};

pub type napi_env = *mut napi_env__;
pub type napi_value = *mut napi_value__;

#[repr(C)]
pub struct napi_handle_scope__ {
  _unused: [u8; 0],
}
pub type napi_handle_scope = *mut napi_handle_scope__;

#[repr(C)]
pub struct napi_callback_info__ {
  _unused: [u8; 0],
}
pub type napi_callback_info = *mut napi_callback_info__;

#[repr(C)]
pub struct napi_callback_scope__ {
  _unused: [u8; 0],
}
pub type napi_callback_scope = *mut napi_callback_scope__;

#[repr(C)]
pub struct napi_async_context__ {
  _unused: [u8; 0],
}
pub type napi_async_context = *mut napi_async_context__;

#[repr(C)]
pub struct napi_async_work__ {
  _unused: [u8; 0],
}
pub type napi_async_work = *mut napi_async_work__;

#[repr(C)]
pub struct napi_threadsafe_function__ {
  _unused: [u8; 0],
}
pub type napi_threadsafe_function = *mut napi_threadsafe_function__;

#[repr(C)]
pub struct napi_async_cleanup_hook_handle__ {
  _unused: [u8; 0],
}
pub type napi_async_cleanup_hook_handle = *mut napi_async_cleanup_hook_handle__;

#[repr(C)]
pub struct uv_loop_s {
  _unused: [u8; 0],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum uv_run_mode {
  UV_RUN_DEFAULT = 0,
  UV_RUN_ONCE = 1,
  UV_RUN_NOWAIT = 2,
}

pub mod TypedarrayType {
  pub const int8_array: i32 = 0;
  pub const uint8_array: i32 = 1;
  pub const uint8_clamped_array: i32 = 2;
  pub const int16_array: i32 = 3;
  pub const uint16_array: i32 = 4;
  pub const int32_array: i32 = 5;
  pub const uint32_array: i32 = 6;
  pub const float32_array: i32 = 7;
  pub const float64_array: i32 = 8;
  pub const bigint64_array: i32 = 9;
  pub const biguint64_array: i32 = 10;
  pub const float16_array: i32 = 11;
}

pub type napi_status = i32;
pub mod Status {
  pub const napi_ok: i32 = 0;
  pub const napi_invalid_arg: i32 = 1;
  pub const napi_object_expected: i32 = 2;
  pub const napi_string_expected: i32 = 3;
  pub const napi_name_expected: i32 = 4;
  pub const napi_function_expected: i32 = 5;
  pub const napi_number_expected: i32 = 6;
  pub const napi_boolean_expected: i32 = 7;
  pub const napi_array_expected: i32 = 8;
  pub const napi_generic_failure: i32 = 9;
  pub const napi_pending_exception: i32 = 10;
  pub const napi_cancelled: i32 = 11;
  pub const napi_escape_called_twice: i32 = 12;
  pub const napi_handle_scope_mismatch: i32 = 13;
  pub const napi_callback_scope_mismatch: i32 = 14;
  pub const napi_queue_full: i32 = 15;
  pub const napi_closing: i32 = 16;
  pub const napi_bigint_expected: i32 = 17;
  pub const napi_date_expected: i32 = 18;
  pub const napi_arraybuffer_expected: i32 = 19;
  pub const napi_detachable_arraybuffer_expected: i32 = 20;
  pub const napi_would_deadlock: i32 = 21;
  pub const napi_no_external_buffers_allowed: i32 = 22;
  pub const napi_cannot_run_js: i32 = 23;
}

pub type napi_threadsafe_function_release_mode = i32;
pub mod ThreadsafeFunctionReleaseMode {
  pub const release: i32 = 0;
  pub const abort: i32 = 1;
}

pub type napi_threadsafe_function_call_mode = i32;
pub mod ThreadsafeFunctionCallMode {
  pub const nonblocking: i32 = 0;
  pub const blocking: i32 = 1;
}

pub type napi_callback = Option<unsafe extern "C" fn(env: napi_env, info: napi_callback_info) -> napi_value>;
pub type napi_finalize =
  Option<unsafe extern "C" fn(env: napi_env, finalize_data: *mut c_void, finalize_hint: *mut c_void)>;
pub type napi_async_execute_callback = Option<unsafe extern "C" fn(env: napi_env, data: *mut c_void)>;
pub type napi_async_complete_callback =
  Option<unsafe extern "C" fn(env: napi_env, status: napi_status, data: *mut c_void)>;
pub type napi_threadsafe_function_call_js =
  Option<unsafe extern "C" fn(env: napi_env, js_callback: napi_value, context: *mut c_void, data: *mut c_void)>;
pub type napi_cleanup_hook = Option<unsafe extern "C" fn(arg: *mut c_void)>;
pub type napi_async_cleanup_hook =
  Option<unsafe extern "C" fn(handle: napi_async_cleanup_hook_handle, data: *mut c_void)>;
pub type napi_addon_register_func = Option<unsafe extern "C" fn(env: napi_env, exports: napi_value) -> napi_value>;

#[repr(C)]
#[derive(Copy, Clone)]
pub struct napi_node_version {
  pub major: u32,
  pub minor: u32,
  pub patch: u32,
  pub release: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct napi_module {
  pub nm_version: c_int,
  pub nm_flags: c_uint,
  pub nm_filename: *const c_char,
  pub nm_register_func: napi_addon_register_func,
  pub nm_modname: *const c_char,
  pub nm_priv: *mut c_void,
  pub reserved: [*mut c_void; 4],
}

pub const NAPI_AUTO_LENGTH: usize = usize::MAX;
/// What an addon that reports no version was built for.
pub const NAPI_VERSION_DEFAULT: i32 = 8;

// SAFETY: as js_native_api.h declares them.
unsafe extern "C" {
  pub fn napi_open_handle_scope(env: napi_env, result: *mut napi_handle_scope) -> napi_status;
  pub fn napi_close_handle_scope(env: napi_env, scope: napi_handle_scope) -> napi_status;
  pub fn napi_call_function(
    env: napi_env,
    recv: napi_value,
    func: napi_value,
    argc: usize,
    argv: *const napi_value,
    result: *mut napi_value,
  ) -> napi_status;
  pub fn napi_create_arraybuffer(
    env: napi_env,
    byte_length: usize,
    data: *mut *mut c_void,
    result: *mut napi_value,
  ) -> napi_status;
  pub fn napi_create_external_arraybuffer(
    env: napi_env,
    external_data: *mut c_void,
    byte_length: usize,
    finalize_cb: napi_finalize,
    finalize_hint: *mut c_void,
    result: *mut napi_value,
  ) -> napi_status;
  pub fn napi_get_typedarray_info(
    env: napi_env,
    typedarray: napi_value,
    type_: *mut i32,
    length: *mut usize,
    data: *mut *mut c_void,
    arraybuffer: *mut napi_value,
    byte_offset: *mut usize,
  ) -> napi_status;
}
