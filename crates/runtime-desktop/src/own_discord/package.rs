use std::{
   env,
   fs::{
      self,
      File,
   },
   io::{
      self,
      BufReader,
      BufWriter,
      Read,
      Write,
   },
   path::{
      Component,
      Path,
      PathBuf,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use brotli_decompressor::Decompressor;
use phoenix_runtime::{
   fetch::{
      self,
      FetchTrouble,
   },
   shared::hex,
};
use sha2::{
   Digest as _,
   Sha256,
};
use tar::Archive;

use super::{
   DiscordRelease,
   State,
   builds::fits_here,
   canceled,
   set,
};
use crate::tested_builds::parts;

const MANUAL: &str = "manual";
const LABEL_BY_HAND: &str = "manual.label";
const PARTIAL: &str = "partial";
#[cfg(target_os = "linux")]
const STAMP: &str = ".install-discord";
const PIECE: u64 = 4 << 20;
const MOST_RETRIES: usize = 3;
const RETRY_PAUSE: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 2 });
const UNPACK_BUFFER: usize = 1 << 16;

#[cfg(windows)]
fn folder() -> Result<PathBuf, String> {
   let local = env::var_os("LOCALAPPDATA").filter(|local| !local.is_empty());
   let local = PathBuf::from(local.ok_or("LOCALAPPDATA is empty")?);
   Ok(local.join("Velacord").join("discord"))
}

#[cfg(target_os = "linux")]
fn folder() -> Result<PathBuf, String> {
   let mut folder = managed_folder()
      .ok_or("Only a Discord that install-discord.sh set up can be updated by Velacord")?
      .into_os_string();
   folder.push(".update");
   Ok(folder.into())
}

#[cfg(target_os = "linux")]
fn managed_folder() -> Option<PathBuf> {
   let exe = env::current_exe().ok()?;
   let mut above = exe.ancestors().skip(1).take(3);
   Some(
      above
         .find(|folder| folder.join(STAMP).is_file())?
         .to_owned(),
   )
}

#[cfg(target_os = "linux")]
pub fn is_managed() -> bool {
   managed_folder().is_some()
}

#[cfg(target_os = "linux")]
pub fn version_in_place() -> Option<String> {
   let stamp = fs::read_to_string(managed_folder()?.join(STAMP)).ok()?;
   let version = stamp.trim();
   (!version.is_empty()).then(|| version.to_owned())
}

pub fn is_loadable() -> bool {
   folder().is_ok()
}

pub fn lies_ready(version: &str) -> bool {
   parts(version).is_some() && folder().is_ok_and(|folder| folder.join(version).is_dir())
}

pub fn picked_by_hand() -> Result<Option<String>, String> {
   let folder = folder()?;
   if !folder.join(MANUAL).is_dir() {
      return Ok(None);
   }
   let label = fs::read_to_string(folder.join(LABEL_BY_HAND)).unwrap_or_default();
   let label = label.trim();
   Ok(Some(if label.is_empty() {
      "Another Discord build".to_owned()
   } else {
      label.to_owned()
   }))
}

#[cfg(windows)]
pub fn replaceable() -> bool {
   env::current_exe().is_ok_and(|exe| exe.parent().is_some_and(takes_files))
}

#[cfg(windows)]
fn takes_files(folder: &Path) -> bool {
   let probe = folder.join(format!("velacord-{}.probe", std::process::id()));
   File::create_new(&probe).is_ok() && fs::remove_file(&probe).is_ok()
}

#[cfg(target_os = "linux")]
pub const fn replaceable() -> bool {
   true
}

pub fn discard() {
   if let Ok(folder) = folder() {
      clear(&folder, |path| {
         let name = path.file_name().and_then(|name| name.to_str());
         let build = name.is_some_and(|name| parts(name).is_some());
         if build {
            log::info!("Discord download: throwing {} away", path.display());
         }
         !build
      });
   }
}

fn clear(folder: &Path, stays: impl Fn(&Path) -> bool) {
   for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
      let path = entry.path();
      if !stays(&path) {
         remove(&path);
      }
   }
}

fn remove(path: &Path) {
   let removed = if path.is_dir() {
      fs::remove_dir_all(path)
   } else {
      fs::remove_file(path)
   };
   if let Err(err) = removed
      && err.kind() != io::ErrorKind::NotFound
   {
      log::info!("trouble with updating Discord, {}: {err}", path.display());
   }
}

