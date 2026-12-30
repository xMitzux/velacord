use std::{
   env,
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
   process::{
      self,
      Command,
   },
   thread,
   time::Duration,
};

use crate::{
   home::Home,
   http,
   list::{
      self,
      LAUNCHER,
      List,
      Loader,
      Seal,
   },
   process::is_this_program,
   settings::{
      Channel,
      Settings,
   },
   shortcuts::Places,
   signing,
   staged,
   trouble::{
      Explain as _,
      Result,
      note,
   },
};

pub const UPDATED_ITSELF: &str = "VELACORD_SELF_UPDATED";

const SITE: &str = "https://assets.velacord.dev";
const RELEASES: &str = "https://github.com/xMitzux/velacord-releases/releases/latest/download";
const FILE_TIME: Duration = Duration::from_secs(300);
const LIST_TIME: Duration = Duration::from_secs(10);
const LIST_TIME_WITH_LOADER: Duration = Duration::from_millis(1500);
const PAUSE: Duration = Duration::from_secs(2);
const NO_FILES: &str = "Discord didn't start, because Velacord's files couldn't be \
                        downloaded.\n\nSee if your internet works and open Velacord again. An \
                        antivirus can stop the download too, and so can a Wi-Fi that wants you to \
                        sign in first.";

pub enum Ready {
   Loader(PathBuf),
   NewLauncherStarted,
}

pub enum Stage {
   Loading { got: u64, whole: Option<u64> },
   Checking,
   Placing,
}

pub type Seen<'a> = &'a mut dyn FnMut(Stage) -> Result<()>;

pub struct Install<'a> {
   pub home:           &'a Home,
   pub app:            &'a Path,
   pub settings:       Settings,
   pub channel:        Option<Channel>,
   pub updated_itself: bool,
}

impl Install<'_> {
   pub fn run(&self) -> Result<Ready> {
      let channel = self.channel_now()?;
      self.settle_launcher()?;
      self.bring(channel, &mut |_| Ok(()))
   }

   pub fn never_ran(&self, seen: Seen<'_>) -> Result<()> {
      let channel = self.channel_now()?;
      fs::create_dir_all(self.home.folder()).explain(|| self.no_place())?;
      self.bring(channel, seen)?;
      seen(Stage::Placing)?;
      self.settle_launcher()
   }

   fn channel_now(&self) -> Result<Channel> {
      if let Some(channel) = self.channel {
         self.settings.switch_to(channel)?;
      }
      Ok(self.channel.unwrap_or_else(|| self.settings.channel()))
   }

   fn no_place(&self) -> String {
      format!(
         "Velacord's files couldn't be put into {}.",
         self.home.folder().display()
      )
   }

   fn bring(&self, channel: Channel, seen: Seen<'_>) -> Result<Ready> {
      let loader = self.home.loader();
      let switching = Channel::that_built(&self.home.version()) != channel;
      if loader.is_file() && !switching && !self.settings.updates() {
         return Ok(Ready::Loader(loader));
      }
      match self.update(channel, switching, seen) {
         Err(trouble) if !loader.is_file() => Err(trouble.under(NO_FILES)),
         Ok(Ready::NewLauncherStarted) => Ok(Ready::NewLauncherStarted),
         _ => Ok(Ready::Loader(loader)),
      }
   }

   fn settle_launcher(&self) -> Result<()> {
      fs::create_dir_all(self.home.folder())?;
      let launcher = self.home.launcher();
      clear(&with_ending(&launcher, "old"));
      let copied = !is_this_program(&launcher)?;
      if copied {
         fs::copy(env::current_exe()?, &launcher).explain(|| self.no_place())?;
      }
      let picked = self
         .home
         .picked_discord()
         .is_some_and(|picked| picked == self.app);
      if (copied || picked)
         && let Some(places) = note(Places::of_this_user())
      {
         if copied {
            note(places.add(&launcher));
         }
         if picked {
            note(places.route(self.app, &launcher));
         }
      }
      Ok(())
   }

   fn update(&self, channel: Channel, switching: bool, seen: Seen<'_>) -> Result<Ready> {
      let loader = self.home.loader();
      let have_loader = loader.is_file();
      let root = site()?;
      let site = channel.on(&root);
      let limit = if have_loader {
         LIST_TIME_WITH_LOADER
      } else {
         LIST_TIME
      };
      let tries = if have_loader { 1 } else { 2 };
      let text = again(tries, || signed_list(&site, &signing::KEYS, limit))?;
      let list = List::new(&text);

      let installed = self.home.version();
      let goes_back = list
         .newest()
         .is_some_and(|newest| list::goes_back(newest, &installed));
      if have_loader && !switching && goes_back {
         return Ok(Ready::Loader(loader));
      }
      if self.settings.updates()
         && !self.updated_itself
         && let Some(seal) = list.launcher()
         && note(update_itself(&site, &self.home.launcher(), seal)) == Some(true)
      {
         return Ok(Ready::NewLauncherStarted);
      }
      let build = staged::version_to_start(&self.home.waiting_discord(), self.app);
      let wanted = list.loader_for(build.as_deref(), &root, &site)?;
      fetch_loader(self.home, &wanted, seen)?;
      Ok(Ready::Loader(loader))
   }
}

