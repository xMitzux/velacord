use std::sync::{
   PoisonError,
   RwLock,
};

static FONTS: RwLock<(&'static str, &'static str)> = RwLock::new(("", ""));

pub fn set(main: &str, mono: &str) {
   let main = crate::gpui::intern_str(main.trim());
   let mono = crate::gpui::intern_str(mono.trim());
   *FONTS.write().unwrap_or_else(PoisonError::into_inner) = (main, mono);
}

pub fn clear() {
   set("", "");
}

pub fn is_supported() -> bool {
   hook::installed()
}

pub fn install(image: &phoenix_hook::image::Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   hook::install(image, ix);
   #[cfg(windows)]
   match dwrite::fall_back_to_japanese() {
      Ok(()) => log::info!("desktop fonts: Japanese fallback installed"),
      Err(err) => log::warn!("desktop fonts: Japanese fallback: {err}"),
   }
}

pub fn families() -> Vec<String> {
   #[cfg(windows)]
   let mut out = dwrite::families();
   #[cfg(target_os = "macos")]
   let mut out = coretext::families();
   #[cfg(target_os = "linux")]
   let mut out = fontconfig::families();
   out.retain(|name| !name.trim().is_empty());
   out.sort_unstable_by_key(|name| name.to_lowercase());
   out.dedup();
   out
}

#[cfg(windows)]
mod dwrite {
   use std::sync::{
      OnceLock,
      atomic::{
         AtomicPtr,
         Ordering,
      },
   };

   type Com = *mut *const usize;

   #[repr(C)]
   struct Guid(u32, u16, u16, [u8; 8]);

   static IID_IDWRITE_FACTORY: Guid = Guid(0xB859_EE5A, 0xD838, 0x4B5B, [
      0xA2, 0xE8, 0x1A, 0xDC, 0x7D, 0x93, 0xDB, 0x48,
   ]);

   #[link(name = "dwrite")]
   unsafe extern "system" {
      fn DWriteCreateFactory(kind: u32, iid: *const Guid, factory: *mut Com) -> i32;
   }

   unsafe fn method<F: Copy>(this: Com, index: usize) -> F {
      unsafe { std::mem::transmute_copy(&*(*this).add(index)) }
   }

   unsafe fn release(this: Com) {
      unsafe { method::<unsafe extern "system" fn(Com) -> u32>(this, 2)(this) };
   }

   const JAPANESE_FAMILIES: [&str; 2] = ["Noto Sans JP", "Meiryo"];

   const JAPANESE_RANGES: [[u32; 2]; 6] = [
      [0x3000, 0x30FF],
      [0x31F0, 0x4DBF],
      [0x4E00, 0x9FFF],
      [0xF900, 0xFAFF],
      [0xFF00, 0xFFEF],
      [0x2_0000, 0x3_134F],
   ];

   static IID_IDWRITE_FACTORY2: Guid = Guid(0x0439_FC60, 0xCA44, 0x4994, [
      0x8D, 0xEE, 0x3A, 0x9A, 0xF7, 0xB7, 0x32, 0xEC,
   ]);
   static IID_IDWRITE_TEXT_LAYOUT2: Guid = Guid(0x1093_C18F, 0x8D5E, 0x43F0, [
      0xB0, 0x64, 0x09, 0x17, 0x31, 0x1B, 0x52, 0x5E,
   ]);

   type OutFn = unsafe extern "system" fn(Com, *mut Com) -> i32;
   type CreateTextLayout =
      unsafe extern "system" fn(Com, *const u16, u32, Com, f32, f32, *mut Com) -> i32;

   static ORIGINAL: OnceLock<CreateTextLayout> = OnceLock::new();
   static FALLBACK: AtomicPtr<*const usize> = AtomicPtr::new(std::ptr::null_mut());

   fn out(what: &str, call: impl FnOnce(*mut Com) -> i32) -> Result<Com, String> {
      let mut object = std::ptr::null_mut();
      let hr = call(&raw mut object);
      if hr < 0 || object.is_null() {
         return Err(format!("{what} failed: {hr:#x}"));
      }
      Ok(object)
   }

