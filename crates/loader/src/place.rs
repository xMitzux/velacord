use std::{
   env,
   path::PathBuf,
};

const OWN_FOLDER: &str = "velacord";

fn given(variable: &str) -> Option<PathBuf> {
   env::var_os(variable)
      .filter(|value| !value.is_empty())
      .map(PathBuf::from)
}

pub fn home() -> PathBuf {
   given("PHOENIX_HOME").unwrap_or_else(usual)
}

#[cfg(unix)]
fn usual() -> PathBuf {
   given("LIBDISCORD_DATA_DIR")
      .unwrap_or_else(discord_data)
      .join(OWN_FOLDER)
}

#[cfg(target_os = "macos")]
fn discord_data() -> PathBuf {
   let user = given("HOME").unwrap_or_else(env::temp_dir);
   user.join("Library/Application Support").join("libdiscord")
}

#[cfg(target_os = "linux")]
fn discord_data() -> PathBuf {
   let shared = given("XDG_DATA_HOME").or_else(|| Some(given("HOME")?.join(".local/share")));
   shared.unwrap_or_else(env::temp_dir).join("discord-phoenix")
}

#[cfg(windows)] pub use windows::clean_up;
#[cfg(windows)] use windows::usual;

#[cfg(windows)]
mod windows {
   use std::{
      env,
      path::PathBuf,
      sync::OnceLock,
      time::Instant,
   };

   use super::{
      OWN_FOLDER,
      given,
   };
   use crate::{
      channel,
      home_folder::{
         self,
         Settled,
      },
   };

   static SETTLED: OnceLock<Settled> = OnceLock::new();

   pub fn usual() -> PathBuf {
      SETTLED.get_or_init(settle).home.clone()
   }

   fn settle() -> Settled {
      let local = given("VELACORD_LOCALAPPDATA").or_else(|| given("LOCALAPPDATA"));
      let discord = env::current_exe()
         .ok()
         .and_then(|program| channel::folder_for_data(program.parent()?))
         .unwrap_or_else(|| {
            local
               .clone()
               .unwrap_or_else(env::temp_dir)
               .join("DiscordPhoenix")
         });
      let earlier = discord.join(OWN_FOLDER);
      phoenix_runtime::set_files_dir(discord);

      let stay = |reason: String| {
         log::warn!(
            "data folder: staying in {} this time, {reason}",
            earlier.display()
         );
         Settled {
            home:  earlier.clone(),
            moved: Vec::new(),
         }
      };
      let Some(local) = local else {
         return stay("LOCALAPPDATA is empty".to_owned());
      };
      let before = Instant::now();
      let settled = match home_folder::settle(&local, &earlier) {
         Ok(settled) => settled,
         Err(err) => return stay(format!("the move failed: {err}")),
      };
      let home = settled.home.display();
      if settled.moved.is_empty() {
         log::info!("data folder: {home}");
      } else {
         log::info!(
            "data folder: {home}, moved in from {:?} in {:?}",
            settled.moved,
            before.elapsed()
         );
      }
      settled
   }

   pub fn clean_up() {
      let Some(Settled { home, moved }) = SETTLED.get() else {
         return;
      };
      if moved.is_empty() && home.ends_with(home_folder::FOLDER) {
         for line in home_folder::clean_up(home) {
            log::info!("data folder: {line}");
         }
      }
   }
}
