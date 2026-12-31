//! Node's `Buffer`, which the engine knows nothing of: a `Uint8Array` with another
//! prototype.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr;

use rquickjs::qjs;

use crate::env::{NapiEnv, check_arg, check_env, js_is_exception, preamble, read_val};
use crate::sys::{
  Status, TypedarrayType, napi_create_arraybuffer, napi_create_external_arraybuffer, napi_env, napi_finalize,
  napi_get_typedarray_info, napi_status, napi_value,
};

/// A `Buffer` over `length` bytes of `memory` from `offset` on.
unsafe fn buffer_over(
  env: &NapiEnv,
  memory: qjs::JSValue,
  offset: usize,
  length: usize,
  result: *mut napi_value,
) -> napi_status {
  let ctx = env.ctx;
  unsafe {
    // Read off the global, which the realm makes when it is first asked for.
    let global = qjs::JS_GetGlobalObject(ctx);
    let class = qjs::JS_GetPropertyStr(ctx, global, c"Buffer".as_ptr());
    qjs::JS_FreeValue(ctx, global);
    let prototype = qjs::JS_GetPropertyStr(ctx, class, c"prototype".as_ptr());
    qjs::JS_FreeValue(ctx, class);
    if js_is_exception(prototype) {
      return env.set_last_error(Status::napi_pending_exception);
    }
    let mut args = [memory, size_value(offset), size_value(length)];
    let view = qjs::JS_NewTypedArray(ctx, 3, args.as_mut_ptr(), qjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT8);
    let is_made =
      !js_is_exception(view) && (!qjs::JS_IsObject(prototype) || qjs::JS_SetPrototype(ctx, view, prototype) >= 0);
    qjs::JS_FreeValue(ctx, prototype);
    if !is_made {
      qjs::JS_FreeValue(ctx, view);
      return env.set_last_error(Status::napi_pending_exception);
    }
    *result = env.push_value(view);
  }
  Status::napi_ok
}

fn size_value(size: usize) -> qjs::JSValue {
  if let Ok(small) = i32::try_from(size) {
    qjs::JS_MKVAL(qjs::JS_TAG_INT, small)
  } else {
    #[allow(clippy::cast_precision_loss)] // Past 2^53 the engine refuses the length anyway.
    qjs::JS_NewFloat64(size as f64)
  }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_create_buffer(
  env: napi_env,
  size: usize,
  data: *mut *mut c_void,
  result: *mut napi_value,
) -> napi_status {
  let host = preamble!(env);
  check_arg!(host, result);
  let mut memory = ptr::null_mut();
  let made = unsafe { napi_create_arraybuffer(env, size, data, &raw mut memory) };
  if made != Status::napi_ok {
    return made;
  }
  unsafe { buffer_over(host, qjs::JS_GetNapiValue(memory), 0, size, result) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_create_buffer_copy(
  env: napi_env,
  length: usize,
  data: *const c_void,
  result_data: *mut *mut c_void,
  result: *mut napi_value,
) -> napi_status {
  let host = preamble!(env);
  if length > 0 && data.is_null() {
    return host.set_last_error(Status::napi_invalid_arg);
  }
  let mut copy = ptr::null_mut();
  let made = unsafe { napi_create_buffer(env, length, &raw mut copy, result) };
  if made != Status::napi_ok {
    return made;
  }
  if length > 0 {
    unsafe { ptr::copy_nonoverlapping(data.cast::<u8>(), copy.cast(), length) };
  }
  if !result_data.is_null() {
    unsafe { *result_data = copy };
  }
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_create_external_buffer(
  env: napi_env,
  length: usize,
  data: *mut c_void,
  finalize_cb: napi_finalize,
  finalize_hint: *mut c_void,
  result: *mut napi_value,
) -> napi_status {
  let host = preamble!(env);
  check_arg!(host, result);
  let mut memory = ptr::null_mut();
  let made =
    unsafe { napi_create_external_arraybuffer(env, data, length, finalize_cb, finalize_hint, &raw mut memory) };
  if made != Status::napi_ok {
    return made;
  }
  unsafe { buffer_over(host, qjs::JS_GetNapiValue(memory), 0, length, result) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn node_api_create_buffer_from_arraybuffer(
  env: napi_env,
  arraybuffer: napi_value,
  byte_offset: usize,
  byte_length: usize,
  result: *mut napi_value,
) -> napi_status {
  let host = preamble!(env);
  check_arg!(host, result);
  let memory = read_val!(host, arraybuffer);
  let shared = qjs::JSBuiltinClassID_JS_CLASS_SHARED_ARRAY_BUFFER as qjs::JSClassID;
  if !unsafe { qjs::JS_IsArrayBuffer(memory) || qjs::JS_GetClassID(memory) == shared } {
    return host.set_last_error(Status::napi_arraybuffer_expected);
  }
  unsafe { buffer_over(host, memory, byte_offset, byte_length, result) }
}

/// Any `Uint8Array` is one here, as it is in Node.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_is_buffer(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
  let host = check_env!(env);
  check_arg!(host, result);
  let value = read_val!(host, value);
  unsafe { *result = qjs::JS_GetTypedArrayType(value) == qjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT8 as i32 };
  Status::napi_ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_get_buffer_info(
  env: napi_env,
  value: napi_value,
  data: *mut *mut c_void,
  length: *mut usize,
) -> napi_status {
  let none = ptr::null_mut();
  let mut kind = TypedarrayType::uint8_array;
  let mut count = 0;
  let found =
    unsafe { napi_get_typedarray_info(env, value, &raw mut kind, &raw mut count, data, none, ptr::null_mut()) };
  if found == Status::napi_ok && !length.is_null() {
    // The length in elements, where a script may pass any view for a buffer.
    let size = match kind {
      TypedarrayType::int16_array | TypedarrayType::uint16_array | TypedarrayType::float16_array => 2,
      TypedarrayType::int32_array | TypedarrayType::uint32_array | TypedarrayType::float32_array => 4,
      TypedarrayType::float64_array | TypedarrayType::bigint64_array | TypedarrayType::biguint64_array => 8,
      _ => 1,
    };
    unsafe { *length = count * size };
  }
  found
}
