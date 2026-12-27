use std::{
   ffi::c_void,
   mem,
   path::{
      Path,
      PathBuf,
   },
   ptr,
};

use windows_sys::{
   Win32::{
      System::Com::{
         CLSCTX_INPROC_SERVER,
         COINIT_APARTMENTTHREADED,
         CoCreateInstance,
         CoInitializeEx,
         CoTaskMemFree,
      },
      UI::Shell::{
         SHGetKnownFolderPath,
         ShellLink,
      },
   },
   core::{
      GUID,
      HRESULT,
      IUnknown_Vtbl,
   },
};

use crate::{
   process::{
      text,
      wide,
   },
   trouble::Result,
};

const LINK: GUID = GUID::from_u128(0x000214F9_0000_0000_C000_000000000046);
const FILE: GUID = GUID::from_u128(0x0000010B_0000_0000_C000_000000000046);
const LONGEST: usize = 260;

type Call<Arguments> = (usize, &'static str, Arguments);

pub fn start() -> Result<()> {
   check("CoInitializeEx", unsafe {
      CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32)
   })
}

pub fn folder(id: &GUID) -> Result<PathBuf> {
   let mut path = ptr::null_mut();
   check("SHGetKnownFolderPath", unsafe {
      SHGetKnownFolderPath(id, 0, ptr::null_mut(), &raw mut path)
   })?;
   let found = unsafe {
      let length = (0..).take_while(|&at| *path.add(at) != 0).count();
      let found = text(std::slice::from_raw_parts(path, length));
      CoTaskMemFree(path.cast());
      found
   };
   Ok(found.into())
}

fn check(step: &str, code: HRESULT) -> Result<()> {
   if code < 0 {
      return Err(format!("{step} failed ({code:#010X})").into());
   }
   Ok(())
}

struct Object(*mut c_void);

impl Object {
   fn table(&self) -> *const *const c_void {
      unsafe { *self.0.cast() }
   }

   fn as_kind(&self, kind: &GUID) -> Result<Self> {
      let mut found = ptr::null_mut();
      check("QueryInterface", unsafe {
         let table = &*self.table().cast::<IUnknown_Vtbl>();
         (table.QueryInterface)(self.0, kind, &raw mut found)
      })?;
      Ok(Self(found))
   }

   fn give(&self, (place, step, value): Call<&[u16]>) -> Result<()> {
      type Method = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;
      check(step, unsafe {
         let method = mem::transmute::<*const c_void, Method>(*self.table().add(place));
         method(self.0, value.as_ptr())
      })
   }

   fn give_with(&self, (place, step, (value, number)): Call<(Option<&[u16]>, i32)>) -> Result<()> {
      type Method = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT;
      check(step, unsafe {
         let method = mem::transmute::<*const c_void, Method>(*self.table().add(place));
         method(self.0, value.map_or(ptr::null(), <[u16]>::as_ptr), number)
      })
   }
}

impl Drop for Object {
   fn drop(&mut self) {
      unsafe {
         let table = &*self.table().cast::<IUnknown_Vtbl>();
         (table.Release)(self.0);
      }
   }
}

pub struct Shortcut {
   link: Object,
   file: Object,
}

impl Shortcut {
   pub fn new() -> Result<Self> {
      let mut link = ptr::null_mut();
      check("CoCreateInstance", unsafe {
         CoCreateInstance(
            &ShellLink,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &LINK,
            &raw mut link,
         )
      })?;
      let link = Object(link);
      let file = link.as_kind(&FILE)?;
      Ok(Self { link, file })
   }

   pub fn open(path: &Path) -> Result<Self> {
      let shortcut = Self::new()?;
      shortcut
         .file
         .give_with((5, "Load", (Some(&wide(path)), 0)))?;
      Ok(shortcut)
   }

   pub fn target(&self) -> Result<PathBuf> {
      type Method =
         unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> HRESULT;
      let mut path = [0; LONGEST];
      check("GetPath", unsafe {
         let method = mem::transmute::<*const c_void, Method>(*self.link.table().add(3));
         method(
            self.link.0,
            path.as_mut_ptr(),
            LONGEST as i32,
            ptr::null_mut(),
            0,
         )
      })?;
      Ok(text(&path).into())
   }

   pub fn icon(&self) -> Result<PathBuf> {
      type Method = unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> HRESULT;
      let mut path = [0; LONGEST];
      let mut number = 0;
      check("GetIconLocation", unsafe {
         let method = mem::transmute::<*const c_void, Method>(*self.link.table().add(16));
         method(
            self.link.0,
            path.as_mut_ptr(),
            LONGEST as i32,
            &raw mut number,
         )
      })?;
      Ok(text(&path).into())
   }

   pub fn set_description(&self, description: &str) -> Result<()> {
      self.link.give((7, "SetDescription", &wide(description)))
   }

   pub fn set_arguments(&self, arguments: &str) -> Result<()> {
      self.link.give((11, "SetArguments", &wide(arguments)))
   }

   pub fn set_icon(&self, icon: &Path) -> Result<()> {
      self
         .link
         .give_with((17, "SetIconLocation", (Some(&wide(icon)), 0)))
   }

   pub fn set_target(&self, target: &Path) -> Result<()> {
      self.link.give((20, "SetPath", &wide(target)))
   }

   pub fn save(&self, to: Option<&Path>) -> Result<()> {
      let to = to.map(wide);
      self.file.give_with((6, "Save", (to.as_deref(), 1)))
   }
}
