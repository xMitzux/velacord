use std::{
   ffi::{
      OsStr,
      OsString,
      c_void,
   },
   fs,
   os::windows::ffi::{
      OsStrExt as _,
      OsStringExt as _,
   },
   path::{
      Path,
      PathBuf,
   },
   ptr,
   slice,
};

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

impl Guid {
   #[expect(
      clippy::cast_possible_truncation,
      reason = "splits the u128 into its fields"
   )]
   const fn new(value: u128) -> Self {
      Self(
         (value >> 96) as u32,
         (value >> 80) as u16,
         (value >> 64) as u16,
         (value as u64).to_be_bytes(),
      )
   }
}

const FOLDER_PROGRAMS: Guid = Guid::new(0xA77F_5D77_2E2B_44C3_A6A2_ABA6_0105_4A51);
const FOLDER_DESKTOP: Guid = Guid::new(0xB4BF_CC3A_DB2C_424C_B029_7FE9_9A87_C641);
const FOLDER_USER_PINNED: Guid = Guid::new(0x9E39_95AB_1F9C_4F13_B827_48B2_4B6C_7174);
const SHELL_LINK: Guid = Guid::new(0x0002_1401_0000_0000_C000_0000_0000_0046);
const ISHELL_LINK_W: Guid = Guid::new(0x0002_14F9_0000_0000_C000_0000_0000_0046);
const IPERSIST_FILE: Guid = Guid::new(0x0000_010B_0000_0000_C000_0000_0000_0046);

const APARTMENT_THREADED: u32 = 2;
const INPROC_SERVER: u32 = 1;
const MAX_PATH: u16 = 260;

type SetText = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;

#[repr(C)]
struct ShellLink {
   query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
   _add_ref:        usize,
   release:         unsafe extern "system" fn(*mut c_void) -> u32,
   get_path:
      unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
   _ids:            [usize; 3],
   set_description: SetText,
   _working_dir:    [usize; 3],
   set_arguments:   SetText,
   _hotkey_show:    [usize; 4],
   get_icon:        unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> i32,
   set_icon:        unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
   _relative:       [usize; 2],
   set_path:        SetText,
}

#[repr(C)]
struct PersistFile {
   _unknown: [usize; 5],
   load:     unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
   save:     unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
}

#[link(name = "ole32")]
unsafe extern "system" {
   fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
   fn CoCreateInstance(
      class: *const Guid,
      outer: *mut c_void,
      context: u32,
      interface: *const Guid,
      out: *mut *mut c_void,
   ) -> i32;
   fn CoTaskMemFree(ptr: *mut c_void);
}

#[link(name = "shell32")]
unsafe extern "system" {
   fn SHGetKnownFolderPath(
      folder: *const Guid,
      flags: u32,
      token: *mut c_void,
      path: *mut *mut u16,
   ) -> i32;
}

struct Com(*mut c_void);

impl Com {
   fn vtable<T>(&self) -> &T {
      unsafe { &**self.0.cast::<*const T>() }
   }
}

impl Drop for Com {
   fn drop(&mut self) {
      unsafe { (self.vtable::<ShellLink>().release)(self.0) };
   }
}

fn check(result: i32, call: &str) -> misstep::Result<()> {
   if result < 0 {
      misstep::bail!("{call} failed ({result:#x})");
   }
   Ok(())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
   text.as_ref().encode_wide().chain([0]).collect()
}

fn known_folder(id: &Guid) -> misstep::Result<PathBuf> {
   let mut raw = ptr::null_mut::<u16>();
   check(
      unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &raw mut raw) },
      "SHGetKnownFolderPath",
   )?;
   let path = unsafe {
      let mut len = 0;
      while *raw.add(len) != 0 {
         len += 1;
      }
      OsString::from_wide(slice::from_raw_parts(raw, len))
   };
   unsafe { CoTaskMemFree(raw.cast()) };
   Ok(path.into())
}

fn new_link() -> misstep::Result<(Com, Com)> {
   let mut raw = ptr::null_mut();
   check(
      unsafe {
         CoCreateInstance(
            &SHELL_LINK,
            ptr::null_mut(),
            INPROC_SERVER,
            &ISHELL_LINK_W,
            &raw mut raw,
         )
      },
      "CoCreateInstance",
   )?;
   let link = Com(raw);
   let mut raw = ptr::null_mut();
   check(
      unsafe {
         (link.vtable::<ShellLink>().query_interface)(link.0, &IPERSIST_FILE, &raw mut raw)
      },
      "QueryInterface",
   )?;
   Ok((link, Com(raw)))
}

