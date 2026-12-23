use std::{
   cell::RefCell,
   collections::HashSet,
   sync::atomic::{
      AtomicU64,
      Ordering,
   },
   time::{
      Duration,
      Instant,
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
   static LISTED: RefCell<Listed> = RefCell::default();
}

#[derive(Default)]
struct Listed {
   channels: HashSet<u64>,
   grew:     Option<Instant>,
}

impl Listed {
   const TOGETHER: Duration = Duration::from_millis(100);

   fn is_new(&mut self, channel: u64, now: Instant) -> bool {
      if self.channels.contains(&channel) {
         return false;
      }
      if self.grew.is_none_or(|grew| now.saturating_duration_since(grew) > Self::TOGETHER) {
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
      self.at.store(STEP.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Release);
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

pub fn shown(
   composer: Option<(u64, u64)>,
   list: Option<(u64, u64)>,
   selected: Option<Selected>,
   guild_of: impl Fn(u64) -> Option<String>,
) -> (Option<String>, Option<String>) {
   let selected = selected.unwrap_or_default();
   let saved = selected.channel_id.as_deref().and_then(|channel| channel.parse().ok());
   let open = composer.or_else(|| saved.map(|channel| (channel, 0)));
   let guild = open.and_then(|(channel, _)| guild_of(channel));
   let drawn = open.map_or(0, |(_, at)| at);
   let listed = list
      .filter(|&(_, at)| at > drawn && !selected.favorites)
      .and_then(|(channel, _)| guild_of(channel));
   match listed {
      Some(listed) if guild.as_ref() != Some(&listed) => {
         let channel = selected.channel_id.filter(|_| selected.guild_id.as_ref() == Some(&listed));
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
      let mut listed = Listed::default();
      let start = Instant::now();
      let later = |ms| start + Duration::from_millis(ms);
      assert!(listed.is_new(10, later(0)));
      assert!(listed.is_new(11, later(1)));
      assert!(!listed.is_new(10, later(500)));
      assert!(listed.is_new(20, later(1000)));
      assert!(listed.is_new(10, later(2000)));
      assert!(!listed.is_new(10, later(2001)));
   }

   fn guild_of(channel: u64) -> Option<String> {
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
      assert_eq!(shown(Some((10, 1)), Some((20, 2)), stale, guild_of), place(None, Some("2")));
      let voice = selected(Some("2"), "25", false);
      assert_eq!(shown(Some((10, 1)), Some((20, 2)), voice, guild_of), place(Some("25"), Some("2")));
      let from_dm = selected(None, "99", false);
      assert_eq!(shown(Some((99, 1)), Some((20, 2)), from_dm, guild_of), place(None, Some("2")));
   }

   #[test]
   fn the_message_box_wins_when_it_was_drawn_last() {
      let dm = selected(None, "99", false);
      assert_eq!(shown(Some((99, 5)), Some((20, 2)), dm, guild_of), place(Some("99"), None));
   }

   #[test]
   fn the_open_chat_stays_while_its_own_server_is_listed() {
      let open = selected(Some("1"), "10", false);
      assert_eq!(shown(Some((12, 1)), Some((15, 2)), open, guild_of), place(Some("12"), Some("1")));
   }

   #[test]
   fn favorites_list_channels_of_many_servers() {
      let open = selected(Some("1"), "10", true);
      assert_eq!(shown(Some((10, 1)), Some((20, 2)), open, guild_of), place(Some("10"), Some("1")));
   }

   #[test]
   fn before_anything_is_drawn_the_saved_channel_counts() {
      let saved = selected(Some("2"), "21", false);
      assert_eq!(shown(None, None, saved, guild_of), place(Some("21"), Some("2")));
      assert_eq!(shown(None, None, None, guild_of), place(None, None));
      let stale = selected(Some("2"), "21", false);
      assert_eq!(shown(None, Some((10, 1)), stale, guild_of), place(None, Some("1")));
      assert_eq!(shown(None, Some((10, 1)), None, guild_of), place(None, Some("1")));
   }
}
