use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      OnceLock,
   },
   thread,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   MenuEntry,
   wasm::ui::menu_toggled,
};
use phoenix_sigs::locate::{
   gif_picker,
   picker_frame::{
      self,
      GIF_TAB,
   },
};

use crate::{
   accessories,
   composer::buttons::{
      self,
      Button,
   },
   detour::{
      Original,
      X86_CODE,
      guarded,
   },
   gpui::{
      self,
      ClosureTable,
      RawDiv,
      Style,
      TextRef,
      gpui_px,
      gpui_rems,
   },
   located::{
      self,
      LazyMap,
   },
   shape::{
      ABSOLUTE,
      ALIGN_CENTER,
      BOTTOM,
      LEFT,
      RIGHT,
      TALL,
      TOP,
      WIDE,
      around,
      holding,
      styled,
   },
   switches::locked,
};

type JoinFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, *mut RawDiv) -> *mut RawDiv;
type SearchFn = unsafe extern "C" fn(*mut RawDiv, usize, usize, usize, usize, usize) -> *mut RawDiv;
type TrapFn =
   unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, usize, usize, usize, usize) -> *mut RawDiv;

const GAP: f32 = 0.75;
const CHOICE: f32 = 10.0;
const TABS_AT: f32 = 1.0;
const TABS_HIGH: f32 = 1.875;

static JOIN: Original<JoinFn> = Original::new();
static SEARCH: Original<SearchFn> = Original::new();
static FRAME: Original<SearchFn> = Original::new();
static TRAP: Original<TrapFn> = Original::new();
static TAB: OnceLock<usize> = OnceLock::new();
static ADDED: Mutex<Vec<Added>> = Mutex::new(Vec::new());
static CHOSEN: ClosureTable = ClosureTable::for_u64(chosen as *const c_void);

thread_local! {
   static ON_GIFS: Cell<bool> = const { Cell::new(false) };
}

#[derive(PartialEq, Eq)]
struct Added {
   button:  Button,
   choices: Vec<MenuEntry>,
}

impl Added {
   const fn is_choice(&self) -> bool {
      !self.choices.is_empty()
   }

   const fn width(&self) -> f32 {
      GAP + if self.is_choice() {
         CHOICE
      } else {
         buttons::ICON_REMS
      }
   }

