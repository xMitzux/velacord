use std::{
   cell::LazyCell,
   collections::BTreeMap,
   fs,
   path::Path,
   sync::{
      LazyLock,
      Mutex,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   Here,
   account::AccountInFront,
   store::{
      self,
      StoreTrouble,
   },
};

use crate::{
   account_in_front,
   place::{
      self,
      CHANNEL_LIST,
      COMPOSER,
   },
   switches::locked,
};

const FRONT_FILE: &str = "front-account";
const MOST_CHANNELS: usize = 256;
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);

static LAST_FRONT: LazyLock<Mutex<Option<u64>>> = LazyLock::new(|| Mutex::new(saved_front()));
static OPEN_CHAT: Mutex<Chat> = Mutex::new(Chat {
   channel: 0,
   owner:   None,
});
static GUILDS: Mutex<Guilds> = Mutex::new(Guilds {
   known:   BTreeMap::new(),
   missing: None,
});

struct Chat {
   channel: u64,
   owner:   Option<u64>,
}

struct Guilds {
   known:   BTreeMap<u64, Option<String>>,
   missing: Option<(u64, Instant)>,
}

pub fn account_in_front() -> AccountInFront {
   let Some(state) = phoenix_runtime::state() else {
      return AccountInFront::NotReady;
   };
   let from_window = account_in_front::user();
   let found = from_window.or_else(|| {
      account_in_front::note_fallback();
      let files = state.folder_for_files();
      let main = store::main_account(&files).and_then(|id| id.parse().ok());
      main
         .or_else(|| owner_of_open_chat(&state.home, &files))
         .or_else(|| locked(&LAST_FRONT).filter(|&id| database_of(&files, id).is_some()))
   });
   found.map_or(AccountInFront::Untracked, AccountInFront::User)
}

fn database_of(files: &Path, account: u64) -> Option<std::path::PathBuf> {
   let folder = files.join("store").join(account.to_string());
   let database = folder.join("cache.sqlite");
   database.is_file().then_some(database)
}

fn saved_front() -> Option<u64> {
   let file = phoenix_runtime::state()?.home.join(FRONT_FILE);
   fs::read_to_string(file).ok()?.trim().parse().ok()
}

#[cfg(any(x86_desktop, arm64_desktop))]
fn owner_of_open_chat(home: &Path, files: &Path) -> Option<u64> {
   let channel = crate::composer::input::channel_on_screen()?;
   let mut chat = locked(&OPEN_CHAT);
   if chat.channel != channel {
      let owner = only_owner(files, channel);
      if let Some(owner) = owner
         && chat.owner != Some(owner)
      {
         log::info!("desktop account: the open chat belongs to account {owner}");
         remember_front(home, owner);
      }
      *chat = Chat {
         channel,
         owner: owner.or(chat.owner),
      };
   }
   chat.owner
}

#[cfg(not(any(x86_desktop, arm64_desktop)))]
fn owner_of_open_chat(_: &Path, _: &Path) -> Option<u64> {
   None
}

fn remember_front(home: &Path, account: u64) {
   let file = home.join(FRONT_FILE);
   if let Err(err) = fs::write(&file, account.to_string()) {
      log::warn!("desktop account: {}: {err}", file.display());
   }
   *locked(&LAST_FRONT) = Some(account);
}

fn only_owner(files: &Path, channel: u64) -> Option<u64> {
   let folders = fs::read_dir(files.join("store")).ok()?;
   let accounts = folders.filter_map(|folder| folder.ok()?.file_name().to_str()?.parse().ok());
   let mut owners = accounts.filter(|&account| {
      let known = database_of(files, account).map(|database| channel_key(&database, channel));
      matches!(known, Some(Ok(Some(_))))
   });
   let owner = owners.next()?;
   owners.next().is_none().then_some(owner)
}

fn channel_key(database: &Path, channel: u64) -> Result<Option<String>, StoreTrouble> {
   let ends_with = [format!("%:{channel:020}")];
   let found = store::query(
      database,
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      &ends_with,
   )?;
   Ok(found.first("k").and_then(|key| key.text()).map(Into::into))
}

