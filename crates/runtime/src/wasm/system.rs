use std::{
   fs,
   io::{
      Read,
      Seek,
      SeekFrom,
      Write,
   },
   path::{
      Path,
      PathBuf,
   },
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
   time::Duration,
};

use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use crate::{
   CoverLook,
   ShortcutSpec,
   StreamRefusal,
   UiRefusal,
   wasm::{
      Guest,
      bindings::velacord::plugin::{
         system::{
            self,
            CoverLook as WitCoverLook,
            MemoryUsage,
            StreamError,
            SystemError,
         },
         ui::Shortcut,
      },
      calls::owner,
      next_id,
      session::off_thread,
      storage::wait_for_saves,
      ui::{
         hold,
         let_go,
      },
   },
};

const MOST_RANDOM_BYTES: u32 = 4096;
const LARGEST_LOG: u64 = 64 * 1024 * 1024;
const LOG_DEPTH: usize = 2;
const MOST_PROGRAMS: usize = 256;

static SHIELDS: AtomicUsize = AtomicUsize::new(0);

pub struct CaptureShield;

impl Drop for CaptureShield {
   fn drop(&mut self) {
      if SHIELDS.fetch_sub(1, Ordering::AcqRel) == 1
         && let Some(platform) = crate::platform()
         && let Err(err) = platform.hide_from_capture(false)
      {
         log::warn!("capture shield: could not show the window again: {err:?}");
      }
   }
}

impl From<UiRefusal> for SystemError {
   fn from(refused: UiRefusal) -> Self {
      match refused {
         UiRefusal::NotOnThisPlatform | UiRefusal::NotFoundInThisBuild => Self::NotOnThisPlatform,
         UiRefusal::Failed => Self::Failed,
      }
   }
}

fn platform() -> Result<&'static dyn crate::Platform, SystemError> {
   crate::platform().ok_or(SystemError::NotOnThisPlatform)
}

impl system::Host for Guest {
   fn hide_from_capture(&mut self) -> Result<Resource<CaptureShield>, SystemError> {
      platform()?.hide_from_capture(true)?;
      SHIELDS.fetch_add(1, Ordering::AcqRel);
      self
         .table
         .push(CaptureShield)
         .map_err(|_| SystemError::Failed)
   }

   fn window_focused(&mut self) -> Option<bool> {
      crate::platform()?.window_focused()
   }

   fn memory_use(&mut self) -> Option<MemoryUsage> {
      let used = crate::platform()?.memory_use()?;
      Some(MemoryUsage {
         window_mb: used.window_mb,
         total_mb:  used.total_mb,
      })
   }

   fn trim_memory(&mut self) -> Result<(), SystemError> {
      Ok(platform()?.trim_memory()?)
   }

   fn restart_in_background(&mut self) -> Result<(), SystemError> {
      wait_for_saves(Duration::from_secs(2));
      Ok(platform()?.restart_in_background()?)
   }

   fn add_global_shortcut(
      &mut self,
      tag: u32,
      shortcut: Shortcut,
   ) -> Result<Resource<GlobalShortcut>, SystemError> {
      let platform = platform()?;
      if shortcut.key.is_empty() || shortcut.key.len() > 32 {
         return Err(SystemError::Failed);
      }
      let id = next_id();
      platform.add_global_shortcut(id, ShortcutSpec {
         key:   shortcut.key.to_ascii_lowercase().into(),
         ctrl:  shortcut.ctrl,
         shift: shortcut.shift,
         alt:   shortcut.alt,
      })?;
      hold(id, self.target(tag));
      self
         .table
         .push(GlobalShortcut(id))
         .map_err(|_| SystemError::Failed)
   }

   fn show_cover(&mut self, tag: u32, look: WitCoverLook) -> Result<Resource<Cover>, SystemError> {
      let platform = platform()?;
      let look = match look {
         WitCoverLook::Loading(loading) => {
            CoverLook::Loading {
               title:  clipped(loading.title),
               detail: clipped(loading.detail),
            }
         },
         WitCoverLook::Text(text) => CoverLook::Text(clipped(text)),
      };
      let id = next_id();
      hold(id, self.target(tag));
      if let Err(err) = platform.show_cover(id, look) {
         let_go(id);
         return Err(err.into());
      }
      self.table.push(Cover(id)).map_err(|_| SystemError::Failed)
   }

