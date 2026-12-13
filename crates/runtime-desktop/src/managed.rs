use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::OnceLock,
};

use phoenix_runtime::update::{
   Channel,
   LoaderUpdates,
   VERSION,
};

#[cfg(windows)]
pub const STAMP: &str = "version.txt";
#[cfg(unix)]
pub const STAMP: &str = "version";

const MARKER: &str = "in-app-update";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loader {
   Managed(PathBuf),
   Development(Option<PathBuf>),
}

impl Loader {
   pub fn updates(&self) -> LoaderUpdates {
      match self {
         Self::Managed(_) => LoaderUpdates::InApp,
         Self::Development(path) => LoaderUpdates::Development(path.clone()),
      }
   }
}

pub fn loader() -> &'static Loader {
   static LOADER: OnceLock<Loader> = OnceLock::new();

   LOADER.get_or_init(|| {
      let path = loaded_path()
         .inspect_err(|err| log::warn!("loader path: {err}"))
         .ok();
      let origin = classify(path, managed_path());
      if let Loader::Development(path) = &origin {
         log::info!(
            "development build ({}), loader updates are off",
            path
               .as_deref()
               .map_or_else(|| "unknown path".into(), Path::to_string_lossy)
         );
      }
      origin
   })
}

pub fn managed() -> Option<&'static Path> {
   match loader() {
      Loader::Managed(path) => Some(path),
      Loader::Development(_) => None,
   }
}

fn classify(loaded: Option<PathBuf>, managed: Option<PathBuf>) -> Loader {
   match (loaded, managed) {
      (Some(loaded), Some(managed))
         if same_file(&loaded, &managed) && managed.with_file_name(STAMP).is_file() =>
      {
         Loader::Managed(loaded)
      },
      (loaded, _) => Loader::Development(loaded),
   }
}

fn same_file(a: &Path, b: &Path) -> bool {
   a.canonicalize()
      .ok()
      .zip(b.canonicalize().ok())
      .is_some_and(|(a, b)| a == b)
}

#[cfg(windows)]
fn managed_path() -> Option<PathBuf> {
   let local = std::env::var_os("LOCALAPPDATA").filter(|dir| !dir.is_empty())?;
   Some(PathBuf::from(local).join("Velacord").join("phoenix.dll"))
}

#[cfg(target_os = "linux")]
fn managed_path() -> Option<PathBuf> {
   let named = phoenix_ui_desktop::launcher()
      .and_then(|launcher| std::fs::read_to_string(launcher).ok())
      .and_then(|text| crate::recovery::script_value(&text, "home"))
      .map(PathBuf::from);
   let home = named.or_else(|| {
      let data = std::env::var_os("XDG_DATA_HOME")
         .filter(|dir| !dir.is_empty())
         .map(PathBuf::from)
         .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
      Some(data.join("velacord"))
   })?;
   Some(home.join("libphoenix.so"))
}

#[cfg(target_os = "macos")]
fn managed_path() -> Option<PathBuf> {
   let home = std::env::var_os("HOME").filter(|dir| !dir.is_empty())?;
   Some(PathBuf::from(home).join("Library/Application Support/Velacord/libphoenix.dylib"))
}

#[cfg(windows)]
pub fn loaded_path() -> Result<PathBuf, String> {
   use std::{
      ffi::{
         OsString,
         c_void,
      },
      os::windows::ffi::OsStringExt as _,
   };

   const FROM_ADDRESS: u32 = 0x4;
   const UNCHANGED_REFCOUNT: u32 = 0x2;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
      fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
   }

   let mut module = std::ptr::null_mut();
   let found = unsafe {
      GetModuleHandleExW(
         FROM_ADDRESS | UNCHANGED_REFCOUNT,
         (loaded_path as *const ()).cast::<u16>(),
         &raw mut module,
      )
   } != 0;
   if !found {
      return Err(format!(
         "GetModuleHandleExW: {}",
         std::io::Error::last_os_error()
      ));
   }
   let mut name = vec![0u16; 32_768];
   let capacity = u32::try_from(name.len()).unwrap_or(u32::MAX);
   let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), capacity) };
   if len == 0 || len >= capacity {
      return Err(format!(
         "GetModuleFileNameW: {}",
         std::io::Error::last_os_error()
      ));
   }
   name.truncate(len as usize);
   Ok(PathBuf::from(OsString::from_wide(&name)))
}

