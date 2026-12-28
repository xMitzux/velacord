use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_sigs::locate::{
   hosted::{
      Chooser,
      badge::{
         TextBadge,
         text_badge,
      },
      checkbox::{
         self,
         Checkbox,
      },
      progress::{
         self,
         Progress,
      },
      radio::{
         self,
         Radio,
      },
      segmented,
      slider::{
         self,
         MARK_LABEL,
         MARK_SIZE,
         MARK_VALUE,
         Slider,
         StateLayout,
      },
   },
   parts::NamedId,
};

use super::{
   raw::{
      ElementIdBuf,
      Handler,
      RawAnyElement,
      RcFnVtbl,
      SharedString,
      intern_str,
   },
   select::{
      Raw,
      finished,
      owned_text,
   },
   toolkit::{
      Make1,
      Make2,
      Make3,
      Widget,
      host_alloc,
      toolkit,
   },
};
use crate::{
   detour::function_at,
   host::Parts,
   located::{
      LazyIndex,
      get,
   },
};

type Text = *const u8;
type NewProgress =
   unsafe extern "C" fn(*mut Raw, Text, usize, *mut SharedString, *const c_void) -> *mut Raw;
type NewCheckbox = unsafe extern "C" fn(*mut Raw, Text, usize, *mut SharedString, bool) -> *mut Raw;
type NewSegment = unsafe extern "C" fn(*mut u8, Text, usize, Text, usize) -> *mut u8;
type NewSliderState = unsafe extern "C" fn(*mut c_void, *mut c_void, *const f32) -> *mut c_void;

const WORD: usize = align_of::<usize>();

static SEGMENTED: OnceLock<Chooser> = OnceLock::new();
static PROGRESS: OnceLock<Progress> = OnceLock::new();
static RADIO: OnceLock<Radio> = OnceLock::new();
static CHECKBOX: OnceLock<Checkbox> = OnceLock::new();
static BADGE: OnceLock<TextBadge> = OnceLock::new();
static SLIDER: OnceLock<Slider> = OnceLock::new();

fn chooser_calls(chooser: &mut Chooser) -> Vec<&mut usize> {
   let own = [&mut chooser.option.make, &mut chooser.choose];
   chooser.element.calls().into_iter().chain(own).collect()
}

pub fn locate(ix: &LazyIndex<'_>) {
   const WITHOUT: &str = "pages do without it";
   Widget {
      name:     "SegmentedControl",
      without:  WITHOUT,
      size:     |found: &Chooser| found.element.bytes,
      builders: chooser_calls,
   }
   .keep(
      &SEGMENTED,
      get("hosted::segmented", || segmented::segmented(ix)),
   );
   Widget {
      name:     "ProgressBar",
      without:  WITHOUT,
      size:     |found: &Progress| found.element.bytes,
      builders: |found| found.element.calls().into(),
   }
   .keep(
      &PROGRESS,
      get("hosted::progress", || progress::progress(ix)),
   );
   let radio = get("hosted::radio", || radio::radio(ix)).and_then(|found| {
      let id = found.as_ref().map_or(0, |found| found.id_bytes);
      if id > size_of::<ElementIdBuf>() {
         return Err(format!("RadioGroup takes a {id:#x}-byte ElementId"));
      }
      Ok(found)
   });
   Widget {
      name:     "RadioGroup",
      without:  WITHOUT,
      size:     |found: &Radio| found.chooser.element.bytes,
      builders: |found| chooser_calls(&mut found.chooser),
   }
   .keep(&RADIO, radio);
   Widget {
      name:     "Checkbox",
      without:  WITHOUT,
      size:     |found: &Checkbox| found.element.bytes,
      builders: |found| found.element.calls().into(),
   }
   .keep(
      &CHECKBOX,
      get("hosted::checkbox", || checkbox::checkbox(ix)),
   );
   Widget {
      name:     "TextBadge",
      without:  WITHOUT,
      size:     |found: &TextBadge| found.element.bytes,
      builders: |found| found.element.calls().into(),
   }
   .keep(&BADGE, get("hosted::badge", || text_badge(ix)));
   Widget {
      name:     "Slider",
      without:  WITHOUT,
      size:     |found: &Slider| found.element.bytes,
      builders: |found| {
         let state = &mut found.state.make;
         found.element.calls().into_iter().chain([state]).collect()
      },
   }
   .keep(&SLIDER, get("hosted::slider", || slider::slider(ix)));
}

