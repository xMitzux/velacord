use std::{
   ffi::OsStr,
   fs,
   path::{
      Path,
      PathBuf,
   },
};

use windows_sys::Win32::UI::Shell::{
   FOLDERID_Desktop,
   FOLDERID_Programs,
   FOLDERID_UserPinned,
};

use crate::{
   com::{
      self,
      Shortcut,
   },
   discord,
   process::is_same_place,
   trouble::Result,
};

const NAME: &str = "Velacord";

pub struct Places {
   programs: PathBuf,
   desktop:  PathBuf,
   taskbar:  PathBuf,
}

impl Places {
   pub fn of_this_user() -> Result<Self> {
      com::start()?;
      Ok(Self {
         programs: com::folder(&FOLDERID_Programs)?,
         desktop:  com::folder(&FOLDERID_Desktop)?,
         taskbar:  com::folder(&FOLDERID_UserPinned)?.join("TaskBar"),
      })
   }

   fn own(&self) -> [(PathBuf, &'static str, &'static str); 3] {
      let whole = "Discord with Velacord";
      let bare = "Only opens Discord's access gate, no plugins";
      [
         (self.programs.join("Velacord.lnk"), "", whole),
         (self.desktop.join("Velacord.lnk"), "", whole),
         (
            self.programs.join("Velacord (access gate only).lnk"),
            "--no-runtime",
            bare,
         ),
      ]
   }

   fn all(&self) -> Vec<PathBuf> {
      [&self.programs, &self.desktop, &self.taskbar]
         .into_iter()
         .filter_map(|folder| fs::read_dir(folder).ok())
         .flatten()
         .filter_map(|entry| Some(entry.ok()?.path()))
         .filter(|path| {
            path
               .extension()
               .is_some_and(|kind| kind.eq_ignore_ascii_case("lnk"))
         })
         .collect()
   }

   pub fn add(&self, launcher: &Path) -> Result<()> {
      self
         .own()
         .into_iter()
         .filter(|(place, ..)| !place.exists())
         .map(|(place, arguments, description)| {
            let shortcut = Shortcut::new()?;
            shortcut.set_target(launcher)?;
            shortcut.set_arguments(arguments)?;
            shortcut.set_description(description)?;
            shortcut.set_icon(launcher)?;
            shortcut.save(Some(&place))
         })
         .fold(Ok(()), Result::and)
   }

   pub fn route(&self, app: &Path, launcher: &Path) -> Result<()> {
      let client = discord::client(app);
      self
         .all()
         .iter()
         .map(|place| {
            if is_own(place) {
               refresh(place, launcher)
            } else {
               lead_here(place, app, client.as_deref(), launcher)
            }
         })
         .fold(Ok(()), Result::and)
   }

   pub fn hand_back(&self, app: &Path, launcher: &Path) -> Result<()> {
      let client = discord::opener(app).unwrap_or_else(|| app.join("Discord.exe"));
      let own = self.own();
      self
         .all()
         .iter()
         .filter_map(|place| Some((place, Shortcut::open(place).ok()?)))
         .filter(|(_, shortcut)| {
            shortcut
               .target()
               .is_ok_and(|target| is_same_place(&target, launcher))
         })
         .map(|(place, shortcut)| {
            if own.iter().any(|(own, ..)| is_same_place(own, place)) {
               drop(shortcut);
               return Ok(fs::remove_file(place)?);
            }
            if is_own(place) {
               return Ok(());
            }
            let icon = shortcut.icon()?;
            shortcut.set_target(&client)?;
            if icon.as_os_str().is_empty() || is_same_place(&icon, launcher) {
               shortcut.set_icon(&client)?;
            }
            shortcut.save(None)
         })
         .fold(Ok(()), Result::and)
   }
}

fn is_own(place: &Path) -> bool {
   place
      .file_name()
      .and_then(OsStr::to_str)
      .is_some_and(|name| name.starts_with(NAME))
}

fn is_gone(icon: &Path) -> bool {
   !icon.exists() && !icon.to_string_lossy().contains('%')
}

fn refresh(place: &Path, launcher: &Path) -> Result<()> {
   let Ok(shortcut) = Shortcut::open(place) else {
      return Ok(());
   };
   let icon = shortcut.icon()?;
   let from_discord = icon
      .parent()
      .is_some_and(|folder| discord::looks_like_discord(folder, &icon));
   if is_same_place(&shortcut.target()?, launcher) && (from_discord || is_gone(&icon)) {
      shortcut.set_icon(launcher)?;
      shortcut.save(None)?;
   }
   Ok(())
}

