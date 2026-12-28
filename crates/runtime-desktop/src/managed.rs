mod applied;

use std::{
   env,
   path::{
      Path,
      PathBuf,
   },
   sync::OnceLock,
};

pub use applied::{
   applied,
   kept,
   record_installed,
};
use phoenix_runtime::update::LoaderUpdates;

pub const STAMP: &str = if cfg!(windows) {
   "version.txt"
} else {
   "version"
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loader {
   Managed(PathBuf),
   Development(Option<PathBuf>),
}

impl Loader {
   fn of(loaded: Option<PathBuf>, installed: Option<&Path>) -> Self {
      match loaded {
         Some(loaded) if installed.is_some_and(|installed| is_installed(&loaded, installed)) => {
            Self::Managed(loaded)
         },
         loaded => Self::Development(loaded),
      }
   }

   pub fn updates(&self) -> LoaderUpdates {
      match self {
         Self::Managed(_) => LoaderUpdates::InApp,
         Self::Development(path) => LoaderUpdates::Development(path.clone()),
      }
   }
}

fn is_installed(loaded: &Path, installed: &Path) -> bool {
   let (Ok(this), Ok(ours)) = (loaded.canonicalize(), installed.canonicalize()) else {
      return false;
   };
   this == ours && installed.with_file_name(STAMP).is_file()
}

pub fn loader() -> &'static Loader {
   static LOADER: OnceLock<Loader> = OnceLock::new();

   LOADER.get_or_init(|| {
      let file = loaded_path().inspect_err(|err| log::warn!("loader path: {err}"));
      let loader = Loader::of(file.ok(), install_place().as_deref());
      if let Loader::Development(path) = &loader {
         let path = path.as_deref().map(Path::to_string_lossy);
         let path = path.unwrap_or_else(|| "unknown path".into());
         log::info!("development build ({path}), loader updates are off");
      }
      loader
   })
}

pub fn managed() -> Option<&'static Path> {
   match loader() {
      Loader::Managed(path) => Some(path),
      Loader::Development(_) => None,
   }
}

fn folder(variable: &str) -> Option<PathBuf> {
   let folder = env::var_os(variable).filter(|folder| !folder.is_empty())?;
   Some(folder.into())
}

#[cfg(windows)]
fn install_place() -> Option<PathBuf> {
   Some(folder("LOCALAPPDATA")?.join(r"Velacord\phoenix.dll"))
}

#[cfg(target_os = "macos")]
fn install_place() -> Option<PathBuf> {
   Some(folder("HOME")?.join("Library/Application Support/Velacord/libphoenix.dylib"))
}

#[cfg(target_os = "linux")]
fn install_place() -> Option<PathBuf> {
   let named = || {
      let launcher = std::fs::read_to_string(phoenix_ui_desktop::launcher()?).ok()?;
      Some(PathBuf::from(crate::recovery::script_value(
         &launcher, "home",
      )?))
   };
   let usual = || {
      let data = folder("XDG_DATA_HOME").or_else(|| Some(folder("HOME")?.join(".local/share")))?;
      Some(data.join("velacord"))
   };
   Some(named().or_else(usual)?.join("libphoenix.so"))
}

#[cfg(windows)]
pub fn loaded_path() -> Result<PathBuf, String> {
   use std::{
      ffi::OsString,
      io,
      os::windows::ffi::OsStringExt as _,
      ptr,
   };

   use windows_sys::Win32::System::LibraryLoader::{
      GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
      GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
      GetModuleFileNameW,
      GetModuleHandleExW,
   };

   const LONGEST: u32 = 1 << 15;

   let failed = |step: &str| format!("{step}: {}", io::Error::last_os_error());
   let how = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
   let inside = (loaded_path as *const ()).cast();
   let mut module = ptr::null_mut();
   if unsafe { GetModuleHandleExW(how, inside, &raw mut module) } == 0 {
      return Err(failed("GetModuleHandleExW"));
   }
   let mut path = vec![0; LONGEST as usize];
   let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), LONGEST) };
   match path.get(..len as usize) {
      Some(path) if (1..LONGEST).contains(&len) => Ok(OsString::from_wide(path).into()),
      _ => Err(failed("GetModuleFileNameW")),
   }
}

#[cfg(unix)]
pub fn loaded_path() -> Result<PathBuf, String> {
   use std::{
      ffi::{
         CStr,
         OsStr,
      },
      mem::MaybeUninit,
      os::unix::ffi::OsStrExt as _,
   };

   let mut place = MaybeUninit::<libc::Dl_info>::zeroed();
   let inside = (loaded_path as *const ()).cast();
   let found = unsafe { libc::dladdr(inside, place.as_mut_ptr()) } != 0;
   let name = unsafe { place.assume_init() }.dli_fname;
   if !found || name.is_null() {
      return Err("dladdr found no file for the loader".to_owned());
   }
   let name = unsafe { CStr::from_ptr(name) };
   Ok(OsStr::from_bytes(name.to_bytes()).into())
}

#[cfg(test)]
mod tests {
   use std::{
      fs,
      process,
   };

   use super::*;

   #[test]
   fn only_the_loader_the_launcher_put_there_is_managed() {
      let folder = env::temp_dir().join(format!("velacord-managed-{}", process::id()));
      let (home, target) = (folder.join("Velacord"), folder.join("target"));
      let (installed, built) = (home.join("loader.bin"), target.join("loader.bin"));
      for (folder, loader) in [(&home, &installed), (&target, &built)] {
         fs::create_dir_all(folder).unwrap();
         fs::write(loader, "loader").unwrap();
      }
      let of = |loaded: &Path| Loader::of(Some(loaded.to_path_buf()), Some(&installed));

      let unstamped = Loader::Development(Some(installed.clone()));
      assert_eq!(of(&installed), unstamped);
      fs::write(home.join(STAMP), "1").unwrap();
      fs::write(target.join(STAMP), "1").unwrap();
      assert_eq!(of(&installed), Loader::Managed(installed.clone()));
      let roundabout = home.join("../Velacord/./loader.bin");
      assert_eq!(of(&roundabout), Loader::Managed(roundabout.clone()));

      let development = Loader::Development(Some(built.clone()));
      assert_eq!(of(&built), development);
      assert_eq!(Loader::of(Some(built.clone()), None), development);
      assert_eq!(
         Loader::of(None, Some(&installed)),
         Loader::Development(None)
      );
      let missing = home.join("missing.bin");
      assert!(!is_installed(&missing, &missing));
      fs::remove_dir_all(folder).unwrap();
   }

   #[test]
   fn only_a_managed_loader_updates_inside_the_app() {
      let path = PathBuf::from("loader.bin");
      let updates = Loader::Managed(path.clone()).updates();
      assert_eq!(updates, LoaderUpdates::InApp);
      let updates = Loader::Development(Some(path.clone())).updates();
      assert_eq!(updates, LoaderUpdates::Development(Some(path)));
   }

   #[test]
   fn this_program_knows_its_own_file() {
      let loaded = loaded_path().unwrap().canonicalize().unwrap();
      let running = env::current_exe().unwrap().canonicalize().unwrap();
      assert_eq!(loaded, running);
   }
}