pub fn has_segmented() -> bool {
   SEGMENTED.get().is_some()
}

pub fn has_progress() -> bool {
   PROGRESS.get().is_some()
}

pub fn has_radio() -> bool {
   RADIO.get().is_some()
}

pub fn has_checkbox() -> bool {
   CHECKBOX.get().is_some()
}

pub fn has_badge() -> bool {
   BADGE.get().is_some()
}

pub fn has_slider() -> bool {
   SLIDER.get().is_some()
}

fn list_of<T>(
   items: &[T],
   bytes: usize,
   mut write: impl FnMut(*mut u8, usize, &T) -> Option<()>,
) -> Option<Parts> {
   if items.is_empty() {
      return Some(Parts::empty(WORD));
   }
   let block = host_alloc(items.len().checked_mul(bytes)?, WORD)?;
   for (at, item) in items.iter().enumerate() {
      write(block.wrapping_add(at * bytes), at, item)?;
   }
   Some(Parts {
      cap: items.len(),
      ptr: block.expose_provenance(),
      len: items.len(),
   })
}

pub fn segmented(
   id: &str,
   labels: &[&str],
   chosen: Option<usize>,
   on_change: *const RcFnVtbl,
   value: u64,
) -> Option<RawAnyElement> {
   let (kit, found) = (toolkit()?, SEGMENTED.get()?);
   let new: Make2<Raw, Text, usize> = function_at(found.element.make);
   let new_option: NewSegment = function_at(found.option.make);
   let choose: Make3<Raw, *mut Raw, Text, usize> = function_at(found.choose);
   let key = |at: usize| intern_str(&at.to_string());
   let options = list_of(labels, found.option.bytes, |place, at, label| {
      let (key, label) = (key(at), intern_str(label));
      unsafe { new_option(place, key.as_ptr(), key.len(), label.as_ptr(), label.len()) };
      Some(())
   })?;
   let id = intern_str(id);
   let mut control = Raw::built(|out| unsafe { new(out, id.as_ptr(), id.len()) });
   control.put(found.options, options);
   if let Some(at) = chosen {
      let key = key(at);
      control = Raw::built(|out| unsafe { choose(out, &raw mut control, key.as_ptr(), key.len()) });
   }
   control.put(found.changed, Handler::new(kit, on_change, value));
   Some(finished(kit, found.element.finish, control))
}

pub fn radio(
   name: &'static str,
   key: u64,
   labels: &[&str],
   chosen: Option<usize>,
   on_change: *const RcFnVtbl,
   value: u64,
) -> Option<RawAnyElement> {
   let (kit, found) = (toolkit()?, RADIO.get()?);
   let new: Make1<Raw, *mut ElementIdBuf> = function_at(found.chooser.element.make);
   let new_option: Make2<u8, *mut Parts, *mut Parts> = function_at(found.chooser.option.make);
   let choose: Make2<Raw, *mut Raw, *mut Parts> = function_at(found.chooser.choose);
   let options = list_of(labels, found.chooser.option.bytes, |place, at, label| {
      let mut key = owned_text(&at.to_string())?;
      let mut label = owned_text(label)?;
      unsafe { new_option(place, &raw mut key, &raw mut label) };
      Some(())
   })?;
   let mut id = ElementIdBuf::zeroed();
   let NamedId {
      id: at,
      name: name_at,
   } = found.id;
   id.put(at.kind.at, at.kind.value);
   id.put(at.key, key);
   id.put(name_at, SharedString::from_static(name));
   let mut control = Raw::built(|out| unsafe { new(out, &raw mut id) });
   control.put(found.chooser.options, options);
   if let Some(at) = chosen {
      let mut key = owned_text(&at.to_string())?;
      control = Raw::built(|out| unsafe { choose(out, &raw mut control, &raw mut key) });
   }
   control.put(found.chooser.changed, Handler::new(kit, on_change, value));
   Some(finished(kit, found.chooser.element.finish, control))
}

