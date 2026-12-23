use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
   atomic::{
      AtomicU8,
      Ordering,
   },
};

use phoenix_sigs::locate::{
   CodePatch,
   apply_all,
   composer::composer_gift,
};

#[cfg(any(x86_desktop, arm64_desktop))]
pub mod input;

static GIFT: OnceLock<CodePatch> = OnceLock::new();
static HIDERS: Mutex<usize> = Mutex::new(0);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("composer::composer_gift", || composer_gift(ix)) {
      Ok(patch) => {
         let _ = GIFT.set(patch);
      },
      Err(err) => log::warn!("composer gift: {err}, the gift button stays"),
   }
}

pub fn hide_gift(hide: bool) -> bool {
   let (Some(patch), Some(state)) = (GIFT.get(), phoenix_runtime::state()) else {
      return false;
   };
   let mut hiders = HIDERS.lock().unwrap_or_else(PoisonError::into_inner);
   let next = if hide {
      *hiders + 1
   } else {
      hiders.saturating_sub(1)
   };
   if (*hiders > 0) != (next > 0) {
      let written = unsafe { apply_all(&state.image, std::slice::from_ref(patch), hide) };
      if let Err(err) = written {
         log::error!("composer gift: {err}");
         return false;
      }
   }
   *hiders = next;
   true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
   Nitro,
   Shop,
   Quests,
}

impl Row {
   const ALL: [Self; 3] = [Self::Nitro, Self::Shop, Self::Quests];

   pub fn named(name: &str) -> Option<Self> {
      match name {
         "dm.nitro" => Some(Self::Nitro),
         "dm.shop" => Some(Self::Shop),
         "dm.quests" => Some(Self::Quests),
         _ => None,
      }
   }

   const fn ids(self) -> &'static [&'static [u8]] {
      match self {
         Self::Nitro => &[b"dm-nitro-row"],
         Self::Shop => &[b"dm-shop-row", b"dm-shop-row-item"],
         Self::Quests => &[b"dm-quests"],
      }
   }

   const fn bit(self) -> u8 {
      1 << self as u8
   }
}

static HIDDEN_ROWS: AtomicU8 = AtomicU8::new(0);

pub fn hide_rows(rows: impl Iterator<Item = Row>) {
   let bits = rows.fold(0, |bits, row| bits | row.bit());
   if HIDDEN_ROWS.swap(bits, Ordering::AcqRel) != bits {
      crate::accessories::invalidate_discord_windows();
   }
}

