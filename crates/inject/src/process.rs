use std::{
   env,
   ffi::{
      OsStr,
      OsString,
   },
   io,
   mem,
   os::windows::{
      ffi::{
         OsStrExt as _,
         OsStringExt as _,
      },
      io::{
         AsRawHandle as _,
         FromRawHandle as _,
         OwnedHandle,
      },
   },
   path::{
      Path,
      PathBuf,
   },
   ptr,
   time::Duration,
};

use windows_sys::Win32::{
   Foundation::{
      HANDLE,
      HWND,
      INVALID_HANDLE_VALUE,
      LPARAM,
   },
   System::{
      Diagnostics::{
         Debug::WriteProcessMemory,
         ToolHelp::{
            CreateToolhelp32Snapshot,
            MODULEENTRY32W,
            Module32FirstW,
            Module32NextW,
            PROCESSENTRY32W,
            Process32FirstW,
            Process32NextW,
            TH32CS_SNAPMODULE,
            TH32CS_SNAPMODULE32,
            TH32CS_SNAPPROCESS,
         },
      },
      LibraryLoader::{
         GetModuleHandleW,
         GetProcAddress,
      },
      Memory::{
         MEM_COMMIT,
         MEM_RESERVE,
         PAGE_READWRITE,
         VirtualAllocEx,
      },
      Threading::{
         CREATE_SUSPENDED,
         CreateProcessW,
         OpenProcess,
         PROCESS_INFORMATION,
         PROCESS_QUERY_LIMITED_INFORMATION,
         PROCESS_SYNCHRONIZE,
         PROCESS_TERMINATE,
         QueryFullProcessImageNameW,
         QueueUserAPC,
         ResumeThread,
         STARTUPINFOW,
         TerminateProcess,
         WaitForSingleObject,
      },
   },
   UI::WindowsAndMessaging::{
      EnumWindows,
      GetClassNameW,
      GetWindowThreadProcessId,
      IsIconic,
      IsWindowVisible,
      SW_RESTORE,
      SetForegroundWindow,
      ShowWindow,
   },
};

use crate::channel;

const DISCORD_WINDOW: &str = "Zed::Window";
const LONGEST_PATH: usize = 1024;

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
   let mut units = text.as_ref().encode_wide().collect::<Vec<_>>();
   units.push(0);
   units
}

pub fn text(units: &[u16]) -> OsString {
   let length = units
      .iter()
      .position(|&unit| unit == 0)
      .unwrap_or(units.len());
   OsString::from_wide(&units[..length])
}

pub fn same_path(one: &Path, other: &Path) -> bool {
   one.as_os_str().eq_ignore_ascii_case(other.as_os_str())
}

fn worked(answer: i32) -> io::Result<()> {
   if answer == 0 {
      Err(io::Error::last_os_error())
   } else {
      Ok(())
   }
}