   fn stream_text(&mut self, text: String) -> Result<Resource<TextStream>, StreamError> {
      let platform = crate::platform().ok_or(StreamError::Unavailable)?;
      let id = next_id();
      platform.stream_text(id, clipped(text)).map_err(|refused| {
         match refused {
            StreamRefusal::Unavailable => StreamError::Unavailable,
            StreamRefusal::NoWindow => StreamError::NoWindow,
            StreamRefusal::Refused => StreamError::Refused,
         }
      })?;
      self.table.push(TextStream(id)).map_err(|_| {
         platform.end_text_stream(id);
         StreamError::Unavailable
      })
   }

   fn bring_to_front(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.bring_to_front();
      }
   }

   fn window_minimized(&mut self) -> Option<bool> {
      crate::platform()?.window_minimized()
   }

   fn idle_ms(&mut self) -> Option<u32> {
      crate::platform()?.idle_ms()
   }

   fn running_programs(&mut self, names: Vec<String>) -> Vec<String> {
      let names = names
         .into_iter()
         .take(MOST_PROGRAMS)
         .map(|name| name.trim().to_ascii_lowercase())
         .filter(|name| !name.is_empty() && name.len() <= 260)
         .collect::<Vec<_>>();
      if names.is_empty() {
         return Vec::new();
      }
      crate::platform().map_or_else(Vec::new, |platform| platform.running_programs(&names))
   }

   fn random_bytes(&mut self, count: u32) -> Vec<u8> {
      random(count.min(MOST_RANDOM_BYTES) as usize).unwrap_or_default()
   }
}

impl<T: Send> system::HostWithStore<T> for HasSelf<Guest> {
   async fn scrub_logs(accessor: &Accessor<T, Self>, ids: Vec<String>) -> u32 {
      let Some(files) = crate::state().map(|state| state.files_dir()) else {
         return 0;
      };
      let mut wanted = ids
         .into_iter()
         .filter(|id| (15..=21).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit()))
         .collect::<Vec<_>>();
      wanted.sort_unstable();
      wanted.dedup();
      if wanted.is_empty() {
         return 0;
      }
      off_thread(&owner(accessor), move || {
         scrub(&files.join("logs"), &wanted)
      })
      .await
      .unwrap_or(0)
   }

   async fn clear_image_cache(accessor: &Accessor<T, Self>) -> Result<(), SystemError> {
      let files = crate::state()
         .map(|state| state.files_dir())
         .ok_or(SystemError::NotOnThisPlatform)?;
      off_thread(&owner(accessor), move || clear_media(&files.join("media")))
         .await
         .ok_or(SystemError::Failed)?
   }
}

fn clipped(text: String) -> String {
   text.chars().take(500).collect()
}

pub struct GlobalShortcut(u64);

impl Drop for GlobalShortcut {
   fn drop(&mut self) {
      let_go(self.0);
      if let Some(platform) = crate::platform() {
         platform.remove_global_shortcut(self.0);
      }
   }
}

pub struct Cover(u64);

impl Drop for Cover {
   fn drop(&mut self) {
      let_go(self.0);
      if let Some(platform) = crate::platform() {
         platform.close_cover(self.0);
      }
   }
}

pub struct TextStream(u64);

impl Drop for TextStream {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.end_text_stream(self.0);
      }
   }
}

impl system::HostTextStream for Guest {
   fn set_key(&mut self, stream: Resource<TextStream>, key: String) {
      let Ok(stream) = self.table.get(&stream) else {
         return;
      };
      if let Some(platform) = crate::platform() {
         platform.set_stream_key(stream.0, key);
      }
   }

   fn drop(&mut self, stream: Resource<TextStream>) -> wasmtime::Result<()> {
      self.table.delete(stream)?;
      Ok(())
   }
}

impl system::HostGlobalShortcut for Guest {
   fn drop(&mut self, shortcut: Resource<GlobalShortcut>) -> wasmtime::Result<()> {
      self.table.delete(shortcut)?;
      Ok(())
   }
}