fn site() -> Result<String> {
   let site = env::var("VELACORD_SITE").unwrap_or_else(|_| SITE.to_owned());
   if is_safe(&site) {
      Ok(site.trim_end_matches('/').to_owned())
   } else {
      Err(
         format!(
            "VELACORD_SITE can be an https:// address or a server on localhost, {site} is neither"
         )
         .into(),
      )
   }
}

fn is_safe(site: &str) -> bool {
   let Some(rest) = site.strip_prefix("http://") else {
      return site.starts_with("https://");
   };
   let host = rest.split([':', '/']).next();
   matches!(host, Some("localhost" | "127.0.0.1"))
}

fn again<T>(tries: usize, mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
   let mut result = attempt();
   for _ in 1..tries {
      if result.is_ok() {
         break;
      }
      thread::sleep(PAUSE);
      result = attempt();
   }
   result
}

fn signed_list(site: &str, keys: &[[u8; 32]], limit: Duration) -> Result<String> {
   let get = |file: &str| http::text(&format!("{site}/{file}"), limit);
   let (list, signature) = thread::scope(|scope| {
      let signature = scope.spawn(|| get("version.sig"));
      (get("version.json"), signature.join())
   });
   let list = list?;
   let signature = signature.map_err(|_| "fetching version.sig failed")??;
   signing::signed_by(keys, list.as_bytes(), signature.as_bytes())?;
   Ok(list)
}

fn update_itself(site: &str, launcher: &Path, seal: Seal<'_>) -> Result<bool> {
   if seal.fits(&fs::read(launcher)?) {
      return Ok(false);
   }
   let folder = if site == SITE {
      RELEASES.to_owned()
   } else {
      format!("{site}/plugins")
   };
   let fresh = Fresh::next_to(launcher);
   let address = format!("{folder}/{LAUNCHER}");
   http::download(&address, &fresh.0, FILE_TIME, &mut |_, _| Ok(()))?;
   if !seal.is_program(&fs::read(&fresh.0)?) {
      return Err("the velacord.exe that arrived differs from the one in version.json".into());
   }
   replace(launcher, &fresh.0)?;
   Command::new(launcher)
      .args(env::args_os().skip(1))
      .env(UPDATED_ITSELF, "1")
      .spawn()?;
   Ok(true)
}

fn fetch_loader(home: &Home, wanted: &Loader<'_>, seen: Seen<'_>) -> Result<()> {
   let loader = home.loader();
   let have_loader = loader.is_file();
   if have_loader && home.version() == wanted.version {
      return Ok(());
   }
   let fresh = Fresh::next_to(&loader);
   again(if have_loader { 1 } else { 3 }, || {
      http::download(&wanted.url, &fresh.0, FILE_TIME, &mut |got, whole| {
         seen(Stage::Loading { got, whole })
      })
   })?;
   seen(Stage::Checking)?;
   if !fs::read(&fresh.0).is_ok_and(|bytes| wanted.seal.is_our_core(&bytes)) {
      return Err("the phoenix.dll that arrived differs from the one in version.json".into());
   }
   replace(&loader, &fresh.0).explain(|| "phoenix.dll couldn't be put in place".to_owned())?;
   Ok(home.set_version(wanted.version)?)
}

struct Fresh(PathBuf);

impl Fresh {
   fn next_to(file: &Path) -> Self {
      Self(with_ending(file, &format!("{}.new", process::id())))
   }
}

impl Drop for Fresh {
   fn drop(&mut self) {
      clear(&self.0);
   }
}

fn replace(file: &Path, fresh: &Path) -> io::Result<()> {
   let old = with_ending(file, "old");
   clear(&old);
   let had_one = file.is_file();
   if had_one {
      fs::rename(file, &old)?;
   }
   let put = fs::rename(fresh, file);
   if put.is_ok() {
      clear(&old);
   } else if had_one {
      fs::rename(&old, file)?;
   }
   put
}

fn clear(file: &Path) {
   if let Err(err) = fs::remove_file(file)
      && err.kind() != io::ErrorKind::NotFound
   {
      eprintln!("{}: {err}", file.display());
   }
}

fn with_ending(file: &Path, ending: &str) -> PathBuf {
   let mut name = file.as_os_str().to_owned();
   name.push(".");
   name.push(ending);
   name.into()
}

