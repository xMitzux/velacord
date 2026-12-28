use std::sync::Mutex;

use phoenix_hook::image::Image;
use phoenix_sigs::locate;

use crate::{
   detour::{
      Original,
      guarded,
   },
   gpui::{
      SharedString,
      intern_str,
   },
   host::text_at,
   located::{
      self,
      LazyIndex,
   },
   switches::locked,
};

type ResolveFn = unsafe extern "C" fn(*const u8, *mut SharedString) -> usize;

#[derive(Clone, Copy)]
struct Fonts {
   text: &'static str,
   code: &'static str,
}

impl Fonts {
   const DISCORDS: Self = Self { text: "", code: "" };

   fn instead_of(self, family: &str) -> Option<&'static str> {
      let own = if family.starts_with("gg sans mono") {
         self.code
      } else if ["gg sans", "ABC Ginto"]
         .iter()
         .any(|known| family.starts_with(known))
      {
         self.text
      } else {
         ""
      };
      (!own.is_empty()).then_some(own)
   }
}

static FONTS: Mutex<Fonts> = Mutex::new(Fonts::DISCORDS);
static RESOLVE: Original<ResolveFn> = Original::new();

pub fn set(main: &str, mono: &str) {
   let fonts = Fonts {
      text: intern_str(main.trim()),
      code: intern_str(mono.trim()),
   };
   *locked(&FONTS) = fonts;
}

pub fn clear() {
   *locked(&FONTS) = Fonts::DISCORDS;
}

pub fn is_supported() -> bool {
   RESOLVE.is_hooked()
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = located::get("locate::resolve_font", || {
      locate::resolve_font(ix).map(|func| func.start)
   });
   match found {
      Ok(at) => {
         if unsafe { RESOLVE.at_entry(image, at, resolve, "desktop fonts") } {
            log::info!("desktop fonts: hooked resolve_font @ {at:#x}");
         }
      },
      Err(err) => log::warn!("desktop fonts: {err}, Discord keeps its own fonts"),
   }
   #[cfg(windows)]
   if let Err(err) = system::fall_back_to_japanese() {
      log::warn!("desktop fonts: no Japanese fallback: {err}");
   }
}

pub fn families() -> Vec<String> {
   let mut names = system::families();
   names.retain(|name| !name.trim().is_empty());
   names.sort_unstable_by_key(|name| name.to_lowercase());
   names.dedup();
   names
}

unsafe fn family_name(family: &SharedString) -> Option<&str> {
   const LONGEST: usize = 256;
   let (start, len) = match family.tag {
      SharedString::STATIC => (family.ptr, family.len),
      SharedString::ARC => (family.ptr.wrapping_add(16), family.len),
      short if short < SharedString::STATIC => {
         let first = std::ptr::from_ref(family).cast::<u8>();
         (first.wrapping_add(1), usize::from(short))
      },
      _ => return None,
   };
   let apart = family.tag >= SharedString::STATIC;
   if len > LONGEST || (apart && family.ptr.is_null()) {
      return None;
   }
   unsafe { text_at(start, len) }
}

unsafe extern "C" fn resolve(system: *const u8, family: *mut SharedString) -> usize {
   guarded(|| {
      let fonts = *locked(&FONTS);
      let asked = unsafe { family.as_ref() }.and_then(|family| unsafe { family_name(family) });
      if let Some(own) = asked.and_then(|asked| fonts.instead_of(asked)) {
         unsafe { family.write(SharedString::from_static(own)) };
      }
   });
   unsafe { RESOLVE.function()(system, family) }
}

#[cfg(windows)]
mod system {
   use std::{
      ffi::c_void,
      mem::ManuallyDrop,
      ptr::{
         self,
         NonNull,
      },
      sync::OnceLock,
   };

   use phoenix_hook::image::swap_words;

   use crate::detour::{
      address_of,
      function_at,
   };

   type Raw = *mut c_void;
   type Status = i32;
   type MakeFn = unsafe extern "system" fn(Raw, *mut Raw) -> Status;
   type NumberFn = unsafe extern "system" fn(Raw) -> u32;
   type LayoutFn =
      unsafe extern "system" fn(Raw, *const u16, u32, Raw, f32, f32, *mut Raw) -> Status;

   #[repr(C)]
   struct Interface(u32, u16, u16, [u8; 8]);