#[cfg(unix)]
pub fn loaded_path() -> Result<PathBuf, String> {
   use std::os::unix::ffi::OsStrExt as _;

   let mut info = std::mem::MaybeUninit::<libc::Dl_info>::zeroed();
   let ok = unsafe { libc::dladdr(loaded_path as *const libc::c_void, info.as_mut_ptr()) };
   let info = unsafe { info.assume_init() };
   if ok == 0 || info.dli_fname.is_null() {
      return Err("dladdr found no file for the loader".to_owned());
   }
   let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) };
   Ok(PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
   Nothing,
   Took,
   Kept { version: String, why: Kept },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
   Replaced {
      by:          String,
      auto_update: bool,
   },
   NotLoaded { running: String },
}

impl Kept {
   pub fn describe(&self) -> String {
      match self {
         Self::Replaced {
            by,
            auto_update: true,
         } => {
            format!(
               "Velacord's launcher replaced it with {by} when Discord restarted, the loader the \
                site lists for the {} channel and this Discord build (auto update is on in \
                launcher.conf)",
               Channel::of_version(by).label()
            )
         },
         Self::Replaced {
            by,
            auto_update: false,
         } => {
            format!(
               "Velacord's launcher replaced it with {by} when Discord restarted. Auto update is \
                off in launcher.conf, so the launcher only does that when the channel there \
                differs from the installed loader's"
            )
         },
         Self::NotLoaded { running } => {
            format!(
               "it is installed, but Discord started with {running}. Quit Discord from the tray \
                and open Velacord again"
            )
         },
      }
   }
}

fn diagnose(
   marker: Option<&str>,
   stamp: Option<&str>,
   running: &str,
   auto_update: bool,
) -> Applied {
   let Some(version) = marker.map(str::trim).filter(|version| !version.is_empty()) else {
      return Applied::Nothing;
   };
   let newer = running > version && Channel::of_version(running) == Channel::of_version(version);
   if running == version || newer {
      return Applied::Took;
   }
   let why = match stamp.map(str::trim) {
      Some(by) if !by.is_empty() && by != version => {
         Kept::Replaced {
            by: by.to_owned(),
            auto_update,
         }
      },
      _ => {
         Kept::NotLoaded {
            running: running.to_owned(),
         }
      },
   };
   Applied::Kept {
      version: version.to_owned(),
      why,
   }
}

pub fn applied() -> &'static Applied {
   static APPLIED: OnceLock<Applied> = OnceLock::new();

   APPLIED.get_or_init(|| {
      let Some(path) = managed() else {
         return Applied::Nothing;
      };
      let marker = path.with_file_name(MARKER);
      let read = |path: &Path| std::fs::read_to_string(path).ok();
      let applied = diagnose(
         read(&marker).as_deref(),
         read(&path.with_file_name(STAMP)).as_deref(),
         VERSION,
         crate::config::load().auto_update,
      );
      match &applied {
         Applied::Nothing => {},
         Applied::Took => {
            let _ = std::fs::remove_file(&marker);
         },
         Applied::Kept { version, why } => {
            log::warn!("loader update {version} did not apply: {}", why.describe());
         },
      }
      applied
   })
}

pub fn kept(version: &str) -> Option<&'static Kept> {
   match applied() {
      Applied::Kept { version: kept, why } if kept == version => Some(why),
      _ => None,
   }
}

pub fn record_installed(dest: &Path, version: &str) {
   let _ = applied();
   let marker = dest.with_file_name(MARKER);
   if let Err(err) = std::fs::write(&marker, format!("{version}\n")) {
      log::warn!("write {}: {err}", marker.display());
   }
}

#[cfg(test)]
mod tests {
   use std::{
      fs,
      path::PathBuf,
   };

   use super::*;

   fn scratch(name: &str) -> PathBuf {
      let dir = std::env::temp_dir().join(format!("velacord-managed-{name}-{}", std::process::id()));
      let _ = fs::remove_dir_all(&dir);
      fs::create_dir_all(&dir).unwrap();
      dir
   }

   #[test]
   fn compares_canonical_paths() {
      let dir = scratch("paths");
      let home = dir.join("Velacord");
      fs::create_dir_all(&home).unwrap();
      let loader = home.join("loader.bin");
      fs::write(&loader, b"loader").unwrap();
      let other = dir.join("loader.bin");
      fs::write(&other, b"loader").unwrap();
      assert!(same_file(&loader, &loader));
      assert!(same_file(&home.join("../Velacord/./loader.bin"), &loader));
      assert!(!same_file(&other, &loader));
      assert!(!same_file(
         &home.join("missing.bin"),
         &home.join("missing.bin")
      ));
      #[cfg(unix)]
      {
         let link = dir.join("link.bin");
         std::os::unix::fs::symlink(&loader, &link).unwrap();
         assert!(same_file(&link, &loader));
      }
      fs::remove_dir_all(dir).unwrap();
   }