fn row_hidden(id: &[u8]) -> bool {
   let bits = HIDDEN_ROWS.load(Ordering::Acquire);
   bits != 0
      && Row::ALL
         .into_iter()
         .any(|row| bits & row.bit() != 0 && row.ids().contains(&id))
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub fn active_view() -> Option<crate::redraw::EntityId> {
   ACTIVE_VIEW.get()
}

#[cfg(any(x86_desktop, target_os = "macos"))]
thread_local! {
   static ACTIVE_VIEW: std::cell::Cell<Option<crate::redraw::EntityId>> =
      const { std::cell::Cell::new(None) };
}

pub mod buttons {
   use std::{
      cell::Cell,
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
         atomic::Ordering,
         mpsc,
      },
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::{
      clickable,
      composer,
   };

   use crate::{
      gpui,
      gpui::{
         BtnSize,
         BtnVariant,
         RawAnyElement,
         RawDiv,
         RcFnVtbl,
         W_FULL,
         build_raw_button,
         flex,
         gpui_px,
         gpui_rems,
         h_row,
         push_any,
         push_div,
         push_raw_button,
         raw_div,
         str_to_any,
         style_div,
         svg_any,
         write_any,
      },
      js,
      modal,
   };
   use phoenix_runtime::wasm::{
      OWNED,
      imports,
   };

   #[derive(PartialEq, Eq)]
   pub struct Button {
      pub id:    u64,
      pub label: String,
      pub tint:       Option<u32>,
      pub background: Option<u32>,
      pub icon:       Option<&'static str>,
   }

   #[derive(Clone, Copy, PartialEq, Eq)]
   pub enum Place {
      Composer,
      Account,
   }

   static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
   static ACCOUNT: Mutex<Vec<Button>> = Mutex::new(Vec::new());

   fn list(place: Place) -> &'static Mutex<Vec<Button>> {
      match place {
         Place::Composer => &BUTTONS,
         Place::Account => &ACCOUNT,
      }
   }

   type RenderFn = unsafe extern "C" fn(usize, usize, usize, usize, usize) -> RawAnyElement;

   static ORIG: OnceLock<RenderFn> = OnceLock::new();

   pub fn set(place: Place, button: Button) {
      let mut buttons = list(place).lock().unwrap_or_else(PoisonError::into_inner);
      match buttons.iter_mut().find(|known| known.id == button.id) {
         Some(known) if *known == button => return,
         Some(known) => *known = button,
         None => buttons.push(button),
      }
      drop(buttons);
      match place {
         Place::Composer => invalidate_composers(),
         Place::Account => crate::user_panel::redraw(),
      }
   }

   pub fn hooked() -> bool {
      ORIG.get().is_some()
   }

   pub fn account_hooked() -> bool {
      ORIG_ID.get().is_some() && crate::user_panel::hooked()
   }

   pub fn remove(ids: &[u64]) {
      let [composer_changed, account_changed] = [Place::Composer, Place::Account].map(|place| {
         let mut buttons = list(place).lock().unwrap_or_else(PoisonError::into_inner);
         let before = buttons.len();
         buttons.retain(|button| !ids.contains(&button.id));
         buttons.len() != before
      });
      if account_changed {
         crate::user_panel::redraw();
      }
      if composer_changed {
         invalidate_composers();
      }
   }

   pub(super) fn invalidate_composers() {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      crate::redraw::invalidate_composers_or_fallback();
      #[cfg(not(any(x86_desktop, target_os = "macos")))]
      crate::accessories::invalidate_discord_windows();
   }

   pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let func = match crate::located::get("composer::composer_buttons", || {
         composer::composer_buttons(ix)
      }) {
         Ok(func) => func,
         Err(err) => {
            log::warn!("composer buttons: {err}, plugin buttons stay off");
            return;
         },
      };
      let Some(orig) = (unsafe {
         crate::hook::<RenderFn>(
            image,
            func,
            detour as *const () as usize,
            "composer buttons: hook failed",
         )
      }) else {
         return;
      };
      let _ = ORIG.set(orig);
      log::info!("composer buttons: hooked the button row @ {func:#x}");
      let emoji =
         crate::located::get("composer::composer_emoji", || composer::composer_emoji(ix, func));
      match emoji {
         Ok(Some(emoji)) => install_emoji(image, emoji),
         Ok(None) => {},
         Err(err) => log::warn!("composer buttons: {err}, plugin buttons stay off"),
      }
      install_ids(image);
      #[cfg(any(x86_desktop, arm64_desktop))]
      if ids_hooked() {
         super::input::install(image, ix);
      }
      install_tooltips(ix);
   }

   static ORIG_EMOJI: OnceLock<RenderFn> = OnceLock::new();

   fn install_emoji(image: &Image<'static>, func: usize) {
      if let Some(orig) = unsafe {
         crate::hook::<RenderFn>(
            image,
            func,
            emoji_detour as *const () as usize,
            "composer buttons: emoji button hook failed",
         )
      } {
         let _ = ORIG_EMOJI.set(orig);
         log::info!("composer buttons: hooked the emoji button @ {func:#x}");
      }
   }

   unsafe extern "C" fn emoji_detour(
      a0: usize,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
   ) -> RawAnyElement {
      let orig = *ORIG_EMOJI
         .get()
         .expect("the detour only runs once ORIG_EMOJI is set");
      let in_bar = IN_BAR.replace(true);
      let out = unsafe { orig(a0, a1, a2, a3, a4) };
      IN_BAR.set(in_bar);
      out
   }

   type DivIdFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, *const u8, usize) -> *mut RawDiv;

   static ORIG_ID: OnceLock<DivIdFn> = OnceLock::new();

   thread_local! {
      static IN_BAR: Cell<bool> = const { Cell::new(false) };
   }

   const ANCHOR: &[u8] = b"emoji-tooltip";
   const ACCOUNT_ANCHOR: &[u8] = b"account-input-pair";
   const ACCOUNT_PAD_REMS: f32 = 0.375;
   const ACCOUNT_GAP_REMS: f32 = 0.5;
   pub const ICON_REMS: f32 = 1.25;
   const GAP_REMS: f32 = 1.25;
   const EMOJI_GAP_REMS: f32 = 0.875;
   const LEAD_REMS: f32 = 0.375;
   const CURSOR_POINTING_HAND: u8 = 5;

   fn install_ids(image: &Image<'static>) {
      let addr = crate::modal::DIV_ID.load(Ordering::Acquire);
      if addr == 0 {
         return;
      }
      if let Some(orig) = unsafe {
         crate::hook_sret::<DivIdFn>(
            image,
            addr,
            id_detour as *const () as usize,
            "composer buttons: Div::id hook failed",
         )
      } {
         let _ = ORIG_ID.set(orig);
      }
   }

   unsafe extern "C" fn id_detour(
      out: *mut RawDiv,
      div: *mut RawDiv,
      id: *const u8,
      len: usize,
   ) -> *mut RawDiv {
      const DISPLAY_NONE: u8 = 3;
      let orig = *ORIG_ID
         .get()
         .expect("the detour only runs once ORIG_ID is set");
      let out = unsafe { orig(out, div, id, len) };
      if out.is_null() || id.is_null() {
         return out;
      }
      let id = unsafe { std::slice::from_raw_parts(id, len) };
      if super::row_hidden(id) {
         style_div(unsafe { &mut *out }, |s| s.set(s.at.display, DISPLAY_NONE));
      }
      crate::arrange::dress(unsafe { &mut *out }, id);
      let in_bar = IN_BAR.get();
      let in_panel = crate::user_panel::inside();
      #[cfg(any(x86_desktop, arm64_desktop))]
      let in_box = in_bar || super::input::in_field();
      #[cfg(any(x86_desktop, arm64_desktop))]
      if in_box && id == b"composer-field" {
         super::input::FIELD_DRAWN.set(true);
      }
      #[cfg(any(x86_desktop, target_os = "macos"))]
      if in_box && id == b"autocomplete-listbox" {
         super::input::LIST_DRAWN.set(true);
      }
      if in_bar && id == ANCHOR {
         let _ = panic::catch_unwind(AssertUnwindSafe(|| join(out)));
      } else if in_panel && crate::user_panel::is_anchor(id) {
         crate::user_panel::join(out);
      } else if in_panel && id == ACCOUNT_ANCHOR {
         let _ = panic::catch_unwind(AssertUnwindSafe(|| join_account(out)));
      }
      out
   }

   pub fn ids_hooked() -> bool {
      ORIG_ID.get().is_some()
   }

   fn join(wrapper: *mut RawDiv) {
      const ALIGN_CENTER: u8 = 4;
      let buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
      if buttons.is_empty() {
         return;
      }
      let div = unsafe { ptr::read(wrapper) };
      let Some(mut div) = flex(div) else {
         return;
      };
      style_div(&mut div, |s| {
         s.lengths(&s.at.gap, gpui_rems(EMOJI_GAP_REMS));
         s.set(s.at.align_items, ALIGN_CENTER);
      });
      let Some(mut ours) = h_row(0.0, false) else {
         return;
      };
      style_div(&mut ours, |s| {
         s.lengths(&s.at.gap, gpui_rems(GAP_REMS));
         s.length(s.at.padding[3], gpui_rems(LEAD_REMS));
      });
      for button in buttons.iter() {
         if let Some(cell) = icon_button(button, 0.0) {
            ours = push_cell(ours, cell, button, "velacord-composer");
         }
      }
      drop(buttons);
      div = push_div(div, ours);
      unsafe { ptr::write(wrapper, div) };
   }

   fn join_account(pair: *mut RawDiv) {
      let Some(ours) = account_row() else {
         return;
      };
      let div = unsafe { ptr::read(pair) };
      unsafe { ptr::write(pair, push_div(div, ours)) };
   }

   pub(crate) fn account_row() -> Option<RawDiv> {
      let buttons = ACCOUNT.lock().unwrap_or_else(PoisonError::into_inner);
      if buttons.is_empty() {
         return None;
      }
      let mut ours = h_row(0.0, false)?;
      style_div(&mut ours, |s| {
         s.lengths(&s.at.gap, gpui_rems(ACCOUNT_GAP_REMS));
         s.length(s.at.padding[1], gpui_rems(ACCOUNT_GAP_REMS));
      });
      for button in buttons.iter() {
         if let Some(cell) = icon_button(button, ACCOUNT_PAD_REMS) {
            ours = push_cell(ours, cell, button, "velacord-account");
         }
      }
      Some(ours)
   }

   fn push_cell(mut row: RawDiv, cell: RawDiv, button: &Button, prefix: &str) -> RawDiv {
      match CLICKABLE.get() {
         Some(found) => {
            push_any(&mut row, &mut tooltipped(cell, button, found, prefix));
            row
         },
         None => push_div(row, cell),
      }
   }

   static CLICKABLE: OnceLock<clickable::Clickable> = OnceLock::new();
   const CLICKABLE_CAP: usize = 0x400;
   const TOOLTIP_ABOVE: u8 = 0;
   const TOOLTIP_NONE: u8 = 0xFF;

   fn install_tooltips(ix: &crate::located::LazyIndex<'_>) {
      let found = crate::located::get("clickable::clickable", || clickable::clickable(ix))
         .and_then(callable)
         .and_then(|found| {
            let div = gpui::layout().map(|layout| layout.div.size);
            if found.size > CLICKABLE_CAP
               || found.inner + found.inner_size > found.size
               || div != Some(found.inner_size)
               || found.tooltip >= found.size
               || (found.inner..found.inner + found.inner_size).contains(&found.tooltip)
            {
               return Err(format!(
                  "Clickable is {:#x} bytes with a {:#x}-byte Div and the tooltip at +{:#x}, not {div:x?}",
                  found.size, found.inner_size, found.tooltip
               ));
            }
            Ok(found)
         });
      match found {
         Ok(found) => {
            let _ = CLICKABLE.set(found);
         },
         Err(err) => log::warn!("composer buttons: {err}, buttons have no tooltips"),
      }
   }

   fn callable(found: clickable::Clickable) -> Result<clickable::Clickable, String> {
      if crate::X86_CODE {
         return Ok(found);
      }
      let thunk = |func: usize| {
         phoenix_hook::image::sret_caller(func)
            .ok_or_else(|| format!("no memory for a Clickable thunk to {func:#x}"))
      };
      Ok(clickable::Clickable {
         new: thunk(found.new)?,
         into_any: thunk(found.into_any)?,
         ..found
      })
   }

   pub fn with_tooltip(cell: RawDiv, id: &str, tip: &str) -> Option<RawAnyElement> {
      let found = CLICKABLE.get()?;
      Some(wrap_tooltip(cell, gpui::intern_str(id), tip, found))
   }

   fn tooltipped(
      cell: RawDiv,
      button: &Button,
      found: &clickable::Clickable,
      prefix: &str,
   ) -> RawAnyElement {
      let id = gpui::intern_str(&format!("{prefix}-{}", button.id));
      wrap_tooltip(cell, id, &button.label, found)
   }

   fn wrap_tooltip(
      cell: RawDiv,
      id: &'static str,
      tip: &str,
      found: &clickable::Clickable,
   ) -> RawAnyElement {
      type NewFn =
         unsafe extern "C" fn(*mut u8, *const u8, usize, *mut gpui::SharedString) -> *mut u8;
      type IntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut u8) -> *mut RawAnyElement;
      let mut inner = std::mem::MaybeUninit::<RawAnyElement>::uninit();
      write_any(cell, inner.as_mut_ptr());
      let mut label = gpui::SharedString::from_str(tip);
      let mut built = gpui::Scratch::<CLICKABLE_CAP>::zeroed();
      let mut out = std::mem::MaybeUninit::<RawAnyElement>::uninit();
      unsafe {
         let mut inner = inner.assume_init();
         let new = std::mem::transmute::<usize, NewFn>(found.new);
         let into_any = std::mem::transmute::<usize, IntoAnyFn>(found.into_any);
         new(built.as_mut_ptr(), id.as_ptr(), id.len(), &raw mut label);
         let at = built.as_mut_ptr().add(found.inner);
         let mut div = RawDiv::zeroed();
         ptr::copy_nonoverlapping(at, div.as_mut_ptr(), found.inner_size);
         push_any(&mut div, &mut inner);
         ptr::copy_nonoverlapping(div.as_mut_ptr(), at, found.inner_size);
         if built.bytes()[found.tooltip] == TOOLTIP_NONE {
            built.put(found.tooltip, TOOLTIP_ABOVE);
         }
         into_any(out.as_mut_ptr(), built.as_mut_ptr());
         out.assume_init()
      }
   }
   pub fn element(button: &Button) -> Option<RawAnyElement> {
      let cell = icon_button(button, 0.0)?;
      match CLICKABLE.get() {
         Some(found) => Some(tooltipped(cell, button, found, "velacord-gif")),
         None => gpui::div_any(cell),
      }
   }

   fn icon_button(button: &Button, pad_rems: f32) -> Option<RawDiv> {
      let color = button.tint.map_or_else(
         || crate::mana_theme::color_to_hsla(crate::mana_theme::velacord_palette().icon, None),
         gpui::argb_to_hsla,
      );
      let mut cell = h_row(0.0, false)?;
      style_div(&mut cell, |s| {
         s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND);
         if pad_rems > 0.0 {
            s.lengths(&s.at.padding, gpui_rems(pad_rems));
         }
         if let Some(background) = button.background {
            s.solid_background(gpui::argb_to_hsla(background));
            s.lengths(&s.at.corner_radii, gpui_rems(0.5));
         }
      });
      if let Some(mut icon) = button
         .icon
         .and_then(|path| svg_any(path, gpui_rems(ICON_REMS), color))
      {
         push_any(&mut cell, &mut icon);
      } else {
         let mut label = raw_div()?;
         style_div(&mut label, |s| {
            s.length(s.at.font_size, gpui_px(13.0));
            s.length(s.at.line_height, gpui_px(18.0));
            s.hsla(s.at.text_color, color);
         });
         let mut text = str_to_any(&button.label)?;
         push_any(&mut label, &mut text);
         cell = push_div(cell, label);
      }
      modal::listen_mouse_down(&mut cell, button.id as *mut u8, &MOUSE_VTBL);
      Some(cell)
   }

   static MOUSE_VTBL: RcFnVtbl = RcFnVtbl {
      drop_in_place: noop_drop as *const c_void,
      size:          0,
      align:         1,
      call_once:     mouse_press as *const c_void,
      call_mut:      mouse_press as *const c_void,
      call:          mouse_press as *const c_void,
      extra:         ptr::null(),
   };

   const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

   unsafe fn mouse_press(
      data: *const u8,
      _event: *mut u8,
      phase: u8,
      hitbox: *const c_void,
      window: *const c_void,
      _app: *mut u8,
   ) {
      let _ = panic::catch_unwind(|| {
         if phase == modal::PHASE_BUBBLE && modal::hovered(hitbox, window) {
            let id = data as u64;
            #[cfg(any(x86_desktop, target_os = "macos"))]
            if crate::gif_picker::holds(id) {
               crate::gpui_shortcuts::press_after_input(b"g");
            }
            let _ = worker().send(id);
         }
      });
   }

   unsafe extern "C" fn detour(
      a0: usize,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
   ) -> RawAnyElement {
      let orig = *ORIG.get().expect("the detour only runs once ORIG is set");
      let in_bar = IN_BAR.replace(true);
      #[cfg(any(x86_desktop, arm64_desktop))]
      let previous_field = super::input::FIELD_DRAWN.replace(false);
      #[cfg(any(x86_desktop, target_os = "macos"))]
      let previous_list = super::input::LIST_DRAWN.replace(false);
      #[cfg(any(x86_desktop, target_os = "macos"))]
      let previous_view = unsafe { scope_view([a0, a1, a2, a3, a4]) };
      #[cfg(any(x86_desktop, target_os = "macos"))]
      if let Some(view) = super::ACTIVE_VIEW.get() {
         crate::redraw::register(
            crate::redraw::Target::Composer {
               client:  0,
               channel: a1 as u64,
            },
            view,
         );
      }
      let mut out = unsafe { orig(a0, a1, a2, a3, a4) };
      #[cfg(any(x86_desktop, target_os = "macos"))]
      super::ACTIVE_VIEW.set(previous_view);
      IN_BAR.set(in_bar);
      #[cfg(any(x86_desktop, arm64_desktop))]
      if super::input::FIELD_DRAWN.replace(previous_field) && super::input::bar_draws_field() {
         unsafe { super::input::apply(a0, a1, a3, a4) };
      }
      #[cfg(any(x86_desktop, target_os = "macos"))]
      super::input::LIST_DRAWN.set(previous_list);
      let _ = panic::catch_unwind(AssertUnwindSafe(|| decorate(&raw mut out)));
      out
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe fn scope_view(args: [usize; 5]) -> Option<crate::redraw::EntityId> {
      use crate::redraw;
      let Some((&window, &cx)) = redraw::composer_window()
         .and_then(|slot| Some((args.get(slot)?, args.get(slot + 1)?)))
         .filter(|&(_, &cx)| cx != 0)
      else {
         return super::ACTIVE_VIEW.replace(None);
      };
      let view = unsafe {
         let app = ptr::with_exposed_provenance::<*mut c_void>(cx).read();
         redraw::observe_app(app);
         redraw::read_current_view(ptr::with_exposed_provenance_mut::<c_void>(window))
      };
      super::ACTIVE_VIEW.replace(view)
   }

   fn decorate(sret: *mut RawAnyElement) {
      if ORIG_ID.get().is_some() {
         return;
      }
      let buttons = BUTTONS.lock().unwrap_or_else(PoisonError::into_inner);
      if buttons.is_empty() {
         return;
      }
      let Some(mut row) = h_row(4.0, false) else {
         return;
      };
      for button in buttons.iter() {
         let variant = if button.tint.is_some() {
            BtnVariant::Primary
         } else {
            BtnVariant::Secondary
         };
         let id = format!("velacord-composer-{}", button.id);
         if let Some(built) = build_raw_button(
            &id,
            &button.label,
            variant,
            BtnSize::Small,
            &raw const PRESS_VTBL,
            button.id,
         ) {
            row = push_raw_button(row, built);
         }
      }
      drop(buttons);
      let Some(mut bar) = raw_div() else {
         return;
      };
      style_div(&mut row, |style| style.length(style.at.size[0], W_FULL));
      style_div(&mut bar, |style| {
         style.length(style.at.size[0], W_FULL);
         style.length(style.at.min_size[0], gpui_px(0.0));
         style.float(style.at.flex_shrink, 1.0);
      });
      let mut orig = unsafe { ptr::read(sret) };
      if !push_any(&mut bar, &mut orig) {
         unsafe { ptr::write(sret, orig) };
         return;
      }
      write_any(push_div(row, bar), sret);
   }

   static PRESS_VTBL: RcFnVtbl = RcFnVtbl {
      drop_in_place: ptr::null(),
      size:          size_of::<u64>(),
      align:         align_of::<u64>(),
      call_once:     press as *const c_void,
      call_mut:      press as *const c_void,
      call:          press as *const c_void,
      extra:         ptr::null(),
   };

   unsafe extern "C" fn press(
      id: *const u64,
      _event: *const c_void,
      _window: *mut c_void,
      _app: *mut c_void,
   ) {
      if id.is_null() {
         return;
      }
      let id = unsafe { *id };
      let _ = worker().send(id);
   }

   fn worker() -> &'static mpsc::Sender<u64> {
      static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();
      WORKER.get_or_init(|| {
         let (tx, rx) = mpsc::channel::<u64>();
         let _ = std::thread::Builder::new()
            .name("velacord-composer".to_owned())
            .spawn(move || {
               while let Ok(id) = rx.recv() {
                  if id & OWNED != 0 {
                     imports::pressed(id);
                  } else if let Some(engine) = phoenix_runtime::engine() {
                     js::ui::press_composer_button(&engine, id);
                  }
               }
            });
         tx
      })
   }
}
