use std::{
   ptr,
   sync::OnceLock,
};

use phoenix_sigs::locate::views::ViewEntry;

use crate::{
   detour::{
      Original,
      guarded,
   },
   gpui::{
      self,
      RawAnyElement,
      gpui_px,
   },
   host::word_at,
   located::{
      LazyIndex,
      VIEWS,
   },
   shape::{
      ABSOLUTE,
      styled,
   },
   switches::Flag,
};

type DrawFn = unsafe extern "C" fn(
   drawn: *mut RawAnyElement,
   view: usize,
   window: usize,
   app: usize,
) -> *mut RawAnyElement;

const VEIL_RADIUS: f32 = 9999.0;
const VEIL: u32 = 0xFF4E_5058;
const AVATAR: &str = "mana_gpui::components::avatar::Avatar";
const MAX_AVATARS: usize = 32;

static AVATARS: OnceLock<Vec<usize>> = OnceLock::new();
static COVERED: Flag = Flag::off();
static DRAW: [Original<DrawFn>; MAX_AVATARS] = [const { Original::new() }; MAX_AVATARS];

pub fn install(ix: &LazyIndex<'_>) {
   let entries = match VIEWS.get(ix) {
      Ok(found) => found.named,
      Err(err) => return log::warn!("views: {err}, avatars cannot be covered"),
   };
   log::info!("views: {} named render entries", entries.len());
   AVATARS.get_or_init(|| avatars(&entries));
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
   if COVERED.is_on() == on {
      return;
   }
   if on && let Err(reason) = hook_avatars() {
      log::warn!("views: avatars stay uncovered: {reason}");
      return;
   }
   COVERED.turn(on);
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
   ($($place:literal)*) => {
      const DETOURS: [DrawFn; MAX_AVATARS] = [$(drawn::<$place>),*];
   };
}
detours!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31);

fn hook_avatars() -> Result<(), String> {
   let state = phoenix_runtime::state().ok_or("Velacord has not started")?;
   let found = found();
   if found.is_empty() {
      return Err("no avatar was found on this build".to_owned());
   }
   if found.len() > MAX_AVATARS {
      return Err(format!("{} kinds of avatar are too many", found.len()));
   }
   for ((&place, draw), detour) in found.iter().zip(&DRAW).zip(DETOURS) {
      let what = "views: hooking an avatar";
      if !draw.is_hooked() && !unsafe { draw.at_entry(&state.image, place, detour, what) } {
         return Err(format!("{place:#x} cannot be hooked"));
      }
   }
   Ok(())
}

unsafe extern "C" fn drawn<const PLACE: usize>(
   element: *mut RawAnyElement,
   view: usize,
   window: usize,
   app: usize,
) -> *mut RawAnyElement {
   let drawn = unsafe { DRAW[PLACE].function()(element, view, window, app) };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if let Some(&avatar) = found().get(PLACE) {
      let target = crate::redraw::Target::View(avatar);
      unsafe { crate::redraw::capture(target, ptr::with_exposed_provenance_mut(window)) };
   }
   if COVERED.is_on() && guarded(|| cover(element)).is_none() {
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
   let veil = styled(gpui::raw_div()?, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.lengths(&style.at.inset, gpui_px(0.0));
      style.lengths(&style.at.border.corners, gpui_px(VEIL_RADIUS));
      style.solid_background(gpui::argb_to_hsla(VEIL));
   });
   gpui::div_any(veil)
}

#[derive(Clone, Copy)]
struct Boxed {
   data:  usize,
   table: usize,
}

impl Boxed {
   unsafe fn of(element: *const RawAnyElement) -> Self {
      let [data, table] = [1, 2].map(|word| unsafe { word_at(element.cast(), word * 8) });
      Self { data, table }
   }
}

#[derive(Clone, Copy)]
struct Shape {
   table:    usize,
   children: usize,
}

impl Shape {
   fn of_a_div() -> Option<Self> {
      static KNOWN: OnceLock<Option<Shape>> = OnceLock::new();
      *KNOWN.get_or_init(Self::measure)
   }

   fn measure() -> Option<Self> {
      let at = &gpui::layout()?.div;
      let mut div = gpui::raw_div()?;
      let inside = unsafe { word_at(div.as_mut_ptr(), at.interactivity.at) };
      let boxed = gpui::div_any(div)?;
      let Boxed { data, table } = unsafe { Boxed::of(&raw const boxed) };
      let data = ptr::with_exposed_provenance(data);
      let found = (0..at.bytes * 4)
         .step_by(8)
         .find(|&place| unsafe { word_at(data, place) } == inside)?;
      Some(Self {
         table,
         children: found.checked_sub(at.interactivity.at)? + at.children,
      })
   }
}

unsafe fn children_of(element: *const RawAnyElement) -> Option<*mut u8> {
   let div = Shape::of_a_div()?;
   let Boxed { data, table } = unsafe { Boxed::of(element) };
   let is_div = table == div.table && data != 0;
   is_div.then(|| ptr::with_exposed_provenance_mut::<u8>(data).wrapping_add(div.children))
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
