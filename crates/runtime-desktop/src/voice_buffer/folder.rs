use std::{
   ffi::c_void,
   fs,
   path::{
      Path,
      PathBuf,
   },
   ptr::null_mut,
};

use crate::voice_buffer::capture::{
   Com,
   Guid,
   Raw,
   method,
};

static MUSIC: Guid = Guid(0x4BD8_D571, 0x6D19, 0x48D3, [
   0xBE, 0x97, 0x42, 0x22, 0x20, 0x08, 0x0E, 0x43,
]);
static PICKER: Guid = Guid(0xDC1C_5A9C, 0xE88A, 0x4DDE, [
   0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7,
]);
static PICKER_CALLS: Guid = Guid(0xD57C_7288, 0xD4AD, 0x4768, [
   0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60,
]);
static ITEM_CALLS: Guid = Guid(0x4382_6D1E, 0xE718, 0x42EE, [
   0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE,
]);
const ONE_THREAD: u32 = 2;
const IN_PROCESS: u32 = 1;
const SHOW: usize = 3;
const SET_OPTIONS: usize = 9;
const SET_FOLDER: usize = 12;
const SET_TITLE: usize = 17;
const GET_RESULT: usize = 20;
const DISPLAY_NAME: usize = 5;
const FOLDERS_ON_DISK: u32 = 0x08 | 0x20 | 0x40 | 0x800;
const FILE_PATH: u32 = 0x8005_8000;
const CANCELLED: i32 = 0x8007_04C7_u32.cast_signed();
const MOST: usize = 32_768;
const OWN: &str = "Velacord";

#[link(name = "shell32")]
unsafe extern "system" {
   fn SHGetKnownFolderPath(
      folder: *const Guid,
      flags: u32,
      user: *mut c_void,
      path: *mut *mut u16,
   ) -> i32;
   fn SHCreateItemFromParsingName(
      path: *const u16,
      context: *mut c_void,
      interface: *const Guid,
      item: *mut Raw,
   ) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
   fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
   fn CoUninitialize();
   fn CoTaskMemFree(memory: *mut c_void);
   fn CoCreateInstance(
      kind: *const Guid,
      whole: *mut c_void,
      runs_in: u32,
      wanted: *const Guid,
      made: *mut Raw,
   ) -> i32;
}

unsafe fn taken(path: *mut u16) -> Option<PathBuf> {
   if path.is_null() {
      return None;
   }
   let len = (0..MOST)
      .take_while(|&at| unsafe { *path.add(at) } != 0)
      .count();
   let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(path, len) });
   unsafe { CoTaskMemFree(path.cast()) };
   (!text.is_empty()).then(|| PathBuf::from(text))
}

fn usual() -> Option<PathBuf> {
   let mut path = null_mut::<u16>();
   let code = unsafe { SHGetKnownFolderPath(&raw const MUSIC, 0, null_mut(), &raw mut path) };
   let music = unsafe { taken(path) }.filter(|_| code >= 0)?;
   Some(music.join(OWN))
}

fn note() -> Option<PathBuf> {
   Some(phoenix_runtime::state()?.recordings_path())
}

fn picked() -> Option<PathBuf> {
   let text = fs::read_to_string(note()?).ok()?;
   let folder = PathBuf::from(text);
   folder.is_absolute().then_some(folder)
}

pub fn target() -> Result<PathBuf, String> {
   if let Some(folder) = picked() {
      if folder.is_dir() {
         return Ok(folder);
      }
      log::warn!("voice buffer: the picked folder is gone, using the Music folder");
   }
   let folder = usual().ok_or("Windows has no Music folder")?;
   fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
   Ok(folder)
}

pub fn short(path: &Path) -> String {
   let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
   home
      .and_then(|home| path.strip_prefix(home).ok())
      .filter(|rest| !rest.as_os_str().is_empty())
      .unwrap_or(path)
      .display()
      .to_string()
}

