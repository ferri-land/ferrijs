//! `Intl.ListFormat`.

use icu::list::options::{ListFormatterOptions, ListLength};
use icu::list::{ListFormatter, ListFormatterPreferences};
use icu::locale::Locale;
use rquickjs::atom::PredefinedAtom;
use rquickjs::class::Trace;
use rquickjs::convert::Coerced;
use rquickjs::function::{Opt, This};
use rquickjs::{Array, Ctx, Exception, Function, JsLifetime, Object, Result, Value};

use crate::locale;
use crate::options;
use crate::parts::{self, JsPart, Recorder};

#[derive(Trace)]
#[rquickjs::class(rename = "ListFormat")]
pub struct ListFormat {
  #[qjs(skip_trace)]
  locale: String,
  #[qjs(skip_trace)]
  kind: &'static str,
  #[qjs(skip_trace)]
  style: &'static str,
  #[qjs(skip_trace)]
  formatter: ListFormatter,
}

// SAFETY: holds no JS value.
#[allow(unsafe_code)]
unsafe impl JsLifetime<'_> for ListFormat {
  type Changed<'to> = ListFormat;
}

/// `StringListFromIterable(iterable)`: every element must be a string.
fn strings<'js>(ctx: &Ctx<'js>, list: Option<Value<'js>>) -> Result<Vec<rquickjs::String<'js>>> {
  let Some(list) = list.filter(|value| !value.is_undefined()) else {
    return Ok(Vec::new());
  };
  if let Some(text) = list.as_string() {
    // By characters, as its own iterator goes.
    let mut out = Vec::new();
    let mut unit = [0; 2];
    for next in char::decode_utf16(text.to_utf16()?) {
      let units = match next {
        Ok(char) => &*char.encode_utf16(&mut unit),
        Err(half) => &[half.unpaired_surrogate()],
      };
      out.push(rquickjs::String::from_utf16(ctx.clone(), units)?);
    }
    return Ok(out);
  }
  let begin = match list.as_object() {
    Some(object) => object.get::<_, Value<'js>>(PredefinedAtom::SymbolIterator)?,
    None => Value::new_undefined(ctx.clone()),
  };
  let Some(begin) = begin.as_function() else {
    let kind = if list.is_null() { "object" } else { list.type_name() };
    let kind = match kind {
      "bool" => "boolean",
      "int" | "float" => "number",
      "array" => "object",
      "constructor" => "function",
      kind => kind,
    };
    let shown = if list.is_object() || list.is_symbol() {
      String::new()
    } else {
      format!(" {}", crate::prototypes::receiver(&list))
    };
    return Err(Exception::throw_type(
      ctx,
      &format!("{kind}{shown} is not iterable (cannot read property Symbol(Symbol.iterator))"),
    ));
  };
  let iterator: Value<'js> = begin.call((This(list),))?;
  let Some(iterator) = iterator.into_object() else {
    return Err(Exception::throw_type(
      ctx,
      "Result of the Symbol.iterator method is not an object",
    ));
  };
  let next: Value<'js> = iterator.get(PredefinedAtom::Next)?;
  let Some(next) = next.as_function() else {
    let shown = crate::prototypes::receiver(&next);
    return Err(Exception::throw_type(ctx, &format!("{shown} is not a function")));
  };
  let mut out = Vec::new();
  loop {
    let step: Value<'js> = next.call((This(iterator.clone()),))?;
    let Some(step) = step.as_object() else {
      let shown = crate::prototypes::receiver(&step);
      return Err(Exception::throw_type(
        ctx,
        &format!("Iterator result {shown} is not an object"),
      ));
    };
    if step.get::<_, Coerced<bool>>(PredefinedAtom::Done)?.0 {
      return Ok(out);
    }
    let element: Value<'js> = step.get(PredefinedAtom::Value)?;
    if let Some(text) = element.as_string() {
      out.push(text.clone());
      continue;
    }
    // What closing throws gives way to the error that it is closed for.
    if let Ok(Some(close)) = iterator.get::<_, Option<Function<'js>>>(PredefinedAtom::Return)
      && close.call::<_, Value<'js>>((This(iterator),)).is_err()
    {
      ctx.catch();
    }
    let shown = crate::prototypes::receiver(&element);
    return Err(Exception::throw_type(
      ctx,
      &format!("Iterable yielded {shown} which is not a string"),
    ));
  }
}

