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
   RestartWay,
   SCRIPT_TO_COME_BACK,
   relaunch,
};

use crate::{
   detour::address_of,
   host::WORD,
   located::{
      self,
      LazyMap,
      OrWarn as _,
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

pub fn modifiers_held() -> TapKeys {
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
   phoenix_ui_desktop::repaint_windows();
}

pub fn system() -> String {
   let mut text = [0_u8; 32];
   let mut room = text.len();
   let (name, place) = (c"kern.osproductversion".as_ptr(), text.as_mut_ptr().cast());
   let failed = unsafe { libc::sysctlbyname(name, place, &raw mut room, ptr::null_mut(), 0) };
   let version = CStr::from_bytes_until_nul(&text).ok();
   let version = version.filter(|_| failed == 0).unwrap_or_default();
   format!("macOS {}", version.to_string_lossy())
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let way = located::get("macos::relaunch", || relaunch(ix));
   let replaced = match way.or_warn(
      "relaunch",
      "after an update Discord starts without Velacord",
   ) {
      Some(RestartWay::Script(at)) => replace_script(image, at),
      Some(RestartWay::Helper(_)) => replace_helper(image),
      None => return,
   };
   match replaced {
      Ok(news) => log::info!("relaunch: {news}"),
      Err(err) => log::warn!("relaunch: {err}"),
   }
}

type Replaced = Result<&'static str, String>;

fn replace_script(image: &Image<'static>, at: usize) -> Replaced {
   const LEN: usize = SCRIPT_TO_COME_BACK.len();
   const OURS: &str =
      r#"while kill -0 $0 2>&-;do sleep .2;done;/usr/bin/open -n "${VELACORD:-$1}";rm -rf "$2""#;
   const { assert!(OURS.len() <= LEN) };

   let script = format!("{OURS:<LEN$}");
   unsafe { image.write_code(at, script.as_bytes()) }.map_err(|err| err.to_string())?;
   Ok("Discord's updater now starts Velacord")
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

fn replace_helper(image: &Image<'static>) -> Replaced {
   env::var_os("VELACORD")
      .ok_or("no launcher in VELACORD, after an update Discord starts without it")?;
   let got =
      imports(image).ok_or("no __got in Discord, after an update it starts without Velacord")?;
   let [system, ours] = [libc::posix_spawnp, on_spawn].map(|spawn: Spawn| address_of(spawn));
   let mut slots = Vec::new();
   for slot in (got.0..got.0 + got.1).step_by(WORD) {
      if image.one_word_from(slot) == Some(system) {
         slots.push((slot, ours));
      }
   }
   if slots.is_empty() {
      return Err(
         "posix_spawnp isn't imported, after an update Discord starts without Velacord".to_owned(),
      );
   }
   unsafe { image.exchange_words(&slots) }.map_err(|err| err.to_string())?;
   Ok("Discord's helper now starts Velacord")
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
      log::info!("relaunch: Velacord's launcher takes over");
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
