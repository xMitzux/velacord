use std::{
   ffi::OsString,
   os::windows::ffi::OsStringExt as _,
   path::PathBuf,
   ptr,
};

use windows_sys::Win32::{
   System::Com::{
      COINIT_APARTMENTTHREADED,
      COINIT_DISABLE_OLE1DDE,
      CoInitializeEx,
      CoUninitialize,
   },
   UI::{
      Controls::Dialogs::{
         GetOpenFileNameW,
         GetSaveFileNameW,
         OFN_EXPLORER,
         OFN_FILEMUSTEXIST,
         OFN_HIDEREADONLY,
         OFN_NOCHANGEDIR,
         OFN_OVERWRITEPROMPT,
         OFN_PATHMUSTEXIST,
         OPENFILENAMEW,
      },
      Shell::ShellExecuteW,
      WindowsAndMessaging::{
         IDYES,
         MB_ICONWARNING,
         MB_SETFOREGROUND,
         MB_TOPMOST,
         MB_YESNO,
         MESSAGEBOX_STYLE,
         MessageBoxW,
         SW_SHOWNORMAL,
      },
   },
};

use super::wide;
use crate::{
   Error,
   Pick,
};

const LONGEST_PATH: u32 = 32_768;
const LETTERS_PER_NAME: usize = 255;

fn message_box(title: &str, body: &str, buttons: MESSAGEBOX_STYLE) -> i32 {
   let style = buttons | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST;
   let (title, body) = (wide(title), wide(body));
   unsafe { MessageBoxW(ptr::null_mut(), body.as_ptr(), title.as_ptr(), style) }
}

pub fn alert(title: &str, body: &str) {
   message_box(title, body, 0);
}

pub fn confirm(title: &str, body: &str) -> bool {
   message_box(title, body, MB_YESNO) == IDYES
}

pub fn open(target: &str) -> Result<(), Error> {
   let target = target.to_owned();
   crate::spawn("velacord-open", move || {
      let options = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).cast_unsigned();
      let ready = unsafe { CoInitializeEx(ptr::null(), options) } >= 0;
      let (verb, file) = (wide("open"), wide(&target));
      let answer = unsafe {
         ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
         )
      };
      if answer as usize <= 32 {
         log::warn!(
            "open: Windows could not open {target} (code {})",
            answer as usize
         );
      }
      if ready {
         unsafe { CoUninitialize() };
      }
   })
}

pub fn pick(pick: &Pick, save_as: Option<&str>) -> Option<PathBuf> {
   let mut path = vec![0_u16; LONGEST_PATH as usize];
   let name = save_as
      .unwrap_or_default()
      .encode_utf16()
      .take(LETTERS_PER_NAME);
   path
      .iter_mut()
      .zip(name)
      .for_each(|(place, unit)| *place = unit);

   let filter = wide(format!(
      "{} ({})\0{}\0All Files (*.*)\0*.*\0",
      pick.label,
      pick.patterns(", "),
      pick.patterns(";"),
   ));
   let title = wide(pick.title);
   let ending = wide(pick.suffixes.first().unwrap_or(&""));
   let mut dialog = OPENFILENAMEW {
      lStructSize: size_of::<OPENFILENAMEW>() as u32,
      lpstrFilter: filter.as_ptr(),
      nFilterIndex: 1,
      lpstrFile: path.as_mut_ptr(),
      nMaxFile: LONGEST_PATH,
      lpstrTitle: title.as_ptr(),
      lpstrDefExt: ending.as_ptr(),
      Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
      ..OPENFILENAMEW::default()
   };
   let chosen = unsafe {
      if save_as.is_some() {
         dialog.Flags |= OFN_OVERWRITEPROMPT | OFN_HIDEREADONLY;
         GetSaveFileNameW(&raw mut dialog)
      } else {
         dialog.Flags |= OFN_FILEMUSTEXIST;
         GetOpenFileNameW(&raw mut dialog)
      }
   };
   let end = path.iter().position(|&unit| unit == 0)?;
   (chosen != 0).then(|| OsString::from_wide(&path[..end]).into())
}
