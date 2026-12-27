use std::{
   ffi::OsStr,
   io,
   ptr,
};

use windows_sys::Win32::{
   Foundation::{
      ERROR_FILE_NOT_FOUND,
      ERROR_MORE_DATA,
      ERROR_NO_MORE_ITEMS,
      ERROR_SUCCESS,
      WIN32_ERROR,
   },
   System::{
      Registry::{
         HKEY,
         HKEY_CURRENT_USER,
         KEY_NOTIFY,
         KEY_QUERY_VALUE,
         KEY_SET_VALUE,
         REG_NOTIFY_CHANGE_LAST_SET,
         REG_SZ,
         RRF_RT_REG_SZ,
         RegCloseKey,
         RegCreateKeyExW,
         RegDeleteValueW,
         RegEnumValueW,
         RegGetValueW,
         RegNotifyChangeKeyValue,
         RegSetValueExW,
      },
      Threading::{
         CreateEventW,
         INFINITE,
         WaitForSingleObject,
      },
   },
};

use super::{
   last_error,
   wide,
};
use crate::Error;

const LONGEST_NAME: usize = 16_384;
const LONGEST_TEXT: usize = 4_096;

pub struct Key(HKEY);

unsafe impl Send for Key {}

fn check(call: &str, code: WIN32_ERROR) -> Result<(), Error> {
   if code == ERROR_SUCCESS {
      return Ok(());
   }
   let reason = io::Error::from_raw_os_error(code.cast_signed());
   Err(Error::new(format!("{call}: {reason}")))
}

fn text(units: &[u16], bytes: u32) -> String {
   let units = &units[..units.len().min(bytes as usize / size_of::<u16>())];
   String::from_utf16_lossy(units.strip_suffix(&[0]).unwrap_or(units))
}

impl Key {
   fn open(path: &str, access: u32) -> Result<Self, Error> {
      let mut key = Self(ptr::null_mut());
      let path = wide(path);
      check("RegCreateKeyExW", unsafe {
         RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            ptr::null(),
            0,
            access,
            ptr::null(),
            &raw mut key.0,
            ptr::null_mut(),
         )
      })?;
      Ok(key)
   }

   pub fn watched(path: &str) -> Result<Self, Error> {
      Self::open(path, KEY_NOTIFY)
   }

   pub fn check_on_change(&self, mut look: impl FnMut() -> Result<(), Error>) -> Result<(), Error> {
      let changed = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
      if changed.is_null() {
         return Err(last_error("CreateEventW"));
      }
      loop {
         check("RegNotifyChangeKeyValue", unsafe {
            RegNotifyChangeKeyValue(self.0, 1, REG_NOTIFY_CHANGE_LAST_SET, changed, 1)
         })?;
         look()?;
         unsafe { WaitForSingleObject(changed, INFINITE) };
      }
   }
}

impl Drop for Key {
   fn drop(&mut self) {
      if !self.0.is_null() {
         unsafe { RegCloseKey(self.0) };
      }
   }
}

pub fn write(path: &str, name: &str, value: impl AsRef<OsStr>) -> Result<(), Error> {
   let key = Key::open(path, KEY_SET_VALUE)?;
   let (name, value) = (wide(name), wide(value));
   let bytes = u32::try_from(size_of_val(value.as_slice()))
      .map_err(|_| Error::new("RegSetValueExW: the text is too long"))?;
   check("RegSetValueExW", unsafe {
      RegSetValueExW(
         key.0,
         name.as_ptr(),
         0,
         REG_SZ,
         value.as_ptr().cast(),
         bytes,
      )
   })
}

pub fn remove(path: &str, name: &str) -> Result<(), Error> {
   let key = Key::open(path, KEY_SET_VALUE)?;
   let name = wide(name);
   match unsafe { RegDeleteValueW(key.0, name.as_ptr()) } {
      ERROR_FILE_NOT_FOUND => Ok(()),
      code => check("RegDeleteValueW", code),
   }
}

pub fn read(path: &str, name: &str) -> Option<String> {
   let (path, name) = (wide(path), wide(name));
   let mut units = vec![0_u16; LONGEST_TEXT];
   let mut bytes = size_of_val(units.as_slice()) as u32;
   let code = unsafe {
      RegGetValueW(
         HKEY_CURRENT_USER,
         path.as_ptr(),
         name.as_ptr(),
         RRF_RT_REG_SZ,
         ptr::null_mut(),
         units.as_mut_ptr().cast(),
         &raw mut bytes,
      )
   };
   (code == ERROR_SUCCESS).then(|| text(&units, bytes))
}

pub fn texts(path: &str) -> Result<Vec<(String, String)>, Error> {
   let key = Key::open(path, KEY_QUERY_VALUE)?;
   let (mut name, mut units) = (vec![0_u16; LONGEST_NAME], vec![0_u16; LONGEST_TEXT]);
   let mut found = Vec::new();
   for at in 0.. {
      let (mut letters, mut kind) = (LONGEST_NAME as u32, 0);
      let mut bytes = size_of_val(units.as_slice()) as u32;
      let code = unsafe {
         RegEnumValueW(
            key.0,
            at,
            name.as_mut_ptr(),
            &raw mut letters,
            ptr::null(),
            &raw mut kind,
            units.as_mut_ptr().cast(),
            &raw mut bytes,
         )
      };
      match code {
         ERROR_NO_MORE_ITEMS => break,
         ERROR_MORE_DATA => {},
         _ => {
            check("RegEnumValueW", code)?;
            if kind == REG_SZ {
               let name = String::from_utf16_lossy(&name[..letters as usize]);
               found.push((name, text(&units, bytes)));
            }
         },
      }
   }
   Ok(found)
}
