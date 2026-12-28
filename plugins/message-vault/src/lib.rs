mod clock;
mod images;
mod kit;
mod view;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use exports::velacord::plugin::{
   rewrite_handler::Verdict,
   ui_handler::Event,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
      observe,
   },
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::{
      current_user,
      defer,
      now,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
   },
   settings::{
      Choice as SettingChoice,
      IdKind,
      IdList,
      Kind,
      Select as SettingSelect,
      Spec,
      SwitchSpec,
      Value as SettingValue,
      define,
      define_id_lists,
      get,
   },
   storage,
   stores::{
      Cell,
      find_message,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      current_place,
      mount,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event as GatewayEvent,
   Slot,
};

const VAULT_KEY: &str = "vault";
const SERVERS_KEY: &str = "trackedGuilds";
const MEMORY_LIMIT: usize = 3000;
const RELEASED_LIMIT: usize = 200;
const LABEL_BATCH: usize = 40;

const HOOK_CREATE: u32 = 1;
const HOOK_UPDATE: u32 = 2;
const HOOK_DELETE: u32 = 3;
const HOOK_BULK: u32 = 4;
const HOOK_HISTORY: u32 = 5;
const HOOK_FETCH: u32 = 6;
const HOOK_LABELS: u32 = 7;
const HOOK_IMAGES: u32 = 8;
const CHAT_BUTTON: u32 = 10;

