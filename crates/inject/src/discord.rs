use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
};

use crate::{
   channel,
   json::Json,
   process::is_same_place,
   version_info,
};

const KINDS: [&str; 4] = ["", "Development", "Canary", "PTB"];
const PACKAGING: &str = "discord-packaging.json";

pub fn usual_discord(local: &Path) -> PathBuf {
   local.join("DiscordPhoenix").join("app")
}

fn programs() -> impl Iterator<Item = String> {
   KINDS.iter().map(|kind| format!("Discord{kind}.exe"))
}

pub fn client(app: &Path) -> Option<PathBuf> {
   let mut best = None;
   for name in programs() {
      let program = app.join(name);
      if !program.is_file() {
         continue;
      }
      let version = version_info::of(&program);
      if best.as_ref().is_none_or(|(newest, _)| version >= *newest) {
         best = Some((version, program));
      }
   }
   packaged(app).or(best.map(|(_, program)| program))
}

fn packaged(app: &Path) -> Option<PathBuf> {
   let text = fs::read_to_string(app.join(PACKAGING)).ok()?;
   let name = Json::new(&text).at(&["runtime_executable"])?.text()?;
   let plain = Path::new(name).file_name()? == name;
   Some(app.join(name)).filter(|program| plain && program.is_file())
}

pub fn phoenix(app: &Path) -> Option<PathBuf> {
   let has = |name: &str| app.join(name).is_file();
   if (has("discord_media.exe") || has(PACKAGING)) && !has("Update.exe") {
      client(app)
   } else {
      None
   }
}

pub fn looks_like_discord(app: &Path, program: &Path) -> bool {
   let (Some(folder), Some(name)) = (program.parent(), program.file_name()) else {
      return false;
   };
   is_same_place(folder, app)
      && (programs().any(|known| name.eq_ignore_ascii_case(known))
         || client(app).is_some_and(|client| is_same_place(&client, program)))
}

pub fn opener(app: &Path) -> Option<PathBuf> {
   let client = client(app)?;
   let starter = install_folder(app).join(client.file_name()?);
   Some(if starter.is_file() { starter } else { client })
}

pub fn discord_inside(folder: &Path) -> Option<PathBuf> {
   [folder.join("app"), folder.to_owned()]
      .into_iter()
      .find(|app| phoenix(app).is_some())
      .or_else(|| newest_build(folder))
}

fn newest_build(folder: &Path) -> Option<PathBuf> {
   let mut builds = folders(folder)
      .filter_map(|app| {
         let version = channel::build_version(app.file_name()?.to_str()?)?;
         phoenix(&app).map(|_| (version, app))
      })
      .collect::<Vec<_>>();
   builds.sort();
   builds.pop().map(|(_, app)| app)
}

fn folders(parent: &Path) -> impl Iterator<Item = PathBuf> {
   fs::read_dir(parent)
      .into_iter()
      .flatten()
      .filter_map(|entry| Some(entry.ok()?.path()))
}

pub fn installs(local: &Path) -> Vec<PathBuf> {
   let own = local.join("DiscordPhoenix");
   let mut found = Vec::from_iter(discord_inside(&own));
   for folder in folders(local).chain(folders(&local.join("Programs"))) {
      for app in [discord_inside(&folder), newest_build(&folder)]
         .into_iter()
         .flatten()
      {
         if !found.contains(&app) {
            found.push(app);
         }
      }
   }
   found
}

pub fn install_folder(app: &Path) -> &Path {
   channel::root(app).unwrap_or(app)
}

pub fn folder_for_data(local: &Path, app: &Path) -> PathBuf {
   channel::folder_for_data(app).unwrap_or_else(|| local.join("DiscordPhoenix"))
}

pub fn version(app: &Path) -> Option<Vec<u32>> {
   version_info::of(&client(app)?)
}

pub fn kind(app: &Path) -> &'static str {
   app.ancestors()
      .filter_map(|folder| folder.file_name()?.to_str())
      .find_map(|folder| {
         match folder {
            "DiscordCanary" => Some("Discord Canary"),
            "DiscordPTB" => Some("Discord PTB"),
            "DiscordDevelopment" => Some("Discord Development"),
            _ => None,
         }
      })
      .unwrap_or("Discord")
}

