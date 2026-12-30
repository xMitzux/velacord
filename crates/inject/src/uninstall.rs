use std::{
   env,
   ffi::{
      OsStr,
      OsString,
   },
   fs,
   io,
   path::Path,
   process::{
      self,
      Command,
   },
};

use crate::{
   dialogs,
   discord,
   home::Home,
   process::{
      is_this_program,
      running,
   },
   registry,
   settings::DATA_FOLDER,
   shortcuts::Places,
   trouble::{
      Result,
      note,
   },
};

pub fn run(local: &Path, home: &Home, asked: Option<&Path>, settings: Option<&Path>) -> Result<()> {
   if is_this_program(&home.launcher())? {
      return continue_outside();
   }
   let app = asked
      .and_then(discord::discord_inside)
      .or_else(|| home.picked_discord())
      .unwrap_or_else(|| discord::usual_discord(local));
   if discord::phoenix(&app).is_some_and(|client| has_velacord(&client)) {
      dialogs::alert(
         "Discord is still running with Velacord. Quit Discord, also in the tray, then try again.",
      );
      return Ok(());
   }
   let left = remove(home, &app, settings);
   if left.is_empty() {
      dialogs::inform("Velacord is uninstalled. Open Discord like before.");
   } else {
      dialogs::alert(&format!(
         "Velacord is uninstalled, but something is left:\n\n{}",
         left.join("\n")
      ));
   }
   Ok(())
}

fn has_velacord(client: &Path) -> bool {
   running(client)
      .iter()
      .any(|discord| discord.has_loaded(OsStr::new("phoenix.dll")))
}

fn continue_outside() -> Result<()> {
   let own = env::current_exe()?;
   let mut outside = env::temp_dir().join("velacord-uninstall.exe");
   if fs::copy(&own, &outside).is_err() {
      outside.set_file_name(format!("velacord-uninstall-{}.exe", process::id()));
      fs::copy(&own, &outside)?;
   }
   Command::new(outside)
      .arg("--wait-pid")
      .arg(process::id().to_string())
      .args(without_wait(env::args_os().skip(1)))
      .current_dir(env::temp_dir())
      .spawn()?;
   Ok(())
}

fn without_wait(words: impl Iterator<Item = OsString>) -> impl Iterator<Item = OsString> {
   let mut words = words.peekable();
   if words.next_if(|word| word == "--wait-pid").is_some() {
      words.next();
   }
   words
}

fn remove(home: &Home, app: &Path, settings: Option<&Path>) -> Vec<String> {
   let launcher = home.launcher();
   let mut left = Vec::new();
   let mut tell = |worked: Result<()>, text: &str| {
      if note(worked).is_none() {
         left.push(text.to_owned());
      }
   };
   tell(
      Places::of_this_user().and_then(|places| places.hand_back(app, &launcher)),
      "Some shortcuts could not be changed.",
   );
   tell(
      registry::hand_back(&launcher, discord::opener(app).as_deref()).map_err(Into::into),
      "Some Windows startup or link entries could not be changed.",
   );
   let known = settings.filter(|folder| is_settings(folder));
   if let Some(folder) = known {
      tell(
         registry::forget_fonts(folder).map_err(Into::into),
         "Some fonts added by Velacord could not be removed from Windows.",
      );
   } else if let Some(folder) = settings {
      left.push(format!(
         "{} does not look like Velacord settings and was kept.",
         folder.display()
      ));
   }
   left.extend(
      [Some(home.folder()), known]
         .into_iter()
         .flatten()
         .filter_map(delete),
   );
   left
}

fn delete(folder: &Path) -> Option<String> {
   match fs::remove_dir_all(folder) {
      Err(err) if err.kind() != io::ErrorKind::NotFound => {
         Some(format!(
            "{} could not be deleted ({err}). Delete it yourself.",
            folder.display()
         ))
      },
      _ => None,
   }
}

fn is_settings(folder: &Path) -> bool {
   let named = folder
      .file_name()
      .is_some_and(|name| name == "velacord" || name == DATA_FOLDER);
   let used = ["plugins.json", "unclean-starts"]
      .iter()
      .any(|file| folder.join(file).is_file());
   folder.is_absolute() && named && used
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   #[test]
   fn only_a_settings_folder_may_be_deleted() {
      let folder = Folder::new();
      for (file, allowed) in [
         (r"a\velacord\plugins.json", true),
         (r"b\VelacordData\unclean-starts", true),
         (r"c\velacord\other.json", false),
         (r"d\Documents\plugins.json", false),
         (r"e\velacord\plugins.json\x", false),
      ] {
         let place = folder.put(file, "");
         let settings = folder.path().join(
            Path::new(file)
               .ancestors()
               .nth(Path::new(file).components().count() - 2)
               .unwrap(),
         );
         assert_eq!(is_settings(&settings), allowed, "{}", place.display());
      }
      assert!(!is_settings(Path::new("velacord")));
   }

   #[test]
   fn the_copy_waits_only_for_the_newest_process() {
      let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
      for (given, wanted) in [
         (&["--uninstall"][..], &["--uninstall"][..]),
         (&["--wait-pid", "3", "--uninstall"], &["--uninstall"]),
         (&["--wait-pid"], &[]),
      ] {
         let kept = without_wait(words(given).into_iter()).collect::<Vec<_>>();
         assert_eq!(kept, words(wanted));
      }
   }

   #[test]
   fn tells_what_could_not_be_deleted() {
      let folder = Folder::new();
      assert_eq!(delete(&folder.at("missing")), None);
      folder.put(r"gone\deep\x", "");
      assert_eq!(delete(&folder.at("gone")), None);
      assert!(folder.names(".").is_empty());
      let file = folder.put("file", "");
      let told = delete(&file).unwrap();
      assert!(
         told.starts_with(&format!("{} could not be deleted (", file.display())),
         "{told}"
      );
   }
}