pub fn stage(new_discord: &DiscordRelease) -> Result<(), String> {
   fits_here(new_discord)?;
   #[cfg(windows)]
   if new_discord.manual && super::install_for_channel() {
      return Err("this Discord picks its builds with its own updater".to_owned());
   }
   let folder = folder()?;
   fs::create_dir_all(&folder).map_err(|err| format!("{}: {err}", folder.display()))?;
   stage_in(&folder, new_discord, |range| {
      fetch::get_using(&new_discord.url, vec![("Range".to_owned(), range)])
   })
}

fn stage_in(
   folder: &Path,
   new_discord: &DiscordRelease,
   get: impl FnMut(String) -> Result<Vec<u8>, FetchTrouble>,
) -> Result<(), String> {
   let name = if new_discord.manual {
      MANUAL
   } else {
      &new_discord.version
   };
   let ready = folder.join(name);
   let label = folder.join(LABEL_BY_HAND);
   let clear_leftovers = || {
      clear(folder, |path| {
         let unfinished = path.extension().is_some_and(|ending| ending == PARTIAL);
         path == label || path.is_dir() && !unfinished
      });
   };
   clear_leftovers();
   let package = folder.join(format!("{name}.distro"));
   let staged = download(new_discord, &package, get)
      .and_then(|()| put_in_place(new_discord, &package, &ready));
   if staged.is_err() {
      clear_leftovers();
      return staged;
   }
   if new_discord.manual
      && let Err(err) = fs::write(&label, &new_discord.label)
   {
      log::info!("trouble with updating Discord, {}: {err}", label.display());
   }
   clear(folder, |path| {
      path == ready || new_discord.manual && path == label
   });
   staged
}

fn put_in_place(new_discord: &DiscordRelease, package: &Path, ready: &Path) -> Result<(), String> {
   set(State::Unpacking(new_discord.clone()));
   let partial = package.with_extension(PARTIAL);
   unpack(package, &partial)?;
   #[cfg(target_os = "linux")]
   fs::write(partial.join(STAMP), format!("{}\n", new_discord.version))
      .map_err(|err| err.to_string())?;
   remove(ready);
   fs::rename(&partial, ready).map_err(|err| err.to_string())
}

fn download(
   new_discord: &DiscordRelease,
   package: &Path,
   get: impl FnMut(String) -> Result<Vec<u8>, FetchTrouble>,
) -> Result<(), String> {
   let file = File::create(package).map_err(|err| err.to_string())?;
   let mut file = BufWriter::new(file);
   let mut hash = Sha256::new();
   let started = Instant::now();
   let mut pieces = Pieces {
      get,
      size: new_discord.size,
      done: 0,
   };
   while let Some(piece) = pieces.fetch_next()? {
      hash.update(&piece);
      file.write_all(&piece).map_err(|err| err.to_string())?;
      set(State::Downloading {
         new_discord: new_discord.clone(),
         done: pieces.done,
         started,
      });
   }
   file.flush().map_err(|err| err.to_string())?;
   let hash = hex(&hash.finalize());
   let expected = new_discord.sha256.as_ref();
   if expected.is_none_or(|expected| hash.eq_ignore_ascii_case(expected)) {
      Ok(())
   } else {
      Err("the download isn't the package Discord published (SHA-256 differs)".to_owned())
   }
}

struct Pieces<G> {
   get:  G,
   size: u64,
   done: u64,
}

impl<G: FnMut(String) -> Result<Vec<u8>, FetchTrouble>> Pieces<G> {
   fn fetch_next(&mut self) -> Result<Option<Vec<u8>>, String> {
      let (done, left) = (self.done, self.size - self.done);
      if left == 0 {
         return Ok(None);
      }
      let range = format!("bytes={done}-{}", done + left.min(PIECE) - 1);
      let mut retries = 0..MOST_RETRIES;
      let answer = loop {
         if canceled() {
            return Err("canceled".to_owned());
         }
         match (self.get)(range.clone()) {
            Err(FetchTrouble::Platform { message, .. }) if retries.next().is_some() => {
               log::warn!("Discord download: stopped at {done}: {message}, trying again");
               thread::sleep(RETRY_PAUSE);
            },
            answer => break answer,
         }
      };
      let piece = answer.map_err(|err| format!("couldn't get Discord: {err}"))?;
      let len = piece.len() as u64;
      if len == 0 || len > left {
         return Err(format!("got {len} bytes from Discord at {done}"));
      }
      self.done += len;
      Ok(Some(piece))
   }
}

