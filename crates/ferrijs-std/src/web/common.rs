//! Layouts of objects that a realm posts, or is posted, again and again.
//!
//! Most messages are small and of a few kinds. To tell of the names of each every time
//! takes longer than its values do, and the engine makes a layout anew that no object has
//! any more. So a realm holds on to each such layout. The names go with a number that is
//! the same in the whole process, by which the other side finds what it has kept.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use rquickjs::{Ctx, JsLifetime, Value};

use crate::utils::inside::Inside;
use crate::utils::layout::Layout;
use crate::utils::raw::{Id, Ref};

/// The most that are kept, each way.
const MOST: usize = 32;
/// The most names of one.
const NAMES: usize = 24;
/// How many layouts are remembered to have been there once.
const ONCE: usize = 16;

/// One that is posted.
struct Posted {
  layout: usize,
  known: Known,
  /// Keeps the layout what it is: the engine changes none that is held twice.
  _held: Layout,
}

#[derive(Clone)]
pub(super) struct Known {
  pub number: u32,
  /// The names, as they are written.
  pub names: Rc<[u8]>,
}

/// One that came: its names, which it keeps in use, and an object for them at once.
#[derive(Clone)]
pub(super) struct Laid {
  pub ids: Rc<[Id]>,
  pub layout: Rc<Layout>,
}

#[derive(Default)]
pub(super) struct Common {
  posted: RefCell<Vec<Posted>>,
  once: RefCell<([usize; ONCE], usize)>,
  come: RefCell<Vec<(u32, Laid)>>,
}

// SAFETY: it has layouts, which are of the engine and have no lifetime of a context's.
#[allow(unsafe_code)]
unsafe impl JsLifetime<'_> for Common {
  type Changed<'to> = Common;
}

static NEXT: AtomicU32 = AtomicU32::new(1);

fn with(ctx: &Ctx<'_>, act: impl FnOnce(&Common)) {
  if ctx.userdata::<Common>().is_none() {
    crate::utils::userdata::keep(ctx, Common::default());
  }
  if let Some(common) = ctx.userdata::<Common>() {
    act(&common);
  }
}

/// What is kept of a layout that is posted.
pub(super) fn posted(ctx: &Ctx<'_>, layout: usize) -> Option<Known> {
  let common = ctx.userdata::<Common>()?;
  let posted = common.posted.borrow();
  let found = posted.iter().find(|posted| posted.layout == layout)?;
  Some(found.known.clone())
}

/// An object was posted whose layout is not kept, with its keys written as `names`. It is
/// kept from the second time on.
pub(super) fn learn(ctx: &Ctx<'_>, object: Ref<'_, '_>, inside: Inside, names: &[u8]) {
  // SAFETY: a live object of this realm, of which `inside` was just read.
  #[allow(unsafe_code)]
  let count = unsafe { inside.slots() }.len();
  if count == 0 || count > NAMES {
    return;
  }
  with(ctx, |common| {
    let (seen, next) = &mut *common.once.borrow_mut();
    let layout = inside.layout();
    if !seen.contains(&layout) {
      seen[*next % ONCE] = layout;
      *next += 1;
      return;
    }
    let mut posted = common.posted.borrow_mut();
    // SAFETY: as above. What a realm keeps goes before it does.
    #[allow(unsafe_code)]
    if posted.len() < MOST
      && let Some(held) = unsafe { inside.hold(object.engine()) }
    {
      posted.push(Posted {
        layout,
        known: Known {
          number: NEXT.fetch_add(1, Ordering::Relaxed),
          names: names.into(),
        },
        _held: held,
      });
    }
  });
}

/// A layout that came before, by its number.
pub(super) fn come(ctx: &Ctx<'_>, number: u32) -> Option<Laid> {
  let common = ctx.userdata::<Common>()?;
  let come = common.come.borrow();
  come.iter().find(|come| come.0 == number).map(|come| come.1.clone())
}

/// Keep one that came, for the next time.
pub(super) fn keep(ctx: &Ctx<'_>, number: u32, laid: &Laid) {
  with(ctx, |common| {
    let mut come = common.come.borrow_mut();
    if come.len() < MOST {
      come.push((number, laid.clone()));
    }
  });
}

/// Something for `objects` of [`super::wire::read`] where nothing is met twice.
pub(super) fn nothing<'js>(ctx: &Ctx<'js>) -> Value<'js> {
  Value::new_undefined(ctx.clone())
}
