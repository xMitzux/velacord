use std::{
   cell::RefCell,
   collections::HashSet,
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
      SystemTime,
   },
};

pub struct Seen {
   channel: AtomicU64,
   at:      AtomicU64,
}

static STEP: AtomicU64 = AtomicU64::new(0);

pub static COMPOSER: Seen = Seen::new();
pub static CHANNEL_LIST: Seen = Seen::new();

thread_local! {
   static LISTED: RefCell<CatalogPlugin> = RefCell::default();
}

#[derive(Default)]
struct CatalogPlugin {
   channels: HashSet<u64>,
   grew:     Option<Instant>,
}

impl CatalogPlugin {
   const TOGETHER: Duration = Duration::from_millis(100);

   fn is_new(&mut self, channel: u64, now: Instant) -> bool {
      if self.channels.contains(&channel) {
         return false;
      }
      if self
         .grew
         .is_none_or(|grew| now.saturating_duration_since(grew) > Self::TOGETHER)
      {
         self.channels.clear();
      }
      self.grew = Some(now);
      self.channels.insert(channel)
   }
}

pub fn list_channel(channel: u64) {
   CHANNEL_LIST.draw(channel);
   if LISTED.with_borrow_mut(|listed| listed.is_new(channel, Instant::now())) {
      phoenix_runtime::wasm_place_moved();
   }
}

pub fn write_in(channel: u64) {
   let before = COMPOSER.last().map(|(channel, _)| channel);
   COMPOSER.draw(channel);
   if before != Some(channel) {
      phoenix_runtime::wasm_place_moved();
   }
}

impl Seen {
   const fn new() -> Self {
      Self {
         channel: AtomicU64::new(0),
         at:      AtomicU64::new(0),
      }
   }

   fn draw(&self, channel: u64) {
      self.channel.store(channel, Ordering::Relaxed);
      self
         .at
         .store(STEP.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Release);
      #[cfg(all(windows, x86_desktop))]
      crate::folders::channel_drawn(channel);
   }