fn create(
   shortcut: &Path,
   target: &Path,
   args: &str,
   description: &str,
   icon: &Path,
) -> misstep::Result<()> {
   let (link, file) = new_link()?;
   let shell = link.vtable::<ShellLink>();
   let (target, args, description, icon) =
      (wide(target), wide(args), wide(description), wide(icon));
   unsafe {
      check((shell.set_path)(link.0, target.as_ptr()), "SetPath")?;
      check((shell.set_arguments)(link.0, args.as_ptr()), "SetArguments")?;
      check(
         (shell.set_description)(link.0, description.as_ptr()),
         "SetDescription",
      )?;
      check(
         (shell.set_icon)(link.0, icon.as_ptr(), 0),
         "SetIconLocation",
      )?;
   }
   let shortcut = wide(shortcut);
   check(
      unsafe { (file.vtable::<PersistFile>().save)(file.0, shortcut.as_ptr(), 1) },
      "Save",
   )
}

pub fn sync(app: &Path, launcher: &Path, remove: bool) -> misstep::Result<()> {
   let programs = known_folder(&FOLDER_PROGRAMS)?;
   let desktop = known_folder(&FOLDER_DESKTOP)?;
   let links = [
      (programs.join("Velacord.lnk"), "", "Discord with Velacord"),
      (desktop.join("Velacord.lnk"), "", "Discord with Velacord"),
      (
         programs.join("Velacord (access gate only).lnk"),
         "--no-runtime",
         "Discord past the access gate, without plugins",
      ),
   ];
   if remove {
      let client = crate::discord::opener(app).unwrap_or_else(|| app.join("Discord.exe"));
      init_com()?;
      for (lnk, ..) in &links {
         if Shortcut::load(lnk).is_ok_and(|link| same_path(&link.target, launcher)) {
            fs::remove_file(lnk)?;
         }
      }
      for lnk in discord_links()? {
         let _ = retarget(&lnk, |path| same_path(path, launcher), &client);
      }
      return Ok(());
   }
   init_com()?;
   for (lnk, args, description) in &links {
      if !lnk.exists() {
         create(lnk, launcher, args, description, launcher)?;
      }
   }
   Ok(())
}

pub fn route(app: &Path, launcher: &Path) -> misstep::Result<()> {
   init_com()?;
   for lnk in discord_links()? {
      let _ = retarget(&lnk, |path| crate::discord::is_client(app, path), launcher);
   }
   let client = crate::discord::client(app);
   for lnk in links()? {
      let repaired = if is_ours(&lnk) {
         give_own_icon(&lnk, launcher)
      } else if let Some(client) = &client {
         repair_icon(&lnk, launcher, client)
      } else {
         Ok(())
      };
      if let Err(err) = repaired {
         eprintln!("{}: {err}", lnk.display());
      }
   }
   Ok(())
}

fn init_com() -> misstep::Result<()> {
   check(
      unsafe { CoInitializeEx(ptr::null_mut(), APARTMENT_THREADED) },
      "CoInitializeEx",
   )
}

fn links() -> misstep::Result<Vec<PathBuf>> {
   let folders = [
      known_folder(&FOLDER_PROGRAMS)?,
      known_folder(&FOLDER_DESKTOP)?,
      known_folder(&FOLDER_USER_PINNED)?.join("TaskBar"),
   ];
   Ok(folders
      .iter()
      .filter_map(|folder| fs::read_dir(folder).ok())
      .flatten()
      .filter_map(Result::ok)
      .map(|entry| entry.path())
      .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")))
      .collect())
}

fn discord_links() -> misstep::Result<Vec<PathBuf>> {
   Ok(links()?
      .into_iter()
      .filter(|path| !is_ours(path))
      .collect())
}

fn is_ours(shortcut: &Path) -> bool {
   shortcut
      .file_name()
      .and_then(OsStr::to_str)
      .is_some_and(|name| name.starts_with("Velacord"))
}

fn same_path(left: &Path, right: &Path) -> bool {
   left.as_os_str().eq_ignore_ascii_case(right.as_os_str())
}

struct Shortcut {
   link:   Com,
   file:   Com,
   target: PathBuf,
   icon:   PathBuf,
}