const VAULT_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path d="M4 7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7z" stroke="#000" stroke-width="1.8" stroke-linejoin="round"/><path d="M4 9h16" stroke="#000" stroke-width="1.8" stroke-linecap="round"/><path d="M10 13h4" stroke="#000" stroke-width="1.8" stroke-linecap="round"/></svg>"##;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Edit {
   text: String,
   at:   u64,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct File {
   name:   String,
   url:    String,
   #[json(skip_if_none)]
   proxy:  Option<String>,
   #[json(skip_if_none)]
   kind:   Option<String>,
   #[json(skip_if_none)]
   width:  Option<u32>,
   #[json(skip_if_none)]
   height: Option<u32>,
   #[json(skip_if_none)]
   cache:  Option<String>,
   #[json(skip_if_none)]
   bytes:  Option<u64>,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Kept {
   id:       u64,
   channel:  u64,
   guild:    Option<u64>,
   author:   u64,
   name:     String,
   bot:      bool,
   text:     String,
   files:    Vec<File>,
   stickers: Vec<String>,
   edits:    Vec<Edit>,
   deleted:  bool,
   at:       u64,
   #[json(skip_if_none)]
   avatar:   Option<String>,
   #[json(skip_if_none)]
   label:    Option<String>,
}

#[derive(Clone, Default)]
struct Options {
   track_dms:    bool,
   servers:      HashSet<u64>,
   max:          usize,
   cache_images: bool,
   ignore_bots:  bool,
   ignore_self:  bool,
   users:        HashSet<u64>,
   channels:     HashSet<u64>,
}

#[derive(Clone, Copy)]
enum Home {
   Dm,
   Server(u64),
}

impl Home {
   const fn server(self) -> Option<u64> {
      match self {
         Self::Dm => None,
         Self::Server(server) => Some(server),
      }
   }
}

#[derive(Default)]
struct Memory {
   seen:  HashMap<u64, Kept>,
   order: VecDeque<u64>,
}

struct ChatButton {
   _node:    Node,
   _mounted: Mounted,
}

#[derive(Default)]
struct Held {
   _hooks:       Vec<Subscription>,
   _interceptor: Option<Interceptor>,
}

thread_local! {
   static OPTIONS: RefCell<Options> = RefCell::default();
   static MEMORY: RefCell<Memory> = RefCell::default();
   static VAULT: RefCell<Option<Vec<Kept>>> = const { RefCell::new(None) };
   static PENDING: RefCell<HashMap<u64, (u64, Option<u64>)>> = RefCell::default();
   static RELEASED: RefCell<VecDeque<u64>> = RefCell::default();
   static LABELS: RefCell<HashMap<u64, String>> = RefCell::default();
   static HOMES: RefCell<HashMap<u64, Home>> = RefCell::default();
   static BUTTON: RefCell<Option<ChatButton>> = const { RefCell::new(None) };
   static HELD: RefCell<Held> = RefCell::default();
}

fn switch(key: &str, default: bool) -> bool {
   match get(key) {
      SettingValue::Switch(on) => on,
      _ => default,
   }
}

fn words(key: &str) -> String {
   match get(key) {
      SettingValue::Text(text) => text,
      _ => String::new(),
   }
}

fn parse_ids(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn ids(key: &str) -> HashSet<u64> {
   parse_ids(&words(key))
}

pub(crate) fn tracked_servers() -> HashSet<u64> {
   storage::get(SERVERS_KEY)
      .and_then(|text| Vec::<u64>::parse(&text))
      .map(|list| list.into_iter().collect())
      .unwrap_or_default()
}

pub(crate) fn tracks_dms() -> bool {
   switch("trackDms", true)
}

pub(crate) fn set_tracked_servers(servers: &HashSet<u64>) {
   let mut list = servers.iter().copied().collect::<Vec<_>>();
   list.sort_unstable();
   if let Err(err) = storage::set(SERVERS_KEY, &list.to_json()) {
      write(Level::Warn, &format!("saving tracked servers: {}", err.name()));
   }
   OPTIONS.with_borrow_mut(|options| options.servers = servers.clone());
}

fn load_options() -> Options {
   Options {
      track_dms:    tracks_dms(),
      servers:      tracked_servers(),
      max:          words("maxStored").parse().unwrap_or(1000),
      cache_images: switch("cacheImages", true),
      ignore_bots:  switch("ignoreBots", true),
      ignore_self:  switch("ignoreSelf", false),
      users:        ids("ignoredUsers"),
      channels:     ids("ignoredChannels"),
   }
}

fn options() -> Options {
   OPTIONS.with_borrow(Clone::clone)
}

fn seed_servers() {
   if storage::get(SERVERS_KEY).is_some() {
      return;
   }
   define(&[Spec {
      key:         "servers".to_owned(),
      title:       "Servers".to_owned(),
      description: None,
      kind:        Kind::Text(String::new()),
   }]);
   let earlier = ids("servers");
   set_tracked_servers(&earlier);
}

fn define_settings() {
   let switch_spec = |key: &str, title: &str, description: &str, default: bool| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: Some(description.to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default,
            holds: None,
         }),
      }
   };
   let text_spec = |key: &str, title: &str, description: &str| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: Some(description.to_owned()),
         kind:        Kind::Text(String::new()),
      }
   };
   let button_spec = |key: &str, title: &str, description: Option<&str>| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: description.map(str::to_owned),
         kind:        Kind::Button(None),
      }
   };
   define(&[
      switch_spec(
         "trackDms",
         "Track DMs",
         "Always store deleted messages from direct messages and group DMs.",
         true,
      ),
      button_spec(
         "pickServers",
         "Tracked servers",
         Some(
            "Deleted messages are only stored for the servers you switch on here. DMs are \
             handled by the toggle above.",
         ),
      ),
      Spec {
         key:         "maxStored".to_owned(),
         title:       "Max Stored".to_owned(),
         description: Some(
            "How many deleted messages to keep before the oldest ones are pruned.".to_owned(),
         ),
         kind:        Kind::Select(SettingSelect {
            options: ["200", "500", "1000", "5000", "10000"]
               .into_iter()
               .map(|count| {
                  SettingChoice {
                     value: count.to_owned(),
                     label: format!("{count} messages"),
                  }
               })
               .collect(),
            default: "1000".to_owned(),
         }),
      },
      switch_spec(
         "cacheImages",
         "Cache Images",
         "Save deleted images locally (shrunk to WebP) so they still show after Discord's link \
          dies. Images in tracked chats are saved as they arrive and dropped after 3 days unless \
          their message gets deleted, because Discord removes deleted images almost at once. \
          Clear them anytime from the vault's footer.",
         true,
      ),
      switch_spec(
         "ignoreBots",
         "Ignore Bots",
         "Do not store deleted messages that were sent by bots.",
         true,
      ),
      switch_spec(
         "ignoreSelf",
         "Ignore Self",
         "Do not store your own deleted messages.",
         false,
      ),
      text_spec(
         "ignoredChannels",
         "Excluded Channels",
         "Channel IDs to ignore completely, even in a tracked server. Separate multiple IDs \
          with commas.",
      ),
      text_spec(
         "ignoredUsers",
         "Excluded Users",
         "User IDs to ignore completely. Separate multiple IDs with commas.",
      ),
      button_spec("open", "Open Message Vault", None),
      button_spec("count", "Stored count", None),
      button_spec("wipe", "Wipe all", None),
   ]);
   define_id_lists(&[
      IdList {
         key:  "ignoredUsers".to_owned(),
         kind: IdKind::Users,
      },
      IdList {
         key:  "ignoredChannels".to_owned(),
         kind: IdKind::Channels,
      },
   ]);
}

