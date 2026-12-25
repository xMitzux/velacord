#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)] mod card;
#[cfg(windows)] mod channel;
#[cfg(windows)] mod discord;
#[cfg(windows)] mod http;
#[cfg(any(windows, test))] mod loaders;
#[cfg(windows)] mod shortcuts;
#[cfg(windows)] mod signing;
#[cfg(any(windows, test))] mod version_info;

#[cfg(windows)]
fn main() {
   misstep::install_panic_hook();
   let args = std::env::args().collect::<Vec<_>>();
   if args.len() == 3 && args[1] == "--stream-card" {
      card::run(&args[2]);
   }
   if let Err(err) = windows::run() {
      windows::alert(&windows::describe(&err));
      std::process::exit(1);
   }
}

#[cfg(not(windows))]
fn main() {
   eprintln!("phoenix-inject only runs on Windows");
}

#[cfg(windows)]
mod windows {
   use std::{
      env,
      ffi::{
         OsStr,
         OsString,
         c_void,
      },
      fs,
      io,
      os::windows::ffi::{
         OsStrExt,
         OsStringExt,
      },
      path::{
         Path,
         PathBuf,
      },
      process::Command,
      ptr,
      thread,
      time::Duration,
   };

   use misstep::{
      OptionExt,
      ResultExt,
   };

   type Handle = *mut c_void;

   #[repr(C)]
   struct ProcessInformation {
      process:    Handle,
      thread:     Handle,
      process_id: u32,
      thread_id:  u32,
   }

   const LAUNCHER_ASSET: &str = if cfg!(target_arch = "aarch64") {
      "velacord-windows-aarch64.exe"
   } else {
      "velacord-windows-x86_64.exe"
   };
   const SITE: &str = "https://assets.velacord.dev";
   const RELEASES: &str = "https://github.com/xMitzux/velacord-releases/releases/latest/download";
   const LOADER_ASSET: &str = if cfg!(target_arch = "aarch64") {
      "phoenix-windows-aarch64.dll"
   } else {
      "phoenix-windows-x86_64.dll"
   };
   const PLATFORM: &str = if cfg!(target_arch = "aarch64") {
      "windows-aarch64"
   } else {
      "windows-x86_64"
   };

   const DOWNLOAD_TIME: Duration = Duration::from_secs(300);
   const CHECK_TIME: Duration = Duration::from_secs(10);
   const QUICK_CHECK_TIME: Duration = Duration::from_millis(1500);

