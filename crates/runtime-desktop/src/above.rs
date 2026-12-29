use std::{
   collections::HashSet,
   ffi::c_void,
   panic::catch_unwind,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_sigs::locate::{
   body_layout::BodyLayout,
   own_drawing::OwnDrawing,
};

use crate::{
   accessories,
   arrange,
   gpui::{
      self,
      ClosureTable,
      RawElement,
      RcInner,
   },
   located,
};

type ChildNodeFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type EmptyFn = unsafe extern "C" fn() -> *mut c_void;
type DrawnFn = unsafe extern "C" fn(
   *mut u8,
   *const u8,
   usize,
   *mut RcInner,
   *const ClosureTable,
   *mut c_void,
) -> *mut u8;

const NAME: &[u8] = b"velacord-above";
const DEEPEST: usize = 6;
const MOST_LEFT_OUT: usize = 512;

struct Parts {
   child_node: ChildNodeFn,
   empty:      EmptyFn,
   drawn:      DrawnFn,
   own:        OwnDrawing,
   body:       BodyLayout,
}

static PARTS: OnceLock<Parts> = OnceLock::new();
static LEFT_OUT: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Mutex::default);
static LINES: ClosureTable = ClosureTable::for_u64(lines as *const c_void);

pub fn install(ix: &located::LazyMap<'_>) {
   match locate(ix) {
      Ok(parts) => {
         log::info!("above: lines can go above a message {:x?}", parts.own);
         let _ = PARTS.set(parts);
      },
      Err(err) => log::warn!("above: {err}, these lines go below the message"),
   }
}

fn locate(ix: &located::LazyMap<'_>) -> Result<Parts, String> {
   let fill = located::POST_FILL.get(ix)?;
   let child_node = located::HEADER.get(ix)?.add_child;
   unsafe {
      Ok(Parts {
         child_node: std::mem::transmute::<usize, ChildNodeFn>(child_node),
         empty:      std::mem::transmute::<usize, EmptyFn>(fill.empty),
         drawn:      std::mem::transmute::<usize, DrawnFn>(fill.drawn),
         own:        located::OWN_DRAWING.get(ix)?,
         body:       located::BODY_LAYOUT.get(ix)?,
      })
   }
}

pub fn ready() -> bool {
   PARTS.get().is_some()
}

pub fn placed(message: u64) -> bool {
   ready()
      && !LEFT_OUT
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .contains(&message)
}

pub unsafe fn put(body: *mut c_void, message: u64) -> *mut c_void {
   let Some(parts) = PARTS.get() else {
      return body;
   };
   let grown = unsafe { before_text(parts, body, message) };
   let mut left_out = LEFT_OUT.lock().unwrap_or_else(PoisonError::into_inner);
   if grown.is_some() {
      left_out.remove(&message);
   } else {
      if left_out.len() >= MOST_LEFT_OUT {
         left_out.clear();
      }
      left_out.insert(message);
   }
   grown.unwrap_or(body)
}

unsafe fn before_text(parts: &Parts, body: *mut c_void, message: u64) -> Option<*mut c_void> {
   unsafe {
      if !arrange::is_only_owner(body.cast()) {
         return None;
      }
      let to = text_at(&leaves(parts, body.cast()), parts.own.kind)?;
      let drawing = gpui::host_alloc(parts.own.size, align_of::<u64>())?;
      let capture = gpui::alloc_rc_u64(message)?;
      let grown = (parts.child_node)(body, (parts.empty)());
      let Some((start, count)) =
         arrange::slots(grown.cast(), &parts.body).filter(|&(_, count)| count > to)
      else {
         return Some(grown);
      };
      let last = count - 1;
      let slot = start.add(last * arrange::CHILD);
      let held = slot.add(size_of::<u64>()).cast::<*mut c_void>();
      (parts.drawn)(
         drawing,
         NAME.as_ptr(),
         NAME.len(),
         capture,
         &raw const LINES,
         held.read(),
      );
      slot.cast::<u32>().write(parts.own.kind);
      held.write(drawing.cast());
      arrange::bring_forward(grown.cast(), &parts.body, to, last);
      Some(grown)
   }
}

fn text_at(leaves: &[Option<u32>], drawing: u32) -> Option<usize> {
   leaves
      .iter()
      .position(|leaf| leaf.is_some_and(|kind| kind != drawing))
      .or_else(|| leaves.iter().position(|leaf| *leaf == Some(drawing)))
}

unsafe fn leaves(parts: &Parts, body: *mut u8) -> Vec<Option<u32>> {
   let Some((start, count)) = (unsafe { arrange::slots(body, &parts.body) }) else {
      return Vec::new();
   };
   (0..count)
      .map(|at| unsafe { leaf(parts, start.add(at * arrange::CHILD)) })
      .collect()
}

unsafe fn leaf(parts: &Parts, mut slot: *mut u8) -> Option<u32> {
   for _ in 0..DEEPEST {
      let kind = unsafe { slot.cast::<u32>().read() };
      if kind != arrange::ELEMENT {
         return Some(kind);
      }
      let node = unsafe { slot.add(size_of::<u64>()).cast::<*mut u8>().read() };
      if node.is_null() || unsafe { arrange::floats(node, &parts.body) } {
         return None;
      }
      let (start, count) = unsafe { arrange::slots(node, &parts.body) }?;
      if count != 1 {
         return None;
      }
      slot = start;
   }
   None
}

unsafe extern "C" fn lines(
   out: *mut RawElement,
   message: *const u64,
   _window: usize,
   app: *mut c_void,
) -> *mut RawElement {
   let message = unsafe { message.read() };
   let shown = catch_unwind(|| {
      gpui::with_app(app, || {
         gpui::lines_any(&accessories::lines_above(message), message)
      })
   })
   .ok()
   .flatten()
   .or_else(|| gpui::raw_div().and_then(gpui::div_any));
   if let Some(shown) = shown {
      unsafe { out.write(shown) };
   }
   out
}

#[cfg(test)]
mod tests {
   use super::*;

   const DRAWING: u32 = 10;
   const TEXT: u32 = 8;

   #[test]
   fn the_lines_go_right_before_the_text() {
      assert_eq!(
         text_at(&[None, None, Some(TEXT), Some(DRAWING)], DRAWING),
         Some(2)
      );
      assert_eq!(
         text_at(&[None, Some(TEXT), Some(DRAWING)], DRAWING),
         Some(1)
      );
   }

   #[test]
   fn a_message_without_text_has_them_before_its_attachments() {
      assert_eq!(text_at(&[None, None, Some(DRAWING)], DRAWING), Some(2));
   }

   #[test]
   fn nothing_is_placed_in_an_unknown_message() {
      assert_eq!(text_at(&[None, None], DRAWING), None);
      assert_eq!(text_at(&[], DRAWING), None);
   }
}