fn place_tracked(options: &Options, channel: Option<u64>, guild: Option<u64>) -> bool {
   if channel.is_some_and(|channel| options.channels.contains(&channel)) {
      return false;
   }
   match guild {
      None => options.track_dms,
      Some(guild) => options.servers.contains(&guild),
   }
}

fn author_tracked(options: &Options, kept: &Kept) -> bool {
   if options.users.contains(&kept.author) {
      return false;
   }
   if options.ignore_bots && kept.bot {
      return false;
   }
   !(options.ignore_self && current_user() == Some(kept.author))
}

fn tracked(options: &Options, kept: &Kept) -> bool {
   place_tracked(options, Some(kept.channel), kept.guild) && author_tracked(options, kept)
}

fn text_of(json: &Value, key: &str) -> Option<String> {
   json
      .get(key)
      .and_then(|value| value.text())
      .filter(|text| !text.is_empty())
}

fn size_of(json: &Value, key: &str) -> Option<u32> {
   json
      .get(key)
      .and_then(|value| value.unsigned())
      .and_then(|value| u32::try_from(value).ok())
      .filter(|&value| value > 0)
}

fn file_name(url: &str, fallback: &str) -> String {
   url.split(['?', '#'])
      .next()
      .and_then(|path| path.rsplit('/').next())
      .filter(|name| !name.is_empty() && !name.contains(':'))
      .unwrap_or(fallback)
      .to_owned()
}

fn files_of(json: &Value) -> Vec<File> {
   let mut files = json
      .get("attachments")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|attachment| {
         let url = text_of(attachment, "url")?;
         Some(File {
            name: text_of(attachment, "filename").unwrap_or_else(|| "file".to_owned()),
            proxy: text_of(attachment, "proxy_url"),
            kind: text_of(attachment, "content_type"),
            width: size_of(attachment, "width"),
            height: size_of(attachment, "height"),
            cache: None,
            bytes: None,
            url,
         })
      })
      .collect::<Vec<_>>();
   for embed in json
      .get("embeds")
      .map(|list| list.items())
      .unwrap_or_default()
   {
      let picture = ["image", "thumbnail"].into_iter().find_map(|key| {
         let part = embed.get(key)?;
         let url = text_of(&part, "url")?;
         Some((part, url))
      });
      let Some((part, url)) = picture else {
         continue;
      };
      let proxy = text_of(&part, "proxy_url");
      let kind = images::guess_kind(&url)
         .or_else(|| proxy.as_deref().and_then(images::guess_kind))
         .unwrap_or("image/png");
      files.push(File {
         name: file_name(&url, "embed-image"),
         kind: Some(kind.to_owned()),
         width: size_of(&part, "width"),
         height: size_of(&part, "height"),
         cache: None,
         bytes: None,
         proxy,
         url,
      });
   }
   let mut seen = HashSet::new();
   files.retain(|file| seen.insert(file.url.clone()));
   files
}

fn kept_from(json: &Value) -> Option<Kept> {
   let id = json.get("id")?.unsigned()?;
   let channel = json.get("channel_id")?.unsigned()?;
   let author = json.get("author")?;
   let author_id = author.get("id")?.unsigned()?;
   let name = text_of(&author, "global_name")
      .or_else(|| text_of(&author, "username"))
      .unwrap_or_else(|| "Unknown".to_owned());
   let stickers = json
      .get("sticker_items")
      .or_else(|| json.get("stickers"))
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|sticker| text_of(sticker, "name"))
      .collect();
   Some(Kept {
      id,
      channel,
      guild: json.get("guild_id").and_then(|guild| guild.unsigned()),
      author: author_id,
      name,
      bot: author
         .get("bot")
         .and_then(|bot| bot.boolean())
         .unwrap_or(false),
      text: json.get("content").and_then(|text| text.text()).unwrap_or_default(),
      files: files_of(json),
      stickers,
      edits: Vec::new(),
      deleted: false,
      at: now(),
      avatar: text_of(&author, "avatar"),
      label: None,
   })
}