#[cfg(test)]
mod tests {
   use base64::Engine as _;
   use ed25519_dalek::{
      Signer as _,
      SigningKey,
   };

   use super::*;
   use crate::{
      http::tests::serve,
      list::tests::{
         seal,
         sha_of,
      },
      scratch::Folder,
   };

   const LIMIT: Duration = Duration::from_secs(5);

   #[test]
   fn only_a_safe_site_is_asked() {
      let hosts =
         |site: &str| ["http", "https", "ftp"].map(|by| is_safe(&format!("{by}://{site}")));
      for (site, plain) in [
         ("localhost:4000/files", true),
         ("127.0.0.1", true),
         ("127.0.0.1/files", true),
         ("127.0.0.11", false),
         ("localhost.example", false),
         ("me@localhost", false),
         ("me:localhost@example.org", false),
         ("example.org/localhost", false),
      ] {
         assert_eq!(hosts(site), [plain, true, false], "{site}");
      }
      assert!(is_safe(SITE) && !is_safe("127.0.0.1") && !is_safe(""));
   }

   #[test]
   fn a_list_counts_only_with_a_signature_of_ours() {
      let list = b"{\"loader\": \"2026.12.22.0125-2170f9890\"}\n";
      let [ours, theirs] = [7, 8].map(|seed| SigningKey::from_bytes(&[seed; 32]));
      let keys = [[1; 32], ours.verifying_key().to_bytes()];
      let sign = |key: &SigningKey, bytes: &[u8]| {
         let code = base64::engine::general_purpose::STANDARD;
         format!("{}\n", code.encode(key.sign(bytes).to_bytes())).into_bytes()
      };
      let good = sign(&ours, list);
      let fetch = |list: Option<&[u8]>, signature: Option<&[u8]>| {
         let list = list.map(|list| ("/version.json", list.to_vec()));
         let signature = signature.map(|signature| ("/version.sig", signature.to_vec()));
         signed_list(
            &serve(list.into_iter().chain(signature).collect()),
            &keys,
            LIMIT,
         )
      };
      assert_eq!(fetch(Some(list), Some(&good)).unwrap().as_bytes(), list);
      let mut changed = list.to_vec();
      changed[14] = b'7';
      for (name, list, signature) in [
         ("changed", Some(&changed[..]), Some(&good[..])),
         ("foreign", Some(list), Some(&sign(&theirs, list))),
         ("empty", Some(list), Some(b"")),
         ("unsigned", Some(list), None),
         ("missing", None, Some(&good)),
      ] {
         assert!(fetch(list, signature).is_err(), "{name}");
      }
      assert!(signed_list("http://127.0.0.1:1", &keys, LIMIT).is_err());
   }

   #[test]
   fn only_the_listed_loader_is_put_in() {
      let local = Folder::new();
      let home = Home::of(local.path());
      local.put(r"Velacord\phoenix.dll", "installed");
      local.put(r"Velacord\version.txt", "1");
      let real = b"MZ phoenix-version:2; real";
      let fake = b"MZ phoenix-version:2; fake";
      let sha = sha_of(real);
      let site = serve(vec![("/real", real.to_vec()), ("/fake", fake.to_vec())]);
      let fetch = |file: &str, bytes: &[u8]| {
         let wanted = Loader {
            url:     format!("{site}/{file}"),
            version: "2",
            seal:    seal(bytes, &sha),
         };
         fetch_loader(&home, &wanted, &mut |_| Ok(()))
      };
      for (file, bytes) in [("fake", fake), ("fake", real), ("missing", real)] {
         assert!(fetch(file, bytes).is_err(), "{file}");
         assert_eq!(local.read(r"Velacord\phoenix.dll"), "installed");
         assert_eq!(home.version(), "1");
         assert_eq!(local.names("Velacord"), ["phoenix.dll", "version.txt"]);
      }
      fetch("real", real).unwrap();
      assert_eq!(fs::read(home.loader()).unwrap(), real);
      assert_eq!(home.version(), "2");
      assert_eq!(local.names("Velacord"), ["phoenix.dll", "version.txt"]);
      fetch("missing", real).unwrap();
   }

   #[test]
   fn a_file_is_replaced_or_stays() {
      let folder = Folder::new();
      let file = folder.put("velacord.exe", "old");
      let fresh = folder.put("fresh", "new");
      folder.put("velacord.exe.old", "older");
      replace(&file, &fresh).unwrap();
      assert_eq!(folder.read("velacord.exe"), "new");
      assert!(replace(&file, &fresh).is_err());
      assert_eq!(folder.read("velacord.exe"), "new");
      assert_eq!(folder.names("."), ["velacord.exe"]);
      let first = folder.at("first.exe");
      replace(&first, &file).unwrap();
      assert_eq!(folder.names("."), ["first.exe"]);
   }
}
