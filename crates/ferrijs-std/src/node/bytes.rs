//! Byte extraction: the one place a JS value becomes `Vec<u8>`.
//!
//! `BufferSource` (an `ArrayBuffer` or any view over one), Node's
//! `Buffer`, an array of byte values, or a string in one of the encodings
//! `Buffer` understands. Every consumer — `crypto`, the compression
//! streams, `Buffer.from`, `setInputFiles` — reads through here rather
//! than repeating the walk.

use base64::Engine as _;
use rquickjs::{Ctx, Value};

use super::throw_named;
use crate::utils::raw::Ref;

/// A `BufferSource`: an `ArrayBuffer`, or a view over one.
///
/// # Errors
///
/// A `TypeError` when the value is neither, or when the buffer is
/// detached or the view is out of bounds.
pub fn buffer_source_bytes(ctx: &Ctx<'_>, value: &Value<'_>) -> rquickjs::Result<Vec<u8>> {
  if let Some(memory) = Ref::of(value).memory() {
    let Some(start) = memory.start else {
      return Err(throw_named(ctx, "TypeError", "detached ArrayBuffer"));
    };
    // SAFETY: that much memory of a live value, copied out at once.
    #[allow(unsafe_code)]
    return Ok(unsafe { std::slice::from_raw_parts(start.as_ptr(), memory.length) }.to_vec());
  }
  Err(throw_named(
    ctx,
    "TypeError",
    "expected an ArrayBuffer or ArrayBuffer view",
  ))
}

/// Decode a string under one of the encodings `Buffer` supports.
fn decode(ctx: &Ctx<'_>, s: &str, encoding: &str) -> rquickjs::Result<Vec<u8>> {
  match encoding {
    "utf8" | "utf-8" => Ok(s.as_bytes().to_vec()),
    "base64" => base64::engine::general_purpose::STANDARD
      .decode(s)
      .map_err(|e| throw_named(ctx, "TypeError", format!("invalid base64: {e}"))),
    // By bytes: two of them may be no characters.
    "hex" => hex_simd::decode_to_vec(&s.as_bytes()[..s.len() & !1])
      .map_err(|e| throw_named(ctx, "TypeError", format!("invalid hex: {e}"))),
    other => Err(throw_named(
      ctx,
      "TypeError",
      format!("unsupported Buffer encoding {other:?} (utf8 | base64 | hex)"),
    )),
  }
}

/// Node's `Buffer.from` lowering: a string in `encoding`, an array of
/// byte values, another `Buffer`, or any `BufferSource`.
///
/// # Errors
///
/// A `TypeError` for an unsupported encoding or a value that is none of
/// those.
pub fn value_to_bytes<'js>(ctx: &Ctx<'js>, value: &Value<'js>, encoding: Option<&str>) -> rquickjs::Result<Vec<u8>> {
  if let Some(s) = value.as_string() {
    return decode(ctx, &s.to_string()?, encoding.unwrap_or("utf8"));
  }
  if let Some(obj) = value.as_object() {
    // A `Buffer` needs no branch of its own: it is a `Uint8Array`
    // subclass, so the BufferSource walk below already reads it.
    if let Some(arr) = obj.as_array() {
      let mut out = Vec::with_capacity(arr.len());
      for i in 0..arr.len() {
        out.push(arr.get::<u8>(i)?);
      }
      return Ok(out);
    }
  }
  buffer_source_bytes(ctx, value)
}
