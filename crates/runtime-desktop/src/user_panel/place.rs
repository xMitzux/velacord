use std::{
   cell::{
      Cell,
      RefCell,
   },
   ptr,
   slice,
   sync::{
      OnceLock,
      atomic::Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::{
   apply_patches,
   user_panel::{
      UserPanel,
      panels_by_user,
   },
   voice_slot::voice_slot,
};

use super::card;
use crate::{
   account_in_front,
   composer::buttons::watches_ids,
   detour::{
      Original,
      guarded,
   },
   gpui::{
      self,
      BareBox,
      FULL_WIDTH,
      RawElement,
   },
   host::{
      WORD,
      nth_word,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   modal::BOX_NAME_CALL,
   redraw::{
      self,
      Target,
   },
   shape::{
      WIDE,
      holding,
      styled,
   },
   sidebar,
   switches::ForNow,
};

type DrawCall =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type WrapEntry = unsafe extern "C" fn(place: usize, stack: *mut BareBox, held: usize) -> usize;
#[cfg(arm64_desktop)]
type WrapFromCall =
   unsafe extern "C" fn(place: usize, stack: *mut BareBox, held: usize, back: usize) -> usize;
type SlotEntry = unsafe extern "C" fn(
   out: *mut u8,
   name: *const u8,
   name_span: usize,
   element: *mut RawElement,
   kind: u8,
) -> *mut u8;

const MOST_ARGUMENTS: usize = 8;
const NOT_SHOWN: u8 = 3;
const NOTHING: u64 = u64::MAX;

static DRAW: Original<DrawCall> = Original::new();
static WRAP: Original<WrapEntry> = Original::new();
static SLOT: Original<SlotEntry> = Original::new();
static FOUND: OnceLock<UserPanel> = OnceLock::new();

thread_local! {
   static IS_DRAWING: Cell<bool> = const { Cell::new(false) };
   static ARE_PLACED: Cell<bool> = const { Cell::new(false) };
   static WAITING: RefCell<Vec<BareBox>> = const { RefCell::new(Vec::new()) };
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if let Err(why) = try_install(image, ix) {
      log::warn!("user panel: {why}, plugins show nothing there");
   }
}

fn try_install(image: &Image<'static>, ix: &LazyMap<'_>) -> Result<(), String> {
   if !watches_ids() {
      return Err("Div::id is not hooked".to_owned());
   }
   if !gpui::can_append_any() {
      return Err("Div::child for elements was not found".to_owned());
   }
   let box_name_call = BOX_NAME_CALL.load(Ordering::Acquire);
   if box_name_call == 0 {
      return Err("Div::id was not found".to_owned());
   }
   let found = located::get("user_panel::panels_by_user", || {
      panels_by_user(ix, box_name_call)
   })?;
   if !(1..=MOST_ARGUMENTS).contains(&found.args) || found.anchor.is_empty() {
      return Err(format!(
         "the render takes {} arguments with anchor {:?}",
         found.args, found.anchor
      ));
   }
   let found = FOUND.get_or_init(|| found);
   account_in_front::install(ix, found.render, found.args);
   if !hook_wrap(image, found) {
      return Err("the call that wraps the panel is not hooked".to_owned());
   }
   if !unsafe { DRAW.at_builder(image, found.render, drawn, "user panel") } {
      return Ok(());
   }
   hook_slot(image, ix, found.render);
   log::info!(
      "user panel: hooked the render @ {:#x} ({} args, anchor {}, account buttons {})",
      found.render,
      found.args,
      found.anchor,
      if found.account_pair {
         "beside the mic"
      } else {
         "on a row of their own"
      }
   );
   Ok(())
}

#[cfg(not(arm64_desktop))]
fn hook_wrap(image: &Image<'static>, found: &UserPanel) -> bool {
   unsafe { WRAP.at_call(image, found.wrap, wrapped, "user panel: wrap call") }
}

#[cfg(arm64_desktop)]
fn hook_wrap(image: &Image<'static>, found: &UserPanel) -> bool {
   const RETURN: u32 = 3;

   let what = "user panel: wrap call";
   let detour = wrapped_from as WrapFromCall;
   unsafe { WRAP.at_builder_in(image, found.wrapper, RETURN, detour, what) }
}

fn hook_slot(image: &Image<'static>, ix: &LazyMap<'_>, render: usize) {
   let found = located::get("user_panel::voice_slot_always", || voice_slot(ix, render));
   let without = "plugin panels sit above the panel";
   let Some(found) = found.or_warn("user panel", without) else {
      return;
   };
   if !unsafe { SLOT.at_call(image, found.slot, slotted, "place in the user panel") } {
      return;
   }
   if let Some(gate) = found.gate {
      match unsafe { apply_patches(image, &[gate], true) } {
         Ok(()) => log::info!("user panel: the voice slot stays open without a call"),
         Err(err) => {
            log::warn!("user panel: {err}, plugin panels sit above the panel without a call");
         },
      }
   }
   log::info!(
      "user panel: plugin panels sit in the voice slot @ {:#x}",
      found.slot
   );
}

pub fn hooked() -> bool {
   DRAW.is_hooked()
}

pub fn inside() -> bool {
   IS_DRAWING.get()
}

pub fn marks_the_spot(id: &[u8]) -> bool {
   FOUND
      .get()
      .is_some_and(|found| found.anchor.as_bytes() == id)
}

pub fn join() {
   if !SLOT.is_hooked() {
      guarded(|| WAITING.with_borrow_mut(|waiting| waiting.extend(all_cards())));
   }
}

fn all_cards() -> Vec<BareBox> {
   let mut cards = card::cards();
   if FOUND.get().is_some_and(|found| !found.account_pair) {
      cards.extend(card::account_strip());
   }
   cards
}

unsafe extern "C" fn drawn(
   a0: usize,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> usize {
   let draw = DRAW.function();
   let arguments = [a0, a1, a2, a3, a4, a5, a6, a7];
   let app = arguments[FOUND.wait().args - 1];
   account_in_front::observe(&arguments);
   unsafe { redraw::capture_known(Target::Panel, &arguments) };
   let _drawing = ForNow::set(&IS_DRAWING, true);
   let waiting = WAITING.take();
   ARE_PLACED.set(false);
   let made = gpui::inside_app(ptr::with_exposed_provenance_mut(app), || unsafe {
      draw(a0, a1, a2, a3, a4, a5, a6, a7)
   });
   if !WAITING.replace(waiting).is_empty() {
      log::warn!("user panel: drawing ended before its wrap call");
   }
   made
}

#[cfg(arm64_desktop)]
unsafe extern "C" fn wrapped_from(
   place: usize,
   stack: *mut BareBox,
   held: usize,
   back: usize,
) -> usize {
   if FOUND.wait().wrap + 4 == back {
      return unsafe { wrapped(place, stack, held) };
   }
   unsafe { WRAP.function()(place, stack, held) }
}

unsafe extern "C" fn wrapped(place: usize, stack: *mut BareBox, held: usize) -> usize {
   let is_collapsed = sidebar::collapsed();
   let waiting = WAITING.take();
   let is_first = SLOT.is_hooked() && inside() && !ARE_PLACED.replace(true);
   let cards = if is_first && !is_collapsed {
      guarded(all_cards).unwrap_or_default()
   } else {
      waiting
   };
   if !stack.is_null() {
      if is_collapsed {
         let hide = |div| styled(div, |style| style.set(style.at.display, NOT_SHOWN));
         unsafe { stack.write_unaligned(hide(stack.read_unaligned())) };
      }
      if !cards.is_empty() {
         unsafe { put_above_account(stack, cards) };
      }
   }
   unsafe { WRAP.function()(place, stack, held) }
}

unsafe fn children<'a>(div: *mut BareBox) -> Option<&'a mut [RawElement]> {
   const INLINE: usize = 2;
   const ROOM: usize = INLINE * size_of::<RawElement>();

   let place = gpui::layout()?.div.children;
   unsafe {
      let list = div.cast::<u8>().add(place);
      let (start, len) = match nth_word(list, ROOM) {
         few @ ..=INLINE => (list, few),
         _ => {
            (
               ptr::with_exposed_provenance_mut(nth_word(list, 0)),
               nth_word(list, WORD),
            )
         },
      };
      Some(slice::from_raw_parts_mut(start.cast(), len))
   }
}

unsafe fn put_above_account(stack: *mut BareBox, cards: Vec<BareBox>) {
   let Some(before) = unsafe { children(stack) }.map(|children| children.len()) else {
      return;
   };
   let added = cards.len();
   unsafe { stack.write_unaligned(holding(stack.read_unaligned(), cards)) };
   if let Some(children) = unsafe { children(stack) } {
      raise(children, before, added);
   }
}

fn raise<T>(children: &mut [T], before: usize, added: usize) {
   if before > 0 && children.len() == before + added {
      children[before - 1..].rotate_right(added);
   }
}

const unsafe fn is_empty(element: *const RawElement) -> bool {
   unsafe { nth_word(element.cast(), 0) == 0 }
}

unsafe extern "C" fn slotted(
   out: *mut u8,
   name: *const u8,
   name_span: usize,
   element: *mut RawElement,
   kind: u8,
) -> *mut u8 {
   if !element.is_null() {
      if inside() && !sidebar::collapsed() {
         ARE_PLACED.set(true);
         guarded(|| unsafe { fill(element) });
      }
      if unsafe { is_empty(element) } {
         unsafe { out.cast::<u64>().write_unaligned(NOTHING) };
         return out;
      }
   }
   unsafe { SLOT.function()(out, name, name_span, element, kind) }
}

unsafe fn fill(element: *mut RawElement) {
   let cards = all_cards();
   if cards.is_empty() {
      return;
   }
   let Some(column) = gpui::pile_up(0.0) else {
      return;
   };
   let mut column = styled(column, |style| {
      style.length(style.at.size[WIDE], FULL_WIDTH);
      style.float(style.at.flex.shrink, 0.0);
   });
   let is_free = unsafe { is_empty(element) };
   if (is_free || gpui::append_any(&mut column, unsafe { &mut *element }))
      && let Some(column) = gpui::box_as_any(holding(column, cards))
   {
      unsafe { element.write(column) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn cards_go_right_above_the_last_child() {
      let raised = |mut children: Vec<u8>, before, added| {
         raise(&mut children, before, added);
         children
      };
      assert_eq!(raised(vec![1, 2, 3, 8, 9], 3, 2), [1, 2, 8, 9, 3]);
      assert_eq!(raised(vec![8, 9], 0, 2), [8, 9]);
      assert_eq!(raised(vec![1, 2, 3], 3, 2), [1, 2, 3]);
   }

   #[test]
   fn an_element_takes_four_words() {
      assert_eq!(size_of::<RawElement>(), 4 * WORD);
   }

   #[test]
   fn only_a_first_word_of_zero_means_nothing() {
      let element = |first: u8| {
         let mut bytes = [7; size_of::<RawElement>()];
         bytes[..WORD].fill(0);
         bytes[0] = first;
         RawElement(bytes)
      };
      assert!(unsafe { is_empty(&raw const *Box::new(element(0))) });
      assert!(!unsafe { is_empty(&raw const *Box::new(element(1))) });
   }
}
