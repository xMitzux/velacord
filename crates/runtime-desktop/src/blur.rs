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
   detour::function_at,
   gpui::{
      RawElement,
      Scratch,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   with_result_place,
};

type RawEffected = Scratch<{ layout::EFFECTED_CAP }>;
type IntoAnyCall = unsafe extern "C" fn(*mut RawElement, *mut RawEffected) -> *mut RawElement;
type ScopeCall = unsafe extern "C" fn() -> *const [u8; 16];

enum ScopeAt {
   Getter(ScopeCall),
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

impl TryFrom<&Scope> for ScopeAt {
   type Error = String;

   fn try_from(found: &Scope) -> Result<Self, String> {
      match *found {
         Scope::Getter(getter) => Ok(Self::Getter(function_at(getter))),
         #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
         Scope::Thread(offset) => {
            isize::try_from(offset)
               .map(Self::Thread)
               .map_err(|_| format!("the scope is {offset:#x} from the thread"))
         },
         #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
         Scope::Thread(offset) => {
            Err(format!(
               "the scope is {offset:#x} from the thread, which is only read on Linux"
            ))
         },
      }
   }
}

struct Symbols {
   into_any: IntoAnyCall,
   scope:    ScopeAt,
   layout:   EffectedLayout,
   presets:  [Option<Preset>; PRESETS],
}

static SYMBOLS: OnceLock<Symbols> = OnceLock::new();

pub fn install(ix: &LazyMap<'_>) {
   if SYMBOLS.get().is_some() {
      return;
   }
   let found = located::BLUR.get(ix);
   let Some(found) = found.or_warn("blur", "blurred elements stay sharp") else {
      return;
   };
   if found.layout.size > layout::EFFECTED_CAP {
      log::warn!(
         "blur: Effected is {:#x} bytes, over {:#x}",
         found.layout.size,
         layout::EFFECTED_CAP
      );
      return;
   }
   let symbols = with_result_place(found.into_any)
      .map_err(str::to_owned)
      .and_then(|into_any| {
         Ok(Symbols {
            into_any: function_at(into_any),
            scope:    ScopeAt::try_from(&found.scope)?,
            layout:   found.layout,
            presets:  found.presets,
         })
      });
   if let Some(symbols) = symbols.or_warn("blur", "") {
      SYMBOLS.get_or_init(|| symbols);
      log::info!("blur: resolved Effected {found:x?}");
   }
}

pub fn ready() -> bool {
   SYMBOLS.get().is_some()
}

pub fn blur_any(element: RawElement, radius_px: f32) -> Result<RawElement, RawElement> {
   effected(element, radius_px, 0.0)
}

pub fn backdrop_any(element: RawElement, radius_px: f32) -> Result<RawElement, RawElement> {
   effected(element, 0.0, radius_px)
}

fn effected(element: RawElement, blur_px: f32, backdrop_px: f32) -> Result<RawElement, RawElement> {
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
      let mut out = MaybeUninit::<RawElement>::uninit();
      (symbols.into_any)(out.as_mut_ptr(), &raw mut raw);
      out.assume_init()
   };
   Ok(out)
}
