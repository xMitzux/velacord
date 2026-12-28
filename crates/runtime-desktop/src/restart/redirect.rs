use std::{
   env,
   ffi::{
      OsStr,
      OsString,
      c_void,
   },
   iter,
   os::windows::ffi::OsStrExt as _,
   path::{
      Path,
      PathBuf,
   },
   process,
   ptr::NonNull,
   slice,
   sync::atomic::{
      AtomicPtr,
      Ordering,
   },
};

use phoenix_hook::{
   Inline,
   image::Image,
};
use phoenix_sigs::locate;
use windows_sys::{
   Win32::{
      Security::SECURITY_ATTRIBUTES,
      System::{
         LibraryLoader::{
            GetModuleHandleW,
            GetProcAddress,
         },
         Threading::{
            PROCESS_INFORMATION,
            STARTUPINFOW,
         },
      },
   },
   core::{
      BOOL,
      PCWSTR,
      PWSTR,
      s,
      w,
   },
};

use crate::{
   detour::{
      address_of,
      function_at,
   },
   located,
};

const SCRIPT: &str = r#"$gone = $env:ZED_RESTART_PID
$app = $env:ZED_RESTART_EXECUTABLE
$with = $env:ZED_RESTART_ARGUMENTS
Remove-Item Env:ZED_RESTART_*
$velacord = $env:VELACORD_RESTART_EXE
if ($velacord -and (Test-Path -PathType Leaf -LiteralPath $velacord)) {
    $app = $velacord
    $with = "$env:VELACORD_RESTART_ARGS $with"
}
Wait-Process -Id $gone -ErrorAction SilentlyContinue
if ("$with".Trim()) {
    Start-Process -FilePath $app -ArgumentList $with
} else {
    Start-Process -FilePath $app
}
"#;

const RELAUNCH: &str = "--phoenix-relaunch";

type CreateProcess = unsafe extern "system" fn(
   app: PCWSTR,
   command: PWSTR,
   process: *const SECURITY_ATTRIBUTES,
   thread: *const SECURITY_ATTRIBUTES,
   inherit: BOOL,
   flags: u32,
   environment: *const c_void,
   folder: PCWSTR,
   startup: *const STARTUPINFOW,
   started: *mut PROCESS_INFORMATION,
) -> BOOL;

static CREATE_PROCESS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

pub fn install(image: &Image<'static>) {
   if let Err(err) = replace_script(image) {
      log::warn!("could not redirect Discord restart: {err}");
   }
   if let Err(err) = watch_relaunch() {
      log::warn!("could not redirect Discord relaunch: {err}");
   }
}

fn replace_script(image: &Image<'static>) -> Result<(), String> {
   let found = located::get("locate::windows_restart_script", || {
      locate::windows_restart_script(image)
   })?;
   let script = filled(&found.vars.named(SCRIPT), found.len)
      .ok_or_else(|| format!("its script is only {} bytes", found.len))?;
   unsafe { image.write_code(found.at, script.as_bytes()) }.map_err(|err| err.to_string())
}

fn filled(script: &str, len: usize) -> Option<String> {
   (script.len() <= len).then(|| format!("{script:<len$}"))
}

fn watch_relaunch() -> Result<(), String> {
   let create = unsafe {
      let library = GetModuleHandleW(w!("kernelbase.dll"));
      GetProcAddress(library, s!("CreateProcessW"))
   };
   let create = create.ok_or("no CreateProcessW in kernelbase")?;
   let place = |address: usize| NonNull::new(std::ptr::with_exposed_provenance_mut(address));
   let places = place(address_of(create)).zip(place(address_of(on_create as CreateProcess)));
   let (create, detour) = places.ok_or("no CreateProcessW in kernelbase")?;
   let hook = unsafe { Inline::attach_into(create, detour, &CREATE_PROCESS) };
   hook.map(drop).map_err(|err| err.to_string())
}

