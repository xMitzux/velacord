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
      X86_STUB,
      function_at,
      with_result_place,
   },
   gpui::{
      self,
      BareBox,
      BareButton,
      Handler,
      Make1,
      Make2,
      Make3,
      RawElement,
      Scratch,
      TextRef,
      callable,
      gpui_px,
      intern_str,
   },
   located::{
      LazyMap,
      SCALE_FADE,
   },
};

type RawWindow = Scratch<{ layout::SCRATCH_BYTES }>;
type RawScale = Scratch<{ layout::FADE_SPACE }>;

pub struct Windows(Modal);

pub static WINDOWS: OnceLock<Windows> = OnceLock::new();
pub static BOX_NAME_CALL: AtomicUsize = AtomicUsize::new(0);
static SCALE: OnceLock<ScaleFade> = OnceLock::new();

impl Windows {
   pub fn new(mut found: Modal) -> Result<Self, &'static str> {
      BOX_NAME_CALL.store(found.name_div, Ordering::Release);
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

   pub fn identified(&self, mut div: BareBox, id: &str) -> BareBox {
      let name: Make3<BareBox, *mut BareBox, *const u8, usize> = function_at(self.0.name_div);
      let id = intern_str(id);
      BareBox::built(|out| unsafe { name(out, &raw mut div, id.as_ptr(), id.len()) })
   }

   pub fn build(&self, dialog: Dialog<'_>, runs_on_close: Handler) -> RawElement {
      let Self(found) = self;
      let new: Make1<RawWindow, *const TextRef> = function_at(found.window.make);
      let hold: Make2<RawWindow, *mut RawWindow, *mut BareBox> = function_at(found.window.hold);
      let add: Make2<RawWindow, *mut RawWindow, *mut BareButton> = function_at(found.window.add);
      let finish: Make1<RawElement, *mut RawWindow> = function_at(found.window.finish);
      let Dialog {
         title,
         subtitle,
         size,
         mut body,
         footer,
      } = dialog;
      let title = TextRef::from_str(title);
      let mut window = RawWindow::built(|out| unsafe { new(out, &raw const title) });
      window.put(found.places.scale, size.scale());
      if let Some(subtitle) = subtitle {
         window.put(found.places.subtitle, TextRef::from_str(subtitle));
      }
      window.put(found.places.closed, runs_on_close);
      let window = RawWindow::built(|out| unsafe { hold(out, &raw mut window, &raw mut body) });
      let mut window = footer.into_iter().fold(window, |mut window, mut button| {
         RawWindow::built(|out| unsafe { add(out, &raw mut window, &raw mut button) })
      });
      RawElement::built(|out| unsafe { finish(out, &raw mut window) })
   }
}

pub fn scales() -> bool {
   SCALE.get().is_some()
}

pub fn scaled(window: RawElement, progress: f32, number: u64) -> RawElement {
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
      TextRef::from_static("velacord-modal-scale"),
   );
   let caller = found
      .caller
      .map_or(ptr::null(), ptr::with_exposed_provenance::<u8>);
   let finish: Make2<RawElement, *mut RawScale, *const u8> = function_at(found.finish);
   RawElement::built(|out| unsafe { finish(out, &raw mut raw, caller) })
}

pub fn find_scale(ix: &LazyMap<'_>) {
   if X86_STUB {
      return;
   }
   let wrapped = |found: ScaleFade| -> Found<ScaleFade> {
      Ok(ScaleFade {
         finish: with_result_place(found.finish)?,
         ..found
      })
   };
   match SCALE_FADE.get(ix).and_then(wrapped) {
      Ok(found) => {
         log::info!("windows: ScaleFade at {:x?}", found.layout);
         SCALE.get_or_init(|| found);
      },
      Err(err) => log::info!("windows: no ScaleFade ({err}), only opacity fades"),
   }
}

#[cfg(x86_desktop)]
pub fn can_set_box_name() -> bool {
   WINDOWS.get().is_some()
}

#[cfg(x86_desktop)]
pub fn set_box_name(div: &mut BareBox, id: &str) -> bool {
   let windows = WINDOWS.get();
   if let Some(windows) = windows {
      *div = windows.identified(mem::replace(div, BareBox::zeroed()), id);
   }
   windows.is_some()
}

pub fn sideways(id: &str, width: f32, height: f32) -> Option<BareBox> {
   let windows = WINDOWS.get()?;
   let row = windows.identified(gpui::line_up(0.0, false)?, id);
   Some(row.styled(|s| {
      s.size([width, height].map(gpui_px));
      s.set(s.at.overflow.x, SCROLL);
   }))
}
