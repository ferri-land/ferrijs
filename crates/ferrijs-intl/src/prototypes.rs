//! The locale-sensitive methods of the language's own prototypes, which
//! ECMA-402 redefines over `Intl`.

use rquickjs::convert::Coerced;
use rquickjs::object::Property;
use rquickjs::{Ctx, Exception, Function, Object, Result, Value};

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
  let string: Object<'_> = prototype(ctx, "String")?;
  method(ctx, &string, "localeCompare", 1, crate::collator::locale_compare)?;
  method(ctx, &string, "toLocaleUpperCase", 0, to_locale_upper_case)?;
  method(ctx, &string, "toLocaleLowerCase", 0, to_locale_lower_case)?;
  let number = prototype(ctx, "Number")?;
  method(
    ctx,
    &number,
    "toLocaleString",
    0,
    crate::number_format::number_to_locale_string,
  )?;
  let bigint = prototype(ctx, "BigInt")?;
  method(
    ctx,
    &bigint,
    "toLocaleString",
    0,
    crate::number_format::bigint_to_locale_string,
  )?;
  let date = prototype(ctx, "Date")?;
  method(
    ctx,
    &date,
    "toLocaleString",
    0,
    crate::date_time_format::to_locale_string,
  )?;
  method(
    ctx,
    &date,
    "toLocaleDateString",
    0,
    crate::date_time_format::to_locale_date_string,
  )?;
  method(
    ctx,
    &date,
    "toLocaleTimeString",
    0,
    crate::date_time_format::to_locale_time_string,
  )?;
  Ok(())
}

fn prototype<'js>(ctx: &Ctx<'js>, name: &str) -> Result<Object<'js>> {
  let constructor: Object<'js> = ctx.globals().get(name)?;
  constructor.get("prototype")
}

fn method<'js, P, F>(ctx: &Ctx<'js>, target: &Object<'js>, name: &str, length: u32, f: F) -> Result<()>
where
  F: rquickjs::function::IntoJsFunc<'js, P> + 'js,
{
  let function = Function::new(ctx.clone(), f)?
    .with_name(name)?
    .with_length(length as usize)?;
  target.prop(name, Property::from(function).writable().configurable())
}

/// `RequireObjectCoercible(this)` then `ToString(this)`.
pub(crate) fn this_string<'js>(ctx: &Ctx<'js>, this: &Value<'js>, method: &str) -> Result<rquickjs::String<'js>> {
  if this.is_undefined() || this.is_null() {
    return Err(Exception::throw_type(
      ctx,
      &format!("String.prototype.{method} called on null or undefined"),
    ));
  }
  Ok(this.get::<Coerced<rquickjs::String<'js>>>()?.0)
}

/// `thisNumberValue` / `thisBigIntValue`: the primitive, unwrapped from
/// its wrapper object.
pub(crate) fn this_primitive<'js>(ctx: &Ctx<'js>, this: &Value<'js>, kind: &str) -> Result<Value<'js>> {
  let value = if this.is_object() {
    this.primitive()
  } else {
    this.clone()
  };
  let is_one = if kind == "BigInt" {
    value.is_big_int()
  } else {
    value.is_number() && !this.is_date()
  };
  if is_one {
    return Ok(value);
  }
  Err(Exception::throw_type(
    ctx,
    &format!("{kind}.prototype.toLocaleString requires that 'this' be a {kind}"),
  ))
}

/// What an error calls a value that a method is not for.
pub(crate) fn receiver(value: &Value<'_>) -> String {
  if value.is_array() {
    return "[object Array]".to_owned();
  }
  if value.is_object() && !value.is_function() {
    let name = value.as_object().and_then(|object| {
      let constructor: Object<'_> = object.get("constructor").ok()?;
      constructor.get::<_, String>("name").ok()
    });
    if name.is_none() {
      value.ctx().catch();
    }
    return format!("#<{}>", name.as_deref().unwrap_or("Object"));
  }
  if let Some(symbol) = value.as_symbol() {
    let description = symbol.description().and_then(|text| text.get::<Option<String>>());
    return format!("Symbol({})", description.ok().flatten().unwrap_or_default());
  }
  value
    .get::<Coerced<String>>()
    .map_or_else(|_| String::new(), |text| text.0)
}

/// `TransformCase(S, locales, upper)`: the first requested locale's
/// language picks the tailoring (Turkish dotted I, Lithuanian dots,
/// Greek accents), as ECMA-402 specifies.
fn transform_case<'js>(
  ctx: &Ctx<'js>,
  this: &Value<'js>,
  locales: Option<&Value<'js>>,
  upper: bool,
  method: &str,
) -> Result<rquickjs::String<'js>> {
  let given = this_string(ctx, this, method)?;
  let requested = crate::locale::canonicalize_list(ctx, locales)?;
  let language = match requested.first() {
    Some(locale) => locale.id.clone(),
    None => crate::state::state(ctx)?.default_locale.id.clone(),
  };
  let mapper = icu::casemap::CaseMapper::new();
  let cased = |text: &str| {
    if upper {
      mapper.uppercase_to_string(text, &language).into_owned()
    } else {
      mapper.lowercase_to_string(text, &language).into_owned()
    }
  };
  let text = given.to_string()?;
  if !text.contains(char::REPLACEMENT_CHARACTER) {
    return rquickjs::String::from_str(ctx.clone(), &cased(&text));
  }
  // Half a character has no case and stays.
  let mut units = Vec::with_capacity(text.len());
  let mut whole = String::new();
  for next in char::decode_utf16(given.to_utf16()?) {
    match next {
      Ok(char) => whole.push(char),
      Err(half) => {
        units.extend(cased(&std::mem::take(&mut whole)).encode_utf16());
        units.push(half.unpaired_surrogate());
      },
    }
  }
  units.extend(cased(&whole).encode_utf16());
  rquickjs::String::from_utf16(ctx.clone(), &units)
}

fn to_locale_upper_case<'js>(
  ctx: Ctx<'js>,
  this: rquickjs::function::This<Value<'js>>,
  locales: rquickjs::function::Opt<Value<'js>>,
) -> Result<rquickjs::String<'js>> {
  transform_case(&ctx, &this.0, locales.0.as_ref(), true, "toLocaleUpperCase")
}

fn to_locale_lower_case<'js>(
  ctx: Ctx<'js>,
  this: rquickjs::function::This<Value<'js>>,
  locales: rquickjs::function::Opt<Value<'js>>,
) -> Result<rquickjs::String<'js>> {
  transform_case(&ctx, &this.0, locales.0.as_ref(), false, "toLocaleLowerCase")
}
