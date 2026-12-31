//! Callback scopes, and the errors that nobody is there to catch.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char};
use std::ptr;

use rquickjs::qjs;

use crate::env::{check_arg, check_env, preamble, read_val};
use crate::sys::{
  NAPI_AUTO_LENGTH, Status, napi_async_context, napi_call_function, napi_callback_scope, napi_env, napi_status,
  napi_value,
};

struct NapiAsyncContext {
  resource: Option<qjs::JSValue>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_async_init(
  env: napi_env,
  async_resource: napi_value,
  _async_resource_name: napi_value,
  result: *mut napi_async_context,
) -> napi_status {
  let env = check_env!(env);
  check_arg!(env, result);
  let res = if async_resource.is_null() {
    None
  } else {
    let v = read_val!(env, async_resource);
    Some(unsafe { qjs::JS_DupValue(env.ctx, v) })
  };
  let boxed = Box::into_raw(Box::new(NapiAsyncContext { resource: res }));
  unsafe { *result = boxed.cast() };
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_async_destroy(env: napi_env, async_context: napi_async_context) -> napi_status {
  let env = check_env!(env);
  check_arg!(env, async_context);
  let ctx_obj = unsafe { Box::from_raw(async_context.cast::<NapiAsyncContext>()) };
  if let Some(res) = ctx_obj.resource {
    unsafe { qjs::JS_FreeValueRT(env.rt, res) };
  }
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_make_callback(
  env: napi_env,
  _async_context: napi_async_context,
  recv: napi_value,
  func: napi_value,
  argc: usize,
  argv: *const napi_value,
  result: *mut napi_value,
) -> napi_status {
  unsafe { napi_call_function(env, recv, func, argc, argv, result) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_open_callback_scope(
  env: napi_env,
  _resource_object: napi_value,
  _context: napi_async_context,
  result: *mut napi_callback_scope,
) -> napi_status {
  let env = check_env!(env);
  check_arg!(env, result);
  // A scope is only counted: the loop drains microtasks after each event.
  env.open_callback_scopes += 1;
  unsafe { *result = std::ptr::dangling_mut() };
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_close_callback_scope(env: napi_env, scope: napi_callback_scope) -> napi_status {
  let env = check_env!(env);
  check_arg!(env, scope);
  if env.open_callback_scopes == 0 {
    return Status::napi_callback_scope_mismatch;
  }
  env.open_callback_scopes -= 1;
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_fatal_exception(env: napi_env, err: napi_value) -> napi_status {
  let env = preamble!(env);
  let val = read_val!(env, err);
  if let Some(non_null) = ptr::NonNull::new(env.ctx) {
    let ctx = unsafe { rquickjs::Ctx::from_raw(non_null) };
    let owned = unsafe { qjs::JS_DupValue(env.ctx, val) };
    let rval = unsafe { rquickjs::Value::from_raw(ctx.clone(), owned) };
    ferrijs_std::uncaught::report(&ctx, rval);
  }
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_fatal_error(
  location: *const c_char,
  location_len: usize,
  message: *const c_char,
  message_len: usize,
) -> ! {
  let loc = if location.is_null() {
    "<unknown>"
  } else if location_len == NAPI_AUTO_LENGTH {
    unsafe { CStr::from_ptr(location) }.to_str().unwrap_or("<invalid utf8>")
  } else {
    let slice = unsafe { std::slice::from_raw_parts(location.cast::<u8>(), location_len) };
    std::str::from_utf8(slice).unwrap_or("<invalid utf8>")
  };
  let msg = if message.is_null() {
    "<no message>"
  } else if message_len == NAPI_AUTO_LENGTH {
    unsafe { CStr::from_ptr(message) }.to_str().unwrap_or("<invalid utf8>")
  } else {
    let slice = unsafe { std::slice::from_raw_parts(message.cast::<u8>(), message_len) };
    std::str::from_utf8(slice).unwrap_or("<invalid utf8>")
  };
  eprintln!("FATAL ERROR in {loc}: {msg}");
  std::process::abort()
}