fn unpack(package: &Path, to: &Path) -> Result<(), String> {
   let read = |file| unpack_from(BufReader::new(file), to);
   let unpacked = File::open(package).and_then(read);
   unpacked.map_err(|err| format!("Discord's package couldn't be unpacked: {err}"))
}

fn unpack_from(package: impl Read, to: &Path) -> io::Result<()> {
   let mut archive = Archive::new(Decompressor::new(package, UNPACK_BUFFER));
   for file in archive.entries()? {
      let mut file = file?;
      if file.header().entry_type().is_file()
         && let Some(place) = place_of(&file.path()?)
      {
         let place = to.join(place);
         fs::create_dir_all(place.parent().unwrap_or(to))?;
         file.unpack(place)?;
      }
   }
   Ok(())
}

fn place_of(path: &Path) -> Option<PathBuf> {
   let place = path.strip_prefix("files").ok()?;
   let mut parts = place.components();
   let plain = parts.all(|part| matches!(part, Component::Normal(_)));
   (plain && !place.as_os_str().is_empty()).then(|| place.to_owned())
}

#[cfg(test)]
mod tests {
   use std::collections::VecDeque;

   use super::*;

   const VERSION: &str = "2.0.9";

   struct Folder(PathBuf);

   impl Folder {
      fn new(name: &str) -> Self {
         let own = format!("velacord-package-{name}-{}", std::process::id());
         let folder = env::temp_dir().join(own);
         remove(&folder);
         fs::create_dir_all(&folder).unwrap();
         Self(folder)
      }

      fn add(&self, file: &str, text: &str) {
         let file = self.0.join(file);
         fs::create_dir_all(file.parent().unwrap()).unwrap();
         fs::write(file, text).unwrap();
      }

      fn text(&self, file: &str) -> String {
         fs::read_to_string(self.0.join(file)).unwrap()
      }

      fn names(&self) -> Vec<String> {
         let entries = fs::read_dir(&self.0).unwrap().flatten();
         let names = entries.map(|entry| entry.file_name().into_string().unwrap());
         let mut names = Vec::from_iter(names);
         names.sort();
         names
      }
   }

   impl Drop for Folder {
      fn drop(&mut self) {
         remove(&self.0);
      }
   }

   fn packed(files: &[(&str, &str)]) -> Vec<u8> {
      let mut archive = tar::Builder::new(Vec::new());
      for (path, text) in files {
         let mut header = tar::Header::new_gnu();
         header.set_size(text.len() as u64);
         header.set_mode(0o755);
         header.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
         header.set_cksum();
         archive.append(&header, text.as_bytes()).unwrap();
      }
      let mut package = Vec::new();
      let mut first = 1;
      for block in archive.into_inner().unwrap().chunks(1 << 16) {
         let header = ((block.len() as u32 - 1) << 3 | 1 << 19) << first;
         package.extend_from_slice(&header.to_le_bytes()[..3]);
         package.extend_from_slice(block);
         first = 0;
      }
      package.push(3);
      package
   }

   fn new_discord(package: &[u8], manual: bool) -> DiscordRelease {
      DiscordRelease {
         version: VERSION.to_owned(),
         label: "a build".to_owned(),
         url: String::new(),
         sha256: Some(hex(&Sha256::digest(package)).to_uppercase()),
         size: package.len() as u64,
         manual,
         switch: None,
      }
   }

   fn lost() -> Result<Vec<u8>, FetchTrouble> {
      Err(FetchTrouble::Platform {
         url:     String::new(),
         message: "gone".to_owned(),
      })
   }

   #[test]
   fn a_package_becomes_a_folder_and_the_rest_goes() {
      let folder = Folder::new("whole");
      for old in [
         "2.0.8/old",
         "2.0.7.partial/a",
         "manual/a",
         "2.0.8.distro",
         "manual.label",
      ] {
         folder.add(old, "old");
      }
      folder.add("2.0.9/left", "over");
      let package = packed(&[
         ("files/Discord.exe", "program"),
         ("files/locales/de.pak", "words"),
         ("files/../outside", "no"),
         ("other/file", "no"),
      ]);
      let get = |range: String| {
         assert_eq!(range, format!("bytes=0-{}", package.len() - 1));
         assert_eq!(folder.names(), [
            "2.0.8",
            VERSION,
            "2.0.9.distro",
            MANUAL,
            LABEL_BY_HAND
         ]);
         Ok(package.clone())
      };
      stage_in(&folder.0, &new_discord(&package, false), get).unwrap();
      assert_eq!(folder.names(), [VERSION]);
      assert_eq!(folder.text("2.0.9/Discord.exe"), "program");
      assert_eq!(folder.text("2.0.9/locales/de.pak"), "words");
      let inside = Folder(folder.0.join(VERSION));
      let files = Vec::from_iter(
         inside
            .names()
            .into_iter()
            .filter(|name| name != ".install-discord"),
      );
      assert_eq!(files, ["Discord.exe", "locales"]);
   }

