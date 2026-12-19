use std::{
   ffi::{
      OsStr,
      OsString,
      c_void,
   },
   os::windows::ffi::OsStrExt as _,
   path::PathBuf,
   ptr::{
      NonNull,
      null_mut,
   },
   sync::atomic::{
      AtomicPtr,
      Ordering,
   },
};

use phoenix_hook::{
   Inline,
   image::Image,
};
use phoenix_sigs::locate::windows_restart_script;

const RESTART_SCRIPT: &str = r#"$oldPid = $env:ZED_RESTART_PID
$exePath = $env:ZED_RESTART_EXECUTABLE
$arguments = $env:ZED_RESTART_ARGUMENTS
foreach ($name in 'PID','EXECUTABLE','ARGUMENTS') {
    Remove-Item "Env:ZED_RESTART_$name" -ErrorAction SilentlyContinue
}
$launcher = $env:VELACORD_RESTART_EXE
if ($launcher -and (Test-Path -LiteralPath $launcher -PathType Leaf)) {
    $exePath = $launcher
    $arguments = "$env:VELACORD_RESTART_ARGS $arguments"
}
while (Get-Process -Id $oldPid -ErrorAction SilentlyContinue) {
    Start-Sleep -Seconds 0.1
}
$opts = @{}
if ($arguments) { $opts.ArgumentList = $arguments }
Start-Process -FilePath $exePath @opts
"#;

const RELAUNCH_FLAG: &[u8] = b"--phoenix-relaunch";

type CreateProcessW = unsafe extern "system" fn(
   app: *const u16,
   command: *mut u16,
   process_attrs: *mut c_void,
   thread_attrs: *mut c_void,
   inherit: i32,
   flags: u32,
   env: *mut c_void,
   dir: *const u16,
   startup: *mut c_void,
   info: *mut c_void,
) -> i32;

static CREATE_PROCESS: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetModuleHandleW(name: *const u16) -> *mut c_void;
   fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

pub fn install(image: &Image<'static>) {
   redirect_script(image);
   hook_relaunch();
}

fn redirect_script(image: &Image<'static>) {
   let found = match crate::located::get("locate::windows_restart_script", || {
      windows_restart_script(image)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("could not redirect Discord restart: {err}");
         return;
      },
   };
   let ours = found.vars.named(RESTART_SCRIPT);
   if ours.len() > found.len {
      log::warn!(
         "could not redirect Discord restart: its script is only {} bytes",
         found.len
      );
      return;
   }
   let mut script = vec![b' '; found.len];
   script[..ours.len()].copy_from_slice(ours.as_bytes());
   if let Err(err) = unsafe { image.write_code(found.at, &script) } {
      log::warn!("could not redirect Discord restart: {err}");
   }
}

fn hook_relaunch() {
   let kernelbase = wide(OsStr::new("kernelbase.dll"));
   let module = unsafe { GetModuleHandleW(kernelbase.as_ptr()) };
   let target = NonNull::new(unsafe { GetProcAddress(module, c"CreateProcessW".as_ptr().cast()) });
   let detour = NonNull::new((create_process_detour as *const ()).cast_mut().cast());
   let (Some(target), Some(detour)) = (target, detour) else {
      log::warn!("could not redirect Discord relaunch: no CreateProcessW in kernelbase");
      return;
   };
   if let Err(err) = unsafe { Inline::attach_into(target, detour, &CREATE_PROCESS) } {
      log::warn!("could not redirect Discord relaunch: {err}");
   }
}

unsafe extern "system" fn create_process_detour(
   app: *const u16,
   command: *mut u16,
   process_attrs: *mut c_void,
   thread_attrs: *mut c_void,
   inherit: i32,
   flags: u32,
   env: *mut c_void,
   dir: *const u16,
   startup: *mut c_void,
   info: *mut c_void,
) -> i32 {
   let original = unsafe {
      std::mem::transmute::<*mut c_void, CreateProcessW>(CREATE_PROCESS.load(Ordering::Acquire))
   };
   let mut relaunch = unsafe { is_relaunch(command) }
      .then(relaunch_command)
      .flatten();
   let (app, command) = match &mut relaunch {
      Some((launcher, line)) => (launcher.as_ptr(), line.as_mut_ptr()),
      None => (app, command),
   };
   unsafe {
      original(
         app,
         command,
         process_attrs,
         thread_attrs,
         inherit,
         flags,
         env,
         dir,
         startup,
         info,
      )
   }
}

unsafe fn is_relaunch(command: *const u16) -> bool {
   if command.is_null() {
      return false;
   }
   let mut len = 0;
   while unsafe { *command.add(len) } != 0 {
      len += 1;
   }
   let units = unsafe { std::slice::from_raw_parts(command, len) };
   units.windows(RELAUNCH_FLAG.len()).any(|window| {
      window
         .iter()
         .zip(RELAUNCH_FLAG)
         .all(|(&unit, &byte)| unit == u16::from(byte))
   })
}

fn relaunch_command() -> Option<(Vec<u16>, Vec<u16>)> {
   let started = std::env::var_os("VELACORD_RESTART_EXE")
      .map(PathBuf::from)
      .filter(|path| path.is_file());
   let Some(launcher) = started.or_else(phoenix_ui_desktop::launcher) else {
      log::warn!("Discord relaunch: no Velacord launcher, Discord restarts without it");
      return None;
   };
   let mut line = OsString::from("\"");
   line.push(&launcher);
   line.push(format!("\" --wait-pid {} ", std::process::id()));
   line.push(std::env::var_os("VELACORD_RESTART_ARGS").unwrap_or_default());
   log::info!("Discord relaunch goes through {}", launcher.display());
   Some((wide(launcher.as_os_str()), wide(&line)))
}

fn wide(text: &OsStr) -> Vec<u16> {
   text.encode_wide().chain([0]).collect()
}