   unsafe extern "system" fn create_text_layout(
      this: Com,
      text: *const u16,
      len: u32,
      format: Com,
      max_width: f32,
      max_height: f32,
      layout: *mut Com,
   ) -> i32 {
      let original = *ORIGINAL.wait();
      let hr = unsafe { original(this, text, len, format, max_width, max_height, layout) };
      if hr < 0 {
         return hr;
      }
      unsafe {
         let layout = *layout;
         let query: unsafe extern "system" fn(Com, *const Guid, *mut Com) -> i32 =
            method(layout, 0);
         if let Ok(layout2) = out("layout2", |o| {
            query(layout, &raw const IID_IDWRITE_TEXT_LAYOUT2, o)
         }) {
            let set: unsafe extern "system" fn(Com, Com) -> i32 = method(layout2, 78);
            set(layout2, FALLBACK.load(Ordering::Acquire));
            release(layout2);
         }
      }
      hr
   }

   pub(super) fn fall_back_to_japanese() -> Result<(), String> {
      let names =
         JAPANESE_FAMILIES.map(|family| family.encode_utf16().chain([0]).collect::<Vec<u16>>());
      let names = names.each_ref().map(Vec::as_ptr);
      unsafe {
         let factory = out("DWriteCreateFactory", |o| {
            DWriteCreateFactory(0, &raw const IID_IDWRITE_FACTORY2, o)
         })?;
         let create_builder: OutFn = method(factory, 27);
         let builder = out("CreateFontFallbackBuilder", |o| create_builder(factory, o))?;
         let add_mapping: unsafe extern "system" fn(
            Com,
            *const [u32; 2],
            u32,
            *const *const u16,
            u32,
            Com,
            *const u16,
            *const u16,
            f32,
         ) -> i32 = method(builder, 3);
         let hr = add_mapping(
            builder,
            JAPANESE_RANGES.as_ptr(),
            6,
            names.as_ptr(),
            2,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            1.0,
         );
         let get_system: OutFn = method(factory, 26);
         let system = out("GetSystemFontFallback", |o| get_system(factory, o))?;
         let add_mappings: unsafe extern "system" fn(Com, Com) -> i32 = method(builder, 4);
         let hr = if hr < 0 {
            hr
         } else {
            add_mappings(builder, system)
         };
         release(system);
         let create: OutFn = method(builder, 5);
         let fallback = if hr < 0 {
            Err(format!("AddMapping failed: {hr:#x}"))
         } else {
            out("CreateFontFallback", |o| create(builder, o))
         };
         release(builder);
         FALLBACK.store(fallback?, Ordering::Release);

         let slot = (*factory).add(18) as usize;
         let _ = ORIGINAL.set(method(factory, 18));
         phoenix_hook::image::swap_words(&[(slot, create_text_layout as *const () as usize)])
            .map_err(|err| err.to_string())?;
      }
      Ok(())
   }

   unsafe fn english(names: Com) -> Option<String> {
      unsafe {
         let find: unsafe extern "system" fn(Com, *const u16, *mut u32, *mut i32) -> i32 =
            method(names, 4);
         let len: unsafe extern "system" fn(Com, u32, *mut u32) -> i32 = method(names, 7);
         let get: unsafe extern "system" fn(Com, u32, *mut u16, u32) -> i32 = method(names, 8);
         let locale: Vec<u16> = "en-us".encode_utf16().chain([0]).collect();
         let (mut index, mut exists) = (0, 0);
         if find(names, locale.as_ptr(), &raw mut index, &raw mut exists) < 0 || exists == 0 {
            index = 0;
         }
         let mut n = 0;
         if len(names, index, &raw mut n) < 0 {
            return None;
         }
         let mut buf = vec![0u16; n as usize + 1];
         if get(names, index, buf.as_mut_ptr(), n + 1) < 0 {
            return None;
         }
         buf.truncate(n as usize);
         String::from_utf16(&buf).ok()
      }
   }

