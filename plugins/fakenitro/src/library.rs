use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   FromJson as _,
   Tree,
   app::{
      self,
      Level,
   },
   menus,
   past::{
      self,
      Cell,
   },
};

use super::{
   Hook,
   swap::{
      Hit,
      Written,
   },
};

const SERVERS_AT_ONCE: usize = 10;
const CHANNELS_AT_ONCE: usize = 2000;
const FIRST_SERVER: &str = "00000000000000000001";
const PAUSE_MS: u64 = 15 * 1000;
const FILLING_MS: u64 = 5 * 60 * 1000;

const SERVER_LISTS: &str = "SELECT k, json_extract(CAST(v AS TEXT), '$.emojis'), json_extract(CAST(v AS TEXT), '$.stickers') FROM guilds";
const SERVERS_WHOLE: &str = "SELECT k, CAST(v AS TEXT) FROM guilds";
const EMOJI_LISTS: &str = "SELECT k, CAST(v AS TEXT) FROM guild_emojis";
const STICKER_LISTS: &str = "SELECT k, CAST(v AS TEXT) FROM guild_stickers";
const CHANNEL_KEYS: [&str; 2] = ["SELECT k FROM channel_stubs", "SELECT k FROM channels"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Emoji {
   pub id:        u64,
   pub name:      String,
   pub animated:  bool,
   pub available: bool,
   pub guild:     u64,
}

#[derive(Clone, Debug)]
pub struct Sticker {
   pub name:      String,
   pub format:    u8,
   pub available: bool,
   pub guild:     u64,
}

#[derive(velacord_sdk::FromJson)]
struct ListedEmoji {
   id:        Option<u64>,
   name:      Option<String>,
   #[json(usual)]
   animated:  bool,
   available: Option<bool>,
}

#[derive(velacord_sdk::FromJson)]
struct ListedSticker {
   format_type: Option<u8>,
   id:          Option<u64>,
   name:        Option<String>,
   available:   Option<bool>,
}

impl ListedEmoji {
   fn at(self, guild: u64) -> Option<Emoji> {
      Some(Emoji {
         id: self.id?,
         name: self.name.filter(|name| !name.is_empty())?,
         animated: self.animated,
         available: self.available.unwrap_or(true),
         guild,
      })
   }
}

impl ListedSticker {
   fn at(self, guild: u64) -> Option<(u64, Sticker)> {
      let known = menus::Sticker::PNG..=menus::Sticker::GIF;
      let format = self.format_type.filter(|format| known.contains(format))?;
      let sticker = Sticker {
         name: self.name.filter(|name| !name.is_empty())?,
         format,
         available: self.available.unwrap_or(true),
         guild,
      };
      Some((self.id?, sticker))
   }
}

#[derive(Clone, Copy)]
pub struct Sender {
   pub guild:  Option<u64>,
   pub nitro:  bool,
   pub always: bool,
}

impl Sender {
   pub fn can_use(self, emoji: &Emoji) -> bool {
      let paid = self.nitro && !self.always;
      emoji.available && (paid || (!emoji.animated && self.guild == Some(emoji.guild)))
   }

   pub fn can_send(self, sticker: &Sticker) -> bool {
      sticker.available && (self.nitro || self.guild == Some(sticker.guild))
   }
}

#[derive(Default)]
pub struct Library {
   emojis:   HashMap<u64, Emoji>,
   named:    HashMap<String, Vec<u64>>,
   stickers: HashMap<u64, Sticker>,
   homes:    HashMap<u64, u64>,
   picks:    HashMap<String, u64>,
   waiting:  VecDeque<(u64, u64)>,
}

impl Library {
   pub fn emoji(&self, id: u64) -> Option<&Emoji> {
      self.emojis.get(&id)
   }

   pub fn sticker(&self, id: u64) -> Option<&Sticker> {
      self.stickers.get(&id)
   }

   pub fn home_of(&self, channel: Option<u64>) -> Option<u64> {
      self.homes.get(&channel?).copied()
   }

   pub fn add_emoji(&mut self, emoji: Emoji) {
      let same_name = self
         .emojis
         .get(&emoji.id)
         .is_some_and(|known| known.name == emoji.name);
      if !same_name {
         self.drop_name(emoji.id);
         self
            .named
            .entry(emoji.name.clone())
            .or_default()
            .push(emoji.id);
      }
      self.emojis.insert(emoji.id, emoji);
   }

   fn drop_name(&mut self, id: u64) {
      let Some(known) = self.emojis.get(&id) else {
         return;
      };
      if let Some(ids) = self.named.get_mut(&known.name) {
         ids.retain(|other| *other != id);
         if ids.is_empty() {
            self.named.remove(&known.name);
         }
      }
   }

   fn replace_emojis(&mut self, guild: u64, fresh: Vec<Emoji>) {
      let staying = fresh.iter().map(|emoji| emoji.id).collect::<HashSet<_>>();
      let deleted = self
         .emojis
         .values()
         .filter(|emoji| emoji.guild == guild && !staying.contains(&emoji.id))
         .map(|emoji| emoji.id)
         .collect::<Vec<_>>();
      for id in deleted {
         self.drop_name(id);
         self.emojis.remove(&id);
      }
      for emoji in fresh {
         self.add_emoji(emoji);
      }
   }

   fn replace_stickers(&mut self, guild: u64, fresh: Vec<(u64, Sticker)>) {
      self.stickers.retain(|_, sticker| sticker.guild != guild);
      self.stickers.extend(fresh);
   }

   pub fn pick(&mut self, id: u64, sender: Sender) -> Option<String> {
      let emoji = self
         .emojis
         .get(&id)
         .filter(|emoji| !sender.can_use(emoji))?;
      self.picks.insert(emoji.name.clone(), id);
      Some(format!(":{}: ", emoji.name))
   }

   pub fn forget_picks(&mut self) {
      self.picks.clear();
   }

   pub fn picked(&self, hit: &Hit<'_>) -> Option<&Emoji> {
      match hit.written {
         Written::Name(name) => self.emojis.get(self.picks.get(name)?),
         Written::Code(_) => None,
      }
   }

   pub fn blocked(&self, hit: &Hit<'_>, sender: Sender) -> Option<&Emoji> {
      match hit.written {
         Written::Code(id) => self.emojis.get(&id).filter(|emoji| !sender.can_use(emoji)),
         Written::Name(name) => {
            let same_name = self
               .named
               .get(name)?
               .iter()
               .filter_map(|id| self.emojis.get(id))
               .collect::<Vec<_>>();
            if same_name.iter().any(|emoji| sender.can_use(emoji)) {
               return None;
            }
            same_name.into_iter().find(|emoji| emoji.available)
         },
      }
   }

   pub fn pick_sticker(&mut self, id: u64, channel: u64, sender: Sender) -> bool {
      let replaced = self.stickers.get(&id).is_some_and(|sticker| {
         sticker.format != menus::Sticker::LOTTIE && !sender.can_send(sticker)
      });
      if replaced {
         self.waiting.push_back((id, channel));
      }
      replaced
   }

   pub fn next_sticker(&mut self) -> Option<(u64, u64, Sticker)> {
      let (id, channel) = self.waiting.pop_front()?;
      Some((id, channel, self.stickers.get(&id)?.clone()))
   }
}

#[derive(Default)]
struct Reading {
   account: u64,
   running: bool,
   again:   bool,
   since:   u64,
   last:    u64,
   servers: usize,
   growing: bool,
}

impl Reading {
   const fn due(&self, at: u64) -> bool {
      !self.running
         && at.saturating_sub(self.last) >= PAUSE_MS
         && (self.growing || at.saturating_sub(self.since) < FILLING_MS)
   }
}

thread_local! {
   pub static LIBRARY: RefCell<Library> = RefCell::new(Library::default());
   static READING: RefCell<Reading> = RefCell::new(Reading::default());
}

pub fn read_now() {
   READING.with_borrow_mut(|reading| {
      reading.since = app::clock();
      reading.last = reading.since;
   });
   app::later(Hook::Reload, 0);
}

pub fn refresh() {
   let at = app::clock();
   let due = READING.with_borrow_mut(|reading| {
      let due = reading.due(at);
      if due {
         reading.last = at;
      }
      due
   });
   if due {
      app::later(Hook::Reload, 0);
   }
}

pub fn forget() {
   LIBRARY.set(Library::default());
   READING.with_borrow_mut(|reading| {
      reading.account += 1;
      reading.servers = 0;
      reading.growing = false;
   });
   read_now();
}

pub async fn load() {
   let started = READING.with_borrow_mut(|reading| {
      if reading.running {
         reading.again = true;
         return false;
      }
      reading.running = true;
      true
   });
   if !started {
      return;
   }
   loop {
      read_everything().await;
      let again = READING.with_borrow_mut(|reading| {
         reading.running = std::mem::take(&mut reading.again);
         reading.running
      });
      if !again {
         return;
      }
   }
}

async fn read_everything() {
   let account = READING.with_borrow(|reading| reading.account);
   let mut servers = HashSet::new();
   read_table(
      &[SERVER_LISTS, SERVERS_WHOLE],
      "",
      SERVERS_AT_ONCE,
      |query, row| {
         let (Some(guild), true) = (server_in(row), same_account(account)) else {
            return;
         };
         servers.insert(guild);
         if query == 0 {
            add_lists(guild, text_in(row, 1), text_in(row, 2));
         } else if let Some(server) = text_in(row, 1).and_then(|text| Tree::parse(&text)) {
            add_server(guild, &server);
         }
      },
   )
   .await;
   read_table(&[EMOJI_LISTS], "", SERVERS_AT_ONCE, |_, row| {
      if let (Some(guild), true) = (server_in(row), same_account(account)) {
         servers.insert(guild);
         add_lists(guild, text_in(row, 1), None);
      }
   })
   .await;
   read_table(&[STICKER_LISTS], "", SERVERS_AT_ONCE, |_, row| {
      if let (Some(guild), true) = (server_in(row), same_account(account)) {
         servers.insert(guild);
         add_lists(guild, None, text_in(row, 1));
      }
   })
   .await;
   for query in CHANNEL_KEYS {
      read_table(&[query], FIRST_SERVER, CHANNELS_AT_ONCE, |_, row| {
         if let (Some((guild, channel)), true) = (channel_in(row), same_account(account)) {
            LIBRARY.with_borrow_mut(|library| library.homes.insert(channel, guild));
         }
      })
      .await;
   }
   finish(account, servers.len());
}

fn same_account(account: u64) -> bool {
   READING.with_borrow(|reading| reading.account == account)
}

fn finish(account: u64, servers: usize) {
   if !same_account(account) {
      return;
   }
   let growing = READING.with_borrow_mut(|reading| {
      reading.growing = servers > reading.servers;
      reading.servers = servers;
      reading.growing
   });
   if growing {
      let known = LIBRARY.with_borrow(|library| {
         format!(
            "found {} emojis and {} stickers in {servers} servers with {} channels",
            library.emojis.len(),
            library.stickers.len(),
            library.homes.len()
         )
      });
      app::note(&known);
   }
}

async fn read_table(
   selects: &[&str],
   from: &str,
   at_once: usize,
   mut take: impl FnMut(usize, &[Cell]),
) {
   let mut after = from.to_owned();
   loop {
      let mut found = None;
      for (at, select) in selects.iter().enumerate() {
         let query = format!("{select} WHERE k > ? ORDER BY k LIMIT {at_once}");
         match past::ask(query, vec![after.clone()]).await {
            Ok(rows) => {
               found = Some((at, rows.rows));
               break;
            },
            Err(err) => {
               app::log(
                  Level::Debug,
                  &format!("skipping a part of Discord's cache: {err}"),
               )
            },
         }
      }
      let Some((at, rows)) = found else {
         return;
      };
      for row in &rows {
         take(at, row);
      }
      let last = rows.last().and_then(|row| text_in(row, 0));
      let Some(last) = last.filter(|last| rows.len() == at_once && *last > after) else {
         return;
      };
      after = last;
      app::sleep(0).await;
   }
}

fn text_in(row: &[Cell], column: usize) -> Option<String> {
   match row.get(column)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn server_in(row: &[Cell]) -> Option<u64> {
   text_in(row, 0)?.parse().ok()
}

fn channel_in(row: &[Cell]) -> Option<(u64, u64)> {
   channel_key(&text_in(row, 0)?)
}

fn channel_key(key: &str) -> Option<(u64, u64)> {
   let (guild, channel) = key.split_once(':')?;
   let guild = guild.parse().ok().filter(|guild| *guild != 0)?;
   Some((guild, channel.parse().ok()?))
}

fn emojis_at(guild: u64, listed: Vec<ListedEmoji>) -> Vec<Emoji> {
   listed
      .into_iter()
      .filter_map(|emoji| emoji.at(guild))
      .collect()
}

fn stickers_at(guild: u64, listed: Vec<ListedSticker>) -> Vec<(u64, Sticker)> {
   listed
      .into_iter()
      .filter_map(|sticker| sticker.at(guild))
      .collect()
}

fn add_lists(guild: u64, emojis: Option<String>, stickers: Option<String>) {
   let emojis = emojis
      .and_then(|text| Vec::parse(&text))
      .unwrap_or_default();
   let stickers = stickers
      .and_then(|text| Vec::parse(&text))
      .unwrap_or_default();
   add(emojis_at(guild, emojis), stickers_at(guild, stickers));
}

fn add(emojis: Vec<Emoji>, stickers: Vec<(u64, Sticker)>) {
   LIBRARY.with_borrow_mut(|library| {
      for emoji in emojis {
         library.add_emoji(emoji);
      }
      library.stickers.extend(stickers);
   });
}

fn id_in(value: &Tree, key: &str) -> Option<u64> {
   value.field(key)?.as_id()
}

fn emojis_in(value: &Tree, guild: u64) -> Option<Vec<Emoji>> {
   Vec::from_tree(&value.at("emojis")?).map(|listed| emojis_at(guild, listed))
}

fn stickers_in(value: &Tree, guild: u64) -> Option<Vec<(u64, Sticker)>> {
   Vec::from_tree(&value.at("stickers")?).map(|listed| stickers_at(guild, listed))
}

fn add_server(guild: u64, server: &Tree) {
   add(
      emojis_in(server, guild).unwrap_or_default(),
      stickers_in(server, guild).unwrap_or_default(),
   );
}

pub fn joined_server(server: &Tree) {
   let Some(guild) = id_in(server, "id") else {
      return;
   };
   add_server(guild, server);
   let channels = server.list("channels");
   LIBRARY.with_borrow_mut(|library| {
      library.homes.extend(
         channels
            .iter()
            .filter_map(|channel| Some((id_in(channel, "id")?, guild))),
      );
   });
}

pub fn changed_emojis(update: &Tree) {
   if let Some(guild) = id_in(update, "guild_id")
      && let Some(emojis) = emojis_in(update, guild)
   {
      LIBRARY.with_borrow_mut(|library| library.replace_emojis(guild, emojis));
   }
}

pub fn changed_stickers(update: &Tree) {
   if let Some(guild) = id_in(update, "guild_id")
      && let Some(stickers) = stickers_in(update, guild)
   {
      LIBRARY.with_borrow_mut(|library| library.replace_stickers(guild, stickers));
   }
}

pub fn new_channel(channel: &Tree) {
   if let (Some(id), Some(guild)) = (id_in(channel, "id"), id_in(channel, "guild_id")) {
      LIBRARY.with_borrow_mut(|library| library.homes.insert(id, guild));
   }
}

#[cfg(test)]
pub mod tests {
   use super::*;
   use crate::swap::hits;

   const HERE: u64 = 1;
   const THERE: u64 = 2;

   pub fn emoji(id: u64, name: &str, guild: u64) -> Emoji {
      Emoji {
         id,
         name: name.to_owned(),
         animated: false,
         available: true,
         guild,
      }
   }

   pub fn sticker(name: &str, format: u8) -> Sticker {
      Sticker {
         name: name.to_owned(),
         format,
         available: true,
         guild: THERE,
      }
   }

   pub fn library(emojis: Vec<Emoji>, stickers: Vec<(u64, Sticker)>) -> Library {
      let mut library = Library::default();
      for emoji in emojis {
         library.add_emoji(emoji);
      }
      library.stickers.extend(stickers);
      library
   }

   const FREE: Sender = Sender {
      guild:  Some(HERE),
      nitro:  false,
      always: false,
   };

   fn blocked(library: &Library, text: &str, sender: Sender) -> Vec<u64> {
      hits(text)
         .iter()
         .filter_map(|hit| library.blocked(hit, sender))
         .map(|emoji| emoji.id)
         .collect()
   }

   #[test]
   fn only_plain_emojis_of_this_server_are_free() {
      let moving = Emoji {
         animated: true,
         ..emoji(1, "a", HERE)
      };
      let gone = Emoji {
         available: false,
         ..emoji(2, "b", HERE)
      };
      let nitro = Sender {
         nitro: true,
         ..FREE
      };
      let always = Sender {
         always: true,
         ..nitro
      };
      assert!(FREE.can_use(&emoji(3, "c", HERE)));
      assert!(!FREE.can_use(&emoji(3, "c", THERE)));
      assert!(!FREE.can_use(&moving) && nitro.can_use(&moving) && !always.can_use(&moving));
      assert!(!nitro.can_use(&gone));
      assert!(always.can_use(&emoji(3, "c", HERE)) && !always.can_use(&emoji(3, "c", THERE)));
      assert!(always.can_send(&sticker("s", menus::Sticker::PNG)));
      assert!(!FREE.can_send(&sticker("s", menus::Sticker::PNG)));
   }

   #[test]
   fn a_typed_name_stays_when_one_of_them_is_free() {
      let known = library(
         vec![
            emoji(5, "cat", THERE),
            emoji(6, "cat", HERE),
            emoji(7, "dog", THERE),
         ],
         Vec::new(),
      );
      assert!(blocked(&known, ":cat: :bird:", FREE).is_empty());
      assert_eq!(blocked(&known, ":dog: <:cat:5> <:cat:6> <:x:99>", FREE), [
         7, 5
      ]);
   }

   #[test]
   fn a_renamed_emoji_is_only_found_by_its_new_name() {
      let mut known = library(vec![emoji(5, "old", THERE)], Vec::new());
      known.add_emoji(emoji(5, "new", THERE));
      known.add_emoji(emoji(5, "new", THERE));
      assert!(blocked(&known, ":old:", FREE).is_empty());
      assert_eq!(blocked(&known, ":new:", FREE), [5]);
      assert_eq!(known.named["new"], [5]);
   }

   #[test]
   fn deleted_emojis_of_a_server_are_forgotten() {
      let mut known = library(
         vec![emoji(5, "a", THERE), emoji(6, "b", THERE), emoji(7, "c", 3)],
         Vec::new(),
      );
      known.replace_emojis(THERE, vec![emoji(6, "b", THERE)]);
      assert!(blocked(&known, ":a:", FREE).is_empty());
      assert_eq!(blocked(&known, ":b: :c:", FREE), [6, 7]);
   }

   #[test]
   fn a_picked_emoji_is_remembered_until_it_was_sent() {
      let mut known = library(
         vec![emoji(5, "cat", THERE), emoji(6, "cat", HERE)],
         Vec::new(),
      );
      assert_eq!(known.pick(6, FREE), None);
      assert_eq!(known.pick(5, FREE).as_deref(), Some(":cat: "));
      let text = "hi :cat: ";
      assert_eq!(known.picked(&hits(text)[0]).map(|emoji| emoji.id), Some(5));
      known.forget_picks();
      assert!(known.picked(&hits(text)[0]).is_none());
   }

   #[test]
   fn picked_stickers_wait_in_their_order() {
      let mut known = library(Vec::new(), vec![
         (8, sticker("wave", menus::Sticker::PNG)),
         (9, sticker("lottie", menus::Sticker::LOTTIE)),
      ]);
      assert!(!known.pick_sticker(9, 50, FREE) && !known.pick_sticker(1, 50, FREE));
      assert!(known.pick_sticker(8, 50, FREE) && known.pick_sticker(8, 51, FREE));
      assert_eq!(
         known.next_sticker().map(|(id, channel, _)| (id, channel)),
         Some((8, 50))
      );
      assert_eq!(
         known.next_sticker().map(|(id, channel, _)| (id, channel)),
         Some((8, 51))
      );
      assert!(known.next_sticker().is_none());
   }

   #[test]
   fn the_cache_is_read_again_while_it_fills_up() {
      let mut reading = Reading {
         since: 100_000,
         last: 100_000,
         ..Reading::default()
      };
      assert!(!reading.due(114_999) && reading.due(115_000));
      let late = 100_000 + FILLING_MS;
      assert!(!reading.due(late));
      reading.growing = true;
      assert!(reading.due(late));
      reading.running = true;
      assert!(!reading.due(late));
   }

   #[test]
   fn direct_messages_have_no_server() {
      assert_eq!(
         channel_key("00000000000000000007:00000000000000000009"),
         Some((7, 9))
      );
      assert_eq!(
         channel_key("00000000000000000000:00000000000000000009"),
         None
      );
      assert_eq!(channel_key("7"), None);
   }
}