   pub fn last(&self) -> Option<(u64, u64)> {
      let at = self.at.load(Ordering::Acquire);
      let channel = self.channel.load(Ordering::Relaxed);
      (channel != 0).then_some((channel, at))
   }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Selected {
   pub guild_id:   Option<String>,
   pub channel_id: Option<String>,
   #[serde(default)]
   pub favorites:  bool,
}

type Stamp = [Option<(SystemTime, u64)>; 2];

struct Saved {
   database: PathBuf,
   stamp:    Stamp,
   selected: Option<Selected>,
}

static SAVED: Mutex<Option<Saved>> = Mutex::new(None);

fn stamp(database: &Path) -> Stamp {
   let mut log = database.as_os_str().to_owned();
   log.push("-wal");
   [database, Path::new(&log)].map(|file| {
      let found = fs::metadata(file).ok()?;
      Some((found.modified().ok()?, found.len()))
   })
}

pub fn selected(database: &Path, read: impl FnOnce() -> Option<Selected>) -> Option<Selected> {
   let stamp = stamp(database);
   let mut saved = SAVED.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(saved) = saved.as_ref()
      && saved.database == database
      && saved.stamp == stamp
   {
      return saved.selected.clone();
   }
   let selected = read();
   *saved = Some(Saved {
      database: database.to_owned(),
      stamp,
      selected: selected.clone(),
   });
   selected
}

pub fn shown(
   composer: Option<(u64, u64)>,
   list: Option<(u64, u64)>,
   selected: impl FnOnce() -> Option<Selected>,
   server_behind: impl Fn(u64) -> Option<String>,
) -> (Option<String>, Option<String>) {
   if let Some((channel, drawn)) = composer {
      let guild = server_behind(channel);
      let listed = list
         .filter(|&(_, at)| at > drawn)
         .and_then(|(channel, _)| server_behind(channel));
      if listed.is_none() || listed == guild {
         return (Some(channel.to_string()), guild);
      }
   }
   let selected = selected().unwrap_or_default();
   let saved = selected
      .channel_id
      .as_deref()
      .and_then(|channel| channel.parse().ok());
   let open = composer.or_else(|| saved.map(|channel| (channel, 0)));
   let guild = open.and_then(|(channel, _)| server_behind(channel));
   let drawn = open.map_or(0, |(_, at)| at);
   let listed = list
      .filter(|&(_, at)| at > drawn && !selected.favorites)
      .and_then(|(channel, _)| server_behind(channel));
   match listed {
      Some(listed) if guild.as_ref() != Some(&listed) => {
         let channel = selected
            .channel_id
            .filter(|_| selected.guild_id.as_ref() == Some(&listed));
         (channel, Some(listed))
      },
      _ => (open.map(|(channel, _)| channel.to_string()), guild),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn another_servers_channels_are_new_every_time() {
      let mut listed = CatalogPlugin::default();
      let start = Instant::now();
      let later = |ms| start + Duration::from_millis(ms);
      assert!(listed.is_new(10, later(0)));
      assert!(listed.is_new(11, later(1)));
      assert!(!listed.is_new(10, later(500)));
      assert!(listed.is_new(20, later(1000)));
      assert!(listed.is_new(10, later(2000)));
      assert!(!listed.is_new(10, later(2001)));
   }

   fn server_behind(channel: u64) -> Option<String> {
      match channel {
         10..20 => Some("1".to_owned()),
         20..30 => Some("2".to_owned()),
         _ => None,
      }
   }

   fn selected(guild: Option<&str>, channel: &str, favorites: bool) -> Option<Selected> {
      Some(Selected {
         guild_id: guild.map(str::to_owned),
         channel_id: Some(channel.to_owned()),
         favorites,
      })
   }

   fn place(channel: Option<&str>, guild: Option<&str>) -> (Option<String>, Option<String>) {
      (channel.map(str::to_owned), guild.map(str::to_owned))
   }

   #[test]
   fn a_page_without_a_message_box_belongs_to_the_listed_server() {
      let stale = selected(Some("1"), "10", false);
      assert_eq!(
         shown(Some((10, 1)), Some((20, 2)), || stale, server_behind),
         place(None, Some("2"))
      );
      let voice = selected(Some("2"), "25", false);
      assert_eq!(
         shown(Some((10, 1)), Some((20, 2)), || voice, server_behind),
         place(Some("25"), Some("2"))
      );
      let from_dm = selected(None, "99", false);
      assert_eq!(
         shown(Some((99, 1)), Some((20, 2)), || from_dm, server_behind),
         place(None, Some("2"))
      );
   }

   #[test]
   fn the_message_box_wins_when_it_was_drawn_last() {
      let dm = selected(None, "99", false);
      assert_eq!(
         shown(Some((99, 5)), Some((20, 2)), || dm, server_behind),
         place(Some("99"), None)
      );
   }

   #[test]
   fn the_open_chat_stays_while_its_own_server_is_listed() {
      let open = selected(Some("1"), "10", false);
      assert_eq!(
         shown(Some((12, 1)), Some((15, 2)), || open, server_behind),
         place(Some("12"), Some("1"))
      );
   }

   #[test]
   fn an_open_chat_needs_no_look_into_the_store() {
      let never = || -> Option<Selected> { panic!("the store was read") };
      assert_eq!(
         shown(Some((12, 1)), Some((15, 2)), never, server_behind),
         place(Some("12"), Some("1"))
      );
      assert_eq!(
         shown(Some((12, 3)), Some((20, 2)), never, server_behind),
         place(Some("12"), Some("1"))
      );
      assert_eq!(
         shown(Some((99, 1)), None, never, server_behind),
         place(Some("99"), None)
      );
      assert_eq!(
         shown(Some((99, 1)), Some((98, 2)), never, server_behind),
         place(Some("99"), None)
      );
   }

   #[test]
   fn the_saved_channel_is_read_again_only_after_a_change() {
      let dir = std::env::temp_dir().join(format!("velacord-place-{}", std::process::id()));
      fs::create_dir_all(&dir).expect("a folder");
      let database = dir.join("cache.sqlite");
      let log = dir.join("cache.sqlite-wal");
      fs::write(&database, "a").expect("a file");
      let first = || selected(Some("1"), "10", false);
      let second = || selected(Some("2"), "20", false);
      assert_eq!(super::selected(&database, first), first());
      assert_eq!(super::selected(&database, second), first());
      fs::write(&log, "change").expect("a file");
      assert_eq!(super::selected(&database, second), second());
      assert_eq!(super::selected(&database, first), second());
      fs::write(&log, "change and more").expect("a file");
      assert_eq!(super::selected(&database, || None), None);
      assert_eq!(super::selected(&dir.join("other.sqlite"), first), first());
      fs::remove_dir_all(&dir).expect("a clean end");
   }

   #[test]
   fn favorites_list_channels_of_many_servers() {
      let open = selected(Some("1"), "10", true);
      assert_eq!(
         shown(Some((10, 1)), Some((20, 2)), || open, server_behind),
         place(Some("10"), Some("1"))
      );
   }

   #[test]
   fn before_anything_is_drawn_the_saved_channel_counts() {
      let saved = selected(Some("2"), "21", false);
      assert_eq!(
         shown(None, None, || saved, server_behind),
         place(Some("21"), Some("2"))
      );
      assert_eq!(shown(None, None, || None, server_behind), place(None, None));
      let stale = selected(Some("2"), "21", false);
      assert_eq!(
         shown(None, Some((10, 1)), || stale, server_behind),
         place(None, Some("1"))
      );
      assert_eq!(
         shown(None, Some((10, 1)), || None, server_behind),
         place(None, Some("1"))
      );
   }
}