   #[test]
   fn tells_managed_loaders_from_development_builds() {
      let dir = scratch("classify");
      let home = dir.join("Velacord");
      let target = dir.join("target");
      fs::create_dir_all(&home).unwrap();
      fs::create_dir_all(&target).unwrap();
      let installed = home.join("loader.bin");
      let built = target.join("loader.bin");
      fs::write(&installed, b"installed").unwrap();
      fs::write(&built, b"built").unwrap();

      assert_eq!(
         classify(Some(installed.clone()), Some(installed.clone())),
         Loader::Development(Some(installed.clone()))
      );
      fs::write(home.join(STAMP), "2026.12.07.1200-abc1234\n").unwrap();
      assert_eq!(
         classify(Some(installed.clone()), Some(installed.clone())),
         Loader::Managed(installed.clone())
      );
      assert_eq!(
         classify(
            Some(home.join("../Velacord/loader.bin")),
            Some(installed.clone())
         ),
         Loader::Managed(home.join("../Velacord/loader.bin"))
      );
      fs::write(target.join(STAMP), "2026.12.07.1200-abc1234\n").unwrap();
      assert_eq!(
         classify(Some(built.clone()), Some(installed.clone())),
         Loader::Development(Some(built.clone()))
      );
      assert_eq!(
         classify(Some(built.clone()), None),
         Loader::Development(Some(built.clone()))
      );
      assert_eq!(
         classify(None, Some(installed.clone())),
         Loader::Development(None)
      );
      assert_eq!(Loader::Managed(installed).updates(), LoaderUpdates::InApp);
      assert_eq!(
         Loader::Development(Some(built.clone())).updates(),
         LoaderUpdates::Development(Some(built))
      );
      fs::remove_dir_all(dir).unwrap();
   }

   #[test]
   fn tells_why_an_update_did_not_apply() {
      const OLD: &str = "2026.12.01.0900-0123456";
      const NEW: &str = "2026.12.08.0900-def5678";
      const NEWER: &str = "2026.12.09.0900-fedcba9";
      const PRE: &str = "2026.12.08.0900-def5678-pre.42";
      for auto_update in [true, false] {
         assert_eq!(
            diagnose(None, Some(OLD), OLD, auto_update),
            Applied::Nothing
         );
         assert_eq!(
            diagnose(Some("\n"), Some(OLD), OLD, auto_update),
            Applied::Nothing
         );
         assert_eq!(
            diagnose(
               Some("2026.12.08.0900-def5678\n"),
               Some(NEW),
               NEW,
               auto_update
            ),
            Applied::Took
         );
         assert_eq!(
            diagnose(Some(NEW), Some(NEWER), NEWER, auto_update),
            Applied::Took
         );
         assert_eq!(
            diagnose(Some(NEW), Some(OLD), OLD, auto_update),
            Applied::Kept {
               version: NEW.to_owned(),
               why:     Kept::Replaced {
                  by: OLD.to_owned(),
                  auto_update,
               },
            }
         );
         assert_eq!(
            diagnose(Some(NEW), Some(PRE), PRE, auto_update),
            Applied::Kept {
               version: NEW.to_owned(),
               why:     Kept::Replaced {
                  by: PRE.to_owned(),
                  auto_update,
               },
            }
         );
         assert_eq!(
            diagnose(Some(NEW), Some(NEW), OLD, auto_update),
            Applied::Kept {
               version: NEW.to_owned(),
               why:     Kept::NotLoaded {
                  running: OLD.to_owned(),
               },
            }
         );
         assert_eq!(diagnose(Some(NEW), None, OLD, auto_update), Applied::Kept {
            version: NEW.to_owned(),
            why:     Kept::NotLoaded {
               running: OLD.to_owned(),
            },
         });
      }
      let on = Kept::Replaced {
         by:          OLD.to_owned(),
         auto_update: true,
      };
      assert!(
         on.describe().contains("auto update is on"),
         "{}",
         on.describe()
      );
      let off = Kept::Replaced {
         by:          OLD.to_owned(),
         auto_update: false,
      };
      assert!(
         off.describe().contains("Auto update is off"),
         "{}",
         off.describe()
      );
   }
}