   pub(super) fn families() -> Vec<String> {
      let mut out = Vec::new();
      let mut factory: Com = std::ptr::null_mut();
      if unsafe { DWriteCreateFactory(0, &raw const IID_IDWRITE_FACTORY, &raw mut factory) } < 0
         || factory.is_null()
      {
         return out;
      }
      unsafe {
         let collection_of: unsafe extern "system" fn(Com, *mut Com, i32) -> i32 =
            method(factory, 3);
         let mut collection: Com = std::ptr::null_mut();
         if collection_of(factory, &raw mut collection, 0) >= 0 && !collection.is_null() {
            let count: unsafe extern "system" fn(Com) -> u32 = method(collection, 3);
            let family_at: unsafe extern "system" fn(Com, u32, *mut Com) -> i32 =
               method(collection, 4);
            for i in 0..count(collection) {
               let mut family: Com = std::ptr::null_mut();
               if family_at(collection, i, &raw mut family) < 0 || family.is_null() {
                  continue;
               }
               let names_of: unsafe extern "system" fn(Com, *mut Com) -> i32 = method(family, 6);
               let mut names: Com = std::ptr::null_mut();
               if names_of(family, &raw mut names) >= 0 && !names.is_null() {
                  out.extend(english(names));
                  release(names);
               }
               release(family);
            }
            release(collection);
         }
         release(factory);
      }
      out
   }
}

#[cfg(target_os = "macos")]
mod coretext {
   use std::ffi::{
      c_char,
      c_void,
   };

   type CfRef = *const c_void;

   const UTF8: u32 = 0x0800_0100;

   #[link(name = "CoreText", kind = "framework")]
   unsafe extern "C" {
      fn CTFontManagerCopyAvailableFontFamilyNames() -> CfRef;
   }

   #[link(name = "CoreFoundation", kind = "framework")]
   unsafe extern "C" {
      fn CFArrayGetCount(array: CfRef) -> isize;
      fn CFArrayGetValueAtIndex(array: CfRef, index: isize) -> CfRef;
      fn CFStringGetLength(string: CfRef) -> isize;
      fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
      fn CFStringGetCString(string: CfRef, buf: *mut c_char, size: isize, encoding: u32) -> u8;
      fn CFRelease(object: CfRef);
   }

   unsafe fn text(string: CfRef) -> Option<String> {
      unsafe {
         let size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(string), UTF8) + 1;
         let mut buf = vec![0u8; usize::try_from(size).ok()?];
         if CFStringGetCString(string, buf.as_mut_ptr().cast(), size, UTF8) == 0 {
            return None;
         }
         let len = buf.iter().position(|&byte| byte == 0)?;
         buf.truncate(len);
         String::from_utf8(buf).ok()
      }
   }

   pub(super) fn families() -> Vec<String> {
      unsafe {
         let names = CTFontManagerCopyAvailableFontFamilyNames();
         if names.is_null() {
            return Vec::new();
         }
         let out = (0..CFArrayGetCount(names))
            .filter_map(|index| text(CFArrayGetValueAtIndex(names, index)))
            .filter(|name| !name.starts_with('.'))
            .collect();
         CFRelease(names);
         out
      }
   }
}

#[cfg(target_os = "linux")]
mod fontconfig {
   use std::ffi::{
      CStr,
      c_char,
      c_int,
      c_void,
   };

   use crate::fetch::curl::sym;

   type Pattern = *mut c_void;
   type ObjectSet = *mut c_void;

   #[repr(C)]
   struct FontSet {
      nfont: c_int,
      _size: c_int,
      fonts: *const Pattern,
   }

   const FAMILY: &CStr = c"family";
   const MATCH: c_int = 0;

