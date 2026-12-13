use std::{
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   self,
   SideList,
};
use phoenix_sigs::locate::{
   rail,
   rail_entries::RailEntries,
};

use crate::{
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
      RcFnVtbl,
      gpui_px,
      h_row,
      push_any,
      push_div,
      raw_div,
      str_to_any,
      style_div,
      v_stack,
      write_any,
   },
   js,
   mana_theme::{
      color_to_hsla,
      velacord_palette,
   },
   modal,
};

pub struct Button {
   pub id:    u64,
   pub label: String,
}

type ItemFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *mut u8,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut RawAnyElement;

type RenderFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut c_void, *mut c_void) -> *mut u8;
type RemeasureFn = unsafe extern "C" fn(*mut u8);

struct Heights {
   render:    RenderFn,
   list:      rail::List,
   remeasure: RemeasureFn,
}

const HOME: usize = 0;
const GAP_PX: f32 = 8.0;
const ALIGN_CENTER: u8 = 4;
const JUSTIFY_CENTER: u8 = 4;
const CURSOR_POINTING_HAND: u8 = 5;
const BUTTON_PX: f32 = 48.0;
const FONT_PX: f32 = 11.0;
const SEMIBOLD: f32 = 600.0;

static ORIGINAL: OnceLock<ItemFn> = OnceLock::new();
static HEIGHTS: OnceLock<Heights> = OnceLock::new();
static REMEASURE: AtomicBool = AtomicBool::new(false);
static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
static ENTRIES: OnceLock<RailEntries> = OnceLock::new();
const NO_ENTRY: usize = usize::MAX;

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !gpui::supports_push_any() {
      log::warn!("server list: GPUI push primitives unavailable, no plugin buttons");
      return;
   }
   let found = crate::located::RAIL_LIST
      .get(ix)
      .and_then(|list| Ok((list, crate::located::RAIL_ITEM.get(ix)?)));
   let (list, entries) = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("server list: {err}, no plugin buttons");
         return;
      },
   };
   let Some(original) = (unsafe {
      crate::hook_sret::<RenderFn>(
         image,
         list.render,
         render as *const () as usize,
         "server list render",
      )
   }) else {
      return;
   };
   let _ = HEIGHTS.set(Heights {
      render: original,
      list,
      remeasure: unsafe { std::mem::transmute::<usize, RemeasureFn>(list.remeasure) },
   });
   if let Some(original) = unsafe {
      crate::hook_sret::<ItemFn>(image, entries, item as *const () as usize, "server list")
   } {
      let _ = ORIGINAL.set(original);
      log::info!("server list: hooked the entries @ {entries:#x}");
      match crate::located::RAIL_ENTRIES.get(ix) {
         Ok(found) => {
            let _ = ENTRIES.set(found);
         },
         Err(err) => log::warn!("server list: {err}, servers cannot be hidden"),
      }
   }
}

pub fn filters() -> bool {
   ready() && ENTRIES.get().is_some()
}

pub fn refilter() {
   REMEASURE.store(true, Ordering::Release);
   invalidate();
}

unsafe fn read<T: Copy>(base: *const u8, offset: isize) -> T {
   unsafe { base.offset(offset).cast::<T>().read_unaligned() }
}

unsafe fn server_at(rail: *const u8, index: usize, at: &RailEntries) -> Option<u64> {
   unsafe {
      if index >= read::<usize>(rail, at.len) {
         return None;
      }
      let entries = read::<*const u8>(rail, at.entries);
      if entries.is_null() || !entries.addr().is_multiple_of(align_of::<u32>()) {
         return None;
      }
      let entry = entries.add(index.checked_mul(at.stride)?);
      if entry.cast::<u32>().read_unaligned() != at.guild_tag {
         return None;
      }
      let slot = read::<usize>(entry, at.payload);
      if slot >= read::<usize>(rail, at.guilds_len) {
         return None;
      }
      let guilds = read::<*const *const u8>(rail, at.guilds);
      if guilds.is_null() || !guilds.addr().is_multiple_of(align_of::<usize>()) {
         return None;
      }
      let guild = guilds.add(slot).read();
      if guild.is_null() || !guild.addr().is_multiple_of(align_of::<usize>()) {
         return None;
      }
      Some(read::<u64>(guild, at.guild_id))
   }
}

fn shown_index(rail: *const u8, index: usize) -> usize {
   if rail.is_null() || index == HOME || !lists::hides(SideList::Servers) {
      return index;
   }
   let Some(at) = ENTRIES.get() else {
      return index;
   };
   let hidden = panic::catch_unwind(|| {
      unsafe { server_at(rail, index, at) }
         .is_some_and(|server| lists::hidden(SideList::Servers, server))
   });
   if hidden.unwrap_or(false) { NO_ENTRY } else { index }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some() && HEIGHTS.get().is_some()
}

pub fn set(button: Button) {
   let mut buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(known) = buttons.iter_mut().find(|known| known.id == button.id) {
      *known = button;
   } else {
      buttons.push(button);
   }
   drop(buttons);
   REMEASURE.store(true, Ordering::Release);
   invalidate();
}

pub fn remove(ids: &[u64]) {
   let mut buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
   let before = buttons.len();
   buttons.retain(|button| !ids.contains(&button.id));
   if buttons.len() != before {
      drop(buttons);
      REMEASURE.store(true, Ordering::Release);
      invalidate();
   }
}