   const FACTORY: Interface = Interface(0xB859_EE5A, 0xD838, 0x4B5B, [
      0xA2, 0xE8, 0x1A, 0xDC, 0x7D, 0x93, 0xDB, 0x48,
   ]);
   const FACTORY_2: Interface = Interface(0x0439_FC60, 0xCA44, 0x4994, [
      0x8D, 0xEE, 0x3A, 0x9A, 0xF7, 0xB7, 0x32, 0xEC,
   ]);
   const TEXT_LAYOUT_2: Interface = Interface(0x1093_C18F, 0x8D5E, 0x43F0, [
      0xB0, 0x64, 0x09, 0x17, 0x31, 0x1B, 0x52, 0x5E,
   ]);

   mod slot {
      pub const QUERY: usize = 0;
      pub const RELEASE: usize = 2;
      pub const FACTORY_COLLECTION: usize = 3;
      pub const FACTORY_TEXT_LAYOUT: usize = 18;
      pub const FACTORY_SYSTEM_FALLBACK: usize = 26;
      pub const FACTORY_FALLBACK_BUILDER: usize = 27;
      pub const BUILDER_ADD: usize = 3;
      pub const BUILDER_ADD_ALL: usize = 4;
      pub const BUILDER_FINISH: usize = 5;
      pub const LAYOUT_SET_FALLBACK: usize = 78;
      pub const COLLECTION_COUNT: usize = 3;
      pub const COLLECTION_FAMILY: usize = 4;
      pub const FAMILY_NAMES: usize = 6;
      pub const NAMES_FIND_LOCALE: usize = 4;
      pub const NAMES_LENGTH: usize = 7;
      pub const NAMES_TEXT: usize = 8;
   }

   #[link(name = "dwrite")]
   unsafe extern "system" {
      fn DWriteCreateFactory(kind: u32, wanted: *const Interface, factory: *mut Raw) -> Status;
   }

   fn worked(what: &str, status: Status) -> Result<(), String> {
      if status < 0 {
         return Err(format!("{what} answered {status:#x}"));
      }
      Ok(())
   }

   fn wide(text: &str) -> Vec<u16> {
      text.encode_utf16().chain([0]).collect()
   }

   struct Object(NonNull<c_void>);

   unsafe impl Send for Object {}
   unsafe impl Sync for Object {}

   impl Object {
      fn from(what: &str, make: impl FnOnce(*mut Raw) -> Status) -> Result<Self, String> {
         let mut object = ptr::null_mut();
         worked(what, make(&raw mut object))?;
         NonNull::new(object)
            .map(Self)
            .ok_or_else(|| format!("{what} gave nothing"))
      }

      fn factory(wanted: &Interface) -> Result<Self, String> {
         Self::from("DWriteCreateFactory", |made| unsafe {
            DWriteCreateFactory(0, wanted, made)
         })
      }

      const fn raw(&self) -> Raw {
         self.0.as_ptr()
      }

      const unsafe fn slot(&self, index: usize) -> *const usize {
         unsafe { self.0.cast::<*const usize>().read().add(index) }
      }

      const unsafe fn method<F: Copy>(&self, index: usize) -> F {
         function_at(unsafe { self.slot(index).read() })
      }

      unsafe fn make(&self, what: &str, index: usize) -> Result<Self, String> {
         let make: MakeFn = unsafe { self.method(index) };
         Self::from(what, |made| unsafe { make(self.raw(), made) })
      }
   }

   impl Drop for Object {
      fn drop(&mut self) {
         unsafe { self.method::<NumberFn>(slot::RELEASE)(self.raw()) };
      }
   }

   struct Layouts {
      discords: LayoutFn,
      fallback: Object,
   }

   static LAYOUTS: OnceLock<Layouts> = OnceLock::new();

   unsafe extern "system" fn with_fallback(
      factory: Raw,
      text: *const u16,
      len: u32,
      format: Raw,
      width: f32,
      height: f32,
      made: *mut Raw,
   ) -> Status {
      type QueryFn = unsafe extern "system" fn(Raw, *const Interface, *mut Raw) -> Status;
      type SetFn = unsafe extern "system" fn(Raw, Raw) -> Status;

      let layouts = LAYOUTS.wait();
      let status = unsafe { (layouts.discords)(factory, text, len, format, width, height, made) };
      if status < 0 {
         return status;
      }
      if let Some(layout) = NonNull::new(unsafe { made.read() }) {
         let layout = ManuallyDrop::new(Object(layout));
         let newer = Object::from("QueryInterface", |newer| unsafe {
            layout.method::<QueryFn>(slot::QUERY)(layout.raw(), &TEXT_LAYOUT_2, newer)
         });
         if let Ok(newer) = newer {
            unsafe {
               newer.method::<SetFn>(slot::LAYOUT_SET_FALLBACK)(
                  newer.raw(),
                  layouts.fallback.raw(),
               );
            }
         }
      }
      status
   }