fn worth_keeping(kept: &Kept) -> bool {
   !kept.text.is_empty() || !kept.files.is_empty() || !kept.stickers.is_empty()
}

fn remember(kept: Kept) {
   if !tracked(&options(), &kept) {
      return;
   }
   MEMORY.with_borrow_mut(|memory| {
      let id = kept.id;
      if let Some(old) = memory.seen.get_mut(&id) {
         let edits = std::mem::take(&mut old.edits);
         *old = Kept { edits, ..kept };
         return;
      }
      memory.seen.insert(id, kept);
      memory.order.push_back(id);
      while memory.order.len() > MEMORY_LIMIT {
         if let Some(oldest) = memory.order.pop_front() {
            memory.seen.remove(&oldest);
         }
      }
   });
}

pub(crate) fn with_vault<R>(work: impl FnOnce(&mut Vec<Kept>) -> R) -> R {
   VAULT.with_borrow_mut(|vault| {
      let list = vault.get_or_insert_with(|| {
         storage::get(VAULT_KEY)
            .and_then(|text| Vec::<Kept>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

pub(crate) fn save() {
   let json = with_vault(|vault| vault.to_json());
   if let Err(err) = storage::set(VAULT_KEY, &json) {
      write(Level::Warn, &format!("saving the vault: {}", err.name()));
      toast("Couldn't save the message vault");
   }
}

pub(crate) fn cached_names(entries: &[Kept]) -> Vec<String> {
   entries
      .iter()
      .flat_map(|entry| entry.files.iter().filter_map(|file| file.cache.clone()))
      .collect()
}

fn carry_caches(kept: &mut Kept, old: &Kept) {
   for (index, file) in kept.files.iter_mut().enumerate() {
      if file.cache.is_some() {
         continue;
      }
      if let Some(earlier) = old
         .files
         .get(index)
         .filter(|earlier| earlier.cache.is_some() && earlier.name == file.name)
      {
         file.cache.clone_from(&earlier.cache);
         file.bytes = earlier.bytes;
      }
   }
}

fn keep(mut kept: Kept, deleted: bool) {
   if !worth_keeping(&kept) {
      return;
   }
   let options = options();
   if kept.label.is_none() {
      kept.label = LABELS.with_borrow(|labels| labels.get(&kept.channel).cloned());
   }
   let dropped = with_vault(|vault| {
      if let Some(at) = vault.iter().position(|entry| entry.id == kept.id) {
         let old = vault.remove(at);
         kept.deleted = old.deleted || deleted;
         if kept.text.is_empty() {
            kept.text.clone_from(&old.text);
         }
         if kept.files.is_empty() {
            kept.files.clone_from(&old.files);
         } else {
            carry_caches(&mut kept, &old);
         }
         if kept.edits.is_empty() {
            kept.edits.clone_from(&old.edits);
         }
         if kept.avatar.is_none() {
            kept.avatar.clone_from(&old.avatar);
         }
         if kept.label.is_none() {
            kept.label.clone_from(&old.label);
         }
      } else {
         kept.deleted = deleted;
      }
      kept.at = now();
      let id = kept.id;
      let deleted_now = kept.deleted;
      vault.insert(0, kept);
      let max = options.max.max(1);
      let dropped = if vault.len() > max {
         vault.split_off(max)
      } else {
         Vec::new()
      };
      (dropped, id, deleted_now)
   });
   let (dropped, id, deleted_now) = dropped;
   images::forget(&cached_names(&dropped));
   if deleted_now && options.cache_images {
      images::claim(id);
   }
   save();
   view::redraw();
   if LABELS.with_borrow(|labels| labels.is_empty()) {
      defer(HOOK_LABELS, 0);
   }
}

fn known_deleted(id: u64) -> bool {
   with_vault(|vault| vault.iter().any(|entry| entry.id == id && entry.deleted))
}

fn on_update(payload: &Payload) {
   let json = payload.json();
   let Some(id) = json.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let content = json.get("content").and_then(|text| text.text());
   let fresh = kept_from(&json);
   let (edited, current) = MEMORY.with_borrow_mut(|memory| {
      let Some(old) = memory.seen.get_mut(&id) else {
         return (None, None);
      };
      if let Some(fresh) = &fresh
         && !fresh.files.is_empty()
      {
         old.files.clone_from(&fresh.files);
      }
      let Some(content) = content else {
         return (None, Some(old.clone()));
      };
      if content == old.text {
         return (None, Some(old.clone()));
      }
      if old.text.is_empty() {
         old.text = content;
         return (None, Some(old.clone()));
      }
      old.edits.push(Edit {
         text: std::mem::replace(&mut old.text, content),
         at:   now(),
      });
      (Some(old.clone()), Some(old.clone()))
   });
   if let Some(current) = &current {
      images::prefetch(current);
   }
   match edited {
      Some(kept) => keep(kept, false),
      None if current.is_none() => {
         if let Some(fresh) = fresh {
            images::prefetch(&fresh);
            remember(fresh);
         }
      },
      None => {},
   }
}

fn released(id: u64) -> bool {
   RELEASED.with_borrow_mut(|list| {
      let at = list.iter().position(|&known| known == id)?;
      list.remove(at)
   })
   .is_some()
}

fn on_delete(payload: &Payload) -> Verdict {
   let Some(id) = payload.id() else {
      return Verdict::Keep;
   };
   if released(id) {
      return Verdict::Keep;
   }
   let channel = payload.channel();
   let guild = payload.guild();
   let options = options();
   if let Some(kept) = MEMORY.with_borrow_mut(|memory| memory.seen.remove(&id)) {
      let kept = Kept {
         guild: guild.or(kept.guild),
         ..kept
      };
      if tracked(&options, &kept) {
         keep(kept, true);
      }
      return Verdict::Keep;
   }
   let Some(channel) = channel.filter(|_| place_tracked(&options, channel, guild)) else {
      return Verdict::Keep;
   };
   if known_deleted(id) || PENDING.with_borrow(|pending| pending.contains_key(&id)) {
      return Verdict::Keep;
   }
   PENDING.with_borrow_mut(|pending| pending.insert(id, (channel, guild)));
   defer(HOOK_FETCH, id);
   Verdict::Drop
}

fn on_bulk(payload: &Payload) {
   let json = payload.json();
   let guild = json.get("guild_id").and_then(|guild| guild.unsigned());
   let channel = json.get("channel_id").and_then(|channel| channel.unsigned());
   let options = options();
   if !place_tracked(&options, channel, guild) {
      return;
   }
   let found = json
      .get("ids")
      .map(|ids| ids.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|id| id.unsigned())
      .filter_map(|id| MEMORY.with_borrow_mut(|memory| memory.seen.remove(&id)))
      .collect::<Vec<_>>();
   for kept in found {
      let kept = Kept {
         guild: guild.or(kept.guild),
         ..kept
      };
      if tracked(&options, &kept) {
         keep(kept, true);
      }
   }
}

async fn fetch_deleted(id: u64) {
   let Some((channel, guild)) = PENDING.with_borrow_mut(|pending| pending.remove(&id)) else {
      return;
   };
   let home = match guild {
      Some(guild) => Some(Home::Server(guild)),
      None => home_of(channel).await,
   };
   if let Some(home) = home
      && let Some(message) = find_message(id).await
      && let Some(kept) = kept_from(&message.json())
   {
      let kept = Kept {
         channel,
         guild: home.server(),
         ..kept
      };
      if tracked(&options(), &kept) {
         keep(kept, true);
      }
   }
   RELEASED.with_borrow_mut(|list| {
      list.push_back(id);
      while list.len() > RELEASED_LIMIT {
         list.pop_front();
      }
   });
   let guild = guild.map_or_else(String::new, |guild| format!(r#","guild_id":"{guild}""#));
   let delete = format!(r#"{{"id":"{id}","channel_id":"{channel}"{guild}}}"#);
   if let Err(err) = enqueue(GatewayEvent::MessageDelete.name(), &delete) {
      write(Level::Warn, &format!("passing a delete on: {}", err.name()));
      toast("A deleted message may still show until you switch channels");
   }
}

pub(crate) fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

pub(crate) async fn rows(query: &str, params: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), params).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn first_row(query: &str, key: String) -> Vec<Cell> {
   rows(query, vec![key]).await.into_iter().next().unwrap_or_default()
}

async fn home_of(channel: u64) -> Option<Home> {
   if let Some(known) = HOMES.with_borrow(|homes| homes.get(&channel).copied()) {
      return Some(known);
   }
   let row = first_row(
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      format!("%:{channel:020}"),
   )
   .await;
   let home = match cell_text(row.first())?.split_once(':')?.0.parse().ok()? {
      0 => Home::Dm,
      server => Home::Server(server),
   };
   HOMES.with_borrow_mut(|homes| homes.insert(channel, home));
   Some(home)
}

async fn label_for(channel: u64, guild: Option<u64>) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      format!("%:{channel:020}"),
   )
   .await;
   if row.is_empty() {
      return None;
   }
   let name = cell_text(row.first());
   let kind = match row.get(1) {
      Some(Cell::Integer(kind)) => Some(*kind),
      other => cell_text(other).and_then(|kind| kind.parse().ok()),
   };
   Some(match kind {
      Some(1) => "Direct message".to_owned(),
      Some(3) => name.unwrap_or_else(|| "Group DM".to_owned()),
      _ => {
         let name = name.map_or_else(|| "channel".to_owned(), |name| format!("#{name}"));
         let server = match guild {
            Some(guild) => {
               cell_text(
                  first_row(
                     "SELECT COALESCE(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                      json_extract(CAST(v AS TEXT), '$.name')) \
                      FROM guilds WHERE k = ? LIMIT 1",
                     format!("{guild:020}"),
                  )
                  .await
                  .first(),
               )
            },
            None => None,
         };
         match server {
            Some(server) => format!("{server} · {name}"),
            None => name,
         }
      },
   })
}

fn lacks_label(kept: &Kept) -> bool {
   match &kept.label {
      None => true,
      Some(label) => kept.guild.is_some() && label.starts_with('#'),
   }
}

async fn resolve_labels() {
   let missing = with_vault(|vault| {
      let mut seen = HashSet::new();
      vault
         .iter()
         .filter(|entry| lacks_label(entry) && seen.insert(entry.channel))
         .map(|entry| (entry.channel, entry.guild))
         .collect::<Vec<_>>()
   })
   .into_iter()
   .filter(|(channel, _)| LABELS.with_borrow(|labels| !labels.contains_key(channel)))
   .take(LABEL_BATCH)
   .collect::<Vec<_>>();
   let mut changed = false;
   for (channel, guild) in missing {
      let Some(label) = label_for(channel, guild).await else {
         continue;
      };
      LABELS.with_borrow_mut(|labels| labels.insert(channel, label.clone()));
      with_vault(|vault| {
         for entry in vault.iter_mut().filter(|entry| entry.channel == channel && lacks_label(entry)) {
            changed |= entry.label.as_ref() != Some(&label);
            entry.label = Some(label.clone());
         }
      });
   }
   if changed {
      save();
      view::redraw();
   }
}

pub(crate) fn label(kept: &Kept) -> String {
   kept
      .label
      .clone()
      .or_else(|| LABELS.with_borrow(|labels| labels.get(&kept.channel).cloned()))
      .unwrap_or_else(|| {
         if kept.guild.is_some() {
            "Server channel".to_owned()
         } else {
            "Direct message".to_owned()
         }
      })
}

pub(crate) fn remove_entry(id: u64) {
   let removed = with_vault(|vault| {
      let at = vault.iter().position(|entry| entry.id == id)?;
      Some(vault.remove(at))
   });
   if let Some(removed) = removed {
      images::forget(&cached_names(std::slice::from_ref(&removed)));
      save();
   }
   view::redraw();
}

pub(crate) fn wipe_all() {
   with_vault(Vec::clear);
   images::clear_all();
   save();
   view::redraw();
}

pub(crate) fn stored_count() -> usize {
   with_vault(|vault| vault.len())
}

fn sync_button() {
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::create(
      CHAT_BUTTON,
      &kit::look(
         "Message Vault",
         ButtonStyle::Icon,
         Some(Icon::Svg(VAULT_ICON.to_owned())),
      ),
   )
   .and_then(|node| Ok((mount(Slot::ComposerActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(ChatButton {
            _node:    node,
            _mounted: mounted,
         }));
      },
      Err(err) => write(Level::Info, &format!("no chat bar button: {}", err.name())),
   }
}

async fn confirm_wipe() {
   if view::confirm("Really wipe every stored deleted message?").await {
      wipe_all();
   }
}

fn show_count() {
   let count = stored_count();
   write(Level::Info, &format!("{count} deleted messages stored"));
   toast(&format!(
      "{count} deleted {} stored",
      if count == 1 { "message" } else { "messages" }
   ));
}

struct MessageVault;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_read, http],
   description: "Stores messages deleted around you in a private local database and lets you browse, search and export them from a dedicated panel. Everything stays on your machine.",
   version: "1.2.6",
   author: "Velacord",
   warning: "Saves deleted and edited messages on this PC, from DMs and the servers you pick. Pictures in those chats are downloaded from Discord as they arrive. A link preview picture you open can load from its original site, which then sees your IP address",
   enabled: false,
)]
impl Plugin for MessageVault {
   async fn init() -> Result<(), String> {
      seed_servers();
      define_settings();
      OPTIONS.set(load_options());
      view::sync_saving();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(HOOK_CREATE, GatewayEvent::MessageCreate.name(), all)?,
         intercept(HOOK_UPDATE, GatewayEvent::MessageUpdate.name(), all)?,
         intercept(HOOK_DELETE, GatewayEvent::MessageDelete.name(), all)?,
         intercept(HOOK_BULK, GatewayEvent::MessageDeleteBulk.name(), all)?,
      ];
      let history = observe(HOOK_HISTORY, &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      HELD.set(Held {
         _hooks: hooks,
         _interceptor: Some(history),
      });
      sync_button();
      images::start();
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      match tag {
         HOOK_CREATE => {
            if place_tracked(&options(), payload.channel(), payload.guild())
               && let Some(kept) = kept_from(&payload.json())
            {
               if author_tracked(&options(), &kept) {
                  images::prefetch(&kept);
               }
               remember(kept);
            }
            Verdict::Keep
         },
         HOOK_UPDATE => {
            if place_tracked(&options(), payload.channel(), payload.guild()) {
               on_update(payload);
            }
            Verdict::Keep
         },
         HOOK_DELETE => on_delete(payload),
         HOOK_BULK => {
            on_bulk(payload);
            Verdict::Keep
         },
         _ => Verdict::Keep,
      }
   }

   async fn discord_response(_tag: u32, request: Request, status: u16, body: &Body) {
      if status != 200 {
         return;
      }
      let found = body
         .messages()
         .iter()
         .filter_map(|message| kept_from(&message.json()))
         .collect::<Vec<_>>();
      let Some(channel) = request
         .channel
         .or_else(|| found.first().map(|kept| kept.channel))
      else {
         return;
      };
      let home = match request.guild {
         Some(guild) => Some(Home::Server(guild)),
         None => home_of(channel).await,
      };
      let Some(home) = home else {
         return;
      };
      for kept in found {
         remember(Kept {
            guild: kept.guild.or(home.server()),
            ..kept
         });
      }
   }

   async fn deferred(tag: u32, id: u64) {
      match tag {
         HOOK_FETCH => fetch_deleted(id).await,
         HOOK_LABELS => resolve_labels().await,
         HOOK_IMAGES => images::work().await,
         _ => {},
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      OPTIONS.set(load_options());
      view::sync_saving();
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => view::open_vault(&current_place()),
         "pickServers" => view::open_servers().await,
         "count" => show_count(),
         "wipe" => confirm_wipe().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, place: Place) {
      if tag == CHAT_BUTTON {
         if matches!(event, Event::Press) {
            view::open_vault(&place);
         }
         return;
      }
      view::event(tag, event).await;
   }
}
