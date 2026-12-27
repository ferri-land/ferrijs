use alloc::string::String;

use rquickjs::{String as JSString, Value};

use crate::err::{Error, Result};

pub fn as_key(v: &Value<'_>) -> Result<String> {
  match v.as_string() {
    Some(string) => string_lossy(string),
    None => Err(Error::new("map keys must be a string")),
  }
}

/// The text of `string`, with U+FFFD for each lone surrogate: a JS string may hold one, and
/// a Rust string may not.
pub fn string_lossy(string: &JSString<'_>) -> Result<String> {
  string.to_string().map_err(Error::new)
}