   unsafe fn japanese_first(factory: &Object) -> Result<Object, String> {
      type AddFn = unsafe extern "system" fn(
         Raw,
         *const [u32; 2],
         u32,
         *const *const u16,
         u32,
         Raw,
         *const u16,
         *const u16,
         f32,
      ) -> Status;
      type AddAllFn = unsafe extern "system" fn(Raw, Raw) -> Status;

      const RANGES: [[u32; 2]; 6] = [
         [0x3000, 0x30FF],
         [0x31F0, 0x4DBF],
         [0x4E00, 0x9FFF],
         [0xF900, 0xFAFF],
         [0xFF00, 0xFFEF],
         [0x2_0000, 0x3_134F],
      ];

      let families = ["Noto Sans JP", "Meiryo"].map(wide);
      let families = families.each_ref().map(Vec::as_ptr);
      unsafe {
         let builder = factory.make("font fallback builder", slot::FACTORY_FALLBACK_BUILDER)?;
         let system = factory.make("system font fallback", slot::FACTORY_SYSTEM_FALLBACK)?;
         worked(
            "adding the Japanese fonts",
            builder.method::<AddFn>(slot::BUILDER_ADD)(
               builder.raw(),
               RANGES.as_ptr(),
               6,
               families.as_ptr(),
               2,
               ptr::null_mut(),
               ptr::null(),
               ptr::null(),
               1.0,
            ),
         )?;
         worked(
            "adding the system fonts",
            builder.method::<AddAllFn>(slot::BUILDER_ADD_ALL)(builder.raw(), system.raw()),
         )?;
         builder.make("font fallback", slot::BUILDER_FINISH)
      }
   }

   pub(super) fn fall_back_to_japanese() -> Result<(), String> {
      if LAYOUTS.get().is_some() {
         return Ok(());
      }
      let factory = ManuallyDrop::new(Object::factory(&FACTORY_2)?);
      unsafe {
         let fallback = japanese_first(&factory)?;
         LAYOUTS.get_or_init(|| {
            Layouts {
               discords: factory.method(slot::FACTORY_TEXT_LAYOUT),
               fallback,
            }
         });
         let slot = factory.slot(slot::FACTORY_TEXT_LAYOUT).addr();
         swap_words(&[(slot, address_of::<LayoutFn>(with_fallback))])
            .map_err(|err| err.to_string())?;
      }
      log::info!("desktop fonts: Japanese text falls back to Noto Sans JP and Meiryo");
      Ok(())
   }

   unsafe fn english(names: &Object) -> Option<String> {
      type FindFn = unsafe extern "system" fn(Raw, *const u16, *mut u32, *mut i32) -> Status;
      type LengthFn = unsafe extern "system" fn(Raw, u32, *mut u32) -> Status;
      type TextFn = unsafe extern "system" fn(Raw, u32, *mut u16, u32) -> Status;

      let (mut index, mut known, mut len) = (0, 0, 0);
      let locale = wide("en-us");
      unsafe {
         let find: FindFn = names.method(slot::NAMES_FIND_LOCALE);
         let status = find(names.raw(), locale.as_ptr(), &raw mut index, &raw mut known);
         if status < 0 || known == 0 {
            index = 0;
         }
         let length: LengthFn = names.method(slot::NAMES_LENGTH);
         worked("name length", length(names.raw(), index, &raw mut len)).ok()?;
         let mut text = vec![0; len as usize + 1];
         let read: TextFn = names.method(slot::NAMES_TEXT);
         worked("name", read(names.raw(), index, text.as_mut_ptr(), len + 1)).ok()?;
         String::from_utf16(&text[..len as usize]).ok()
      }
   }

   unsafe fn installed() -> Result<Vec<String>, String> {
      type CollectionFn = unsafe extern "system" fn(Raw, *mut Raw, i32) -> Status;
      type FamilyFn = unsafe extern "system" fn(Raw, u32, *mut Raw) -> Status;

      let factory = Object::factory(&FACTORY)?;
      unsafe {
         let fonts = Object::from("font collection", |made| {
            factory.method::<CollectionFn>(slot::FACTORY_COLLECTION)(factory.raw(), made, 1)
         })?;
         let count = fonts.method::<NumberFn>(slot::COLLECTION_COUNT)(fonts.raw());
         let family_at: FamilyFn = fonts.method(slot::COLLECTION_FAMILY);
         let name_of = |index| {
            let family = Object::from("font family", |made| family_at(fonts.raw(), index, made));
            let names = family.and_then(|family| family.make("family names", slot::FAMILY_NAMES));
            names.ok().and_then(|names| english(&names))
         };
         Ok((0..count).filter_map(name_of).collect())
      }
   }