   #[test]
   fn a_build_picked_by_hand_keeps_its_label() {
      let folder = Folder::new("manual");
      folder.add("2.0.8/old", "old");
      let package = packed(&[("files/a", "new")]);
      let get = |_| Ok(package.clone());
      stage_in(&folder.0, &new_discord(&package, true), get).unwrap();
      assert_eq!(folder.names(), [MANUAL, LABEL_BY_HAND]);
      assert_eq!(folder.text(LABEL_BY_HAND), "a build");
      assert_eq!(folder.text("manual/a"), "new");
   }

   #[test]
   fn a_wrong_package_leaves_the_old_build_alone() {
      let folder = Folder::new("wrong");
      folder.add("2.0.8/old", "old");
      let package = packed(&[("files/a", "new")]);
      let mut other = package.clone();
      other[100] ^= 1;
      let staged = stage_in(&folder.0, &new_discord(&package, false), |_| {
         Ok(other.clone())
      });
      assert!(staged.unwrap_err().contains("SHA-256"));
      assert_eq!(folder.names(), ["2.0.8"]);

      let broken = vec![0xFF; 64];
      let staged = stage_in(&folder.0, &new_discord(&broken, false), |_| {
         Ok(broken.clone())
      });
      assert!(
         staged
            .unwrap_err()
            .starts_with("Discord's package couldn't be unpacked: ")
      );
      assert_eq!(folder.names(), ["2.0.8"]);
   }

   #[test]
   fn a_download_goes_on_where_it_stopped() {
      let folder = Folder::new("pieces");
      let size = PIECE as usize + 10;
      let package = Vec::from_iter((0..size).map(|at| at as u8));
      let mut answers = VecDeque::from([
         lost(),
         Ok(package[..PIECE as usize].to_vec()),
         lost(),
         lost(),
         lost(),
         Ok(package[PIECE as usize..].to_vec()),
      ]);
      let mut asked = Vec::new();
      let to = folder.0.join("package");
      let whole = new_discord(&package, false);
      download(&whole, &to, |range| {
         asked.push(range);
         answers.pop_front().unwrap()
      })
      .unwrap();
      let (first, second) = ("bytes=0-4194303", "bytes=4194304-4194313");
      assert_eq!(asked, [first, first, second, second, second, second]);
      assert_eq!(fs::read(&to).unwrap(), package);
   }

   #[test]
   fn a_download_gives_up() {
      let folder = Folder::new("lost");
      let to = folder.0.join("package");
      let whole = new_discord(&[1, 2, 3], false);
      let mut asked = 0;
      let failed = download(&whole, &to, |_| {
         asked += 1;
         lost()
      });
      assert!(failed.unwrap_err().starts_with("couldn't get Discord: "));
      assert_eq!(asked, 1 + MOST_RETRIES);

      let mut asked = 0;
      let failed = download(&whole, &to, |_| {
         asked += 1;
         Err(FetchTrouble::TooLarge { url: String::new() })
      });
      assert!(failed.is_err() && asked == 1);
      for sent in [0, 4] {
         let failed = download(&whole, &to, |_| Ok(vec![0; sent]));
         assert_eq!(
            failed.unwrap_err(),
            format!("got {sent} bytes from Discord at 0")
         );
      }
   }

   #[test]
   fn files_stay_inside_their_folder() {
      for (path, place) in [
         ("files/a/b", Some("a/b")),
         ("files/", None),
         ("files", None),
         ("files/../b", None),
         ("files/a/../../b", None),
         ("filesystem/b", None),
         ("/files/b", None),
      ] {
         assert_eq!(
            place_of(Path::new(path)),
            place.map(PathBuf::from),
            "{path}"
         );
      }
   }

   #[cfg(windows)]
   #[test]
   fn only_a_folder_that_takes_files_can_be_replaced() {
      let folder = Folder::new("probe");
      assert!(takes_files(&folder.0));
      assert!(folder.names().is_empty());
      assert!(!takes_files(&folder.0.join("missing")));
   }
}