   const CREATE_SUSPENDED: u32 = 0x4;
   const MEM_COMMIT_RESERVE: u32 = 0x3000;
   const PAGE_READWRITE: u32 = 0x4;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn CreateProcessW(
         application: *const u16,
         command_line: *mut u16,
         process_attributes: *const c_void,
         thread_attributes: *const c_void,
         inherit_handles: i32,
         flags: u32,
         environment: *const c_void,
         directory: *const u16,
         startup: *const c_void,
         info: *mut ProcessInformation,
      ) -> i32;
      fn VirtualAllocEx(
         process: Handle,
         address: *const c_void,
         size: usize,
         kind: u32,
         protect: u32,
      ) -> *mut c_void;
      fn WriteProcessMemory(
         process: Handle,
         address: *mut c_void,
         buffer: *const c_void,
         size: usize,
         written: *mut usize,
      ) -> i32;
      fn GetModuleHandleW(name: *const u16) -> Handle;
      fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
      fn LoadLibraryW(name: *const u16) -> Handle;
      fn QueueUserAPC(function: *mut c_void, thread: Handle, data: usize) -> u32;
      fn ResumeThread(thread: Handle) -> u32;
      fn TerminateProcess(process: Handle, code: u32) -> i32;
      fn CloseHandle(handle: Handle) -> i32;
      fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
      fn Process32FirstW(snapshot: Handle, entry: *mut c_void) -> i32;
      fn Process32NextW(snapshot: Handle, entry: *mut c_void) -> i32;
      fn Module32FirstW(snapshot: Handle, entry: *mut c_void) -> i32;
      fn Module32NextW(snapshot: Handle, entry: *mut c_void) -> i32;
      fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> Handle;
      fn QueryFullProcessImageNameW(
         process: Handle,
         flags: u32,
         name: *mut u16,
         size: *mut u32,
      ) -> i32;
      fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
   }

   #[link(name = "advapi32")]
   unsafe extern "system" {
      fn RegDeleteKeyValueW(key: isize, sub_key: *const u16, value: *const u16) -> i32;
      fn RegOpenKeyExW(
         key: isize,
         sub_key: *const u16,
         options: u32,
         access: u32,
         out: *mut isize,
      ) -> i32;
      fn RegEnumValueW(
         key: isize,
         index: u32,
         name: *mut u16,
         name_len: *mut u32,
         reserved: *const u32,
         kind: *mut u32,
         data: *mut u8,
         data_len: *mut u32,
      ) -> i32;
      fn RegSetKeyValueW(
         key: isize,
         sub_key: *const u16,
         name: *const u16,
         kind: u32,
         data: *const c_void,
         size: u32,
      ) -> i32;
      fn RegCloseKey(key: isize) -> i32;
   }

   const CURRENT_USER: isize = 0x8000_0001_u32.cast_signed() as isize;

   #[link(name = "gdi32")]
   unsafe extern "system" {
      fn RemoveFontResourceW(file: *const u16) -> i32;
   }

   #[link(name = "user32")]
   unsafe extern "system" {
      fn MessageBoxW(window: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
      fn EnumWindows(each: unsafe extern "system" fn(isize, isize) -> i32, data: isize) -> i32;
      fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
      fn GetClassNameW(window: isize, name: *mut u16, most: i32) -> i32;
      fn IsWindowVisible(window: isize) -> i32;
      fn IsIconic(window: isize) -> i32;
      fn ShowWindow(window: isize, show: i32) -> i32;
      fn SetForegroundWindow(window: isize) -> i32;
   }

   unsafe extern "system" fn shown_window(window: isize, data: isize) -> i32 {
      let found = unsafe { &mut *(data as *mut (Vec<u32>, isize)) };
      let mut pid = 0u32;
      let mut class = [0u16; 32];
      let length = unsafe {
         GetWindowThreadProcessId(window, &raw mut pid);
         GetClassNameW(window, class.as_mut_ptr(), 32)
      };
      let length = usize::try_from(length).unwrap_or(0);
      let ours = found.0.contains(&pid)
         && unsafe { IsWindowVisible(window) } != 0
         && class[..length].iter().copied().eq("Zed::Window".encode_utf16());
      if ours {
         found.1 = window;
      }
      i32::from(!ours)
   }

   fn bring_back(pids: Vec<u32>) -> bool {
      const SW_RESTORE: i32 = 9;
      let mut found = (pids, 0isize);
      unsafe { EnumWindows(shown_window, (&raw mut found).addr().cast_signed()) };
      let window = found.1;
      if window == 0 {
         return false;
      }
      unsafe {
         if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
         }
         SetForegroundWindow(window);
      }
      true
   }

   fn site() -> misstep::Result<String> {
      let site = env::var("VELACORD_SITE").unwrap_or_else(|_| SITE.to_owned());
      if !site_allowed(&site) {
         misstep::bail!("VELACORD_SITE must be https:// or a localhost server, not {site}");
      }
      Ok(site.trim_end_matches('/').to_owned())
   }

   fn site_allowed(site: &str) -> bool {
      site.starts_with("https://")
         || ["http://127.0.0.1", "http://localhost"]
            .iter()
            .any(|local| {
               site
                  .strip_prefix(local)
                  .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
            })
   }

   pub fn alert(text: &str) {
      message(text, 0x10);
   }

   fn inform(text: &str) {
      message(text, 0x40);
   }

   fn message(text: &str, icon: u32) {
      unsafe {
         MessageBoxW(
            ptr::null_mut(),
            wide(text).as_ptr(),
            wide("Velacord").as_ptr(),
            icon,
         )
      };
   }

   pub fn describe(err: &misstep::Report) -> String {
      let mut contexts = err.contexts().iter().rev();
      let Some(headline) = contexts.next() else {
         return err.to_string();
      };
      let details = contexts
         .map(ToString::to_string)
         .chain(err.chain().map(ToString::to_string))
         .collect::<Vec<_>>()
         .join(": ");
      format!("{headline}\n\nDetails: {details}")
   }

   fn ask(text: &str) -> bool {
      unsafe {
         MessageBoxW(
            ptr::null_mut(),
            wide(text).as_ptr(),
            wide("Velacord").as_ptr(),
            0x24,
         ) == 6
      }
   }

   const SNAPSHOT_PROCESSES: u32 = 0x2;
   const SNAPSHOT_MODULES: u32 = 0x8 | 0x10;
   const PROCESS_ACCESS: u32 = 0x0010_1001;

   fn entry_text(entry: &[u8], at: usize) -> OsString {
      let units: Vec<u16> = entry[at..]
         .as_chunks::<2>()
         .0
         .iter()
         .map(|pair| u16::from_le_bytes(*pair))
         .take_while(|&unit| unit != 0)
         .collect();
      OsString::from_wide(&units)
   }

   fn running(exe: &Path) -> Vec<(Handle, u32)> {
      let name = exe.file_name().unwrap_or_default();
      let want = exe.as_os_str().to_string_lossy().to_lowercase();
      let channel = |exe: &Path| {
         let root = crate::channel::root(exe.parent()?)?;
         Some(root.as_os_str().to_string_lossy().to_lowercase())
      };
      let want_channel = channel(exe);
      let snapshot = unsafe { CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0) };
      if snapshot as isize == -1 {
         return Vec::new();
      }
      let mut entry = [0u64; 71];
      entry[0] = 568;
      let mut found = Vec::new();
      let mut more = unsafe { Process32FirstW(snapshot, entry.as_mut_ptr().cast()) } != 0;
      while more {
         let bytes: &[u8] = as_bytes(&entry);
         let pid = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
         if entry_text(bytes, 44).eq_ignore_ascii_case(name) {
            let process = unsafe { OpenProcess(PROCESS_ACCESS, 0, pid) };
            if !process.is_null() {
               let mut path = [0u16; 1024];
               let mut len = u32::try_from(path.len()).unwrap_or(1024);
               let named = unsafe {
                  QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &raw mut len)
               } != 0;
               let path = String::from_utf16_lossy(&path[..len as usize]).to_lowercase();
               let same = path == want
                  || want_channel.is_some() && channel(Path::new(&path)) == want_channel;
               if named && same {
                  found.push((process, pid));
               } else {
                  unsafe { CloseHandle(process) };
               }
            }
         }
         more = unsafe { Process32NextW(snapshot, entry.as_mut_ptr().cast()) } != 0;
      }
      unsafe { CloseHandle(snapshot) };
      found
   }

   fn has_module(pid: u32, dll: &OsStr) -> bool {
      let snapshot = unsafe { CreateToolhelp32Snapshot(SNAPSHOT_MODULES, pid) };
      if snapshot as isize == -1 {
         return false;
      }
      let mut entry = [0u64; 135];
      entry[0] = 1080;
      let mut found = false;
      let mut more = unsafe { Module32FirstW(snapshot, entry.as_mut_ptr().cast()) } != 0;
      while more && !found {
         found = entry_text(as_bytes(&entry), 48).eq_ignore_ascii_case(dll);
         more = unsafe { Module32NextW(snapshot, entry.as_mut_ptr().cast()) } != 0;
      }
      unsafe { CloseHandle(snapshot) };
      found
   }

   const fn as_bytes(words: &[u64]) -> &[u8] {
      unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
   }

   fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
      text.as_ref().encode_wide().chain([0]).collect()
   }

   fn append_quoted(command: &mut Vec<u16>, arg: &OsStr) {
      const QUOTE: u16 = b'"' as u16;
      const SLASH: u16 = b'\\' as u16;
      command.push(QUOTE);
      let mut slashes = 0;
      for unit in arg.encode_wide() {
         if unit == SLASH {
            slashes += 1;
            continue;
         }
         let count = if unit == QUOTE {
            slashes * 2 + 1
         } else {
            slashes
         };
         command.extend(std::iter::repeat_n(SLASH, count));
         command.push(unit);
         slashes = 0;
      }
      command.extend(std::iter::repeat_n(SLASH, slashes * 2));
      command.push(QUOTE);
   }

   fn check(ok: bool) -> io::Result<()> {
      if ok {
         Ok(())
      } else {
         Err(io::Error::last_os_error())
      }
   }

   fn wait_pid(
      args: &mut std::iter::Peekable<impl Iterator<Item = OsString>>,
   ) -> misstep::Result<Option<u32>> {
      if args.next_if(|arg| arg == "--wait-pid").is_none() {
         return Ok(None);
      }
      let pid = args
         .next()
         .and_then(|pid| pid.to_str()?.parse::<u32>().ok())
         .context("--wait-pid needs a process id")?;
      Ok(Some(pid))
   }

   fn wait_for_exit(pid: u32, timeout: Duration) {
      const SYNCHRONIZE: u32 = 0x0010_0000;
      let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
      if process.is_null() {
         return;
      }
      let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
      unsafe {
         WaitForSingleObject(process, millis);
         CloseHandle(process);
      }
   }

   const SELF_UPDATED: &str = "VELACORD_SELF_UPDATED";
   const CHANNEL_VAR: &str = "VELACORD_CHANNEL";
   const DISCORD_VAR: &str = "VELACORD_DISCORD";

   #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
   enum Channel {
      #[default]
      Stable,
      Prerelease,
   }

   impl Channel {
      fn parse(name: &str) -> Option<Self> {
         match name.trim() {
            "stable" => Some(Self::Stable),
            "prerelease" => Some(Self::Prerelease),
            _ => None,
         }
      }

      const fn name(self) -> &'static str {
         match self {
            Self::Stable => "stable",
            Self::Prerelease => "prerelease",
         }
      }

      fn base(self, site: &str) -> String {
         match self {
            Self::Stable => site.to_owned(),
            Self::Prerelease => format!("{site}/prerelease"),
         }
      }

      fn of_version(version: &str) -> Self {
         if version.contains("-pre.") {
            Self::Prerelease
         } else {
            Self::Stable
         }
      }

      fn from_conf(conf: &str) -> Self {
         conf
            .lines()
            .rev()
            .find_map(|line| {
               let (key, value) = line.split_once('=')?;
               (key.trim() == "channel").then_some(value)
            })
            .and_then(Self::parse)
            .unwrap_or_default()
      }
   }

   fn channel_arg(
      args: &mut std::iter::Peekable<impl Iterator<Item = OsString>>,
   ) -> misstep::Result<Option<Channel>> {
      if args.next_if(|arg| arg == "--channel").is_none() {
         return Ok(None);
      }
      let name = args
         .next()
         .context("--channel needs stable or prerelease")?;
      named_channel(&name.to_string_lossy()).map(Some)
   }

   fn discord_arg(
      args: &mut std::iter::Peekable<impl Iterator<Item = OsString>>,
   ) -> misstep::Result<Option<PathBuf>> {
      if args.next_if(|arg| arg == "--discord").is_none() {
         return Ok(None);
      }
      let dir = args
         .next()
         .filter(|dir| !dir.is_empty())
         .context("--discord needs the folder Discord Phoenix is installed in")?;
      Ok(Some(PathBuf::from(dir)))
   }

   fn dev_run(args: &[OsString]) -> bool {
      args
         .iter()
         .take_while(|arg| *arg != "--")
         .any(|arg| is_dll(arg))
   }

   fn is_dll(arg: &OsStr) -> bool {
      Path::new(arg)
         .extension()
         .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
   }

   const DISCORD_FILE: &str = "discord.txt";

   fn default_app(local: &Path) -> PathBuf {
      local.join(r"DiscordPhoenix\app")
   }

   fn saved_app(home: &Path) -> Option<PathBuf> {
      let saved = PathBuf::from(fs::read_to_string(home.join(DISCORD_FILE)).ok()?.trim());
      if let Some(app) = crate::discord::app_in(&saved) {
         return Some(app);
      }
      saved.join("Update.exe").is_file().then_some(saved)
   }

   fn save_app(home: &Path, app: &Path) {
      let saved = crate::discord::saved_path(app);
      let _ = fs::create_dir_all(home)
         .and_then(|()| fs::write(home.join(DISCORD_FILE), saved.as_os_str().as_encoded_bytes()));
   }

   fn discord_app(
      local: &Path,
      home: &Path,
      asked: Option<PathBuf>,
      installing: bool,
   ) -> Option<PathBuf> {
      let var = env::var_os(DISCORD_VAR)
         .filter(|dir| !dir.is_empty())
         .map(PathBuf::from);
      let app = if let Some(dir) = asked {
         let app = crate::discord::app_in(&dir);
         if installing && let Some(app) = &app {
            save_app(home, app);
         }
         app.unwrap_or(dir)
      } else if let Some(dir) = var {
         crate::discord::app_in(&dir).unwrap_or(dir)
      } else if let Some(app) = saved_app(home).filter(|_| !installing) {
         app
      } else {
         let mut found = crate::discord::installs(local);
         let picked = match found.len() {
            0 => return Some(default_app(local)),
            1 => 0,
            _ => pick(&found, &default_app(local))?,
         };
         let app = found.swap_remove(picked);
         save_app(home, &app);
         app
      };
      unsafe { env::set_var(DISCORD_VAR, crate::discord::saved_path(&app)) };
      Some(app)
   }

   #[repr(C, packed)]
   struct TaskButton {
      id:   i32,
      text: *const u16,
   }

   #[repr(C, packed)]
   struct TaskConfig {
      size:              u32,
      parent:            Handle,
      instance:          Handle,
      flags:             i32,
      common_buttons:    i32,
      title:             *const u16,
      icon:              *const u16,
      instruction:       *const u16,
      content:           *const u16,
      button_count:      u32,
      buttons:           *const TaskButton,
      default_button:    i32,
      radio_count:       u32,
      radios:            *const TaskButton,
      default_radio:     i32,
      verification:      *const u16,
      expanded:          *const u16,
      expanded_control:  *const u16,
      collapsed_control: *const u16,
      footer_icon:       *const u16,
      footer:            *const u16,
      callback:          *const c_void,
      callback_data:     isize,
      width:             u32,
   }

   fn pick(apps: &[PathBuf], default: &Path) -> Option<usize> {
      let labels: Vec<String> = apps
         .iter()
         .map(|app| {
            let version = crate::discord::phoenix(app)
               .and_then(|exe| crate::discord::version(&exe))
               .unwrap_or_else(|| "of an unknown version".to_owned());
            let flavor = app
               .ancestors()
               .filter_map(|dir| dir.file_name()?.to_str())
               .find_map(|name| match name {
                  "DiscordCanary" => Some("Discord Canary"),
                  "DiscordPTB" => Some("Discord PTB"),
                  "DiscordDevelopment" => Some("Discord Development"),
                  _ => None,
               })
               .unwrap_or("Discord");
            format!("{flavor} {version}\n{}", app.display())
         })
         .collect();
      match command_links(&labels) {
         Choice::Picked(index) => Some(index),
         Choice::Declined => None,
         Choice::NoDialog => {
            let index = apps.iter().position(|app| app == default).unwrap_or(0);
            alert(&format!(
               "Velacord found {} Discord Phoenix installs and starts the one in {}.\n\nRun the \
                Velacord installer with --discord <folder> to start another.",
               apps.len(),
               apps[index].display()
            ));
            Some(index)
         },
      }
   }

   enum Choice {
      Picked(usize),
      Declined,
      NoDialog,
   }

   fn command_links(labels: &[String]) -> Choice {
      type Show = unsafe extern "system" fn(*const TaskConfig, *mut i32, *mut i32, *mut i32) -> i32;
      const FIRST: i32 = 100;
      let comctl = unsafe { LoadLibraryW(wide("comctl32.dll").as_ptr()) };
      if comctl.is_null() {
         return Choice::NoDialog;
      }
      let show = unsafe { GetProcAddress(comctl, c"TaskDialogIndirect".as_ptr().cast()) };
      if show.is_null() {
         return Choice::NoDialog;
      }
      let show: Show = unsafe { std::mem::transmute(show) };
      let texts: Vec<Vec<u16>> = labels.iter().map(wide).collect();
      let buttons: Vec<TaskButton> = texts
         .iter()
         .zip(FIRST..)
         .map(|(text, id)| TaskButton { id, text: text.as_ptr() })
         .collect();
      let title = wide("Velacord");
      let instruction = wide("Which Discord should Velacord start?");
      let content = wide(
         "Velacord found more than one Discord Phoenix install and starts the one you pick from \
          now on. Run the Velacord installer again to switch.",
      );
      let config = TaskConfig {
         size: size_of::<TaskConfig>().try_into().unwrap_or(u32::MAX),
         parent: ptr::null_mut(),
         instance: ptr::null_mut(),
         flags: 0x18,
         common_buttons: 0x8,
         title: title.as_ptr(),
         icon: ptr::null(),
         instruction: instruction.as_ptr(),
         content: content.as_ptr(),
         button_count: buttons.len().try_into().unwrap_or(0),
         buttons: buttons.as_ptr(),
         default_button: FIRST,
         radio_count: 0,
         radios: ptr::null(),
         default_radio: 0,
         verification: ptr::null(),
         expanded: ptr::null(),
         expanded_control: ptr::null(),
         collapsed_control: ptr::null(),
         footer_icon: ptr::null(),
         footer: ptr::null(),
         callback: ptr::null(),
         callback_data: 0,
         width: 0,
      };
      let mut chosen = 0;
      let result =
         unsafe { show(&raw const config, &raw mut chosen, ptr::null_mut(), ptr::null_mut()) };
      if result < 0 {
         return Choice::NoDialog;
      }
      usize::try_from(chosen - FIRST)
         .ok()
         .filter(|&index| index < labels.len())
         .map_or(Choice::Declined, Choice::Picked)
   }

   fn take_env() -> (bool, Option<String>) {
      let self_updated = env::var_os(SELF_UPDATED).is_some();
      let channel = env::var(CHANNEL_VAR).ok().filter(|name| !name.is_empty());
      unsafe {
         env::remove_var(SELF_UPDATED);
         env::remove_var(CHANNEL_VAR);
      }
      (self_updated, channel)
   }

   fn asked_channel(
      args: &mut std::iter::Peekable<impl Iterator<Item = OsString>>,
      var: Option<&str>,
   ) -> misstep::Result<Option<Channel>> {
      if let Some(channel) = channel_arg(args)? {
         return Ok(Some(channel));
      }
      var.map(named_channel).transpose()
   }

   fn named_channel(name: &str) -> misstep::Result<Channel> {
      Channel::parse(name).with_context(|| {
         format!("There is no Velacord channel named {name:?}. Use stable or prerelease.")
      })
   }

   const DATA_FOLDER: &str = "VelacordData";

   fn conf_path(local: &Path, app: &Path) -> PathBuf {
      let data = local.join(DATA_FOLDER);
      if data.is_dir() {
         return data.join("launcher.conf");
      }
      crate::discord::data_dir(local, app)
         .join("velacord")
         .join("launcher.conf")
   }

   fn channel(local: &Path, app: &Path, asked: Option<Channel>) -> misstep::Result<Channel> {
      let path = conf_path(local, app);
      let conf = match fs::read_to_string(&path) {
         Ok(conf) => conf,
         Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
         Err(err) if asked.is_some() => {
            misstep::bail!("Velacord couldn't read {}: {err}", path.display());
         },
         Err(_) => return Ok(Channel::default()),
      };
      let Some(asked) = asked else {
         return Ok(Channel::from_conf(&conf));
      };
      if Channel::from_conf(&conf) != asked {
         let fresh = path.with_extension("conf.launcher");
         fs::create_dir_all(path.parent().unwrap_or(local))
            .and_then(|()| fs::write(&fresh, with_channel(&conf, asked)))
            .and_then(|()| fs::rename(&fresh, &path))
            .with_context(|| format!("Velacord couldn't save its channel in {}.", path.display()))?;
      }
      Ok(asked)
   }

   fn with_channel(conf: &str, channel: Channel) -> String {
      let mut text = String::new();
      for line in conf.lines() {
         if line
            .split_once('=')
            .is_none_or(|(key, _)| key.trim() != "channel")
         {
            text.push_str(line);
            text.push('\n');
         }
      }
      text.push_str("channel=");
      text.push_str(channel.name());
      text.push('\n');
      text
   }

   pub fn run() -> misstep::Result<()> {
      let local = env::var_os("LOCALAPPDATA")
         .filter(|dir| !dir.is_empty())
         .map(PathBuf::from)
         .context("Windows didn't say where your AppData folder is (LOCALAPPDATA is unset).")?;
      let home = local.join("Velacord");
      let launched_at = std::time::SystemTime::now()
         .duration_since(std::time::UNIX_EPOCH)
         .map_or(0, |since| since.as_millis());
      let (self_updated, channel_var) = take_env();
      let mut args = env::args_os().skip(1).peekable();
      if let Some(pid) = wait_pid(&mut args)? {
         wait_for_exit(pid, Duration::from_secs(15));
      }
      let asked = asked_channel(&mut args, channel_var.as_deref())?;
      let asked_app = discord_arg(&mut args)?;
      if args.next_if(|arg| arg == "--uninstall").is_some() {
         let aside = step_aside(&home)
            .context("Velacord couldn't start its uninstaller. Nothing was changed. Try again.")?;
         if aside {
            return Ok(());
         }
         let settings = settings_arg(&mut args);
         uninstall(&local, &home, asked_app.as_deref(), settings.as_deref());
         return Ok(());
      }
      let args: Vec<OsString> = args.collect();
      let installing =
         !dev_run(&args) && !same_file(&env::current_exe()?, &home.join("velacord.exe"));
      let mut args = args.into_iter().peekable();
      let Some(app) = discord_app(&local, &home, asked_app, installing) else {
         return Ok(());
      };
      let mut no_runtime = false;
      while args
         .next_if(|arg| arg == "--no-runtime" || arg == "--gate-only")
         .is_some()
      {
         no_runtime = true;
      }
      let exe = phoenix_exe(&app)?;
      let explicit = args.next_if(|arg| is_dll(arg));
      while args
         .next_if(|arg| arg == "--no-runtime" || arg == "--gate-only")
         .is_some()
      {
         no_runtime = true;
      }
      let launcher = if explicit.is_some() {
         env::current_exe()?
      } else {
         home.join("velacord.exe")
      };
      let dll = if let Some(path) = &explicit {
         PathBuf::from(path)
      } else if let Some(dll) = install(&local, &home, &app, self_updated, asked)? {
         dll
      } else {
         return Ok(());
      };
      let dll = dll
         .canonicalize()
         .context("Velacord couldn't find its phoenix.dll. Open Velacord again to download it.")?;
      args.next_if(|arg| arg == "--");
      let args: Vec<OsString> = args.collect();

      let open = running(&exe);
      if !open.is_empty() {
         let dll_name = dll.file_name().unwrap_or_default();
         let with_velacord = open.iter().any(|&(_, pid)| has_module(pid, dll_name));
         let restart = if no_runtime {
            ask(
               "Discord is already running.\n\nRestart it without the Velacord plugin runtime? A \
                call you are in will end.",
            )
         } else {
            !with_velacord
               && ask(
                  "Discord is already running without Velacord.\n\nRestart it with Velacord? A call \
                   you are in will end.",
               )
         };
         let pids = open.iter().map(|&(_, pid)| pid).collect::<Vec<_>>();
         for &(process, _) in &open {
            if restart {
               unsafe { TerminateProcess(process, 0) };
            }
         }
         for (process, _) in open {
            if restart {
               unsafe { WaitForSingleObject(process, 5000) };
            }
            unsafe { CloseHandle(process) };
         }
         if !restart {
            if with_velacord && (!args.is_empty() || !bring_back(pids)) {
               Command::new(&exe).args(&args).current_dir(&app).spawn()?;
            }
            return Ok(());
         }
      }

      let app = match crate::discord::apply(&home, &app) {
         Ok(app) => app,
         Err(err) => {
            alert(&format!("{err:#}"));
            app
         },
      };
      let exe = crate::discord::client(&app).unwrap_or(exe);
      set_restart_env(&launcher, explicit.as_ref().map(|_| dll.as_path()), no_runtime);
      unsafe { env::set_var("VELACORD_LAUNCHED_AT", launched_at.to_string()) };
      launch(&exe, &app, &dll, &args).context(
         "Velacord couldn't start Discord. If an antivirus blocked it, allow Velacord and open it \
          again.",
      )
   }

   fn phoenix_exe(app: &Path) -> misstep::Result<PathBuf> {
      if let Some(exe) = crate::discord::phoenix(app) {
         return Ok(exe);
      }
      if crate::discord::client(app).is_some() {
         misstep::bail!(
            "{} holds the Electron Discord app. Velacord runs on Discord Phoenix only.",
            app.display()
         );
      }
      misstep::bail!(
         "Discord Phoenix is not installed in {}. Install it first, then open Velacord again.",
         app.display()
      );
   }

   fn set_restart_env(launcher: &Path, explicit_dll: Option<&Path>, no_runtime: bool) {
      let mut restart_args = Vec::new();
      if no_runtime {
         restart_args.extend("--no-runtime ".encode_utf16());
      }
      if let Some(dll) = explicit_dll {
         append_quoted(&mut restart_args, dll.as_os_str());
         restart_args.push(u16::from(b' '));
      }
      restart_args.extend("--".encode_utf16());
      unsafe {
         env::set_var("VELACORD_RESTART_EXE", launcher);
         env::set_var("VELACORD_RESTART_ARGS", OsString::from_wide(&restart_args));
         if no_runtime {
            env::set_var("VELACORD_GATE_ONLY", "1");
         }
      }
   }

   fn launch(
      exe: &Path,
      app: &Path,
      dll: &Path,
      args: &[OsString],
   ) -> misstep::Result<()> {
      let mut command = Vec::new();
      append_quoted(&mut command, exe.as_os_str());
      for arg in args {
         command.push(u16::from(b' '));
         append_quoted(&mut command, arg);
      }
      command.push(0);

      let mut startup = [0u64; 13];
      startup[0] = 104;
      let mut info = ProcessInformation {
         process:    ptr::null_mut(),
         thread:     ptr::null_mut(),
         process_id: 0,
         thread_id:  0,
      };
      check(unsafe {
         CreateProcessW(
            wide(exe).as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_SUSPENDED,
            ptr::null(),
            wide(app).as_ptr(),
            startup.as_ptr().cast(),
            &raw mut info,
         ) != 0
      })?;

      let queued = queue_load(&info, &wide(dll));
      if queued.is_err() {
         unsafe { TerminateProcess(info.process, 1) };
      } else {
         unsafe { ResumeThread(info.thread) };
      }
      unsafe {
         CloseHandle(info.thread);
         CloseHandle(info.process);
      }
      queued?;
      println!(
         "started Discord (pid {}) with {}",
         info.process_id,
         dll.display()
      );
      Ok(())
   }

   fn queue_load(info: &ProcessInformation, dll: &[u16]) -> io::Result<()> {
      let size = size_of_val(dll);
      let remote = unsafe {
         VirtualAllocEx(
            info.process,
            ptr::null(),
            size,
            MEM_COMMIT_RESERVE,
            PAGE_READWRITE,
         )
      };
      check(!remote.is_null())?;
      check(unsafe {
         WriteProcessMemory(
            info.process,
            remote,
            dll.as_ptr().cast(),
            size,
            ptr::null_mut(),
         ) != 0
      })?;
      let load = unsafe {
         GetProcAddress(
            GetModuleHandleW(wide("kernel32.dll").as_ptr()),
            c"LoadLibraryW".as_ptr().cast(),
         )
      };
      check(!load.is_null())?;
      check(unsafe { QueueUserAPC(load, info.thread, remote as usize) } != 0)
   }

   fn install(
      local: &Path,
      home: &Path,
      app: &Path,
      self_updated: bool,
      asked: Option<Channel>,
   ) -> misstep::Result<Option<PathBuf>> {
      let channel = channel(local, app, asked)?;
      fs::create_dir_all(home)?;
      let launcher = home.join("velacord.exe");
      let _ = fs::remove_file(home.join("velacord.exe.old"));
      let me = env::current_exe()?;
      let copied = !same_file(&me, &launcher);
      if copied {
         fs::copy(&me, &launcher).with_context(|| {
            format!("Velacord couldn't install itself into {}.", home.display())
         })?;
         let _ = crate::shortcuts::sync(app, &launcher, false);
      }
      if saved_app(home).as_deref() == Some(app) {
         let _ = crate::shortcuts::route(app, &launcher);
      }
      let dll = home.join("phoenix.dll");
      let auto = auto_update(local, app);
      let installed = fs::read_to_string(home.join("version.txt")).unwrap_or_default();
      let switching = Channel::of_version(installed.trim()) != channel;
      if dll.is_file() && !auto && !switching {
         return Ok(Some(dll));
      }
      let check_time = if dll.is_file() { QUICK_CHECK_TIME } else { CHECK_TIME };
      let updated = site().and_then(|root| {
         let site = channel.base(&root);
         let mut manifest = signed_manifest(&site, &crate::signing::KEYS, check_time);
         if manifest.is_err() && !dll.is_file() {
            thread::sleep(Duration::from_secs(2));
            manifest = signed_manifest(&site, &crate::signing::KEYS, check_time);
         }
         let manifest = manifest?;
         if dll.is_file()
            && !switching
            && loader_version(&manifest)
               .is_some_and(|listed| crate::loaders::older_release(listed, installed.trim()))
         {
            println!("keeping {}, the site lists an older release", installed.trim());
            return Ok(true);
         }
         if auto
            && !self_updated
            && let Some(crc) = listed_crc(&manifest, LAUNCHER_ASSET)
            && let Some(sha) = crate::loaders::listed_sha(&manifest, LAUNCHER_ASSET)
            && self_update(&site, &launcher, Expected { crc, sha }).unwrap_or(false)
         {
            return Ok(false);
         }
         let build = crate::discord::effective(home, app);
         let mapped = build
            .as_deref()
            .and_then(|build| crate::loaders::mapped(&manifest, build, PLATFORM));
         let source = if let Some(old) = mapped {
            let file = format!("loaders/{}/{LOADER_ASSET}", old.release);
            Source {
               url:      format!("{root}/{file}"),
               version:  old.version,
               expected: Expected {
                  crc: old.crc,
                  sha: crate::loaders::listed_sha(&manifest, &file)
                     .context("version.json lists no SHA-256 for the older loader")?,
               },
            }
         } else {
            let version = loader_version(&manifest).context("version.json has no loader")?;
            if cfg!(not(windows))
               && !switching
               && installed.trim() != version
               && crate::channel::root(app).is_none()
               && fetches_discord(&dll)
               && let Some(pin) = waiting_for(&site, build.as_deref(), check_time)
            {
               println!("keeping {} until Discord {pin} is staged", installed.trim());
               return Ok(true);
            }
            Source {
               url: format!("{site}/plugins/{LOADER_ASSET}"),
               version,
               expected: Expected {
                  crc: listed_crc(&manifest, LOADER_ASSET)
                     .context("version.json lists no CRC-32 for the loader")?,
                  sha: crate::loaders::listed_sha(&manifest, LOADER_ASSET)
                     .context("version.json lists no SHA-256 for the loader")?,
               },
            }
         };
         update(&source, home, &dll).map(|()| true)
      });
      match updated {
         Ok(false) => Ok(None),
         Err(err) if !dll.is_file() => {
            Err(err.context(
               "Velacord couldn't download its files, so Discord wasn't started.\n\nCheck your \
                internet connection, then open Velacord again. A Wi-Fi sign-in page or an \
                antivirus can also block the download.",
            ))
         },
         _ => Ok(Some(dll)),
      }
   }

   fn signed_manifest(
      site: &str,
      keys: &[[u8; 32]],
      limit: Duration,
   ) -> misstep::Result<String> {
      let get = |file: &str| crate::http::text(&format!("{site}/{file}"), limit);
      let (manifest, signature) = thread::scope(|scope| {
         let signature = scope.spawn(|| get("version.sig"));
         (get("version.json"), signature.join())
      });
      let manifest = manifest?;
      let Ok(signature) = signature else {
         misstep::bail!("fetching version.sig failed");
      };
      if let Err(err) = crate::signing::signed_by(keys, manifest.as_bytes(), signature?.as_bytes())
      {
         misstep::bail!("{err}");
      }
      Ok(manifest)
   }

   fn waiting_for(site: &str, build: Option<&str>, check_time: Duration) -> Option<String> {
      let build = build?;
      let pins = crate::http::text(&format!("{site}/discord.json"), check_time).ok()?;
      let pin = crate::loaders::pinned(&pins, PLATFORM)?;
      crate::loaders::older(build, pin).then(|| pin.to_owned())
   }

   fn fetches_discord(dll: &Path) -> bool {
      const MARK: &[u8] = b"velacord-fetches-discord;";
      fs::read(dll).is_ok_and(|bytes| bytes.windows(MARK.len()).any(|window| window == MARK))
   }

   fn self_update(site: &str, launcher: &Path, expected: Expected<'_>) -> misstep::Result<bool> {
      if expected.matches(&fs::read(launcher)?) {
         return Ok(false);
      }
      let fresh = launcher.with_file_name(format!("velacord.exe.{}.new", std::process::id()));
      let url = if site == SITE {
         format!("{RELEASES}/{LAUNCHER_ASSET}")
      } else {
         format!("{site}/plugins/{LAUNCHER_ASSET}")
      };
      let installed = crate::http::download(&url, &fresh, DOWNLOAD_TIME).and_then(|()| {
         if !is_launcher(&fs::read(&fresh)?, expected) {
            misstep::bail!("the downloaded velacord.exe is not the one version.json lists");
         }
         Ok(replace(launcher, &fresh)?)
      });
      if installed.is_err() {
         let _ = fs::remove_file(&fresh);
      }
      installed?;
      Command::new(launcher)
         .args(env::args_os().skip(1))
         .env(SELF_UPDATED, "1")
         .spawn()?;
      Ok(true)
   }

   fn is_launcher(bytes: &[u8], expected: Expected<'_>) -> bool {
      bytes.starts_with(b"MZ") && expected.matches(bytes)
   }

   fn listed_crc(manifest: &str, file: &str) -> Option<u32> {
      let key = format!("\"{file}\"");
      let rest = manifest[manifest.find(&key)? + key.len()..]
         .trim_start()
         .strip_prefix(':')?
         .trim_start();
      let end = rest
         .find(|c: char| !c.is_ascii_digit())
         .unwrap_or(rest.len());
      rest[..end].parse().ok()
   }

   fn replace(dest: &Path, fresh: &Path) -> io::Result<()> {
      let mut old = dest.as_os_str().to_owned();
      old.push(".old");
      let old = PathBuf::from(old);
      let _ = fs::remove_file(&old);
      let moved = dest.is_file();
      if moved {
         fs::rename(dest, &old)?;
      }
      if let Err(err) = fs::rename(fresh, dest) {
         if moved {
            let _ = fs::rename(&old, dest);
         }
         return Err(err);
      }
      let _ = fs::remove_file(&old);
      Ok(())
   }

   fn auto_update(local: &Path, app: &Path) -> bool {
      fs::read_to_string(conf_path(local, app)).map_or(true, |text| auto_update_in(&text))
   }

   fn auto_update_in(conf: &str) -> bool {
      !conf.lines().any(|line| {
         line
            .split_once('=')
            .is_some_and(|(key, value)| key.trim() == "auto_update" && value.trim() == "false")
      })
   }

   fn same_file(a: &Path, b: &Path) -> bool {
      a.canonicalize()
         .ok()
         .zip(b.canonicalize().ok())
         .is_some_and(|(a, b)| a == b)
   }

   #[derive(Clone, Copy)]
   struct Expected<'a> {
      crc: u32,
      sha: &'a str,
   }

   impl Expected<'_> {
      fn matches(self, bytes: &[u8]) -> bool {
         crc32fast::hash(bytes) == self.crc && sha256(bytes).eq_ignore_ascii_case(self.sha)
      }
   }

   fn sha256(bytes: &[u8]) -> String {
      use std::fmt::Write as _;

      use sha2::Digest as _;

      sha2::Sha256::digest(bytes)
         .iter()
         .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
         })
   }

   struct Source<'a> {
      url:      String,
      version:  &'a str,
      expected: Expected<'a>,
   }

   fn update(source: &Source<'_>, home: &Path, dll: &Path) -> misstep::Result<()> {
      let version = source.version;
      let stamp = home.join("version.txt");
      if dll.is_file() && fs::read_to_string(&stamp).is_ok_and(|have| have.trim() == version) {
         return Ok(());
      }
      let expected = source.expected;
      let fresh = home.join(format!("phoenix.dll.{}.new", std::process::id()));
      let attempts = if dll.is_file() { 1 } else { 3 };
      let url = &source.url;
      let mut downloaded = crate::http::download(url, &fresh, DOWNLOAD_TIME);
      for _ in 1..attempts {
         if downloaded.is_ok() {
            break;
         }
         thread::sleep(Duration::from_secs(2));
         downloaded = crate::http::download(url, &fresh, DOWNLOAD_TIME);
      }
      if let Err(err) = downloaded {
         let _ = fs::remove_file(&fresh);
         return Err(err);
      }
      if !fs::read(&fresh).is_ok_and(|bytes| is_loader(&bytes, expected)) {
         let _ = fs::remove_file(&fresh);
         misstep::bail!("the downloaded phoenix.dll doesn't match the one version.json lists");
      }
      if let Err(install) = replace(dll, &fresh) {
         let _ = fs::remove_file(&fresh);
         if dll.is_file() {
            return Ok(());
         }
         misstep::bail!("installing phoenix.dll failed: {install}");
      }
      fs::write(stamp, version)?;
      Ok(())
   }

   fn is_loader(bytes: &[u8], expected: Expected<'_>) -> bool {
      is_launcher(bytes, expected)
         && bytes
            .windows(16)
            .any(|window| window == b"phoenix-version:")
   }

   fn loader_version(manifest: &str) -> Option<&str> {
      let rest = &manifest[manifest.find("\"loader\"")? + 8..];
      let rest = &rest[rest.find('"')? + 1..];
      rest.get(..rest.find('"')?)
   }

   fn uninstall(local: &Path, home: &Path, asked: Option<&Path>, settings: Option<&Path>) {
      let app = asked
         .and_then(crate::discord::app_in)
         .or_else(|| saved_app(home))
         .unwrap_or_else(|| default_app(local));
      if runs_velacord(&app) {
         alert("Discord is still running with Velacord. Quit Discord, also in the tray, then try again.");
         return;
      }
      let launcher = home.join("velacord.exe");
      let mut left = Vec::new();
      if let Err(err) = crate::shortcuts::sync(&app, &launcher, true) {
         eprintln!("shortcuts: {err:#}");
         left.push("Some shortcuts could not be changed.".to_owned());
      }
      if let Err(err) = release_registry(&launcher, crate::discord::opener(&app).as_deref()) {
         eprintln!("registry: {err}");
         left.push("Some Windows startup or link entries could not be changed.".to_owned());
      }
      let settings = settings.filter(|dir| {
         let known = is_settings(dir);
         if !known {
            left.push(format!("{} does not look like Velacord settings and was kept.", dir.display()));
         }
         known
      });
      if let Some(dir) = settings
         && let Err(err) = release_fonts(dir)
      {
         eprintln!("fonts: {err}");
         left.push("Some fonts added by Velacord could not be removed from Windows.".to_owned());
      }
      for dir in [Some(home), settings].into_iter().flatten() {
         if let Err(err) = fs::remove_dir_all(dir)
            && err.kind() != io::ErrorKind::NotFound
         {
            left.push(format!(
               "{} could not be deleted ({err}). Delete it yourself.",
               dir.display()
            ));
         }
      }
      if left.is_empty() {
         inform("Velacord is uninstalled. Open Discord like before.");
      } else {
         alert(&format!("Velacord is uninstalled, but something is left:\n\n{}", left.join("\n")));
      }
   }

   fn runs_velacord(app: &Path) -> bool {
      let Ok(exe) = phoenix_exe(app) else {
         return false;
      };
      let mut loaded = false;
      for (process, pid) in running(&exe) {
         loaded |= has_module(pid, OsStr::new("phoenix.dll"));
         unsafe { CloseHandle(process) };
      }
      loaded
   }

   fn step_aside(home: &Path) -> io::Result<bool> {
      let own = env::current_exe()?;
      if !same_file(&own, &home.join("velacord.exe")) {
         return Ok(false);
      }
      let mut aside = env::temp_dir().join("velacord-uninstall.exe");
      if fs::copy(&own, &aside).is_err() {
         aside.set_file_name(format!("velacord-uninstall-{}.exe", std::process::id()));
         fs::copy(&own, &aside)?;
      }
      let mut args = env::args_os().skip(1).peekable();
      if args.next_if(|arg| arg == "--wait-pid").is_some() {
         args.next();
      }
      Command::new(aside)
         .arg("--wait-pid")
         .arg(std::process::id().to_string())
         .args(args)
         .current_dir(env::temp_dir())
         .spawn()?;
      Ok(true)
   }

   const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
   const FONTS_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
   const LINK_KEY: &str = r"Software\Classes\discord\shell\open\command";

   fn release_registry(launcher: &Path, client: Option<&Path>) -> io::Result<()> {
      for (name, command) in text_values(RUN_KEY)? {
         if name == "Velacord" {
            if handed_back(&command, launcher, launcher, "").is_some() {
               set_text(RUN_KEY, &name, None)?;
            }
         } else if let Some(client) = client
            && let Some(restored) = handed_back(&command, launcher, client, "")
         {
            set_text(RUN_KEY, &name, Some(&restored))?;
         }
      }
      for (name, command) in text_values(LINK_KEY)? {
         if name.is_empty()
            && let Some(client) = client
            && let Some(restored) = handed_back(&command, launcher, client, "-- ")
         {
            set_text(LINK_KEY, "", Some(&restored))?;
         }
      }
      Ok(())
   }

   fn release_fonts(settings: &Path) -> io::Result<()> {
      for (name, file) in text_values(FONTS_KEY)? {
         if inside(Path::new(&file), settings) {
            unsafe { RemoveFontResourceW(wide(&file).as_ptr()) };
            set_text(FONTS_KEY, &name, None)?;
         }
      }
      Ok(())
   }

   fn inside(file: &Path, dir: &Path) -> bool {
      let file = file.to_string_lossy().to_lowercase().replace('/', "\\");
      let dir = dir.to_string_lossy().to_lowercase().replace('/', "\\");
      let dir = dir.trim_end_matches('\\');
      !dir.is_empty() && file.strip_prefix(dir).is_some_and(|rest| rest.starts_with('\\'))
   }

   fn handed_back(command: &str, launcher: &Path, client: &Path, drop: &str) -> Option<String> {
      let ours = format!("\"{}\"", launcher.display());
      let args = command
         .get(..ours.len())
         .filter(|start| start.eq_ignore_ascii_case(&ours))
         .and_then(|_| command.get(ours.len()..))?
         .trim_start();
      let args = args.strip_prefix(drop).unwrap_or(args);
      Some(format!("\"{}\" {args}", client.display()).trim_end().to_owned())
   }

   fn text_values(sub_key: &str) -> io::Result<Vec<(String, String)>> {
      const QUERY: u32 = 0x1;
      const NOT_FOUND: i32 = 2;
      const NO_MORE: i32 = 259;
      const TEXT: u32 = 1;
      let mut key = 0isize;
      match unsafe { RegOpenKeyExW(CURRENT_USER, wide(sub_key).as_ptr(), 0, QUERY, &raw mut key) } {
         0 => {},
         NOT_FOUND => return Ok(Vec::new()),
         code => return Err(io::Error::from_raw_os_error(code)),
      }
      let mut found = Vec::new();
      let mut result = Ok(());
      for index in 0.. {
         let mut name = vec![0u16; 16_384];
         let mut name_len = 16_384u32;
         let mut data = vec![0u16; 16_384];
         let mut data_len = 32_768u32;
         let mut kind = 0u32;
         let code = unsafe {
            RegEnumValueW(
               key,
               index,
               name.as_mut_ptr(),
               &raw mut name_len,
               ptr::null(),
               &raw mut kind,
               data.as_mut_ptr().cast(),
               &raw mut data_len,
            )
         };
         match code {
            0 if kind == TEXT => {
               let text = String::from_utf16_lossy(&data[..data_len as usize / 2]);
               found.push((
                  String::from_utf16_lossy(&name[..name_len as usize]),
                  text.trim_end_matches('\0').to_owned(),
               ));
            },
            0 => {},
            NO_MORE => break,
            code => {
               result = Err(io::Error::from_raw_os_error(code));
               break;
            },
         }
      }
      unsafe { RegCloseKey(key) };
      result.map(|()| found)
   }

   fn set_text(sub_key: &str, name: &str, value: Option<&str>) -> io::Result<()> {
      const TEXT: u32 = 1;
      let (sub_key, name) = (wide(sub_key), wide(name));
      let code = match value.map(wide) {
         Some(value) => {
            let size = u32::try_from(value.len() * 2).unwrap_or(u32::MAX);
            unsafe {
               RegSetKeyValueW(
                  CURRENT_USER,
                  sub_key.as_ptr(),
                  name.as_ptr(),
                  TEXT,
                  value.as_ptr().cast(),
                  size,
               )
            }
         },
         None => unsafe { RegDeleteKeyValueW(CURRENT_USER, sub_key.as_ptr(), name.as_ptr()) },
      };
      if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) }
   }

   fn settings_arg(
      args: &mut std::iter::Peekable<impl Iterator<Item = OsString>>,
   ) -> Option<PathBuf> {
      args.next_if(|arg| arg == "--delete-settings")?;
      args.next().map(PathBuf::from)
   }

   fn is_settings(dir: &Path) -> bool {
      dir.is_absolute()
         && dir
            .file_name()
            .is_some_and(|name| name == "velacord" || name == DATA_FOLDER)
         && ["plugins.json", "unclean-starts"].iter().any(|name| dir.join(name).is_file())
   }

   #[cfg(test)]
   mod tests {
      #[test]
      fn hands_discord_entries_back() {
         let launcher = super::Path::new(r"C:\A\Velacord\velacord.exe");
         let client = super::Path::new(r"C:\A\Discord\Discord.exe");
         for (command, drop, restored) in [
            (
               r#""C:\A\Velacord\velacord.exe" -- --url -- "%1""#,
               "-- ",
               Some(r#""C:\A\Discord\Discord.exe" --url -- "%1""#),
            ),
            (
               r#""c:\a\velacord\velacord.exe" --start-inactive"#,
               "",
               Some(r#""C:\A\Discord\Discord.exe" --start-inactive"#),
            ),
            (
               r#""C:\A\Velacord\velacord.exe""#,
               "",
               Some(r#""C:\A\Discord\Discord.exe""#),
            ),
            (r#""C:\A\Other\other.exe" --url"#, "-- ", None),
         ] {
            assert_eq!(super::handed_back(command, launcher, client, drop).as_deref(), restored);
         }
      }

      #[test]
      fn deletes_only_a_velacord_settings_folder() {
         let root = std::env::temp_dir().join(format!("velacord-settings-{}", std::process::id()));
         let settings = root.join("velacord");
         std::fs::create_dir_all(&settings).unwrap();
         let mut args =
            [super::OsString::from("--delete-settings"), settings.clone().into()].into_iter().peekable();
         assert_eq!(super::settings_arg(&mut args), Some(settings.clone()));
         assert!(!super::is_settings(&settings));
         std::fs::write(settings.join("plugins.json"), "{}").unwrap();
         std::fs::write(root.join("plugins.json"), "{}").unwrap();
         assert!(super::is_settings(&settings));
         assert!(!super::is_settings(&root));
         let data = root.join(super::DATA_FOLDER);
         std::fs::create_dir_all(&data).unwrap();
         std::fs::write(data.join("plugins.json"), "{}").unwrap();
         assert!(super::is_settings(&data));
         std::fs::remove_dir_all(&root).unwrap();
      }

      #[test]
      fn removes_only_fonts_inside_the_settings() {
         let settings = super::Path::new(r"C:\Users\A\AppData\Local\VelacordData");
         for (file, inside) in [
            (r"C:\Users\A\AppData\Local\VelacordData\storage\font-changer.files\fonts\Ubuntu-Bold.ttf", true),
            (r"c:/users/a/appdata/local/velacorddata/storage/x.ttf", true),
            (r"C:\Users\A\AppData\Local\VelacordDataOld\x.ttf", false),
            (r"C:\Users\A\AppData\Local\Microsoft\Windows\Fonts\Ubuntu-Bold.ttf", false),
            ("Ubuntu-Bold.ttf", false),
         ] {
            assert_eq!(super::inside(super::Path::new(file), settings), inside, "{file}");
         }
      }

      #[test]
      fn quotes_windows_arguments_for_restart() {
         for (arg, quoted) in [
            ("", r#""""#),
            ("two words", r#""two words""#),
            (r"C:\a b\", r#""C:\a b\\""#),
            (r#"a\"b"#, r#""a\\\"b""#),
         ] {
            let mut command = Vec::new();
            super::append_quoted(&mut command, arg.as_ref());
            assert_eq!(String::from_utf16(&command).unwrap(), quoted);
         }
      }

      #[test]
      fn reads_the_loader_version() {
         let manifest = "{\n  \"loader\": \"2026.11.23.2353-b51d77c\",\n  \"plugins\": {}\n}";
         assert_eq!(
            super::loader_version(manifest),
            Some("2026.11.23.2353-b51d77c")
         );
         assert_eq!(super::loader_version("{}"), None);
      }

      #[test]
      fn reads_listed_crcs() {
         const EXE: &str = "velacord-windows-x86_64.exe";
         const DLL: &str = "phoenix-windows-x86_64.dll";
         let manifest = "{\n  \"loader\": \"1\",\n  \"loader_crcs\": {\n    \
                         \"phoenix-windows-x86_64.dll\": 169525743\n  },\n  \
                         \"launcher_crcs\": {\n    \"velacord-linux.sh\": 7,\n    \
                         \"velacord-windows-x86_64.exe\": 3735928559\n  },\n  \"plugins\": {}\n}";
         assert_eq!(super::listed_crc(manifest, EXE), Some(0xDEAD_BEEF));
         assert_eq!(super::listed_crc(manifest, DLL), Some(169_525_743));
         assert_eq!(super::listed_crc("{\"loader\": \"1\"}", DLL), None);
         assert_eq!(super::listed_crc("{\"velacord-windows-x86_64.exe\": \"x\"}", EXE), None);
      }

      #[test]
      fn describes_errors_for_people() {
         use misstep::ResultExt as _;

         fn download() -> misstep::Result<()> {
            Err(std::io::Error::other("HTTP 404")).context("fetching version.json")?;
            Ok(())
         }
         let err = download().context("Velacord couldn't download its files.").unwrap_err();
         assert_eq!(
            super::describe(&err),
            "Velacord couldn't download its files.\n\nDetails: fetching version.json: HTTP 404"
         );
         let bare: misstep::Report = std::io::Error::other("no context").into();
         assert_eq!(super::describe(&bare), "no context");
      }

      fn expected<'a>(bytes: &[u8], sha: &'a str) -> super::Expected<'a> {
         super::Expected { crc: crc32fast::hash(bytes), sha }
      }

      #[test]
      fn checks_a_downloaded_launcher() {
         assert_eq!(
            super::sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
         );
         let exe = b"MZ\x90\0rest";
         let sha = super::sha256(exe);
         assert!(super::is_launcher(exe, expected(exe, &sha)));
         assert!(super::is_launcher(exe, expected(exe, &sha.to_uppercase())));
         assert!(!super::is_launcher(exe, expected(b"MZ other", &sha)));
         let page = b"<html>";
         assert!(!super::is_launcher(page, expected(page, &super::sha256(page))));
      }

      #[test]
      fn a_matching_checksum_is_not_enough() {
         let real = b"MZ phoenix-version:1; real";
         let fake = b"MZ phoenix-version:1; fake";
         let sha = super::sha256(real);
         assert!(super::is_loader(real, expected(real, &sha)));
         assert!(!super::is_loader(fake, expected(fake, &sha)));
         assert!(!super::is_launcher(fake, expected(fake, &sha)));
      }

      fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
         use std::io::{
            Read as _,
            Write as _,
         };

         let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
         let site = format!("http://{}", server.local_addr().unwrap());
         std::thread::spawn(move || {
            for mut client in server.incoming().map_while(Result::ok) {
               let mut request = Vec::new();
               let mut chunk = [0; 1024];
               while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                  match client.read(&mut chunk) {
                     Ok(read @ 1..) => request.extend_from_slice(&chunk[..read]),
                     _ => break,
                  }
               }
               let request = String::from_utf8_lossy(&request).into_owned();
               let path = request.split(' ').nth(1).unwrap_or_default();
               let found = files.iter().find(|(name, _)| *name == path);
               let (status, body) =
                  found.map_or(("404 Not Found", &[][..]), |(_, body)| ("200 OK", body.as_slice()));
               let _ = write!(
                  client,
                  "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                  body.len()
               );
               let _ = client.write_all(body);
            }
         });
         site
      }

      const LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

      fn signature(key: &ed25519_dalek::SigningKey, body: &[u8]) -> Vec<u8> {
         use base64::Engine as _;
         use ed25519_dalek::Signer as _;

         let raw = key.sign(body).to_bytes();
         let mut text = base64::engine::general_purpose::STANDARD.encode(raw);
         text.push('\n');
         text.into_bytes()
      }

      #[test]
      fn takes_only_a_signed_manifest() {
         const BODY: &[u8] = b"{\"loader\": \"2026.12.22.0125-2170f9890\"}\n";
         let ours = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
         let theirs = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
         let keys = [ours.verifying_key().to_bytes(); 2];
         let fetch = |files| super::signed_manifest(&serve(files), &keys, LIMIT);
         let good = signature(&ours, BODY);

         let manifest = fetch(vec![("/version.json", BODY.to_vec()), ("/version.sig", good.clone())]);
         assert_eq!(manifest.unwrap().as_bytes(), BODY);

         let changed = String::from_utf8(BODY.to_vec()).unwrap().replace("0125", "0126");
         for (name, files) in [
            ("changed", vec![("/version.json", changed.into_bytes()), ("/version.sig", good.clone())]),
            ("foreign", vec![
               ("/version.json", BODY.to_vec()),
               ("/version.sig", signature(&theirs, BODY)),
            ]),
            ("empty", vec![("/version.json", BODY.to_vec()), ("/version.sig", Vec::new())]),
            ("missing", vec![("/version.json", BODY.to_vec())]),
            ("no manifest", vec![("/version.sig", good)]),
         ] {
            assert!(fetch(files).is_err(), "{name}");
         }
         assert!(super::signed_manifest("http://127.0.0.1:1", &keys, LIMIT).is_err());
      }

      #[test]
      fn installs_only_the_listed_loader() {
         let home = std::env::temp_dir().join(format!("velacord-loader-{}", std::process::id()));
         let _ = std::fs::remove_dir_all(&home);
         std::fs::create_dir_all(&home).unwrap();
         let dll = home.join("phoenix.dll");
         std::fs::write(&dll, "installed").unwrap();
         std::fs::write(home.join("version.txt"), "1").unwrap();
         let real = b"MZ phoenix-version:2; real".to_vec();
         let fake = b"MZ phoenix-version:2; fake".to_vec();
         let sha = super::sha256(&real);
         let install = |served: &[u8]| {
            let site = serve(vec![("/plugins/phoenix.dll", served.to_vec())]);
            let source = super::Source {
               url:      format!("{site}/plugins/phoenix.dll"),
               version:  "2",
               expected: expected(served, &sha),
            };
            super::update(&source, &home, &dll)
         };

         assert!(install(&fake).is_err());
         assert_eq!(std::fs::read_to_string(&dll).unwrap(), "installed");
         assert_eq!(std::fs::read_to_string(home.join("version.txt")).unwrap(), "1");
         assert_eq!(std::fs::read_dir(&home).unwrap().count(), 2);

         install(&real).unwrap();
         assert_eq!(std::fs::read(&dll).unwrap(), real);
         assert_eq!(std::fs::read_to_string(home.join("version.txt")).unwrap(), "2");
         std::fs::remove_dir_all(&home).unwrap();
      }

      #[test]
      fn replaces_a_file_through_old() {
         let dir = std::env::temp_dir().join(format!("velacord-replace-{}", std::process::id()));
         let _ = std::fs::remove_dir_all(&dir);
         std::fs::create_dir_all(&dir).unwrap();
         let dest = dir.join("velacord.exe");
         let fresh = dir.join("velacord.exe.1.new");
         std::fs::write(&dest, "old").unwrap();
         std::fs::write(&fresh, "new").unwrap();
         super::replace(&dest, &fresh).unwrap();
         assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
         assert!(!fresh.exists() && !dir.join("velacord.exe.old").exists());
         assert!(super::replace(&dest, &fresh).is_err());
         assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
         std::fs::remove_dir_all(&dir).unwrap();
      }

      #[test]
      fn reads_auto_update_from_launcher_conf() {
         assert!(super::auto_update_in(""));
         assert!(super::auto_update_in("onboarded=true\nauto_update=true\n"));
         assert!(!super::auto_update_in(
            "onboarded=true\nauto_start=true\nauto_update=false\n"
         ));
         assert!(!super::auto_update_in("auto_update = false\r\n"));
      }

      #[test]
      fn reads_and_saves_the_channel() {
         use super::Channel;

         assert_eq!(Channel::from_conf(""), Channel::Stable);
         assert_eq!(
            Channel::from_conf("auto_update=true\r\nchannel = prerelease\r\n"),
            Channel::Prerelease
         );
         assert_eq!(Channel::from_conf("channel=nightly\n"), Channel::Stable);
         assert_eq!(
            super::with_channel("onboarded=true\nchannel=stable\n", Channel::Prerelease),
            "onboarded=true\nchannel=prerelease\n"
         );
         assert_eq!(Channel::Stable.base("https://a.test"), "https://a.test");
         assert_eq!(
            Channel::Prerelease.base("https://a.test"),
            "https://a.test/prerelease"
         );
         assert_eq!(
            Channel::of_version("2026.12.07.1200-abc1234-pre.3"),
            Channel::Prerelease
         );
         assert_eq!(
            Channel::of_version("2026.12.07.1200-abc1234"),
            Channel::Stable
         );
         let args = |list: &[&str]| {
            list
               .iter()
               .map(std::ffi::OsString::from)
               .collect::<Vec<_>>()
               .into_iter()
               .peekable()
         };
         let mut given = args(&["--channel", "prerelease", "--uninstall"]);
         assert_eq!(
            super::channel_arg(&mut given).unwrap(),
            Some(Channel::Prerelease)
         );
         assert_eq!(given.next().as_deref(), Some("--uninstall".as_ref()));
         assert_eq!(super::channel_arg(&mut args(&["--", "x"])).unwrap(), None);
         assert!(super::channel_arg(&mut args(&["--channel", "beta"])).is_err());
         assert!(super::channel_arg(&mut args(&["--channel"])).is_err());

         let mut given = args(&["--discord", "C:\\Canary", "--", "x"]);
         assert_eq!(
            super::discord_arg(&mut given).unwrap(),
            Some("C:\\Canary".into())
         );
         assert_eq!(given.next().as_deref(), Some("--".as_ref()));
         assert_eq!(super::discord_arg(&mut args(&["x.dll"])).unwrap(), None);
         assert!(super::discord_arg(&mut args(&["--discord"])).is_err());
         assert!(super::discord_arg(&mut args(&["--discord", ""])).is_err());
      }

      #[test]
      fn takes_a_wait_pid() {
         let args = |list: &[&str]| {
            list
               .iter()
               .map(std::ffi::OsString::from)
               .collect::<Vec<_>>()
               .into_iter()
               .peekable()
         };
         let mut given = args(&["--wait-pid", "4242", "--uninstall"]);
         assert_eq!(super::wait_pid(&mut given).unwrap(), Some(4242));
         assert_eq!(given.next().as_deref(), Some("--uninstall".as_ref()));
         assert_eq!(super::wait_pid(&mut args(&["--", "x"])).unwrap(), None);
         assert!(super::wait_pid(&mut args(&["--wait-pid", "nope"])).is_err());
         assert!(super::wait_pid(&mut args(&["--wait-pid"])).is_err());
      }

      #[test]
      fn waits_for_a_process_to_exit() {
         let started = std::time::Instant::now();
         super::wait_for_exit(u32::MAX, std::time::Duration::from_secs(15));
         assert!(started.elapsed() < std::time::Duration::from_secs(1));
         let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 2 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
         super::wait_for_exit(child.id(), std::time::Duration::from_secs(15));
         assert!(child.try_wait().unwrap().is_some());
      }

      #[test]
      fn allows_https_or_localhost_sites() {
         for ok in [
            "https://assets.velacord.dev",
            "http://127.0.0.1:8765",
            "http://localhost",
            "http://localhost/x",
         ] {
            assert!(super::site_allowed(ok), "{ok}");
         }
         for bad in [
            "http://assets.velacord.dev",
            "http://localhost.evil.com",
            "http://127.0.0.1.evil.com",
            "ftp://x",
         ] {
            assert!(!super::site_allowed(bad), "{bad}");
         }
      }
   }
}