pub fn title(app: &Path) -> String {
   let version = version(app).map_or_else(
      || "(unknown version)".to_owned(),
      |version| version_info::display(&version),
   );
   format!("{} {version}", kind(app))
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   #[test]
   fn lists_every_phoenix_once_and_the_own_folder_first() {
      let local = Folder::new();
      for file in [
         r"DiscordPhoenix\app\Discord.exe",
         r"DiscordPhoenix\app\discord_media.exe",
         r"Programs\Discord Phoenix\DiscordDevelopment.exe",
         r"Programs\Discord Phoenix\discord-packaging.json",
         r"DiscordCanary\DiscordCanary.exe",
         r"DiscordCanary\Update.exe",
         r"DiscordCanary\app-1.0.9200\DiscordCanary.exe",
         r"DiscordCanary\phoenix-2.0.9999\DiscordCanary.exe",
         r"DiscordCanary\phoenix-2.0.9999\discord_media.exe",
         r"DiscordCanary\phoenix-2.0.101333\DiscordCanary.exe",
         r"DiscordCanary\phoenix-2.0.101333\discord-packaging.json",
         r"DiscordCanary\phoenix-2.0.101334.partial\DiscordCanary.exe",
         r"DiscordCanary\phoenix-2.0.101334.partial\discord_media.exe",
         r"DiscordCanary\phoenix-2.0.101335\DiscordCanary.exe",
         r"Programs\DiscordPTB\phoenix-2.0.101056\DiscordPTB.exe",
         r"Programs\DiscordPTB\phoenix-2.0.101056\discord_media.exe",
         r"Both\app\Discord.exe",
         r"Both\app\discord_media.exe",
         r"Both\phoenix-1.0\Discord.exe",
         r"Both\phoenix-1.0\discord_media.exe",
         r"Electron\Discord.exe",
      ] {
         local.put(file, "");
      }
      let mut found = installs(local.path());
      assert_eq!(found[0], usual_discord(local.path()));
      found.sort();
      let mut wanted = [
         r"DiscordPhoenix\app",
         r"Programs\Discord Phoenix",
         r"DiscordCanary\phoenix-2.0.101333",
         r"Programs\DiscordPTB\phoenix-2.0.101056",
         r"Both\app",
         r"Both\phoenix-1.0",
      ]
      .map(|app| local.at(app));
      wanted.sort();
      assert_eq!(found, wanted);
      assert!(installs(&local.at("missing")).is_empty());

      let canary = local.at("DiscordCanary");
      let build = local.at(r"DiscordCanary\phoenix-2.0.101333");
      assert_eq!(discord_inside(&canary), Some(build.clone()));
      assert_eq!(discord_inside(&build), Some(build.clone()));
      assert_eq!(discord_inside(&local.at("Electron")), None);
      assert_eq!(install_folder(&build), canary);
      assert_eq!(opener(&build), Some(canary.join("DiscordCanary.exe")));
      assert_eq!(title(&build), "Discord Canary (unknown version)");
      let app = usual_discord(local.path());
      assert_eq!(install_folder(&app), app);
      assert_eq!(opener(&app), Some(app.join("Discord.exe")));
   }

   #[test]
   fn the_data_folder_follows_the_kind_of_install() {
      let local = Folder::new();
      let build = local.at(r"Discord\phoenix-2.0.1");
      local.put(r"Discord\phoenix-2.0.1\Discord.exe", "");
      assert_eq!(
         folder_for_data(local.path(), &build),
         local.at("DiscordPhoenix")
      );
      local.put(r"Discord\Update.exe", "");
      assert_eq!(
         folder_for_data(local.path(), &build),
         local.at(r"Discord\phoenix")
      );
      local.put(r"Discord-PhoenixData\x", "");
      assert_eq!(
         folder_for_data(local.path(), &build),
         local.at("Discord-PhoenixData")
      );
   }

   #[test]
   fn takes_the_named_program_or_the_newest() {
      let app = Folder::new();
      assert_eq!(client(app.path()), None);
      let old = app.put("Discord.exe", "no version");
      assert_eq!(client(app.path()), Some(old.clone()));
      let same = app.put("DiscordCanary.exe", "no version");
      assert_eq!(client(app.path()), Some(same));
      let new = app.put_program("DiscordDevelopment.exe");
      assert_eq!(client(app.path()), Some(new.clone()));
      assert!(version(app.path()).is_some());

      app.put("Special.exe", "");
      for (text, wanted) in [
         (
            r#"{"channel": "x", "runtime_executable": "Special.exe", "version": 1}"#,
            app.at("Special.exe"),
         ),
         (r#"{"runtime_executable": "Missing.exe"}"#, new.clone()),
         (r#"{"runtime_executable": "..\\Special.exe"}"#, new.clone()),
         (r#"{"runtime_executable": ""}"#, new.clone()),
         ("no json", new),
      ] {
         app.put(PACKAGING, text);
         assert_eq!(client(app.path()), Some(wanted), "{text}");
      }

      app.put(PACKAGING, r#"{"runtime_executable": "Special.exe"}"#);
      for program in ["special.EXE", "DISCORDptb.exe", "Discord.exe"] {
         assert!(
            looks_like_discord(app.path(), &app.at(program)),
            "{program}"
         );
      }
      assert!(!looks_like_discord(app.path(), &app.at("Other.exe")));
      assert!(!looks_like_discord(app.path(), &app.at(r"sub\Discord.exe")));
      assert!(!looks_like_discord(app.path(), Path::new("")));
      app.put("Update.exe", "");
      assert_eq!(phoenix(app.path()), None);
      assert!(old.is_file());
   }
}
