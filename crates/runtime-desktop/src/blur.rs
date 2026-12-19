use std::{
   mem::MaybeUninit,
   sync::OnceLock,
};

use phoenix_sigs::{
   layout,
   locate::blur::{
      EffectedLayout,
      PRESETS,
      Preset,
      Scope,
   },
};

use crate::{
   gpui::{
      RawAnyElement,
      Scratch,
   },
   located::LazyIndex,
   sret_wrap,
};

type RawEffected = Scratch<{ layout::EFFECTED_CAP }>;
type IntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut RawEffected) -> *mut RawAnyElement;
type ScopeFn = unsafe extern "C" fn() -> *const [u8; 16];

enum ScopeAt {
   Getter(ScopeFn),
   #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
   Thread(isize),
}

impl ScopeAt {
   unsafe fn read(&self) -> [u8; 16] {
      match self {
         Self::Getter(getter) => unsafe { getter().read_unaligned() },
         #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
         Self::Thread(offset) => {
            let thread: *const u8;
            unsafe {
               std::arch::asm!(
                  "mov {}, fs:[0]",
                  out(reg) thread,
                  options(nostack, preserves_flags, readonly)
               );
               thread.offset(*offset).cast::<[u8; 16]>().read_unaligned()
            }
         },
      }
   }
}

struct Symbols {
   into_any: IntoAnyFn,
   scope:    ScopeAt,
   layout:   EffectedLayout,
   presets:  [Option<Preset>; PRESETS],
}

static SYMBOLS: OnceLock<Symbols> = OnceLock::new();

pub fn install(ix: &LazyIndex<'_>) {
   if SYMBOLS.get().is_some() {
      return;
   }
   let found = match crate::located::BLUR.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("blur: {err}, blurred elements stay sharp");
         return;
      },
   };
   if found.layout.size > layout::EFFECTED_CAP {
      log::warn!(
         "blur: Effected is {:#x} bytes, over {:#x}",
         found.layout.size,
         layout::EFFECTED_CAP
      );
      return;
   }
   let into_any = match sret_wrap(found.into_any) {
      Ok(into_any) => into_any,
      Err(err) => {
         log::warn!("blur: {err}");
         return;
      },
   };
   let scope = match found.scope {
      Scope::Getter(getter) => {
         ScopeAt::Getter(unsafe { std::mem::transmute::<usize, ScopeFn>(getter) })
      },
      #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
      Scope::Thread(offset) => {
         let Ok(offset) = isize::try_from(offset) else {
            log::warn!("blur: the scope is {offset:#x} from the thread");
            return;
         };
         ScopeAt::Thread(offset)
      },
      #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
      Scope::Thread(offset) => {
         log::warn!("blur: the scope is {offset:#x} from the thread, which is only read on Linux");
         return;
      },
   };
   let symbols = unsafe {
      Symbols {
         into_any: std::mem::transmute::<usize, IntoAnyFn>(into_any),
         scope,
         layout: found.layout,
         presets: found.presets,
      }
   };
   let _ = SYMBOLS.set(symbols);
   log::info!("blur: resolved Effected {found:x?}");
}

pub fn ready() -> bool {
   SYMBOLS.get().is_some()
}

pub fn blur_any(element: RawAnyElement, radius_px: f32) -> Result<RawAnyElement, RawAnyElement> {
   effected(element, radius_px, 0.0)
}

pub fn backdrop_any(element: RawAnyElement, radius_px: f32) -> Result<RawAnyElement, RawAnyElement> {
   effected(element, 0.0, radius_px)
}

fn effected(element: RawAnyElement, blur_px: f32, backdrop_px: f32) -> Result<RawAnyElement, RawAnyElement> {
   let radius_px = blur_px.max(backdrop_px);
   let Some(symbols) = SYMBOLS.get() else {
      return Err(element);
   };
   if !radius_px.is_finite() || radius_px <= 0.0 {
      return Err(element);
   }
   let at = &symbols.layout;
   let mut raw = RawEffected::zeroed();
   for preset in symbols.presets.iter().flatten() {
      for (offset, byte) in preset
         .value
         .to_le_bytes()
         .into_iter()
         .take(preset.size)
         .enumerate()
      {
         raw.put(preset.at + offset, byte);
      }
   }
   let scope = unsafe { symbols.scope.read() };
   raw.put(at.scope, scope);
   raw.put(at.mask, u64::MAX);
   raw.put(at.child, element);
   raw.put(at.opacity, 1.0f32);
   raw.put(at.blur, blur_px.max(0.0));
   raw.put(at.tint, [1.0f32, 1.0f32]);
   raw.put(at.backdrop, backdrop_px.max(0.0));
   raw.put(at.bleed, 0u8);
   let out = unsafe {
      let mut out = MaybeUninit::<RawAnyElement>::uninit();
      (symbols.into_any)(out.as_mut_ptr(), &raw mut raw);
      out.assume_init()
   };
   Ok(out)
}
