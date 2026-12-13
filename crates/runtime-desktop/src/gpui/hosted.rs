use std::{
   ffi::c_void,
   mem::MaybeUninit,
   sync::OnceLock,
};

use phoenix_sigs::{
   layout,
   locate::hosted::{
      badge::{
         self,
         TextBadge,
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
      segmented::{
         self,
         Segmented,
      },
      slider::{
         self,
         Slider,
         StateLayout,
      },
   },
};

use super::{
   ElementIdBuf,
   RawAnyElement,
   RcFnVtbl,
   SYMBOLS,
   SharedString,
   Scratch,
   alloc_rc_u64,
   host_alloc,
   intern,
};
use crate::sret_wrap;

type Raw = Scratch<{ layout::SCRATCH_CAP }>;
type RawVec = [usize; 3];

type NewFn = unsafe extern "C" fn(*mut Raw, *const u8, usize) -> *mut Raw;
type OptionNewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, *const u8, usize) -> *mut u8;
type StrSetterFn = unsafe extern "C" fn(*mut Raw, *mut Raw, *const u8, usize) -> *mut Raw;
type IntoAnyFn =
   unsafe extern "C" fn(*mut RawAnyElement, *mut Raw, *const c_void) -> *mut RawAnyElement;

struct SegmentedSymbols {
   new:         NewFn,
   option_new:  OptionNewFn,
   value:       StrSetterFn,
   into_any:    IntoAnyFn,
   options:     usize,
   option_size: usize,
   on_change:   usize,
}

static SEGMENTED: OnceLock<SegmentedSymbols> = OnceLock::new();

type ProgressNewFn =
   unsafe extern "C" fn(*mut Raw, *const u8, usize, *mut SharedString, *const c_void) -> *mut Raw;

struct ProgressSymbols {
   new:          ProgressNewFn,
   into_any:     IntoAnyFn,
   value:        usize,
   min:          usize,
   max:          usize,
   size_variant: usize,
}

static PROGRESS: OnceLock<ProgressSymbols> = OnceLock::new();

const DIALOG_BAR: u8 = 1;

type RadioNewFn = unsafe extern "C" fn(*mut Raw, *mut ElementIdBuf) -> *mut Raw;
type RadioOptionNewFn = unsafe extern "C" fn(*mut u8, *mut RawVec, *mut RawVec) -> *mut u8;
type RadioValueFn = unsafe extern "C" fn(*mut Raw, *mut Raw, *mut RawVec) -> *mut Raw;

struct RadioSymbols {
   id:          radio::IdLayout,
   new:         RadioNewFn,
   option_new:  RadioOptionNewFn,
   value:       RadioValueFn,
   into_any:    IntoAnyFn,
   options:     usize,
   option_size: usize,
   on_change:   usize,
}

static RADIO: OnceLock<RadioSymbols> = OnceLock::new();

type CheckboxNewFn =
   unsafe extern "C" fn(*mut Raw, *const u8, usize, *mut SharedString, bool) -> *mut Raw;

struct CheckboxSymbols {
   new:       CheckboxNewFn,
   into_any:  IntoAnyFn,
   on_change: usize,
   flag:      usize,
}

static CHECKBOX: OnceLock<CheckboxSymbols> = OnceLock::new();

type BadgeNewFn = unsafe extern "C" fn(*mut Raw, *mut SharedString) -> *mut Raw;

struct BadgeSymbols {
   new:        BadgeNewFn,
   into_any:   IntoAnyFn,
   background: usize,
}

static BADGE: OnceLock<BadgeSymbols> = OnceLock::new();

type SliderNewFn = unsafe extern "C" fn(*mut Raw, *const u8, usize, *const c_void) -> *mut Raw;
type SliderStateNewFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *const f32) -> *mut c_void;

struct SliderSymbols {
   new:       SliderNewFn,
   into_any:  IntoAnyFn,
   state_new: SliderStateNewFn,
   marks:     usize,
   percent:   usize,
   no_bubble: usize,
   state:     StateLayout,
}

static SLIDER: OnceLock<SliderSymbols> = OnceLock::new();

pub fn locate(ix: &crate::located::LazyIndex<'_>) {
   locate_segmented(ix);
   locate_progress(ix);
   locate_radio(ix);
   locate_checkbox(ix);
   locate_badge(ix);
   locate_slider(ix);
}