fn owned(handle: HANDLE) -> Option<OwnedHandle> {
   (!handle.is_null() && handle != INVALID_HANDLE_VALUE)
      .then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

type Step<Entry> = unsafe extern "system" fn(HANDLE, *mut Entry) -> i32;

fn entries<Entry: Copy>(
   what: u32,
   pid: u32,
   mut entry: Entry,
   (first, next): (Step<Entry>, Step<Entry>),
) -> impl Iterator<Item = Entry> {
   let list = owned(unsafe { CreateToolhelp32Snapshot(what, pid) });
   let mut step = first;
   std::iter::from_fn(move || {
      let list = list.as_ref()?.as_raw_handle();
      let there = unsafe { step(list, &raw mut entry) } != 0;
      step = next;
      there.then_some(entry)
   })
}

pub struct Process {
   pub pid: u32,
   handle:  OwnedHandle,
}

impl Process {
   fn open(pid: u32, rights: u32) -> Option<Self> {
      let handle = owned(unsafe { OpenProcess(rights, 0, pid) })?;
      Some(Self { pid, handle })
   }

   fn program(&self) -> Option<PathBuf> {
      let mut path = [0; LONGEST_PATH];
      let mut length = path.len() as u32;
      let named = unsafe {
         QueryFullProcessImageNameW(
            self.handle.as_raw_handle(),
            0,
            path.as_mut_ptr(),
            &raw mut length,
         )
      };
      (named != 0).then(|| text(&path).into())
   }

   pub fn has_loaded(&self, library: &OsStr) -> bool {
      let blank = MODULEENTRY32W {
         dwSize: size_of::<MODULEENTRY32W>() as u32,
         ..MODULEENTRY32W::default()
      };
      entries(
         TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32,
         self.pid,
         blank,
         (Module32FirstW, Module32NextW),
      )
      .any(|module| text(&module.szModule).eq_ignore_ascii_case(library))
   }

   pub fn end(&self) {
      unsafe { TerminateProcess(self.handle.as_raw_handle(), 0) };
   }

   pub fn wait(&self, at_most: Duration) {
      let time = u32::try_from(at_most.as_millis()).unwrap_or(u32::MAX);
      unsafe { WaitForSingleObject(self.handle.as_raw_handle(), time) };
   }
}

pub fn wait_for(pid: u32, at_most: Duration) {
   if let Some(process) = Process::open(pid, PROCESS_SYNCHRONIZE) {
      process.wait(at_most);
   }
}

pub fn running(program: &Path) -> Vec<Process> {
   let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
   let name = program.file_name().unwrap_or_default();
   let blank = PROCESSENTRY32W {
      dwSize: size_of::<PROCESSENTRY32W>() as u32,
      ..PROCESSENTRY32W::default()
   };
   entries(
      TH32CS_SNAPPROCESS,
      0,
      blank,
      (Process32FirstW, Process32NextW),
   )
   .filter(|entry| text(&entry.szExeFile).eq_ignore_ascii_case(name))
   .filter_map(|entry| Process::open(entry.th32ProcessID, rights))
   .filter(|process| {
      process
         .program()
         .is_some_and(|found| same_discord(&found, program))
   })
   .collect()
}

fn same_discord(one: &Path, other: &Path) -> bool {
   let root = |program: &Path| program.parent().and_then(channel::root).map(Path::to_owned);
   same_path(one, other)
      || root(one)
         .zip(root(other))
         .is_some_and(|(one, other)| same_path(&one, &other))
}

struct Search<'a> {
   pids:  &'a [u32],
   found: HWND,
}

pub fn bring_to_front(pids: &[u32]) -> bool {
   let mut search = Search {
      pids,
      found: ptr::null_mut(),
   };
   unsafe {
      EnumWindows(Some(look_at), (&raw mut search) as LPARAM);
      if search.found.is_null() {
         return false;
      }
      if IsIconic(search.found) != 0 {
         ShowWindow(search.found, SW_RESTORE);
      }
      SetForegroundWindow(search.found);
   }
   true
}

