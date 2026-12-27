use std::{
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::views::ViewEntry;

use crate::gpui::{
   self,
   RawAnyElement,
};

type RenderFn = unsafe extern "C" fn(*mut RawAnyElement, usize, usize, usize) -> *mut RawAnyElement;

const POSITION_ABSOLUTE: u8 = 1;
const VEIL_RADIUS: f32 = 9999.0;
const VEIL: u32 = 0xFF4E_5058;
const AVATAR: &str = "mana_gpui::components::avatar::Avatar";
const MAX_AVATARS: usize = 32;

struct Slot {
   entry:    AtomicUsize,
   original: AtomicUsize,
}

static AVATARS: OnceLock<Vec<usize>> = OnceLock::new();
static COVERED: AtomicBool = AtomicBool::new(false);
static SLOTS: [Slot; MAX_AVATARS] = [const {
   Slot {
      entry:    AtomicUsize::new(0),
      original: AtomicUsize::new(0),
   }
}; MAX_AVATARS];

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::VIEWS.get(ix) {
      Ok(found) => {
         log::info!("views: {} named render entries", found.entries.len());
         let _ = AVATARS.set(avatars(&found.entries));
      },
      Err(err) => log::warn!("views: {err}, avatars cannot be covered"),
   }
}

fn avatars(entries: &[ViewEntry]) -> Vec<usize> {
   let avatars = entries.iter().filter(|entry| entry.name == AVATAR);
   avatars.map(|entry| entry.render).collect()
}

fn found() -> &'static [usize] {
   AVATARS.get().map_or(&[], Vec::as_slice)
}

pub fn can_cover_avatars() -> bool {
   !found().is_empty()
}

pub fn cover_avatars(on: bool) {
   if COVERED.load(Ordering::Acquire) == on {
      return;
   }
   if on && let Err(reason) = hook_avatars() {
      log::warn!("views: avatars stay uncovered: {reason}");
      return;
   }
   COVERED.store(on, Ordering::Release);
   redraw();
}

fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   for &entry in found() {
      crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::View(entry)]);
   }
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::modal::force_redraw();
}

macro_rules! detours {
   ($($slot:literal)*) => {
      const DETOURS: [RenderFn; MAX_AVATARS] = [$(detour::<$slot>),*];
   };
}
detours!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31);

fn hook_avatars() -> Result<(), String> {
   let state = phoenix_runtime::state().ok_or("Velacord has not started")?;
   if found().is_empty() {
      return Err("no avatar was found on this build".to_owned());
   }
   if found().len() > MAX_AVATARS {
      return Err(format!("{} kinds of avatar are too many", found().len()));
   }
   for ((slot, &entry), detour) in SLOTS.iter().zip(found()).zip(DETOURS) {
      if slot.entry.load(Ordering::Acquire) == 0 {
         hook(&state.image, slot, entry, detour)?;
      }
   }
   Ok(())
}

fn hook(image: &Image<'static>, slot: &Slot, entry: usize, detour: RenderFn) -> Result<(), String> {
   let original = unsafe { image.hook_entry(entry, detour as usize) }
      .map_err(|error| format!("hooking {entry:#x}: {error}"))?;
   slot.original.store(original, Ordering::Release);
   slot.entry.store(entry, Ordering::Release);
   Ok(())
}

unsafe extern "C" fn detour<const SLOT: usize>(
   out: *mut RawAnyElement,
   closure: usize,
   window: usize,
   cx: usize,
) -> *mut RawAnyElement {
   let slot = &SLOTS[SLOT];
   let original = slot.original.load(Ordering::Acquire);
   let original = unsafe { std::mem::transmute::<usize, RenderFn>(original) };
   let drawn = unsafe { original(out, closure, window, cx) };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   {
      let entry = slot.entry.load(Ordering::Acquire);
      if entry != 0 {
         let target = crate::redraw::Target::View(entry);
         unsafe { crate::redraw::capture(target, ptr::with_exposed_provenance_mut(window)) };
      }
   }
   if COVERED.load(Ordering::Acquire)
      && panic::catch_unwind(AssertUnwindSafe(|| cover(out))).is_err()
   {
      log::error!("views: covering an avatar panicked");
   }
   drawn
}

fn cover(out: *mut RawAnyElement) {
   let Some(mut veil) = veil() else {
      return;
   };
   if let Some(children) = unsafe { children_of(out) } {
      gpui::push_child(children.cast(), &mut veil);
      return;
   }
   let Some(mut column) = gpui::v_stack(0.0) else {
      return;
   };
   let mut avatar = unsafe { ptr::read(out) };
   if !gpui::push_any(&mut column, &mut avatar) {
      unsafe { ptr::write(out, avatar) };
      return;
   }
   gpui::push_any(&mut column, &mut veil);
   gpui::write_any(column, out);
}

fn veil() -> Option<RawAnyElement> {
   let mut veil = gpui::raw_div()?;
   gpui::style_div(&mut veil, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.lengths(&s.at.inset, gpui::gpui_px(0.0));
      s.lengths(&s.at.corner_radii, gpui::gpui_px(VEIL_RADIUS));
      s.solid_background(gpui::argb_to_hsla(VEIL));
   });
   gpui::div_any(veil)
}

const fn words(element: &RawAnyElement) -> [usize; 4] {
   unsafe { ptr::from_ref(element).cast::<[usize; 4]>().read_unaligned() }
}

fn div_shape() -> Option<(usize, usize)> {
   static SHAPE: OnceLock<Option<(usize, usize)>> = OnceLock::new();
   *SHAPE.get_or_init(|| {
      let layout = gpui::layout()?;
      let mut div = gpui::raw_div()?;
      let inside = unsafe {
         let at = div.as_mut_ptr().add(layout.div.interactivity);
         at.cast::<usize>().read_unaligned()
      };
      let boxed = gpui::div_any(div)?;
      let [_, data, vtable, _] = words(&boxed);
      let data = ptr::with_exposed_provenance::<usize>(data);
      let at = (0..layout.div.size * 4 / 8)
         .find(|word| unsafe { data.add(*word).read_unaligned() } == inside)?;
      Some((vtable, (at * 8).checked_sub(layout.div.interactivity)?))
   })
}

unsafe fn children_of(out: *const RawAnyElement) -> Option<*mut u8> {
   let (div, offset) = div_shape()?;
   let layout = gpui::layout()?;
   let [_, data, vtable, _] = words(unsafe { &*out });
   if vtable != div || data == 0 {
      return None;
   }
   let data = ptr::with_exposed_provenance_mut::<u8>(data);
   Some(data.wrapping_add(offset).wrapping_add(layout.div.children))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn entry(name: &str, render: usize) -> ViewEntry {
      ViewEntry {
         name: name.to_owned(),
         entity: false,
         render,
      }
   }

   #[test]
   fn only_the_avatar_itself_is_covered() {
      let entries = [
         entry(AVATAR, 1),
         entry("mana_gpui::components::avatar::AvatarStack", 2),
         entry("discord::avatar::Avatar", 3),
         entry(AVATAR, 4),
      ];
      assert_eq!(avatars(&entries), [1, 4]);
      assert!(avatars(&entries[1..3]).is_empty());
   }
}
