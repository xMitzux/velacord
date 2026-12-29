use std::{
   env,
   ffi::{
      CStr,
      CString,
      c_char,
      c_int,
      c_ulong,
      c_void,
   },
   process,
   ptr,
};

use phoenix_hook::image::Image;
use phoenix_runtime::TapKeys;
use phoenix_sigs::locate::macos::{
   RELAUNCH_SCRIPT,
   RestartWay,
   relaunch,
};

use crate::{
   detour::address_of,
   host::WORD,
   located::{
      self,
      LazyMap,
   },
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
   fn CGEventSourceFlagsState(source: i32) -> u64;
}

unsafe extern "C" {
   fn getsectiondata(
      image: *const c_void,
      part: *const c_char,
      name: *const c_char,
      bytes: *mut c_ulong,
   ) -> *mut u8;
}

pub fn tap_modifiers() -> TapKeys {
   const HARDWARE: i32 = 1;
   const SHIFT: u64 = 1 << 17;
   const COMMAND: u64 = 1 << 20;

   let held = unsafe { CGEventSourceFlagsState(HARDWARE) };
   TapKeys {
      ctrl:  held & COMMAND != 0,
      shift: held & SHIFT != 0,
   }
}

pub fn force_redraw(_: usize) {
   phoenix_ui_desktop::redraw_windows();
}

pub fn system() -> String {
   let mut text = [0; 32];
   let mut len = text.len();
   let failed = unsafe {
      libc::sysctlbyname(
         c"kern.osproductversion".as_ptr(),
         text.as_mut_ptr().cast(),
         &raw mut len,
         ptr::null_mut(),
         0,
      )
   };
   let version = CStr::from_bytes_until_nul(&text).ok();
   let version = version.filter(|_| failed == 0).unwrap_or_default();
   format!("macOS {}", version.to_string_lossy())
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match located::get("macos::relaunch", || relaunch(ix)) {
      Ok(RestartWay::Script(at)) => replace_script(image, at),
      Ok(RestartWay::Helper(_)) => replace_helper(image),
      Err(err) => log::warn!("relaunch: {err}, an update restarts without Velacord"),
   }
}

fn replace_script(image: &Image<'static>, at: usize) {
   const OURS: &[u8] =
      br#"while kill -0 $0 2>&-;do sleep .2;done;/usr/bin/open -n "${VELACORD:-$1}";rm -rf "$2""#;

   let mut script = OURS.to_vec();
   script.resize(RELAUNCH_SCRIPT.len(), b' ');
   match unsafe { image.write_code(at, &script) } {
      Ok(()) => log::info!("relaunch: Discord's updater restarts through Velacord"),
      Err(err) => log::warn!("relaunch: {err}"),
   }
}

pub fn image_base(image: &Image<'_>) -> usize {
   let base = || {
      let inside = image.segments.first()?.addr;
      let mut info = libc::Dl_info {
         dli_fname: ptr::null(),
         dli_fbase: ptr::null_mut(),
         dli_sname: ptr::null(),
         dli_saddr: ptr::null_mut(),
      };
      let known = unsafe { libc::dladdr(ptr::with_exposed_provenance(inside), &raw mut info) };
      (known != 0).then(|| info.dli_fbase.expose_provenance())
   };
   base().unwrap_or(0)
}

type Spawn = unsafe extern "C" fn(
   *mut libc::pid_t,
   *const c_char,
   *const libc::posix_spawn_file_actions_t,
   *const libc::posix_spawnattr_t,
   *const *mut c_char,
   *const *mut c_char,
) -> c_int;

pub unsafe fn import_table(image: *const c_void) -> Option<(usize, usize)> {
   let (part, name) = (c"__DATA_CONST".as_ptr(), c"__got".as_ptr());
   let mut bytes = 0;
   let start = unsafe { getsectiondata(image, part, name, &raw mut bytes) };
   let bytes = usize::try_from(bytes).ok()?;
   (!start.is_null()).then(|| (start.expose_provenance(), bytes))
}

fn imports(image: &Image<'static>) -> Option<(usize, usize)> {
   let header = Some(image_base(image)).filter(|&header| header != 0)?;
   unsafe { import_table(ptr::with_exposed_provenance(header)) }
}

fn replace_helper(image: &Image<'static>) {
   if env::var_os("VELACORD").is_none() {
      log::warn!("relaunch: no VELACORD launcher, an update restarts without Velacord");
      return;
   }
   let Some((start, len)) = imports(image) else {
      log::warn!("relaunch: Discord has no __got, an update restarts without Velacord");
      return;
   };
   let system = address_of(libc::posix_spawnp as Spawn);
   let ours = address_of(on_spawn as Spawn);
   let slots = (start..start + len)
      .step_by(WORD)
      .filter(|&slot| image.read_usize(slot) == Some(system))
      .map(|slot| (slot, ours))
      .collect::<Vec<_>>();
   if slots.is_empty() {
      log::warn!(
         "relaunch: Discord doesn't import posix_spawnp, an update restarts without Velacord"
      );
      return;
   }
   match unsafe { image.swap_words(&slots) } {
      Ok(_) => log::info!("relaunch: Discord's relaunch helper restarts through Velacord"),
      Err(err) => log::warn!("relaunch: {err}"),
   }
}

unsafe extern "C" fn on_spawn(
   pid: *mut libc::pid_t,
   file: *const c_char,
   actions: *const libc::posix_spawn_file_actions_t,
   attributes: *const libc::posix_spawnattr_t,
   arguments: *const *mut c_char,
   environment: *const *mut c_char,
) -> c_int {
   const SHELL: &CStr = c"/bin/sh";
   const WAITER: &CStr =
      c"while kill -0 $0 2>&-;do sleep .2;done;exec /usr/bin/open -n \"$VELACORD\"";

   let ours = CString::new(process::id().to_string()).ok();
   let ours = ours.filter(|_| unsafe { restarts(arguments) });
   let waiter = ours.as_deref().map(|discord| {
      let words = [SHELL, c"-c", WAITER, discord];
      let [shell, option, script, discord] = words.map(|word| word.as_ptr().cast_mut());
      [shell, option, script, discord, ptr::null_mut()]
   });
   let (file, arguments) = waiter.as_ref().map_or((file, arguments), |waiter| {
      log::info!("relaunch: Discord restarts through Velacord's launcher");
      (SHELL.as_ptr(), waiter.as_ptr())
   });
   unsafe { libc::posix_spawnp(pid, file, actions, attributes, arguments, environment) }
}

unsafe fn restarts(arguments: *const *mut c_char) -> bool {
   if arguments.is_null() {
      return false;
   }
   let mut words = (0..3).map_while(|at| {
      let word = unsafe { arguments.add(at).read() };
      (!word.is_null()).then(|| unsafe { CStr::from_ptr(word) }.to_bytes())
   });
   words.next().is_some()
      && words.next() == Some(b"--phoenix-mac-relaunch")
      && matches!(words.next(), Some(b"update" | b"restart"))
}