impl system::HostCover for Guest {
   fn drop(&mut self, cover: Resource<Cover>) -> wasmtime::Result<()> {
      self.table.delete(cover)?;
      Ok(())
   }
}

fn log_files(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
   let Ok(entries) = fs::read_dir(dir) else {
      return;
   };
   for entry in entries.flatten() {
      let Ok(kind) = entry.file_type() else {
         continue;
      };
      if kind.is_dir() && depth < LOG_DEPTH {
         log_files(&entry.path(), depth + 1, found);
      } else if kind.is_file() {
         found.push(entry.path());
      }
   }
}

fn scrub_file(path: &Path, wanted: &[String]) -> std::io::Result<u32> {
   let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
   let size = file.metadata()?.len();
   if size > LARGEST_LOG {
      return Ok(0);
   }
   let mut data = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
   file.read_to_end(&mut data)?;
   let mut blanked = 0;
   for id in wanted {
      let needle = id.as_bytes();
      let zeros = vec![b'0'; needle.len()];
      let mut at = 0;
      while let Some(found) = data.get(at..).and_then(|rest| {
         rest
            .windows(needle.len())
            .position(|window| window == needle)
      }) {
         let start = at + found;
         file.seek(SeekFrom::Start(start as u64))?;
         file.write_all(&zeros)?;
         data[start..start + needle.len()].copy_from_slice(&zeros);
         blanked += 1;
         at = start + needle.len();
      }
   }
   file.flush()?;
   Ok(blanked)
}

fn scrub(dir: &Path, wanted: &[String]) -> u32 {
   let mut files = Vec::new();
   log_files(dir, 0, &mut files);
   files
      .iter()
      .map(|path| {
         scrub_file(path, wanted).unwrap_or_else(|err| {
            log::debug!("scrub logs: skipped {}: {err}", path.display());
            0
         })
      })
      .sum()
}

fn clear_folder(dir: &Path) -> bool {
   let Ok(entries) = fs::read_dir(dir) else {
      return false;
   };
   for entry in entries.flatten() {
      if entry.file_type().is_ok_and(|kind| kind.is_file())
         && let Err(err) = fs::remove_file(entry.path())
      {
         log::debug!("image cache: kept {}: {err}", entry.path().display());
      }
   }
   true
}

fn clear_media(media: &Path) -> Result<(), SystemError> {
   let mut cleared = false;
   for size in ["large", "small"] {
      cleared |= clear_folder(&media.join("public").join(size));
   }
   if let Ok(accounts) = fs::read_dir(media.join("accounts")) {
      for account in accounts.flatten() {
         if account.file_type().is_ok_and(|kind| kind.is_dir()) {
            for size in ["large", "small"] {
               cleared |= clear_folder(&account.path().join(size));
            }
         }
      }
   }
   if cleared {
      Ok(())
   } else {
      Err(SystemError::Failed)
   }
}

#[cfg(windows)]
fn random(count: usize) -> Option<Vec<u8>> {
   #[link(name = "bcrypt")]
   unsafe extern "system" {
      fn BCryptGenRandom(
         algorithm: *mut core::ffi::c_void,
         buffer: *mut u8,
         size: u32,
         flags: u32,
      ) -> i32;
   }
   const SYSTEM_PREFERRED_RNG: u32 = 2;
   let mut bytes = vec![0u8; count];
   let size = u32::try_from(count).ok()?;
   let status = unsafe {
      BCryptGenRandom(
         core::ptr::null_mut(),
         bytes.as_mut_ptr(),
         size,
         SYSTEM_PREFERRED_RNG,
      )
   };
   (status >= 0).then_some(bytes)
}

#[cfg(not(windows))]
fn random(count: usize) -> Option<Vec<u8>> {
   let mut bytes = vec![0u8; count];
   fs::File::open("/dev/urandom")
      .ok()?
      .read_exact(&mut bytes)
      .ok()?;
   Some(bytes)
}

impl system::HostCaptureShield for Guest {
   fn renew(&mut self, _shield: Resource<CaptureShield>) {
      if let Some(platform) = crate::platform() {
         let _ = platform.hide_from_capture(true);
      }
   }

   fn drop(&mut self, shield: Resource<CaptureShield>) -> wasmtime::Result<()> {
      self.table.delete(shield)?;
      Ok(())
   }
}
