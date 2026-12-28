#[cfg(x86_desktop)] use std::mem;
use std::{
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_sigs::{
   Found,
   layout,
   locate::{
      modal::Modal,
      parts::NamedId,
      scale_fade::ScaleFade,
   },
};

use super::{
   parts::SCROLL,
   window::Dialog,
};
use crate::{
   detour::{
      X86_CODE,
      function_at,
      sret_wrap,
   },
   gpui::{
      self,
      Handler,
      Make1,
      Make2,
      Make3,
      RawAnyElement,
      RawButton,
      RawDiv,
      Scratch,
      SharedString,
      callable,
      gpui_px,
      intern_str,
   },
   located::{
      LazyIndex,
      SCALE_FADE,
   },
};

type RawWindow = Scratch<{ layout::SCRATCH_CAP }>;
type RawScale = Scratch<{ layout::SCALE_FADE_CAP }>;

pub struct Windows(Modal);

pub static WINDOWS: OnceLock<Windows> = OnceLock::new();
pub static DIV_ID: AtomicUsize = AtomicUsize::new(0);
static SCALE: OnceLock<ScaleFade> = OnceLock::new();

impl Windows {
   pub fn new(mut found: Modal) -> Result<Self, &'static str> {
      DIV_ID.store(found.name_div, Ordering::Release);
      callable([
         &mut found.window.make,
         &mut found.window.finish,
         &mut found.window.hold,
         &mut found.window.add,
         &mut found.name_div,
      ])?;
      Ok(Self(found))
   }

   pub const fn found(&self) -> &Modal {
      &self.0
   }

   pub fn identified(&self, mut div: RawDiv, id: &str) -> RawDiv {
      let name: Make3<RawDiv, *mut RawDiv, *const u8, usize> = function_at(self.0.name_div);
      let id = intern_str(id);
      RawDiv::built(|out| unsafe { name(out, &raw mut div, id.as_ptr(), id.len()) })
   }

   pub fn build(&self, dialog: Dialog<'_>, on_close: Handler) -> RawAnyElement {
      let Self(found) = self;
      let new: Make1<RawWindow, *const SharedString> = function_at(found.window.make);
      let hold: Make2<RawWindow, *mut RawWindow, *mut RawDiv> = function_at(found.window.hold);
      let add: Make2<RawWindow, *mut RawWindow, *mut RawButton> = function_at(found.window.add);
      let finish: Make1<RawAnyElement, *mut RawWindow> = function_at(found.window.finish);
      let Dialog {
         title,
         subtitle,
         size,
         mut body,
         footer,
      } = dialog;
      let title = SharedString::from_str(title);
      let mut window = RawWindow::built(|out| unsafe { new(out, &raw const title) });
      window.put(found.places.scale, size.scale());
      if let Some(subtitle) = subtitle {
         window.put(found.places.subtitle, SharedString::from_str(subtitle));
      }
      window.put(found.places.closed, on_close);
      let window = RawWindow::built(|out| unsafe { hold(out, &raw mut window, &raw mut body) });
      let mut window = footer.into_iter().fold(window, |mut window, mut button| {
         RawWindow::built(|out| unsafe { add(out, &raw mut window, &raw mut button) })
      });
      RawAnyElement::built(|out| unsafe { finish(out, &raw mut window) })
   }
}

pub fn scales() -> bool {
   SCALE.get().is_some()
}

pub fn scaled(window: RawAnyElement, progress: f32, number: u64) -> RawAnyElement {
   const START: f32 = 0.90;
   const NO_LABEL: u8 = 0xFF;
   const ON: u8 = 1;
   let Some(found) = SCALE.get() else {
      return window;
   };
   let at = &found.layout;
   let mut raw = RawScale::zeroed();
   raw.put(at.child, window);
   raw.put(at.progress, progress);
   raw.put(at.smallest, START);
   raw.put(at.opacity, [0.0_f32, 1.0]);
   raw.put(at.unlabeled, NO_LABEL);
   raw.put(at.origin, 0_u32);
   raw.put(at.fades, ON);
   if let Some(whole) = at.whole {
      raw.put(whole, ON);
   }
   let NamedId { id, name } = at.named;
   raw.put(at.id_at + id.kind.at, id.kind.value);
   raw.put(at.id_at + id.key, number);
   raw.put(
      at.id_at + name,
      SharedString::from_static("velacord-modal-scale"),
   );
   let caller = found
      .caller
      .map_or(ptr::null(), ptr::with_exposed_provenance::<u8>);
   let finish: Make2<RawAnyElement, *mut RawScale, *const u8> = function_at(found.finish);
   RawAnyElement::built(|out| unsafe { finish(out, &raw mut raw, caller) })
}

pub fn find_scale(ix: &LazyIndex<'_>) {
   if X86_CODE {
      return;
   }
   let wrapped = |found: ScaleFade| -> Found<ScaleFade> {
      Ok(ScaleFade {
         finish: sret_wrap(found.finish)?,
         ..found
      })
   };
   match SCALE_FADE.get(ix).and_then(wrapped) {
      Ok(found) => {
         log::info!("desktop modal: resolved ScaleFade {:x?}", found.layout);
         SCALE.get_or_init(|| found);
      },
      Err(err) => log::info!("desktop modal: ScaleFade unavailable ({err}), fading opacity"),
   }
}

#[cfg(x86_desktop)]
pub fn supports_div_id() -> bool {
   WINDOWS.get().is_some()
}

#[cfg(x86_desktop)]
pub fn set_div_id(div: &mut RawDiv, id: &str) -> bool {
   let windows = WINDOWS.get();
   if let Some(windows) = windows {
      *div = windows.identified(mem::replace(div, RawDiv::zeroed()), id);
   }
   windows.is_some()
}

pub fn sideways(id: &str, width: f32, height: f32) -> Option<RawDiv> {
   let windows = WINDOWS.get()?;
   let row = windows.identified(gpui::h_row(0.0, false)?, id);
   Some(row.styled(|s| {
      s.size([width, height].map(gpui_px));
      s.set(s.at.overflow.x, SCROLL);
   }))
}
