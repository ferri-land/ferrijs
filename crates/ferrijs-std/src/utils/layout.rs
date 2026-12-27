//! Layouts of plain objects: their names, made once and given to each object whole.

#![allow(unsafe_code)]

use rquickjs::qjs;

/// What objects with the same names in the same order have in common.
pub struct Layout {
  runtime: *mut qjs::JSRuntime,
  raw: *mut qjs::JSLayout,
  count: usize,
}

impl Drop for Layout {
  fn drop(&mut self) {
    // SAFETY: the reference that this was made with.
    unsafe { qjs::JS_FreeLayout(self.runtime, self.raw) }
  }
}

impl Layout {
  /// The layout of an object with these members, put in this order. `None` where a name is
  /// there twice or the engine has no room, of which nothing is left pending.
  ///
  /// # Safety
  ///
  /// `ctx` is live, held by this thread and outlives the answer, and the names are live
  /// ones of it.
  #[must_use]
  pub unsafe fn new(ctx: *mut qjs::JSContext, names: &[qjs::JSAtom]) -> Option<Self> {
    let count = i32::try_from(names.len()).ok()?;
    let raw = unsafe { qjs::JS_NewLayout(ctx, count, names.as_ptr()) };
    if raw.is_null() {
      unsafe { qjs::JS_FreeValue(ctx, qjs::JS_GetException(ctx)) };
      return None;
    }
    Some(Self {
      runtime: unsafe { qjs::JS_GetRuntime(ctx) },
      raw,
      count: names.len(),
    })
  }

  /// Hold the layout that a live object has. `None` where it is that object's alone.
  ///
  /// # Safety
  ///
  /// `ctx` as for [`Self::new`], and `raw` is the layout of a live object of it.
  pub(crate) unsafe fn hold(ctx: *mut qjs::JSContext, raw: *mut qjs::JSLayout, count: usize) -> Option<Self> {
    let raw = unsafe { qjs::JS_DupLayout(raw) };
    (!raw.is_null()).then(|| Self {
      runtime: unsafe { qjs::JS_GetRuntime(ctx) },
      raw,
      count,
    })
  }

  #[must_use]
  pub const fn len(&self) -> usize {
    self.count
  }

  #[must_use]
  pub const fn is_empty(&self) -> bool {
    self.count == 0
  }

  /// An object with these values, which are the engine's from here on. It may be an
  /// exception.
  ///
  /// # Safety
  ///
  /// `ctx` as for [`Self::new`]. Each value is a reference that nobody else gives back.
  #[inline]
  #[must_use]
  pub unsafe fn object(&self, ctx: *mut qjs::JSContext, values: &[qjs::JSValue]) -> qjs::JSValue {
    assert!(values.len() == self.count, "a value for each name");
    unsafe { qjs::JS_NewObjectOfLayout(ctx, self.raw, values.as_ptr()) }
  }
}