fn lead_here(place: &Path, app: &Path, client: Option<&Path>, launcher: &Path) -> Result<()> {
   let Ok(shortcut) = Shortcut::open(place) else {
      return Ok(());
   };
   let (target, icon) = (shortcut.target()?, shortcut.icon()?);
   let starts_discord = discord::looks_like_discord(app, &target);
   if !starts_discord && !is_same_place(&target, launcher) {
      return Ok(());
   }
   let plain = icon.as_os_str().is_empty();
   let new_icon = if plain && starts_discord && target.is_file() {
      Some(target.as_path())
   } else if plain && starts_discord || !plain && is_gone(&icon) {
      client
   } else {
      None
   };
   if starts_discord {
      shortcut.set_target(launcher)?;
   }
   if let Some(icon) = new_icon {
      shortcut.set_icon(icon)?;
   }
   if starts_discord || new_icon.is_some() {
      shortcut.save(None)?;
   }
   Ok(())
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   struct User {
      places:   Places,
      launcher: PathBuf,
      app:      PathBuf,
      folder:   Folder,
   }

   impl User {
      fn new() -> Self {
         let _ = com::start();
         let folder = Folder::new();
         for name in ["programs", "desktop", "taskbar"] {
            fs::create_dir_all(folder.at(name)).unwrap();
         }
         folder.put(r"app\Discord.exe", "");
         Self {
            places: Places {
               programs: folder.at("programs"),
               desktop:  folder.at("desktop"),
               taskbar:  folder.at("taskbar"),
            },
            launcher: folder.put(r"home\velacord.exe", ""),
            app: folder.at("app"),
            folder,
         }
      }

      fn link(&self, place: &str, target: &Path, icon: &str) -> PathBuf {
         let place = self.folder.at(place);
         let shortcut = Shortcut::new().unwrap();
         shortcut.set_target(target).unwrap();
         if !icon.is_empty() {
            shortcut.set_icon(Path::new(icon)).unwrap();
         }
         shortcut.save(Some(&place)).unwrap();
         place
      }

      fn route(&self) {
         self.places.route(&self.app, &self.launcher).unwrap();
      }

      fn hand_back(&self) {
         self.places.hand_back(&self.app, &self.launcher).unwrap();
      }
   }

   fn seen(place: &Path) -> (PathBuf, PathBuf) {
      let shortcut = Shortcut::open(place).unwrap();
      (shortcut.target().unwrap(), shortcut.icon().unwrap())
   }

   #[test]
   fn adds_three_shortcuts_and_takes_only_them_away() {
      let user = User::new();
      user.places.add(&user.launcher).unwrap();
      assert_eq!(user.folder.names("programs"), [
         "Velacord (access gate only).lnk",
         "Velacord.lnk"
      ]);
      assert_eq!(user.folder.names("desktop"), ["Velacord.lnk"]);
      let place = user.folder.at(r"desktop\Velacord.lnk");
      assert_eq!(seen(&place), (user.launcher.clone(), user.launcher.clone()));

      let other = user.folder.put(r"other\velacord.exe", "");
      user.link(r"desktop\Velacord.lnk", &other, "");
      user.places.add(&user.launcher).unwrap();
      assert_eq!(seen(&place).0, other);
      user.folder.put(r"desktop\broken.lnk", "no shortcut");
      user.folder.put(r"desktop\note.txt", "");
      user.link(r"taskbar\Velacord.lnk", &user.launcher, "");
      user.hand_back();
      assert!(user.folder.names("programs").is_empty());
      assert_eq!(user.folder.names("desktop"), [
         "Velacord.lnk",
         "broken.lnk",
         "note.txt"
      ]);
      assert_eq!(user.folder.names("taskbar"), ["Velacord.lnk"]);
   }

   #[test]
   fn discord_shortcuts_lead_here_and_back() {
      let user = User::new();
      let client = user.app.join("Discord.exe");
      let own_icon = user.folder.put("mine.ico", "");
      let plain = user.link(r"desktop\Discord.lnk", &client, "");
      let styled = user.link(r"taskbar\Chat.LNK", &client, own_icon.to_str().unwrap());
      let windows_icon = user.link(
         r"programs\A.lnk",
         &client,
         r"%SystemRoot%\System32\SHELL32.dll",
      );
      let stale = user.link(r"programs\B.lnk", &client, r"C:\missing\old.exe");
      let stranger = user.link(r"desktop\Notes.lnk", &own_icon, "");
      user.route();
      for (place, icon) in [
         (&plain, client.as_path()),
         (&styled, &own_icon),
         (
            &windows_icon,
            Path::new(r"%SystemRoot%\System32\SHELL32.dll"),
         ),
         (&stale, &client),
      ] {
         let (target, found) = seen(place);
         assert_eq!(target, user.launcher, "{}", place.display());
         assert!(
            is_same_place(&found, icon),
            "{} {}",
            place.display(),
            found.display()
         );
      }
      assert_eq!(seen(&stranger).0, own_icon);

      let kept = user.link(r"desktop\Mine.lnk", &user.launcher, "");
      user.route();
      assert_eq!(seen(&kept), (user.launcher.clone(), PathBuf::new()));
      user.hand_back();
      for place in [&plain, &styled, &windows_icon, &stale, &kept] {
         assert_eq!(seen(place).0, client, "{}", place.display());
      }
      assert_eq!(seen(&kept).1, client);
      assert_eq!(seen(&styled).1, own_icon);
   }

   #[test]
   fn an_own_shortcut_shows_the_own_icon_unless_another_was_picked() {
      let user = User::new();
      let picked = user.folder.put("mine.ico", "");
      let discord = user.app.join("Discord.exe");
      let gone = r"C:\missing\phoenix-2.0.1\Discord.exe";
      for (icon, wanted) in [
         (discord.to_str().unwrap(), &user.launcher),
         (gone, &user.launcher),
         ("", &user.launcher),
         (picked.to_str().unwrap(), &picked),
      ] {
         let place = user.link(r"desktop\Velacord.lnk", &user.launcher, icon);
         user.route();
         assert!(is_same_place(&seen(&place).1, wanted), "{icon}");
      }
      let other = user.folder.put(r"other\velacord.exe", "");
      let place = user.link(r"desktop\Velacord.lnk", &other, gone);
      user.route();
      assert_eq!(seen(&place), (other, gone.into()));
   }
}