pub fn invalidate() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::ServerRail]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::accessories::invalidate_discord_windows();
}

extern "C" fn render(out: *mut u8, rail: *mut u8, window: *mut c_void, cx: *mut c_void) -> *mut u8 {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe { crate::redraw::capture(crate::redraw::Target::ServerRail, window) };
   let heights = HEIGHTS.wait();
   if !rail.is_null() && REMEASURE.swap(false, Ordering::AcqRel) {
      unsafe {
         let field = rail.offset(heights.list.field);
         let state = field.cast::<*const u8>().read_unaligned();
         if !state.is_null()
            && state.addr().is_multiple_of(align_of::<usize>())
            && state
               .offset(heights.list.borrow)
               .cast::<usize>()
               .read_unaligned()
               == 0
         {
            (heights.remeasure)(field);
         } else {
            REMEASURE.store(true, Ordering::Release);
         }
      }
   }
   unsafe { (heights.render)(out, rail, window, cx) }
}

extern "C" fn item(
   out: *mut RawAnyElement,
   rail: *mut u8,
   index: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> *mut RawAnyElement {
   let original = *ORIGINAL.wait();
   let shown = shown_index(rail.cast_const(), index);
   let returned = unsafe { original(out, rail, shown, a3, a4, a5, a6, a7) };
   if index == HOME && !returned.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| decorate(returned)));
   }
   returned
}

fn decorate(sret: *mut RawAnyElement) {
   let buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
   if buttons.is_empty() {
      return;
   }
   let Some(mut column) = v_stack(GAP_PX) else {
      return;
   };
   style_div(&mut column, |s| {
      s.set(s.at.align_items, ALIGN_CENTER);
      s.length(s.at.padding[2], gpui_px(GAP_PX));
   });
   let mut home = unsafe { ptr::read(sret) };
   if !push_any(&mut column, &mut home) {
      unsafe { ptr::write(sret, home) };
      return;
   }
   for button in buttons.iter() {
      if let Some(pill) = pill(button) {
         column = push_div(column, pill);
      }
   }
   drop(buttons);
   write_any(column, sret);
}

fn pill(button: &Button) -> Option<RawDiv> {
   let palette = velacord_palette();
   let mut pill = h_row(0.0, false)?;
   style_div(&mut pill, |s| {
      s.length(s.at.size[0], gpui_px(BUTTON_PX));
      s.lengths(&[s.at.padding[0], s.at.padding[2]], gpui_px(4.0));
      s.lengths(&s.at.corner_radii, gpui_px(8.0));
      s.set(s.at.justify_content, JUSTIFY_CENTER);
      s.set(s.at.align_items, ALIGN_CENTER);
      s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND);
      s.solid_background(color_to_hsla(palette.bg_surface, None));
   });
   #[cfg(all(windows, x86_desktop))]
   gpui::hover_background(
      &mut pill,
      &format!("velacord-server-list-button-{}", button.id),
      color_to_hsla(palette.bg_surface.mix(palette.text, 0.10), None),
   );
   let mut label = raw_div()?;
   style_div(&mut label, |s| {
      s.length(s.at.font_size, gpui_px(FONT_PX));
      s.length(s.at.line_height, gpui_px(FONT_PX + 3.0));
      s.hsla(s.at.text_color, color_to_hsla(palette.text_muted, None));
      if let Some(field) = s.at.font_weight {
         s.float(field, SEMIBOLD);
      }
   });
   let mut text = str_to_any(&button.label)?;
   if !push_any(&mut label, &mut text) {
      return None;
   }
   pill = push_div(pill, label);
   modal::listen_mouse_down(&mut pill, button.id as *mut u8, &PRESS_VTBL);
   Some(pill)
}

static PRESS_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     press as *const c_void,
   call_mut:      press as *const c_void,
   call:          press as *const c_void,
   extra:         ptr::null(),
};

const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

unsafe fn press(
   data: *const u8,
   _event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = panic::catch_unwind(|| {
      if phase == modal::PHASE_BUBBLE
         && modal::hovered(hitbox, window)
         && let Some(tx) = worker()
      {
         let _ = tx.send(data as u64);
      }
   });
}

fn worker() -> Option<&'static mpsc::Sender<u64>> {
   static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();
   static STARTING: Mutex<()> = Mutex::new(());
   if let Some(tx) = WORKER.get() {
      return Some(tx);
   }
   let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(tx) = WORKER.get() {
      return Some(tx);
   }
   let (tx, rx) = mpsc::channel::<u64>();
   let spawned = std::thread::Builder::new()
      .name("velacord-server-list".to_owned())
      .spawn(move || {
         while let Ok(id) = rx.recv() {
            if id & phoenix_runtime::wasm::OWNED != 0 {
               phoenix_runtime::wasm_button_pressed(id);
            } else if let Some(engine) = phoenix_runtime::engine() {
               js::ui::press_server_list_button(&engine, id);
            }
         }
      });
   match spawned {
      Ok(_) => Some(WORKER.get_or_init(|| tx)),
      Err(err) => {
         log::warn!("server list: no thread for button presses: {err}");
         None
      },
   }
}