fn texts(items: &[rquickjs::String<'_>]) -> Result<Vec<String>> {
  items.iter().map(rquickjs::String::to_string).collect()
}

impl ListFormat {
  /// As a script's text, in which half a character of an element's is what it was.
  fn text<'js>(&self, ctx: &Ctx<'js>, items: &[rquickjs::String<'js>]) -> Result<rquickjs::String<'js>> {
    let texts = texts(items)?;
    let whole = writeable::Writeable::write_to_string(&self.formatter.format(texts.iter())).into_owned();
    if !whole.contains(char::REPLACEMENT_CHARACTER) {
      return rquickjs::String::from_str(ctx.clone(), &whole);
    }
    let mut units = Vec::with_capacity(whole.len());
    // One that is empty has no part.
    let mut given = items.iter().zip(&texts).filter(|(_, text)| !text.is_empty());
    for part in self.parts(&texts) {
      match (part.kind == "element").then(|| given.next()).flatten() {
        Some((item, _)) => units.extend(item.to_utf16()?),
        None => units.extend(part.value.encode_utf16()),
      }
    }
    rquickjs::String::from_utf16(ctx.clone(), &units)
  }

  fn parts(&self, items: &[String]) -> Vec<JsPart> {
    let mut out = Vec::new();
    for (part, text) in Recorder::record_each(&self.formatter.format(items.iter())) {
      let kind = if part == Some(icu::list::parts::ELEMENT) {
        "element"
      } else {
        "literal"
      };
      out.push(JsPart::new(kind, text));
    }
    out
  }
}

#[rquickjs::methods(rename_all = "camelCase")]
impl<'js> ListFormat {
  pub fn format(&self, ctx: Ctx<'js>, list: Opt<Value<'js>>) -> Result<rquickjs::String<'js>> {
    self.text(&ctx, &strings(&ctx, list.0)?)
  }

  pub fn format_to_parts(&self, ctx: Ctx<'js>, list: Opt<Value<'js>>) -> Result<Array<'js>> {
    let parts = self.parts(&texts(&strings(&ctx, list.0)?)?);
    parts::to_array(&ctx, &parts)
  }

  pub fn resolved_options(&self, ctx: Ctx<'js>) -> Result<Object<'js>> {
    let object = Object::new(ctx)?;
    object.set("locale", self.locale.as_str())?;
    object.set("type", self.kind)?;
    object.set("style", self.style)?;
    Ok(object)
  }

  #[qjs(prop, rename = PredefinedAtom::SymbolToStringTag, configurable)]
  pub fn to_string_tag() -> &'static str {
    "Intl.ListFormat"
  }
}

pub(crate) fn define<'js>(ctx: &Ctx<'js>, intl: &Object<'js>) -> Result<()> {
  let constructor = rquickjs::Constructor::new_class::<ListFormat, _, _>(
    ctx.clone(),
    |ctx: Ctx<'js>,
     new_target: This<Value<'js>>,
     locales: Opt<Value<'js>>,
     options: Opt<Value<'js>>|
     -> Result<ListFormat> {
      crate::intl::require_new(&ctx, &new_target.0, "ListFormat")?;
      let requested = locale::canonicalize_list(&ctx, locales.0.as_ref())?;
      let options = options::options_object(&ctx, options.0)?;
      let options = options.as_ref();
      options::locale_matcher(&ctx, options)?;
      let kind =
        options::string(&ctx, options, "type", &["conjunction", "disjunction", "unit"])?.unwrap_or("conjunction");
      let style = options::string(&ctx, options, "style", &["long", "short", "narrow"])?.unwrap_or("long");
      let found = locale::negotiate(&requested, &crate::state::state(&ctx)?.default_locale);
      let data_locale = Locale::from(found.id.clone());
      let prefs = ListFormatterPreferences::from(&data_locale);
      let length = match style {
        "short" => ListLength::Short,
        "narrow" => ListLength::Narrow,
        _ => ListLength::Wide,
      };
      let list_options = ListFormatterOptions::default().with_length(length);
      let formatter = match kind {
        "disjunction" => ListFormatter::try_new_or(prefs, list_options),
        "unit" => ListFormatter::try_new_unit(prefs, list_options),
        _ => ListFormatter::try_new_and(prefs, list_options),
      }
      .map_err(|error| Exception::throw_range(&ctx, &format!("Intl.ListFormat: {error}")))?;
      Ok(ListFormat {
        locale: data_locale.to_string(),
        kind,
        style,
        formatter,
      })
    },
  )?;
  crate::intl::finish_constructor(ctx, intl, &constructor, "ListFormat", 0)
}