fn guild_in(key: &str) -> Option<String> {
   let (guild, _) = key.split_once(':')?;
   let guild: u64 = guild.parse().ok()?;
   (guild != 0).then(|| guild.to_string())
}

impl Guilds {
   fn server_behind(
      &mut self,
      channel: u64,
      now: Instant,
      search_person: impl FnOnce() -> Option<Option<String>>,
   ) -> Option<String> {
      if let Some(guild) = self.known.get(&channel) {
         return guild.clone();
      }
      let looked_just_now = self.missing.is_some_and(|(missing, at)| {
         missing == channel && now.saturating_duration_since(at) < TRY_AGAIN_AFTER
      });
      if looked_just_now {
         return None;
      }
      let Some(key) = search_person()? else {
         self.missing = Some((channel, now));
         return None;
      };
      if self.known.len() >= MOST_CHANNELS {
         self.known.clear();
      }
      let guild = guild_in(&key);
      self.known.insert(channel, guild.clone());
      guild
   }
}

pub fn here() -> Here {
   let database = LazyCell::new(|| {
      let files = phoenix_runtime::state()?.folder_for_files();
      store::database(&files).ok()
   });
   let server_behind = |channel| {
      locked(&GUILDS).server_behind(channel, Instant::now(), || {
         channel_key(database.as_deref()?, channel).ok()
      })
   };
   let selected = || {
      let database = database.as_deref()?;
      place::selected(database, || {
         let saved = store::meta(database, "selected").ok()??;
         serde_json::from_str(&saved).ok()
      })
   };
   let (channel, guild) = place::shown(
      COMPOSER.last(),
      CHANNEL_LIST.last(),
      selected,
      server_behind,
   );
   Here { guild, channel }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn empty() -> Guilds {
      Guilds {
         known:   BTreeMap::new(),
         missing: None,
      }
   }

   #[test]
   fn guilds_come_from_the_front_of_the_key() {
      assert_eq!(guild_in("00000000000000000042:7").as_deref(), Some("42"));
      assert_eq!(guild_in("00000000000000000000:7"), None);
      assert_eq!(guild_in("me:7"), None);
   }

   #[test]
   fn a_known_channel_is_looked_up_once() {
      let mut guilds = empty();
      let now = Instant::now();
      let first = guilds.server_behind(7, now, || Some(Some("42:7".to_owned())));
      assert_eq!(first.as_deref(), Some("42"));
      let again = guilds.server_behind(7, now, || panic!("it is known"));
      assert_eq!(again.as_deref(), Some("42"));
      assert_eq!(
         guilds.server_behind(8, now, || Some(Some("0:8".to_owned()))),
         None
      );
      assert_eq!(guilds.server_behind(8, now, || panic!("it is known")), None);
   }

   #[test]
   fn a_missing_channel_waits_before_the_next_look() {
      let mut guilds = empty();
      let now = Instant::now();
      assert_eq!(guilds.server_behind(7, now, || Some(None)), None);
      let soon = now + Duration::from_secs(4);
      assert_eq!(guilds.server_behind(7, soon, || panic!("too soon")), None);
      let later = now + Duration::from_secs(5);
      let found = guilds.server_behind(7, later, || Some(Some("42:7".to_owned())));
      assert_eq!(found.as_deref(), Some("42"));
   }

   #[test]
   fn a_failed_look_is_repeated_at_once() {
      let mut guilds = empty();
      let now = Instant::now();
      assert_eq!(guilds.server_behind(7, now, || None), None);
      let found = guilds.server_behind(7, now, || Some(Some("42:7".to_owned())));
      assert_eq!(found.as_deref(), Some("42"));
   }

   #[test]
   fn the_memory_starts_over_when_it_is_full() {
      let mut guilds = empty();
      let now = Instant::now();
      for channel in 1..=257 {
         guilds.server_behind(channel, now, || Some(Some("42:1".to_owned())));
      }
      assert_eq!(guilds.known.len(), 1);
      assert!(guilds.known.contains_key(&257));
   }
}