fn locate_slider(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::slider", || slider::slider(ix)).and_then(|found| {
      found
         .map(|s| {
            Ok(Slider {
               new: sret_wrap(s.new)?,
               into_any: sret_wrap(s.into_any)?,
               state_new: sret_wrap(s.state_new)?,
               ..s
            })
         })
         .transpose()
   });
   let Some(found) = usable("Slider", located, |found| found.size) else {
      return;
   };
   let symbols = unsafe {
      SliderSymbols {
         new:       std::mem::transmute::<usize, SliderNewFn>(found.new),
         into_any:  std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         state_new: std::mem::transmute::<usize, SliderStateNewFn>(found.state_new),
         marks:     found.marks,
         percent:   found.percent,
         no_bubble: found.no_bubble,
         state:     found.state,
      }
   };
   let _ = SLIDER.set(symbols);
   log::info!("desktop gpui: resolved Slider builders {found:x?}");
}

pub fn has_slider() -> bool {
   SLIDER.get().is_some()
}

pub fn slider_state() -> Option<StateLayout> {
   SLIDER.get().map(|found| found.state)
}

pub unsafe fn new_slider_state(out: *mut c_void, app: *mut c_void, value: f32) -> bool {
   let Some(found) = SLIDER.get() else {
      return false;
   };
   unsafe { (found.state_new)(out, app, &raw const value) };
   true
}

pub unsafe fn slider(
   id: &str,
   state: *const c_void,
   marks: &[(f32, Option<&str>)],
) -> Option<RawAnyElement> {
   let found = SLIDER.get()?;
   let sym = SYMBOLS.get()?;
   let id = intern(id);
   let ticks: RawVec = if marks.is_empty() {
      [0, 8, 0]
   } else {
      let buf = host_alloc(marks.len() * slider::MARK_SIZE, 8)?;
      for (at, &(value, label)) in marks.iter().enumerate() {
         let mark = buf.wrapping_add(at * slider::MARK_SIZE);
         unsafe {
            match label {
               Some(label) => {
                  mark
                     .add(slider::MARK_LABEL)
                     .cast::<SharedString>()
                     .write_unaligned(SharedString::from_str(label));
               },
               None => mark.add(slider::MARK_LABEL).write(0xFF),
            }
            mark
               .add(slider::MARK_VALUE)
               .cast::<f32>()
               .write_unaligned(value);
         }
      }
      [marks.len(), buf as usize, marks.len()]
   };
   let mut raw = Raw::zeroed();
   unsafe { (found.new)(&raw mut raw, id.as_ptr(), id.len(), state) };
   raw.put(found.marks, ticks);
   raw.put(found.percent, false);
   raw.put(
      found.no_bubble,
      marks.iter().any(|(_, label)| label.is_some()),
   );
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (found.into_any)(out.as_mut_ptr(), &raw mut raw, sym.caller_loc);
      Some(out.assume_init())
   }
}

fn locate_checkbox(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::checkbox", || checkbox::checkbox(ix))
      .and_then(|found| {
         found
            .map(|c| {
               Ok(Checkbox {
                  new: sret_wrap(c.new)?,
                  into_any: sret_wrap(c.into_any)?,
                  ..c
               })
            })
            .transpose()
      });
   let Some(found) = usable("Checkbox", located, |found| found.size) else {
      return;
   };
   let symbols = unsafe {
      CheckboxSymbols {
         new:       std::mem::transmute::<usize, CheckboxNewFn>(found.new),
         into_any:  std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         on_change: found.on_change,
         flag:      found.flag,
      }
   };
   let _ = CHECKBOX.set(symbols);
   log::info!("desktop gpui: resolved Checkbox builders {found:x?}");
}

pub fn has_checkbox() -> bool {
   CHECKBOX.get().is_some()
}

pub fn checkbox(
   id: &str,
   label: &str,
   checked: bool,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawAnyElement> {
   let boxed = CHECKBOX.get()?;
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   let id = intern(id);
   let mut label = SharedString::from_str(label);
   let mut raw = Raw::zeroed();
   unsafe { (boxed.new)(&raw mut raw, id.as_ptr(), id.len(), &raw mut label, checked) };
   raw.put(boxed.flag, 1u8);
   raw.put(boxed.on_change, rc_ptr);
   raw.put(boxed.on_change + 8, vtbl);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (boxed.into_any)(out.as_mut_ptr(), &raw mut raw, sym.caller_loc);
      Some(out.assume_init())
   }
}