pub fn checkbox(
   id: &str,
   label: &str,
   checked: bool,
   on_change: *const RcFnVtbl,
   value: u64,
) -> Option<RawAnyElement> {
   const SHOWN: u8 = 1;
   let (kit, found) = (toolkit()?, CHECKBOX.get()?);
   let new: NewCheckbox = function_at(found.element.make);
   let id = intern_str(id);
   let mut label = SharedString::from_str(label);
   let mut control =
      Raw::built(|out| unsafe { new(out, id.as_ptr(), id.len(), &raw mut label, checked) });
   control.put(found.shown, SHOWN);
   control.put(found.changed, Handler::new(kit, on_change, value));
   Some(finished(kit, found.element.finish, control))
}

pub fn badge(text: &str, rgba: Option<u32>) -> Option<RawAnyElement> {
   const GIVEN: u32 = 1;
   let (kit, found) = (toolkit()?, BADGE.get()?);
   let new: Make1<Raw, *mut SharedString> = function_at(found.element.make);
   let mut text = SharedString::from_str(text);
   let mut control = Raw::built(|out| unsafe { new(out, &raw mut text) });
   if let Some(rgba) = rgba {
      control.put(found.background, [GIVEN, rgba]);
   }
   Some(finished(kit, found.element.finish, control))
}

pub fn progress(id: &str, value: f32, label: &str) -> Option<RawAnyElement> {
   const IN_DIALOGS: u8 = 1;
   let (kit, found) = (toolkit()?, PROGRESS.get()?);
   let new: NewProgress = function_at(found.element.make);
   let id = intern_str(id);
   let mut label = SharedString::from_str(label);
   let mut control =
      Raw::built(|out| unsafe { new(out, id.as_ptr(), id.len(), &raw mut label, kit.caller()) });
   for (at, number) in [(found.least, 0.0), (found.most, 1.0), (found.value, value)] {
      control.put::<f32>(at, number);
   }
   control.put(found.scale, IN_DIALOGS);
   Some(finished(kit, found.element.finish, control))
}

pub fn slider_state() -> Option<StateLayout> {
   SLIDER.get().map(|found| found.state.places)
}

pub unsafe fn new_slider_state(out: *mut c_void, app: *mut c_void, value: f32) -> bool {
   let Some(found) = SLIDER.get() else {
      return false;
   };
   let new: NewSliderState = function_at(found.state.make);
   unsafe { new(out, app, &raw const value) };
   true
}

pub unsafe fn slider(
   id: &str,
   state: *const c_void,
   marks: &[(f32, Option<&str>)],
) -> Option<RawAnyElement> {
   const NO_LABEL: u8 = 0xFF;
   let (kit, found) = (toolkit()?, SLIDER.get()?);
   let new: Make3<Raw, Text, usize, *const c_void> = function_at(found.element.make);
   let ticks = list_of(marks, MARK_SIZE, |place, _, &(value, label)| {
      let at = place.wrapping_add(MARK_LABEL);
      unsafe {
         match label {
            Some(label) => {
               at.cast::<SharedString>()
                  .write_unaligned(SharedString::from_str(label));
            },
            None => at.write(NO_LABEL),
         }
         place
            .wrapping_add(MARK_VALUE)
            .cast::<f32>()
            .write_unaligned(value);
      }
      Some(())
   })?;
   let id = intern_str(id);
   let mut control = Raw::built(|out| unsafe { new(out, id.as_ptr(), id.len(), state) });
   control.put(found.marks, ticks);
   control.put(found.percent, false);
   control.put(
      found.no_bubble,
      marks.iter().any(|(_, label)| label.is_some()),
   );
   Some(finished(kit, found.element.finish, control))
}
