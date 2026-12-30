use std::{
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
};

use crate::discord;

pub struct Home(PathBuf);

impl Home {
   pub fn of(local: &Path) -> Self {
      Self(local.join("Velacord"))
   }

   pub fn folder(&self) -> &Path {
      &self.0
   }

   pub fn launcher(&self) -> PathBuf {
      self.0.join("velacord.exe")
   }

   pub fn loader(&self) -> PathBuf {
      self.0.join("phoenix.dll")
   }

   pub fn waiting_discord(&self) -> PathBuf {
      self.0.join("discord")
   }

   pub fn version(&self) -> String {
      self.line("version.txt").unwrap_or_default()
   }

   pub fn set_version(&self, version: &str) -> io::Result<()> {
      fs::write(self.0.join("version.txt"), version)
   }

   pub fn picked_discord(&self) -> Option<PathBuf> {
      let folder = PathBuf::from(self.line("discord.txt")?);
      discord::discord_inside(&folder)
         .or_else(|| folder.join("Update.exe").is_file().then_some(folder))
   }

   pub fn pick_discord(&self, app: &Path) -> io::Result<()> {
      fs::create_dir_all(&self.0)?;
      let folder = discord::install_folder(app).as_os_str();
      fs::write(self.0.join("discord.txt"), folder.as_encoded_bytes())
   }

   fn line(&self, file: &str) -> Option<String> {
      let text = fs::read_to_string(self.0.join(file)).ok()?;
      Some(text.trim().to_owned())
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   #[test]
   fn remembers_the_install_and_not_the_build() {
      let local = Folder::new();
      let home = Home::of(local.path());
      assert_eq!(home.picked_discord(), None);
      for file in [
         r"D\Update.exe",
         r"D\phoenix-1.0\Discord.exe",
         r"D\phoenix-1.0\discord_media.exe",
      ] {
         local.put(file, "");
      }
      home.pick_discord(&local.at(r"D\phoenix-1.0")).unwrap();
      assert_eq!(
         local.read(r"Velacord\discord.txt"),
         local.at("D").to_str().unwrap()
      );
      assert_eq!(home.picked_discord(), Some(local.at(r"D\phoenix-1.0")));
      for file in [
         r"D\phoenix-2.0\Discord.exe",
         r"D\phoenix-2.0\discord_media.exe",
      ] {
         local.put(file, "");
      }
      assert_eq!(home.picked_discord(), Some(local.at(r"D\phoenix-2.0")));
      for build in ["phoenix-1.0", "phoenix-2.0"] {
         fs::remove_dir_all(local.at("D").join(build)).unwrap();
      }
      assert_eq!(home.picked_discord(), Some(local.at("D")));
      fs::remove_file(local.at(r"D\Update.exe")).unwrap();
      assert_eq!(home.picked_discord(), None);
      assert_eq!(home.version(), "");
      local.put(r"Velacord\version.txt", " 1.2 \r\n");
      assert_eq!(home.version(), "1.2");
   }
}
