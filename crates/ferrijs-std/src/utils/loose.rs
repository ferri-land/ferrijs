//! The memory of an `ArrayBuffer`, moved from one realm to another where it is.

#![allow(unsafe_code)]

use std::any::Any;
use std::ffi::c_void;
use std::mem::MaybeUninit;

use rquickjs::{Ctx, Error, JsLifetime, Object, Result, qjs};

use super::weight;

/// From how many bytes on it pays to move a buffer.
pub(crate) const LARGE: usize = 16 * 1024;

/// How a block of the realm's allocator is freed, on any thread, whether or not the realm
/// is still there.
#[derive(Clone, Copy)]
pub struct Blocks(pub unsafe fn(*mut u8));

// SAFETY: holds no value of a script's.
unsafe impl JsLifetime<'_> for Blocks {
  type Changed<'to> = Blocks;
}

/// Bytes that belong to no realm.
pub(crate) enum Loose {
  Copied(Vec<u8>),
  /// What Rust had given to the engine.
  Given(Box<dyn AsMut<[u8]> + Send>),
  Engine(Block),
}

pub(crate) struct Block {
  start: *mut u8,
  length: usize,
  /// What was allocated, which starts before the bytes.
  whole: *mut c_void,
  free: Blocks,
}

// SAFETY: nobody else has the block, and any thread may free it.
unsafe impl Send for Block {}

impl Drop for Block {
  fn drop(&mut self) {
    // SAFETY: a block of that allocator, freed once.
    unsafe { (self.free.0)(self.whole.cast()) }
  }
}

impl Default for Loose {
  fn default() -> Self {
    Self::Copied(Vec::new())
  }
}

impl AsMut<[u8]> for Loose {
  fn as_mut(&mut self) -> &mut [u8] {
    match self {
      Self::Copied(bytes) => bytes,
      Self::Given(bytes) => (**bytes).as_mut(),
      // SAFETY: the memory of what was a buffer of that length.
      Self::Engine(block) => unsafe { std::slice::from_raw_parts_mut(block.start, block.length) },
    }
  }
}

impl Loose {
  pub fn of<T: AsMut<[u8]> + Send + 'static>(bytes: T) -> Self {
    let mut bytes = Some(bytes);
    if let Some(known) = (&mut bytes as &mut dyn Any).downcast_mut::<Option<Self>>() {
      return known.take().unwrap_or_default();
    }
    bytes.map_or_else(Self::default, |bytes| Self::Given(Box::new(bytes)))
  }
}

/// Whose the memory of a buffer is.
enum Whose {
  /// Rust's, with what it is freed with.
  Ours(*mut c_void),
  Engine(Blocks),
}

type Ask = unsafe extern "C" fn(*mut qjs::JSRuntime, qjs::JSValue, *mut qjs::JSArrayBufferMemory) -> bool;

/// What `ask` says of the memory of `buffer`.
fn memory(ctx: &Ctx<'_>, buffer: &Object<'_>, ask: Ask) -> Option<qjs::JSArrayBufferMemory> {
  let mut memory = MaybeUninit::uninit();
  // SAFETY: a live runtime and value. The memory is written where the answer is yes.
  unsafe {
    let runtime = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
    ask(runtime, buffer.as_value().as_raw(), memory.as_mut_ptr()).then(|| memory.assume_init())
  }
}

/// Whose the memory of `buffer` is, if it can be moved.
fn whose(ctx: &Ctx<'_>, buffer: &Object<'_>) -> Option<Whose> {
  let memory = memory(ctx, buffer, qjs::JS_GetArrayBufferMemory)?;
  if memory.byte_length < LARGE as qjs::size_t || memory.max_byte_length >= 0 {
    return None;
  }
  if !memory.block.is_null() {
    return ctx.userdata::<Blocks>().map(|free| Whose::Engine(*free));
  }
  let is_ours = memory
    .realloc_func
    .is_some_and(|free| std::ptr::fn_addr_eq(free, weight::free as weight::Free));
  is_ours.then_some(Whose::Ours(memory.opaque))
}

/// Whether [`take`] has an answer for `buffer`.
pub(crate) fn can_move(ctx: &Ctx<'_>, buffer: &Object<'_>) -> bool {
  whose(ctx, buffer).is_some()
}

/// Take the memory of `buffer`, which is left detached. `None` where it cannot be moved,
/// and then nothing has changed.
pub(crate) fn take(ctx: &Ctx<'_>, buffer: &Object<'_>) -> Result<Option<Loose>> {
  let Some(whose) = whose(ctx, buffer) else {
    return Ok(None);
  };
  let memory = memory(ctx, buffer, qjs::JS_ReleaseArrayBuffer).ok_or(Error::Unknown)?;
  Ok(Some(match whose {
    // SAFETY: what the buffer would have been freed with, which the engine has let go of.
    Whose::Ours(owner) => unsafe { weight::part(owner) },
    Whose::Engine(free) => Loose::Engine(Block {
      start: memory.data,
      #[allow(clippy::cast_possible_truncation)] // It is in memory.
      length: memory.byte_length as usize,
      whole: memory.block,
      free,
    }),
  }))
}
