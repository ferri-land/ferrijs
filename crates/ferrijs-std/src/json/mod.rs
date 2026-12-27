//! `JSON.parse`, in place of the engine's.
//!
//! The engine makes each object through its general way to define a property, which looks
//! a name up anew each time it is read. This does the common cases itself and hands the
//! rest to the engine: a reviver, and text that is no JSON. So an error is always the
//! engine's own.

mod read;

use rquickjs::object::Property;
use rquickjs::{Ctx, Function, Object, Result, Value, qjs};

use self::read::Reader;
use crate::utils::chars::Text;
use crate::utils::native::{Call, native};
use crate::utils::raw::Ref;

/// `JSON.parse(text)`
///
/// # Errors
///
/// The engine's `SyntaxError` for what is no JSON.
pub fn parse<'js>(ctx: &Ctx<'js>, text: &[u8]) -> Result<Value<'js>> {
  if let Ok(text) = std::str::from_utf8(text)
    && let Ok(value) = Reader::new(ctx, text).read()
  {
    return Ok(value.into_value(ctx));
  }
  ctx.json_parse(text)
}

/// `JSON.stringify(value)`, as UTF-8 and `None` for what has no text.
///
/// # Errors
///
/// What a getter or a `toJSON` throws, and for an object within itself.
pub fn stringify<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<Option<Vec<u8>>> {
  // SAFETY: a live context and a value of it. The engine answers with a reference of its own.
  #[allow(unsafe_code)]
  let text = unsafe {
    let raw = ctx.as_raw().as_ptr();
    let text = qjs::JS_JSONStringify(raw, value.as_raw(), qjs::JS_UNDEFINED, qjs::JS_UNDEFINED);
    Value::from_raw(ctx.clone(), text)
  };
  if text.type_of() == rquickjs::Type::Exception {
    return Err(rquickjs::Error::Exception);
  }
  if text.is_undefined() {
    return Ok(None);
  }
  Ok(Some(Text::of(Ref::of(&text))?.bytes().to_vec()))
}

/// It holds the engine's own.
fn parse_text<'js>(call: Call<'_, 'js>) -> Result<Value<'js>> {
  let (ctx, text) = (call.ctx(), call.arg_ref(0));
  if text.is_string() && !call.arg_ref(1).is_function() {
    let text = Text::of(text)?;
    if let Ok(text) = std::str::from_utf8(text.bytes())
      && let Ok(value) = Reader::new(ctx, text).read()
    {
      return Ok(value.into_value(ctx));
    }
  }
  Ok(call.give(call.pass_on(call.held_ref(0), call.this_ref(), 0)?))
}

/// Put it on `JSON`.
///
/// # Errors
///
/// When the engine is out of memory.
pub fn init(ctx: &Ctx<'_>) -> Result<()> {
  let json: Object<'_> = crate::utils::primordials::original(ctx, "JSON")?;
  let parse: Function<'_> = json.get("parse")?;
  let parse = native(ctx, "parse", 2, &[parse.into_value()], parse_text)?;
  json.prop("parse", Property::from(parse).writable().configurable())
}