   pub(super) fn families() -> Vec<String> {
      unsafe {
         let lib = libc::dlopen(c"libfontconfig.so.1".as_ptr(), libc::RTLD_NOW);
         if lib.is_null() {
            log::warn!("desktop fonts: libfontconfig.so.1 is not installed, no fonts listed");
            return Vec::new();
         }
         let Some(names) = (|| {
            let pattern_create: unsafe extern "C" fn() -> Pattern = sym(lib, c"FcPatternCreate")?;
            let pattern_destroy: unsafe extern "C" fn(Pattern) = sym(lib, c"FcPatternDestroy")?;
            let set_create: unsafe extern "C" fn() -> ObjectSet = sym(lib, c"FcObjectSetCreate")?;
            let set_add: unsafe extern "C" fn(ObjectSet, *const c_char) -> c_int =
               sym(lib, c"FcObjectSetAdd")?;
            let set_destroy: unsafe extern "C" fn(ObjectSet) = sym(lib, c"FcObjectSetDestroy")?;
            let list: unsafe extern "C" fn(*mut c_void, Pattern, ObjectSet) -> *mut FontSet =
               sym(lib, c"FcFontList")?;
            let list_destroy: unsafe extern "C" fn(*mut FontSet) = sym(lib, c"FcFontSetDestroy")?;
            let get: unsafe extern "C" fn(
               Pattern,
               *const c_char,
               c_int,
               *mut *const c_char,
            ) -> c_int = sym(lib, c"FcPatternGetString")?;

            let pattern = pattern_create();
            let objects = set_create();
            set_add(objects, FAMILY.as_ptr());
            let fonts = list(std::ptr::null_mut(), pattern, objects);
            set_destroy(objects);
            pattern_destroy(pattern);
            if fonts.is_null() {
               return Some(Vec::new());
            }
            let count = usize::try_from((*fonts).nfont).unwrap_or(0);
            let patterns = if count == 0 || (*fonts).fonts.is_null() {
               &[][..]
            } else {
               std::slice::from_raw_parts((*fonts).fonts, count)
            };
            let names = patterns
               .iter()
               .filter_map(|&font| {
                  let mut name = std::ptr::null();
                  (get(font, FAMILY.as_ptr(), 0, &raw mut name) == MATCH && !name.is_null())
                     .then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
               })
               .collect();
            list_destroy(fonts);
            Some(names)
         })() else {
            log::warn!("desktop fonts: libfontconfig.so.1 lacks a listing symbol");
            return Vec::new();
         };
         names
      }
   }
}

mod hook {
   use std::sync::{
      OnceLock,
      PoisonError,
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate;

   use super::FONTS;
   use crate::gpui::SharedString;

   type ResolveFn = unsafe extern "C" fn(*const u8, *mut SharedString) -> usize;

   static ORIGINAL: OnceLock<ResolveFn> = OnceLock::new();

   #[derive(Clone, Copy)]
   enum Role {
      Main,
      Mono,
   }

   impl Role {
      fn of(family: &str) -> Option<Self> {
         if family.starts_with("gg sans mono") {
            Some(Self::Mono)
         } else if family.starts_with("gg sans") || family.starts_with("ABC Ginto") {
            Some(Self::Main)
         } else {
            None
         }
      }
   }

   pub(super) fn installed() -> bool {
      ORIGINAL.get().is_some()
   }

   pub(super) fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let func = match crate::located::get("locate::resolve_font", || {
         locate::resolve_font(ix).map(|func| func.start)
      }) {
         Ok(func) => func,
         Err(err) => {
            log::warn!("desktop fonts: {err}, fonts disabled");
            return;
         },
      };
      if let Some(original) = unsafe {
         crate::hook::<ResolveFn>(
            image,
            func,
            on_resolve_font as *const () as usize,
            "desktop fonts",
         )
      } {
         let _ = ORIGINAL.set(original);
         log::info!("desktop fonts: hooked resolve_font @ {func:#x}");
      }
   }

   unsafe fn text(family: &SharedString) -> Option<&str> {
      let (bytes, len) = match family.tag {
         len @ 0..SharedString::STATIC => {
            let inline = std::ptr::from_ref(family).cast::<u8>().wrapping_add(1);
            (inline, len.into())
         },
         SharedString::STATIC => (family.ptr, family.len),
         SharedString::ARC => (unsafe { family.ptr.add(16) }, family.len),
         _ => return None,
      };
      if bytes.is_null() || len > 256 {
         return None;
      }
      std::str::from_utf8(unsafe { std::slice::from_raw_parts(bytes, len) }).ok()
   }

   extern "C" fn on_resolve_font(system: *const u8, family: *mut SharedString) -> usize {
      let fonts = *FONTS.read().unwrap_or_else(PoisonError::into_inner);
      let _ = std::panic::catch_unwind(|| {
         if fonts == ("", "") || family.is_null() {
            return;
         }
         let Some(role) = (unsafe { text(&*family) }).and_then(Role::of) else {
            return;
         };
         let to = match role {
            Role::Main => fonts.0,
            Role::Mono => fonts.1,
         };
         if to.is_empty() {
            return;
         }
         unsafe { family.write(SharedString::from_static(to)) };
      });
      let original = *ORIGINAL.wait();
      unsafe { original(system, family) }
   }
}