   fn draw(&self) -> Option<RawDiv> {
      let element = if self.is_choice() {
         let labels = Vec::from_iter(self.choices.iter().map(|choice| choice.label.as_str()));
         gpui::native_select(
            &format!("velacord-gif-{}", self.button.id),
            &labels,
            self.choices.iter().position(|choice| choice.on),
            &raw const CHOSEN,
            self.button.id,
         )
      } else {
         buttons::element(&self.button)
      };
      let cell = styled(gpui::raw_div()?, |style| {
         style.float(style.at.flex.shrink, 0.0);
         style.length(style.at.padding[LEFT], gpui_rems(GAP));
         if self.is_choice() {
            style.length(style.at.size[WIDE], gpui_rems(self.width()));
         }
      });
      around(cell, element?)
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   in_frame(image, ix);
   let found = match located::get("gif_picker::gif_picker", || gif_picker::gif_picker(ix)) {
      Ok(found) => found,
      Err(err) => {
         return log::warn!("gif picker: {err}, plugin GIF picker additions stay off");
      },
   };
   match found.header_row {
      Some(call) if X86_CODE => {
         if unsafe { JOIN.at_call(image, call, joined, "gif picker row") } {
            log::info!("gif picker: hooked the header row @ {call:#x}");
         }
      },
      _ => {
         let bar = found.search_bar;
         let what = "gif picker: search bar hook failed";
         if unsafe { SEARCH.at_builder(image, bar, searched, what) } {
            log::info!("gif picker: hooked the search bar @ {bar:#x}");
         }
      },
   }
}

fn in_frame(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = match located::get("picker_frame::picker_frame", || {
      picker_frame::picker_frame(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         return log::warn!("gif picker: {err}, plugin additions stay off the shared picker");
      },
   };
   TAB.get_or_init(|| found.tab);
   let what = "gif picker: shared picker hook failed";
   let hooked = unsafe {
      FRAME.at_builder(image, found.render, framed, what)
         && TRAP.at_builder(image, found.trap, boxed, what)
   };
   if hooked {
      log::info!("gif picker: hooked the shared picker @ {:#x}", found.render);
   }
}

pub fn buttons_ready() -> bool {
   JOIN.is_hooked() || SEARCH.is_hooked() || TRAP.is_hooked()
}

pub fn set_button(button: Button, choices: Vec<MenuEntry>) {
   if put(&mut locked(&ADDED), Added { button, choices }) {
      accessories::invalidate_discord_windows();
   }
}

fn put(added: &mut Vec<Added>, new: Added) -> bool {
   match added
      .iter_mut()
      .find(|known| known.button.id == new.button.id)
   {
      Some(known) if *known == new => return false,
      Some(known) => *known = new,
      None => added.push(new),
   }
   true
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub fn holds(id: u64) -> bool {
   let is_button = |added: &Added| added.button.id == id && !added.is_choice();
   locked(&ADDED).iter().any(is_button)
}

pub fn remove(id: u64) {
   let is_gone = locked(&ADDED)
      .extract_if(.., |added| added.button.id == id)
      .count()
      > 0;
   if is_gone {
      accessories::invalidate_discord_windows();
   }
}

fn drawn() -> (Vec<RawDiv>, f32) {
   let (cells, widths): (Vec<_>, Vec<_>) = locked(&ADDED)
      .iter()
      .filter_map(|added| Some((added.draw()?, added.width())))
      .unzip();
   (cells, widths.into_iter().sum())
}

unsafe fn change(place: *mut RawDiv, change: impl FnOnce(RawDiv) -> RawDiv) {
   let Some(size) = gpui::layout().map(|layout| layout.div.bytes) else {
      return;
   };
   let mut div = RawDiv::zeroed();
   unsafe { ptr::copy_nonoverlapping(place.cast(), div.as_mut_ptr(), size) };
   let div = change(div);
   unsafe { ptr::copy_nonoverlapping(div.as_ptr(), place.cast(), size) };
}

unsafe extern "C" fn joined(
   row: *mut RawDiv,
   header: *mut RawDiv,
   child: *mut RawDiv,
) -> *mut RawDiv {
   if !child.is_null() && !ON_GIFS.get() {
      guarded(|| {
         let (cells, _) = drawn();
         unsafe { change(child, |child| holding(child, cells)) };
      });
   }
   unsafe { JOIN.function()(row, header, child) }
}

unsafe extern "C" fn searched(
   out: *mut RawDiv,
   a: usize,
   b: usize,
   c: usize,
   d: usize,
   more: usize,
) -> *mut RawDiv {
   let bar = unsafe { SEARCH.function()(out, a, b, c, d, more) };
   if !bar.is_null() && !ON_GIFS.get() {
      guarded(|| unsafe { cover_end(bar) });
   }
   bar
}

unsafe extern "C" fn framed(
   out: *mut RawDiv,
   picker: usize,
   b: usize,
   c: usize,
   d: usize,
   e: usize,
) -> *mut RawDiv {
   let outer = ON_GIFS.replace(unsafe { shows_gifs(picker) });
   let frame = unsafe { FRAME.function()(out, picker, b, c, d, e) };
   ON_GIFS.set(outer);
   frame
}

unsafe fn shows_gifs(picker: usize) -> bool {
   let tab = TAB.get().filter(|_| picker != 0);
   tab.is_some_and(
      |tab| unsafe { ptr::with_exposed_provenance::<u32>(picker + tab).read() } == GIF_TAB,
   )
}

unsafe extern "C" fn boxed(
   out: *mut RawDiv,
   picker: *mut RawDiv,
   name: usize,
   len: usize,
   focus: usize,
   e: usize,
) -> *mut RawDiv {
   if !picker.is_null() && ON_GIFS.get() {
      guarded(|| unsafe { beside_tabs(picker) });
   }
   unsafe { TRAP.function()(out, picker, name, len, focus, e) }
}

fn floating(cells: Vec<RawDiv>, place: impl FnOnce(&Style)) -> Option<RawDiv> {
   let row = styled(gpui::h_row(0.0, false)?, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.set(style.at.flex.align, ALIGN_CENTER);
      place(style);
   });
   Some(holding(row, cells))
}

unsafe fn beside_tabs(picker: *mut RawDiv) {
   let (cells, _) = drawn();
   if cells.is_empty() {
      return;
   }
   let row = floating(cells, |style| {
      let inset = style.at.inset;
      style.lengths(&[inset[TOP], inset[RIGHT]], gpui_rems(TABS_AT));
      style.length(style.at.size[TALL], gpui_rems(TABS_HIGH));
   });
   if let Some(row) = row {
      unsafe { change(picker, |picker| gpui::push_div(picker, row)) };
   }
}

unsafe fn cover_end(bar: *mut RawDiv) {
   let (cells, width) = drawn();
   if cells.is_empty() {
      return;
   }
   let row = floating(cells, |style| {
      let inset = style.at.inset;
      style.lengths(&[inset[TOP], inset[RIGHT], inset[BOTTOM]], gpui_px(0.0));
      style.length(style.at.padding[RIGHT], gpui_rems(GAP));
   });
   let Some(row) = row else {
      return;
   };
   let make_room = |bar| {
      styled(bar, |style| {
         style.length(style.at.padding[RIGHT], gpui_rems(width + GAP));
      })
   };
   unsafe { change(bar, |bar| gpui::push_div(make_room(bar), row)) };
}

fn choose(added: &mut [Added], id: u64, row: usize) -> Option<u32> {
   let added = added.iter_mut().find(|added| added.button.id == id)?;
   let tag = added.choices.get(row)?.tag;
   for (place, choice) in added.choices.iter_mut().enumerate() {
      choice.on = place == row;
   }
   Some(tag)
}

unsafe fn chosen(id: *const u64, value: *const TextRef, _window: *mut c_void, _app: *mut c_void) {
   if id.is_null() || value.is_null() {
      return;
   }
   guarded(|| {
      let (id, value) = unsafe { (id.read(), gpui::shared_str(value)) };
      let Some(row) = value.and_then(|row| row.parse().ok()) else {
         return;
      };
      let Some(tag) = choose(&mut locked(&ADDED), id, row) else {
         return;
      };
      let teller = thread::Builder::new().name("velacord-gif-menu".to_owned());
      if let Err(err) = teller.spawn(move || menu_toggled(id, tag, true)) {
         log::warn!("gif picker: telling the plugin: {err}");
      }
      accessories::invalidate_discord_windows();
   });
}

#[cfg(test)]
mod tests {
   use super::*;

   fn button(id: u64, label: &str) -> Button {
      Button {
         id,
         label: label.to_owned(),
         tint: None,
         background: None,
         icon: None,
      }
   }

   fn choices(on: usize) -> Vec<MenuEntry> {
      let entry = |place: u32| {
         MenuEntry {
            tag:   place + 10,
            label: place.to_string(),
            on:    place as usize == on,
         }
      };
      (0..3).map(entry).collect()
   }

   #[test]
   fn the_same_button_again_changes_nothing() {
      let mut added = Vec::new();
      let new = |label, choices| {
         Added {
            button: button(1, label),
            choices,
         }
      };

      assert!(put(&mut added, new("one", Vec::new())));
      assert!(!put(&mut added, new("one", Vec::new())));
      assert!(put(&mut added, new("two", Vec::new())));
      assert!(put(&mut added, new("two", choices(0))));
      assert!(!put(&mut added, new("two", choices(0))));
      assert!(put(&mut added, new("two", choices(1))));
      assert_eq!(added.len(), 1);
   }

   #[test]
   fn a_choice_is_the_only_one_that_is_on() {
      let mut added = vec![
         Added {
            button:  button(1, "one"),
            choices: Vec::new(),
         },
         Added {
            button:  button(2, "two"),
            choices: choices(0),
         },
      ];

      assert_eq!(choose(&mut added, 2, 1), Some(11));
      assert_eq!(added[1].choices, choices(1));
      assert_eq!(choose(&mut added, 2, 3), None);
      assert_eq!(choose(&mut added, 1, 0), None);
      assert_eq!(choose(&mut added, 3, 0), None);
      assert_eq!(added[1].choices, choices(1));
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   #[test]
   fn a_choice_does_not_count_as_a_button() {
      let added = |id, choices| {
         Added {
            button: button(id, "one"),
            choices,
         }
      };
      locked(&ADDED).extend([added(1, Vec::new()), added(2, choices(0))]);
      assert_eq!([1, 2, 3].map(holds), [true, false, false]);
      locked(&ADDED).clear();
   }

   #[test]
   #[expect(clippy::float_cmp, reason = "the widths are fixed numbers")]
   fn a_choice_is_wider_than_a_button() {
      let width = |choices| {
         Added {
            button: button(1, "one"),
            choices,
         }
         .width()
      };
      assert_eq!(width(Vec::new()), 2.0);
      assert_eq!(width(choices(0)), 10.75);
   }

   #[test]
   fn only_the_gif_tab_takes_buttons() {
      thread_local! {
         static SEEN: Cell<bool> = const { Cell::new(false) };
      }

      unsafe extern "C" fn drawn(
         out: *mut RawDiv,
         _: usize,
         _: usize,
         _: usize,
         _: usize,
         _: usize,
      ) -> *mut RawDiv {
         SEEN.set(ON_GIFS.get());
         out
      }

      FRAME.stand_in(drawn);
      let tab_at = *TAB.get_or_init(|| 8);
      let takes_buttons = |tab: u32| {
         let mut picker = [0_u32; 4];
         picker[tab_at / 4] = tab;
         let picker = picker.as_ptr().expose_provenance();
         unsafe { framed(ptr::null_mut(), picker, 0, 0, 0, 0) };
         SEEN.get()
      };
      assert_eq!([0, 2, GIF_TAB, 5].map(takes_buttons), [
         false, false, true, false
      ]);
      assert!(!ON_GIFS.get());
      assert!(!unsafe { shows_gifs(0) });
   }

   #[test]
   fn the_box_around_the_picker_gets_what_discord_passed() {
      thread_local! {
         static GOT: Cell<[usize; 5]> = const { Cell::new([0; 5]) };
      }

      unsafe extern "C" fn made(
         out: *mut RawDiv,
         picker: *mut RawDiv,
         name: usize,
         len: usize,
         focus: usize,
         e: usize,
      ) -> *mut RawDiv {
         GOT.set([picker.addr(), name, len, focus, e]);
         out
      }

      TRAP.stand_in(made);
      let mut out = RawDiv::zeroed();
      let mut picker = RawDiv::zeroed();
      let at = &raw mut picker;
      for on_gifs in [false, true] {
         ON_GIFS.set(on_gifs);
         let given = unsafe { boxed(&raw mut out, at, 2, 3, 4, 5) };
         assert_eq!(given, &raw mut out);
         assert_eq!(GOT.replace([0; 5]), [at.addr(), 2, 3, 4, 5]);
      }
      ON_GIFS.set(false);
   }
}
