use std::{
   mem,
   ptr,
};

use windows_sys::{
   Win32::{
      System::LibraryLoader::{
         GetProcAddress,
         LoadLibraryW,
      },
      UI::{
         Controls::{
            TASKDIALOG_BUTTON,
            TASKDIALOGCONFIG,
            TDCBF_CANCEL_BUTTON,
            TDF_ALLOW_DIALOG_CANCELLATION,
            TDF_USE_COMMAND_LINKS,
         },
         WindowsAndMessaging::{
            IDYES,
            MB_ICONERROR,
            MB_ICONINFORMATION,
            MB_ICONQUESTION,
            MB_YESNO,
            MESSAGEBOX_STYLE,
            MessageBoxW,
         },
      },
   },
   core::HRESULT,
};

use crate::process::wide;

const TITLE: &str = "Velacord";
const FIRST: i32 = 100;

pub fn alert(message: &str) {
   show(message, MB_ICONERROR);
}

pub fn inform(message: &str) {
   show(message, MB_ICONINFORMATION);
}

pub fn ask(question: &str) -> bool {
   show(question, MB_ICONQUESTION | MB_YESNO) == IDYES
}

fn show(message: &str, style: MESSAGEBOX_STYLE) -> i32 {
   let (message, title) = (wide(message), wide(TITLE));
   unsafe { MessageBoxW(ptr::null_mut(), message.as_ptr(), title.as_ptr(), style) }
}

pub enum Answer {
   Picked(usize),
   Closed,
   NotShown,
}

pub fn choose(question: &str, explanation: &str, choices: &[String]) -> Answer {
   type Show =
      unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut i32) -> HRESULT;
   let show = unsafe {
      let library = LoadLibraryW(wide("comctl32.dll").as_ptr());
      if library.is_null() {
         return Answer::NotShown;
      }
      let Some(show) = GetProcAddress(library, c"TaskDialogIndirect".as_ptr().cast()) else {
         return Answer::NotShown;
      };
      mem::transmute::<unsafe extern "system" fn() -> isize, Show>(show)
   };

   let choices = choices.iter().map(wide).collect::<Vec<_>>();
   let buttons = choices
      .iter()
      .zip(FIRST..)
      .map(|(choice, id)| {
         TASKDIALOG_BUTTON {
            nButtonID:     id,
            pszButtonText: choice.as_ptr(),
         }
      })
      .collect::<Vec<_>>();
   let (title, question, explanation) = (wide(TITLE), wide(question), wide(explanation));
   let dialog = TASKDIALOGCONFIG {
      cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
      dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_USE_COMMAND_LINKS,
      dwCommonButtons: TDCBF_CANCEL_BUTTON,
      pszWindowTitle: title.as_ptr(),
      pszMainInstruction: question.as_ptr(),
      pszContent: explanation.as_ptr(),
      cButtons: buttons.len() as u32,
      pButtons: buttons.as_ptr(),
      nDefaultButton: FIRST,
      ..TASKDIALOGCONFIG::default()
   };
   let mut pressed = 0;
   let code = unsafe {
      show(
         &raw const dialog,
         &raw mut pressed,
         ptr::null_mut(),
         ptr::null_mut(),
      )
   };
   if code < 0 {
      return Answer::NotShown;
   }
   match usize::try_from(pressed - FIRST) {
      Ok(at) if at < buttons.len() => Answer::Picked(at),
      _ => Answer::Closed,
   }
}
