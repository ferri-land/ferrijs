//! The characters of a string of the engine's, for as long as they are looked at.

#![allow(unsafe_code)]

use rquickjs::{Error, Result, qjs};

use super::raw::Ref;

/// As UTF-8, in which half a character is three bytes that are no UTF-8.
pub(crate) struct Text {
  raw: *mut qjs::JSContext,
  start: *const std::ffi::c_char,
  length: usize,
}

impl Text {
  pub fn new(raw: *mut qjs::JSContext, read: impl FnOnce(*mut qjs::size_t) -> *const std::ffi::c_char) -> Result<Self> {
    let mut length = 0;
    let start = read(&raw mut length);
    if start.is_null() {
      return Err(Error::Exception);
    }
    Ok(Self {
      raw,
      start,
      length: length as usize,
    })
  }

  /// `String(value)`
  pub fn of(value: Ref<'_, '_>) -> Result<Self> {
    let raw = value.engine().raw();
    // SAFETY: a live value of this context.
    Self::new(raw, |length| unsafe {
      qjs::JS_ToCStringLen2(raw, length, value.raw(), false)
    })
  }

  pub fn bytes(&self) -> &[u8] {
    // SAFETY: that many bytes, until they are given back.
    unsafe { std::slice::from_raw_parts(self.start.cast(), self.length) }
  }
}

/// As UTF-8, with `U+FFFD` for half a character.
pub(crate) struct Utf8(Text);

impl Utf8 {
  /// What one of the engine's calls that write only UTF-8 gives.
  pub fn new(raw: *mut qjs::JSContext, read: impl FnOnce(*mut qjs::size_t) -> *const std::ffi::c_char) -> Result<Self> {
    Text::new(raw, read).map(Self)
  }

  /// `String(value).toWellFormed()`
  pub fn of(value: Ref<'_, '_>) -> Result<Self> {
    let raw = value.engine().raw();
    // SAFETY: a live value of this context.
    Self::new(raw, |length| unsafe { qjs::JS_ToUtf8Len(raw, length, value.raw()) })
  }

  pub fn text(&self) -> &str {
    // SAFETY: the engine writes nothing but UTF-8 here.
    unsafe { std::str::from_utf8_unchecked(self.0.bytes()) }
  }
}

impl Drop for Text {
  fn drop(&mut self) {
    // SAFETY: it is given back once.
    unsafe { qjs::JS_FreeCString(self.raw, self.start) }
  }
}

/// As the units of UTF-16 that a script counts.
pub(crate) struct Units {
  raw: *mut qjs::JSContext,
  start: *const u16,
  length: usize,
}

impl Units {
  pub fn of(value: Ref<'_, '_>) -> Result<Self> {
    let raw = value.engine().raw();
    let mut length = 0;
    // SAFETY: a live value of this context.
    let start = unsafe { qjs::JS_ToCStringLenUTF16(raw, &raw mut length, value.raw()) };
    if start.is_null() {
      return Err(Error::Exception);
    }
    Ok(Self {
      raw,
      start,
      length: length as usize,
    })
  }

  pub fn all(&self) -> &[u16] {
    // SAFETY: that many units, until they are given back.
    unsafe { std::slice::from_raw_parts(self.start, self.length) }
  }
}

impl Drop for Units {
  fn drop(&mut self) {
    // SAFETY: it is given back once.
    unsafe { qjs::JS_FreeCStringUTF16(self.raw, self.start) }
  }
}