pub fn shown() -> String {
   picked()
      .filter(|folder| folder.is_dir())
      .or_else(usual)
      .map_or_else(String::new, |folder| short(&folder))
}

pub fn pick(owner: isize) -> Result<(), String> {
   let asked = std::thread::Builder::new()
      .name("velacord-folder-picker".to_owned())
      .spawn(move || {
         if unsafe { CoInitializeEx(null_mut(), ONE_THREAD) } < 0 {
            return Err("Windows can't open its folder window".to_owned());
         }
         let answer = ask(owner);
         unsafe { CoUninitialize() };
         answer
      })
      .map_err(|err| err.to_string())?
      .join()
      .map_err(|_| "the folder window ended early".to_owned())??;
   let Some(folder) = asked else {
      return Ok(());
   };
   let text = folder.to_str().ok_or("this folder name can't be stored")?;
   fs::write(note().ok_or("Velacord isn't up yet")?, text).map_err(|err| err.to_string())
}

fn wide(text: &str) -> Vec<u16> {
   text.encode_utf16().chain([0]).collect()
}

fn item_at(folder: &Path) -> Result<Com, String> {
   let path = wide(&folder.display().to_string());
   let mut item: Raw = null_mut();
   let code = unsafe {
      SHCreateItemFromParsingName(
         path.as_ptr(),
         null_mut(),
         &raw const ITEM_CALLS,
         &raw mut item,
      )
   };
   Com::new(code, item, "the current folder")
}

fn ask(owner: isize) -> Result<Option<PathBuf>, String> {
   type Plain = unsafe extern "system" fn(Raw, usize) -> i32;
   type Found = unsafe extern "system" fn(Raw, *mut Raw) -> i32;
   type Name = unsafe extern "system" fn(Raw, u32, *mut *mut u16) -> i32;

   let mut window: Raw = null_mut();
   let code = unsafe {
      CoCreateInstance(
         &raw const PICKER,
         null_mut(),
         IN_PROCESS,
         &raw const PICKER_CALLS,
         &raw mut window,
      )
   };
   let window = Com::new(code, window, "the folder window")?;
   let call = |index: usize, value: usize| unsafe {
      method::<Plain>(window.raw(), index)(window.raw(), value)
   };
   let code = call(SET_OPTIONS, FOLDERS_ON_DISK as usize);
   if code < 0 {
      return Err(format!("the folder window's options: {code:#x}"));
   }
   let title = wide("Choose a folder for your recordings");
   call(SET_TITLE, title.as_ptr().expose_provenance());
   let start = target().and_then(|folder| item_at(&folder));
   if let Ok(start) = &start {
      call(SET_FOLDER, start.raw().expose_provenance());
   }
   match call(SHOW, owner.cast_unsigned()) {
      CANCELLED => return Ok(None),
      code if code < 0 => return Err(format!("showing the folder window: {code:#x}")),
      _ => {},
   }
   let mut item: Raw = null_mut();
   let code = unsafe { method::<Found>(window.raw(), GET_RESULT)(window.raw(), &raw mut item) };
   let item = Com::new(code, item, "the picked folder")?;
   let mut path = null_mut::<u16>();
   let code =
      unsafe { method::<Name>(item.raw(), DISPLAY_NAME)(item.raw(), FILE_PATH, &raw mut path) };
   unsafe { taken(path) }
      .filter(|folder| code >= 0 && folder.is_dir())
      .map(Some)
      .ok_or_else(|| format!("the picked folder has no path: {code:#x}"))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn leaves_the_user_name_out() {
      let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
      assert_eq!(short(&home.join("Music").join(OWN)), r"Music\Velacord");
      assert_eq!(short(Path::new(r"D:\Clips")), r"D:\Clips");
   }

   #[test]
   fn finds_the_music_folder() {
      assert!(usual().unwrap().ends_with(OWN));
   }
}