   pub(super) fn families() -> Vec<String> {
      unsafe { installed() }.unwrap_or_else(|err| {
         log::warn!("desktop fonts: no list of fonts: {err}");
         Vec::new()
      })
   }
}

#[cfg(target_os = "macos")]
mod system {
   use std::{
      ffi::{
         CStr,
         c_char,
         c_void,
      },
      ptr::NonNull,
   };

   type Raw = *const c_void;

   const UTF_8: u32 = 0x0800_0100;

   #[link(name = "CoreText", kind = "framework")]
   unsafe extern "C" {
      fn CTFontManagerCopyAvailableFontFamilyNames() -> Raw;
   }

   #[link(name = "CoreFoundation", kind = "framework")]
   unsafe extern "C" {
      fn CFArrayGetCount(names: Raw) -> isize;
      fn CFArrayGetValueAtIndex(names: Raw, index: isize) -> Raw;
      fn CFStringGetLength(name: Raw) -> isize;
      fn CFStringGetMaximumSizeForEncoding(units: isize, encoding: u32) -> isize;
      fn CFStringGetCString(name: Raw, into: *mut c_char, size: isize, encoding: u32) -> u8;
      fn CFRelease(owned: Raw);
   }

   struct Names(NonNull<c_void>);

   impl Names {
      fn all() -> Option<Self> {
         NonNull::new(unsafe { CTFontManagerCopyAvailableFontFamilyNames() }.cast_mut()).map(Self)
      }

      const fn raw(&self) -> Raw {
         self.0.as_ptr().cast_const()
      }

      fn at(&self, index: isize) -> Option<String> {
         unsafe {
            let name = CFArrayGetValueAtIndex(self.raw(), index);
            let size = 1 + CFStringGetMaximumSizeForEncoding(CFStringGetLength(name), UTF_8);
            let mut text = vec![0_u8; usize::try_from(size).ok()?];
            let copied = CFStringGetCString(name, text.as_mut_ptr().cast(), size, UTF_8) != 0;
            let text = copied
               .then(|| CStr::from_bytes_until_nul(&text).ok())
               .flatten()?;
            text.to_str().ok().map(str::to_owned)
         }
      }
   }

   impl Drop for Names {
      fn drop(&mut self) {
         unsafe { CFRelease(self.raw()) };
      }
   }

   pub(super) fn families() -> Vec<String> {
      let Some(names) = Names::all() else {
         return Vec::new();
      };
      let count = unsafe { CFArrayGetCount(names.raw()) };
      (0..count)
         .filter_map(|index| names.at(index))
         .filter(|name| !name.starts_with('.'))
         .collect()
   }
}

#[cfg(target_os = "linux")]
mod system {
   use std::{
      ffi::{
         CStr,
         c_char,
         c_int,
         c_void,
      },
      ptr,
      slice,
   };

   use crate::fetch::curl::sym;

   type Raw = *mut c_void;
   type MakeFn = unsafe extern "C" fn() -> Raw;
   type DropFn = unsafe extern "C" fn(Raw);

   const FAMILY: &CStr = c"family";
   const FOUND: c_int = 0;

   #[repr(C)]
   struct Fonts {
      count:    c_int,
      _room:    c_int,
      patterns: *const Raw,
   }

   struct Fontconfig {
      pattern:      MakeFn,
      drop_pattern: DropFn,
      fields:       MakeFn,
      add_field:    unsafe extern "C" fn(Raw, *const c_char) -> c_int,
      drop_fields:  DropFn,
      list:         unsafe extern "C" fn(Raw, Raw, Raw) -> *mut Fonts,
      drop_list:    unsafe extern "C" fn(*mut Fonts),
      text:         unsafe extern "C" fn(Raw, *const c_char, c_int, *mut *const c_char) -> c_int,
   }

   impl Fontconfig {
      unsafe fn of(library: Raw) -> Option<Self> {
         unsafe {
            Some(Self {
               pattern:      sym(library, c"FcPatternCreate")?,
               drop_pattern: sym(library, c"FcPatternDestroy")?,
               fields:       sym(library, c"FcObjectSetCreate")?,
               add_field:    sym(library, c"FcObjectSetAdd")?,
               drop_fields:  sym(library, c"FcObjectSetDestroy")?,
               list:         sym(library, c"FcFontList")?,
               drop_list:    sym(library, c"FcFontSetDestroy")?,
               text:         sym(library, c"FcPatternGetString")?,
            })
         }
      }