unsafe extern "system" fn on_create(
   app: PCWSTR,
   command: PWSTR,
   process: *const SECURITY_ATTRIBUTES,
   thread: *const SECURITY_ATTRIBUTES,
   inherit: BOOL,
   flags: u32,
   environment: *const c_void,
   folder: PCWSTR,
   startup: *const STARTUPINFOW,
   started: *mut PROCESS_INFORMATION,
) -> BOOL {
   let create: CreateProcess =
      function_at(CREATE_PROCESS.load(Ordering::Acquire).expose_provenance());
   let mut ours = if unsafe { is_relaunch(command) } {
      through_velacord()
   } else {
      None
   };
   let (app, command) = match &mut ours {
      Some((launcher, line)) => (launcher.as_ptr(), line.as_mut_ptr()),
      None => (app, command),
   };
   unsafe {
      create(
         app,
         command,
         process,
         thread,
         inherit,
         flags,
         environment,
         folder,
         startup,
         started,
      )
   }
}

unsafe fn is_relaunch(command: PCWSTR) -> bool {
   if command.is_null() {
      return false;
   }
   let mut len = 0;
   while unsafe { *command.add(len) } != 0 {
      len += 1;
   }
   String::from_utf16_lossy(unsafe { slice::from_raw_parts(command, len) }).contains(RELAUNCH)
}

pub fn own_launcher() -> Option<PathBuf> {
   let started_by = env::var_os("VELACORD_RESTART_EXE").map(PathBuf::from);
   started_by
      .filter(|launcher| launcher.is_file())
      .or_else(phoenix_ui_desktop::launcher)
}

pub fn own_arguments() -> Option<OsString> {
   env::var_os("VELACORD_RESTART_ARGS").filter(|arguments| !arguments.is_empty())
}

fn through_velacord() -> Option<(Vec<u16>, Vec<u16>)> {
   let Some(launcher) = own_launcher() else {
      log::warn!("Discord relaunch: no Velacord launcher, Discord restarts without it");
      return None;
   };
   log::info!("Discord relaunch goes through {}", launcher.display());
   let line = line(
      &launcher,
      process::id(),
      &own_arguments().unwrap_or_default(),
   );
   Some((wide(launcher.as_os_str()), wide(&line)))
}

fn line(launcher: &Path, gone: u32, arguments: &OsStr) -> OsString {
   let mut line = OsString::from("\"");
   line.push(launcher);
   line.push(format!("\" --wait-pid {gone} "));
   line.push(arguments);
   line
}

fn wide(text: &OsStr) -> Vec<u16> {
   text.encode_wide().chain(iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::{
      RestartVars,
      WINDOWS_RESTART_SCRIPT,
   };

   use super::*;

   #[test]
   fn our_script_fits_where_discords_was() {
      for vars in [RestartVars::Zed, RestartVars::Gpui] {
         let discords = vars.named(WINDOWS_RESTART_SCRIPT).len();
         let ours = filled(&vars.named(SCRIPT), discords).unwrap();
         assert_eq!(ours.len(), discords);
         assert_eq!(ours.contains("$env:GPUI_"), vars == RestartVars::Gpui);
         assert_eq!(ours.contains("$env:ZED_"), vars == RestartVars::Zed);
      }
      assert_eq!(filled("four", 3), None);
   }

   #[test]
   fn only_discords_own_relaunch_is_taken_over() {
      let is_ours = |command: &str| {
         let command = wide(OsStr::new(command));
         unsafe { is_relaunch(command.as_ptr()) }
      };
      assert!(is_ours(r#""C:\Discord.exe" --phoenix-relaunch"#));
      assert!(!is_ours(r#""C:\Discord.exe" --phoenix"#));
      assert!(!is_ours(""));
      assert!(!unsafe { is_relaunch(std::ptr::null()) });
   }

   #[test]
   fn the_launcher_waits_for_us_and_keeps_its_arguments() {
      let launcher = Path::new(r"C:\Some Folder\velacord.exe");
      let line = line(launcher, 12, OsStr::new("--loader x --"));
      assert_eq!(
         line,
         r#""C:\Some Folder\velacord.exe" --wait-pid 12 --loader x --"#
      );
   }
}