impl Shortcut {
   fn load(path: &Path) -> misstep::Result<Self> {
      let (link, file) = new_link()?;
      let shell = link.vtable::<ShellLink>();
      let path = wide(path);
      check(
         unsafe { (file.vtable::<PersistFile>().load)(file.0, path.as_ptr(), 0) },
         "Load",
      )?;
      let mut target = [0u16; MAX_PATH as usize];
      check(
         unsafe {
            (shell.get_path)(
               link.0,
               target.as_mut_ptr(),
               i32::from(MAX_PATH),
               ptr::null_mut(),
               0,
            )
         },
         "GetPath",
      )?;
      let mut icon = [0u16; MAX_PATH as usize];
      let mut index = 0;
      check(
         unsafe {
            (shell.get_icon)(
               link.0,
               icon.as_mut_ptr(),
               i32::from(MAX_PATH),
               &raw mut index,
            )
         },
         "GetIconLocation",
      )?;
      Ok(Self {
         target: OsString::from_wide(until_nul(&target)).into(),
         icon: OsString::from_wide(until_nul(&icon)).into(),
         link,
         file,
      })
   }

   fn set_target(&self, target: &Path) -> misstep::Result<()> {
      let target = wide(target);
      check(
         unsafe { (self.link.vtable::<ShellLink>().set_path)(self.link.0, target.as_ptr()) },
         "SetPath",
      )
   }

   fn set_icon(&self, icon: &Path) -> misstep::Result<()> {
      let icon = wide(icon);
      check(
         unsafe { (self.link.vtable::<ShellLink>().set_icon)(self.link.0, icon.as_ptr(), 0) },
         "SetIconLocation",
      )
   }

   fn save(&self) -> misstep::Result<()> {
      check(
         unsafe { (self.file.vtable::<PersistFile>().save)(self.file.0, ptr::null(), 1) },
         "Save",
      )
   }
}

fn retarget(
   shortcut: &Path,
   matches: impl Fn(&Path) -> bool,
   target: &Path,
) -> misstep::Result<()> {
   let shortcut = Shortcut::load(shortcut)?;
   if !matches(&shortcut.target) {
      return Ok(());
   }
   shortcut.set_target(target)?;
   if shortcut.icon.as_os_str().is_empty() {
      shortcut.set_icon(&shortcut.target)?;
   }
   shortcut.save()
}

fn repair_icon(shortcut: &Path, launcher: &Path, icon: &Path) -> misstep::Result<()> {
   let shortcut = Shortcut::load(shortcut)?;
   if !same_path(&shortcut.target, launcher)
      || shortcut.icon.as_os_str().is_empty()
      || shortcut.icon.exists()
   {
      return Ok(());
   }
   shortcut.set_icon(icon)?;
   shortcut.save()
}

fn give_own_icon(shortcut: &Path, launcher: &Path) -> misstep::Result<()> {
   let shortcut = Shortcut::load(shortcut)?;
   let from_discord = shortcut
      .icon
      .parent()
      .is_some_and(|folder| crate::discord::is_client(folder, &shortcut.icon));
   if !same_path(&shortcut.target, launcher) || !(from_discord || !shortcut.icon.exists()) {
      return Ok(());
   }
   shortcut.set_icon(launcher)?;
   shortcut.save()
}

fn until_nul(units: &[u16]) -> &[u16] {
   &units[..units.iter().position(|&unit| unit == 0).unwrap_or(units.len())]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_velacord_shortcut_gets_the_velacord_icon_and_keeps_a_chosen_one() {
      init_com().unwrap();
      let folder = std::env::temp_dir().join(format!("velacord-shortcut-{}", std::process::id()));
      fs::create_dir_all(&folder).unwrap();
      let launcher = folder.join("velacord.exe");
      let chosen = folder.join("my.ico");
      for file in [&launcher, &chosen] {
         fs::write(file, b"").unwrap();
      }
      let gone = folder.join("phoenix-2.0.1").join("Discord.exe");
      for (icon, expected) in [(&gone, &launcher), (&chosen, &chosen), (&launcher, &launcher)] {
         let lnk = folder.join("Velacord.lnk");
         create(&lnk, &launcher, "", "Discord with Velacord", icon).unwrap();
         give_own_icon(&lnk, &launcher).unwrap();
         let found = Shortcut::load(&lnk).unwrap();
         assert!(same_path(&found.icon, expected), "{}", found.icon.display());
      }
      fs::remove_dir_all(&folder).unwrap();
   }
}