unsafe extern "system" fn look_at(window: HWND, search: LPARAM) -> i32 {
   let search = unsafe { &mut *(search as *mut Search<'_>) };
   let mut pid = 0;
   let mut class = [0; 32];
   let shown = unsafe {
      GetWindowThreadProcessId(window, &raw mut pid);
      GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
      IsWindowVisible(window) != 0
   };
   if shown && search.pids.contains(&pid) && text(&class) == DISCORD_WINDOW {
      search.found = window;
      return 0;
   }
   1
}

pub fn start(
   program: &Path,
   folder: &Path,
   loader: &Path,
   arguments: &[OsString],
) -> io::Result<()> {
   let mut line = Vec::new();
   quote(&mut line, program.as_os_str());
   for argument in arguments {
      line.push(u16::from(b' '));
      quote(&mut line, argument);
   }
   line.push(0);

   let look = STARTUPINFOW {
      cb: size_of::<STARTUPINFOW>() as u32,
      ..STARTUPINFOW::default()
   };
   let mut made = PROCESS_INFORMATION::default();
   let (usual_rights, our_environment) = (ptr::null(), ptr::null());
   worked(unsafe {
      CreateProcessW(
         wide(program).as_ptr(),
         line.as_mut_ptr(),
         usual_rights,
         usual_rights,
         0,
         CREATE_SUSPENDED,
         our_environment,
         wide(folder).as_ptr(),
         &raw const look,
         &raw mut made,
      )
   })?;
   let _open = [owned(made.hProcess), owned(made.hThread)];
   let asked = load_first(&made, loader);
   unsafe {
      if asked.is_ok() {
         ResumeThread(made.hThread);
      } else {
         TerminateProcess(made.hProcess, 1);
      }
   }
   asked
}

fn load_first(discord: &PROCESS_INFORMATION, loader: &Path) -> io::Result<()> {
   let path = wide(loader);
   let size = size_of_val(path.as_slice());
   unsafe {
      let place = VirtualAllocEx(
         discord.hProcess,
         ptr::null(),
         size,
         MEM_COMMIT | MEM_RESERVE,
         PAGE_READWRITE,
      );
      worked(i32::from(!place.is_null()))?;
      worked(WriteProcessMemory(
         discord.hProcess,
         place,
         path.as_ptr().cast(),
         size,
         ptr::null_mut(),
      ))?;
      let load = GetProcAddress(
         GetModuleHandleW(wide("kernel32.dll").as_ptr()),
         c"LoadLibraryW".as_ptr().cast(),
      )
      .ok_or_else(io::Error::last_os_error)?;
      let load = mem::transmute::<
         unsafe extern "system" fn() -> isize,
         unsafe extern "system" fn(usize),
      >(load);
      worked(QueueUserAPC(Some(load), discord.hThread, place as usize) as i32)
   }
}

pub fn restart_line(loader: Option<&Path>, without_plugins: bool) -> OsString {
   let mut line = Vec::new();
   if without_plugins {
      line.extend("--no-runtime ".encode_utf16());
   }
   if let Some(loader) = loader {
      quote(&mut line, loader.as_os_str());
      line.push(u16::from(b' '));
   }
   line.extend("--".encode_utf16());
   OsString::from_wide(&line)
}

fn quote(line: &mut Vec<u16>, argument: &OsStr) {
   const MARK: u16 = b'"' as u16;
   const SLASH: u16 = b'\\' as u16;
   line.push(MARK);
   let mut slashes = 0;
   for unit in argument.encode_wide() {
      if unit == MARK {
         line.extend((0..=slashes).map(|_| SLASH));
      }
      slashes = if unit == SLASH { slashes + 1 } else { 0 };
      line.push(unit);
   }
   line.extend((0..slashes).map(|_| SLASH));
   line.push(MARK);
}

pub fn is_this_program(file: &Path) -> io::Result<bool> {
   let own = env::current_exe()?;
   Ok(matches!((own.canonicalize(), file.canonicalize()), (Ok(own), Ok(file)) if own == file))
}

#[cfg(test)]
mod tests {
   use std::{
      process::Command,
      time::Instant,
   };

   use super::*;

   #[test]
   fn windows_reads_a_quoted_argument_back() {
      for (argument, quoted) in [
         ("", r#""""#),
         ("two words", r#""two words""#),
         (r"C:\a b\", r#""C:\a b\\""#),
         (r"C:\a\b", r#""C:\a\b""#),
         (r#"a\"b"#, r#""a\\\"b""#),
         (r#"""#, r#""\"""#),
         (r#"a\\"#, r#""a\\\\""#),
      ] {
         let mut line = Vec::new();
         quote(&mut line, argument.as_ref());
         assert_eq!(String::from_utf16(&line).unwrap(), quoted);
      }
      assert_eq!(restart_line(None, false), "--");
      assert_eq!(
         restart_line(Some(Path::new(r"C:\a b\x.dll")), true),
         r#"--no-runtime "C:\a b\x.dll" --"#
      );
   }

   #[test]
   fn finds_a_running_program_waits_for_it_and_ends_it() {
      let system = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
      let started = Instant::now();
      wait_for(u32::MAX, Duration::from_secs(15));
      assert!(started.elapsed() < Duration::from_secs(1));

      let ping = system.join("PING.EXE");
      let mut child = Command::new(&ping)
         .args(["-n", "30", "127.0.0.1"])
         .stdout(std::process::Stdio::null())
         .spawn()
         .unwrap();
      let found = running(&ping);
      let ours = found
         .iter()
         .find(|process| process.pid == child.id())
         .unwrap();
      while !ours.has_loaded("kernel32.dll".as_ref()) {
         assert!(started.elapsed() < Duration::from_secs(10));
         std::thread::sleep(Duration::from_millis(20));
      }
      assert!(!ours.has_loaded("phoenix.dll".as_ref()));
      assert!(running(&system.join("missing").join("PING.EXE")).is_empty());
      assert!(!bring_to_front(&[child.id()]));
      ours.end();
      wait_for(child.id(), Duration::from_secs(15));
      assert!(child.try_wait().unwrap().is_some());
   }
}