fn locate_badge(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::badge", || badge::text_badge(ix)).and_then(|found| {
      found
         .map(|b| {
            Ok(TextBadge {
               new: sret_wrap(b.new)?,
               into_any: sret_wrap(b.into_any)?,
               ..b
            })
         })
         .transpose()
   });
   let Some(found) = usable("TextBadge", located, |found| found.size) else {
      return;
   };
   let symbols = unsafe {
      BadgeSymbols {
         new:        std::mem::transmute::<usize, BadgeNewFn>(found.new),
         into_any:   std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         background: found.background,
      }
   };
   let _ = BADGE.set(symbols);
   log::info!("desktop gpui: resolved TextBadge builders {found:x?}");
}

pub fn has_badge() -> bool {
   BADGE.get().is_some()
}

pub fn badge(text: &str, rgba: Option<u32>) -> Option<RawAnyElement> {
   let badge = BADGE.get()?;
   let sym = SYMBOLS.get()?;
   let mut text = SharedString::from_str(text);
   let mut raw = Raw::zeroed();
   unsafe { (badge.new)(&raw mut raw, &raw mut text) };
   if let Some(rgba) = rgba {
      raw.put(badge.background, 1u32);
      raw.put(badge.background + 4, rgba);
   }
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (badge.into_any)(out.as_mut_ptr(), &raw mut raw, sym.caller_loc);
      Some(out.assume_init())
   }
}

fn usable<T>(what: &str, found: Result<Option<T>, String>, size: impl Fn(&T) -> usize) -> Option<T> {
   match found {
      Ok(Some(found)) if size(&found) <= layout::SCRATCH_CAP => Some(found),
      Ok(Some(found)) => {
         log::warn!("desktop gpui: {what} is {:#x} bytes", size(&found));
         None
      },
      Ok(None) => {
         log::info!("desktop gpui: this build has no {what} to build");
         None
      },
      Err(err) => {
         log::warn!("desktop gpui: {err}, no {what}");
         None
      },
   }
}

fn locate_progress(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::progress", || progress::progress(ix))
      .and_then(|found| {
         found
            .map(|p| {
               Ok(Progress {
                  new: sret_wrap(p.new)?,
                  into_any: sret_wrap(p.into_any)?,
                  ..p
               })
            })
            .transpose()
      });
   let Some(found) = usable("ProgressBar", located, |found| found.size) else {
      return;
   };
   let symbols = unsafe {
      ProgressSymbols {
         new:          std::mem::transmute::<usize, ProgressNewFn>(found.new),
         into_any:     std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         value:        found.value,
         min:          found.min,
         max:          found.max,
         size_variant: found.size_variant,
      }
   };
   let _ = PROGRESS.set(symbols);
   log::info!("desktop gpui: resolved ProgressBar builders {found:x?}");
}

fn locate_radio(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::radio", || radio::radio(ix)).and_then(|found| {
      found
         .map(|r| {
            Ok(Radio {
               new: sret_wrap(r.new)?,
               option_new: sret_wrap(r.option_new)?,
               value: sret_wrap(r.value)?,
               into_any: sret_wrap(r.into_any)?,
               ..r
            })
         })
         .transpose()
   });
   let Some(found) = usable("RadioGroup", located, |found| found.size) else {
      return;
   };
   if found.id_size > size_of::<ElementIdBuf>() {
      log::warn!("desktop gpui: RadioGroup takes a {:#x}-byte ElementId", found.id_size);
      return;
   }
   let symbols = unsafe {
      RadioSymbols {
         id:          found.id,
         new:         std::mem::transmute::<usize, RadioNewFn>(found.new),
         option_new:  std::mem::transmute::<usize, RadioOptionNewFn>(found.option_new),
         value:       std::mem::transmute::<usize, RadioValueFn>(found.value),
         into_any:    std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         options:     found.options,
         option_size: found.option_size,
         on_change:   found.on_change,
      }
   };
   let _ = RADIO.set(symbols);
   log::info!("desktop gpui: resolved RadioGroup builders {found:x?}");
}

pub fn has_radio() -> bool {
   RADIO.get().is_some()
}

fn host_string(text: &str) -> Option<RawVec> {
   if text.is_empty() {
      return Some([0, 1, 0]);
   }
   let buf = host_alloc(text.len(), 1)?;
   unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
   Some([text.len(), buf as usize, text.len()])
}