      unsafe fn family(&self, pattern: Raw) -> Option<String> {
         let mut name = ptr::null();
         let found = unsafe { (self.text)(pattern, FAMILY.as_ptr(), 0, &raw mut name) };
         (found == FOUND && !name.is_null()).then(|| {
            unsafe { CStr::from_ptr(name) }
               .to_string_lossy()
               .into_owned()
         })
      }

      unsafe fn families(&self) -> Vec<String> {
         unsafe {
            let (pattern, fields) = ((self.pattern)(), (self.fields)());
            (self.add_field)(fields, FAMILY.as_ptr());
            let fonts = (self.list)(ptr::null_mut(), pattern, fields);
            (self.drop_fields)(fields);
            (self.drop_pattern)(pattern);
            let Some(listed) = fonts.as_ref() else {
               return Vec::new();
            };
            let count = usize::try_from(listed.count).unwrap_or(0);
            let patterns = if count == 0 || listed.patterns.is_null() {
               &[]
            } else {
               slice::from_raw_parts(listed.patterns, count)
            };
            let names = patterns
               .iter()
               .filter_map(|&pattern| self.family(pattern))
               .collect();
            (self.drop_list)(fonts);
            names
         }
      }
   }

   pub(super) fn families() -> Vec<String> {
      const NAME: &CStr = c"libfontconfig.so.1";
      let library = unsafe { libc::dlopen(NAME.as_ptr(), libc::RTLD_NOW) };
      if library.is_null() {
         log::warn!("desktop fonts: {NAME:?} is missing, no list of fonts");
         return Vec::new();
      }
      let Some(fontconfig) = (unsafe { Fontconfig::of(library) }) else {
         log::warn!("desktop fonts: {NAME:?} is too old, no list of fonts");
         return Vec::new();
      };
      unsafe { fontconfig.families() }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const OWN: Fonts = Fonts {
      text: "Inter",
      code: "Fira Code",
   };

   #[test]
   fn only_discords_own_families_are_replaced() {
      assert_eq!(OWN.instead_of("gg sans"), Some("Inter"));
      assert_eq!(OWN.instead_of("ABC Ginto Nord"), Some("Inter"));
      assert_eq!(OWN.instead_of("gg sans mono"), Some("Fira Code"));
      assert_eq!(OWN.instead_of("Segoe UI"), None);
   }

   #[test]
   fn an_empty_choice_keeps_discords_font() {
      assert_eq!(Fonts::DISCORDS.instead_of("gg sans"), None);
      let text_only = Fonts { code: "", ..OWN };
      assert_eq!(text_only.instead_of("gg sans mono"), None);
      assert_eq!(text_only.instead_of("gg sans"), Some("Inter"));
   }

   #[test]
   fn a_family_is_read_in_every_form_it_is_stored() {
      let fixed = SharedString::from_static("gg sans");
      assert_eq!(unsafe { family_name(&fixed) }, Some("gg sans"));

      let counted = *b"0123456789abcdefABC Ginto";
      let mut shared = SharedString::from_static("");
      shared.tag = SharedString::ARC;
      shared.ptr = counted.as_ptr();
      shared.len = 9;
      assert_eq!(unsafe { family_name(&shared) }, Some("ABC Ginto"));

      let mut short = SharedString::from_static("");
      short.tag = 2;
      let first = (&raw mut short).cast::<u8>();
      unsafe { first.add(1).cast::<[u8; 2]>().write(*b"gg") };
      assert_eq!(unsafe { family_name(&short) }, Some("gg"));
   }

   #[test]
   fn an_odd_family_is_not_read() {
      let mut odd = SharedString::from_static("gg sans");
      odd.len = 257;
      assert_eq!(unsafe { family_name(&odd) }, None);
      odd.len = 7;
      odd.ptr = std::ptr::null();
      assert_eq!(unsafe { family_name(&odd) }, None);
      odd.tag = SharedString::ARC;
      assert_eq!(unsafe { family_name(&odd) }, None);
      odd.tag = 0xFF;
      assert_eq!(unsafe { family_name(&odd) }, None);
   }

   #[test]
   fn the_system_lists_its_fonts_once_and_sorted() {
      let names = families();
      assert!(names.is_sorted_by_key(|name| name.to_lowercase()));
      assert!(!cfg!(windows) || names.iter().any(|name| name == "Segoe UI"));
      let unique: std::collections::HashSet<_> = names.iter().collect();
      assert_eq!(unique.len(), names.len());
   }
}
