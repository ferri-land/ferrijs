//! An object as the engine has it, looked at without asking for each of its values.

#![allow(unsafe_code)]

use std::mem::MaybeUninit;

use rquickjs::qjs;

use super::layout::Layout;
use super::raw::{Engine, Keys, Ref};

/// Good for as long as nothing happens that may change the object.
#[derive(Clone, Copy)]
pub(crate) struct Inside(qjs::JSObjectView);

impl Inside {
  #[inline]
  pub fn of(engine: Engine<'_>, object: Ref<'_, '_>) -> Option<Self> {
    let mut view = MaybeUninit::uninit();
    // SAFETY: a live context and value. The view is written where the answer is yes.
    unsafe { qjs::JS_ViewObject(engine.raw(), object.raw(), view.as_mut_ptr()).then(|| Self(view.assume_init())) }
  }

  /// What tells the layout of an object from all others, for as long as it has it.
  #[inline]
  pub fn layout(&self) -> usize {
    self.0.layout as usize
  }

  /// How many references there are to the object.
  #[inline]
  pub const fn holders(&self) -> i32 {
    self.0.ref_count
  }

  /// Whether it is an object of no class, and no proxy either.
  #[inline]
  pub const fn is_ordinary(&self) -> bool {
    self.0.class_id == qjs::JSBuiltinClassID_JS_CLASS_OBJECT as qjs::JSClassID
  }

  /// Whether it is an array that has its items in a row and nothing besides: every one is
  /// a value and not a getter.
  #[inline]
  pub const fn is_row(&self) -> bool {
    self.0.is_row
  }

  /// The items of a row. Its length may be past them.
  ///
  /// # Safety
  ///
  /// Nothing that may change the array happens while they are looked at.
  #[inline]
  pub unsafe fn items<'a>(&self) -> &'a [qjs::JSValue] {
    if self.0.item_count == 0 {
      return &[];
    }
    unsafe { std::slice::from_raw_parts(self.0.items, self.0.item_count as usize) }
  }

  /// The values of an object that [`Self::is_plain`], in the order of its names, or the
  /// length of a row.
  ///
  /// # Safety
  ///
  /// As for [`Self::items`].
  #[inline]
  pub unsafe fn slots<'a>(&self) -> &'a [qjs::JSValue] {
    if self.0.slot_count == 0 {
      return &[];
    }
    unsafe { std::slice::from_raw_parts(self.0.slots, self.0.slot_count as usize) }
  }

  /// Whether `keys`, of which none is an index, are all that the object has, each an
  /// ordinary value. They are in the order that its values are in then.
  pub fn is_plain(&self, keys: &Keys<'_>) -> bool {
    // SAFETY: the layout of a live object.
    self.0.slot_count as usize == keys.len() && unsafe { qjs::JS_IsPlainLayout(self.0.layout) }
  }

  /// Keep its layout what it is, whatever becomes of the object.
  ///
  /// # Safety
  ///
  /// The object is alive, and the context outlives the answer.
  pub unsafe fn hold(&self, engine: Engine<'_>) -> Option<Layout> {
    unsafe { Layout::hold(engine.raw(), self.0.layout, self.0.slot_count as usize) }
  }
}