pub fn radio(
   name: &'static str,
   key: u64,
   labels: &[&str],
   chosen: Option<usize>,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawAnyElement> {
   let group = RADIO.get()?;
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   let options: RawVec = if labels.is_empty() {
      [0, 8, 0]
   } else {
      let buf = host_alloc(labels.len() * group.option_size, 8)?;
      for (at, label) in labels.iter().enumerate() {
         let mut value = host_string(&at.to_string())?;
         let mut label = host_string(label)?;
         unsafe {
            (group.option_new)(buf.add(at * group.option_size), &raw mut value, &raw mut label);
         }
      }
      [labels.len(), buf as usize, labels.len()]
   };
   let mut a = Raw::zeroed();
   let mut b = Raw::zeroed();
   let mut id = ElementIdBuf::zeroed();
   id.put(group.id.tag_at, group.id.tag);
   id.put(group.id.key, key);
   id.put(group.id.name, SharedString::from_static(name));
   let control = unsafe {
      (group.new)(&raw mut a, &raw mut id);
      a.put(group.options, options);
      match chosen {
         Some(at) => {
            let mut value = host_string(&at.to_string())?;
            (group.value)(&raw mut b, &raw mut a, &raw mut value);
            &mut b
         },
         None => &mut a,
      }
   };
   control.put(group.on_change, rc_ptr);
   control.put(group.on_change + 8, vtbl);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (group.into_any)(out.as_mut_ptr(), control, sym.caller_loc);
      Some(out.assume_init())
   }
}

pub fn has_progress() -> bool {
   PROGRESS.get().is_some()
}

pub fn progress(id: &str, value: f32, label: &str) -> Option<RawAnyElement> {
   let bar = PROGRESS.get()?;
   let sym = SYMBOLS.get()?;
   let id = intern(id);
   let mut label = SharedString::from_str(label);
   let mut raw = Raw::zeroed();
   unsafe { (bar.new)(&raw mut raw, id.as_ptr(), id.len(), &raw mut label, sym.caller_loc) };
   raw.put(bar.min, 0.0_f32);
   raw.put(bar.max, 1.0_f32);
   raw.put(bar.value, value);
   raw.put(bar.size_variant, DIALOG_BAR);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (bar.into_any)(out.as_mut_ptr(), &raw mut raw, sym.caller_loc);
      Some(out.assume_init())
   }
}

fn locate_segmented(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::segmented", || segmented::segmented(ix))
      .and_then(|found| {
         found
            .map(|s| {
               Ok(Segmented {
                  new: sret_wrap(s.new)?,
                  option_new: sret_wrap(s.option_new)?,
                  value: sret_wrap(s.value)?,
                  into_any: sret_wrap(s.into_any)?,
                  ..s
               })
            })
            .transpose()
      });
   let Some(found) = usable("SegmentedControl", located, |found| found.size) else {
      return;
   };
   let symbols = unsafe {
      SegmentedSymbols {
         new:         std::mem::transmute::<usize, NewFn>(found.new),
         option_new:  std::mem::transmute::<usize, OptionNewFn>(found.option_new),
         value:       std::mem::transmute::<usize, StrSetterFn>(found.value),
         into_any:    std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         options:     found.options,
         option_size: found.option_size,
         on_change:   found.on_change,
      }
   };
   let _ = SEGMENTED.set(symbols);
   log::info!("desktop gpui: resolved SegmentedControl builders {found:x?}");
}

pub fn has_segmented() -> bool {
   SEGMENTED.get().is_some()
}

pub fn segmented(
   id: &str,
   labels: &[&str],
   chosen: Option<usize>,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawAnyElement> {
   let seg = SEGMENTED.get()?;
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   let id = intern(id);
   let options: RawVec = if labels.is_empty() {
      [0, 8, 0]
   } else {
      let buf = host_alloc(labels.len() * seg.option_size, 8)?;
      for (at, label) in labels.iter().enumerate() {
         let value = intern(&at.to_string());
         let label = intern(label);
         unsafe {
            (seg.option_new)(
               buf.add(at * seg.option_size),
               value.as_ptr(),
               value.len(),
               label.as_ptr(),
               label.len(),
            );
         }
      }
      [labels.len(), buf as usize, labels.len()]
   };
   let mut a = Raw::zeroed();
   let mut b = Raw::zeroed();
   let control = unsafe {
      (seg.new)(&raw mut a, id.as_ptr(), id.len());
      a.put(seg.options, options);
      match chosen {
         Some(at) => {
            let value = intern(&at.to_string());
            (seg.value)(&raw mut b, &raw mut a, value.as_ptr(), value.len());
            &mut b
         },
         None => &mut a,
      }
   };
   control.put(seg.on_change, rc_ptr);
   control.put(seg.on_change + 8, vtbl);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (seg.into_any)(out.as_mut_ptr(), control, sym.caller_loc);
      Some(out.assume_init())
   }
}
