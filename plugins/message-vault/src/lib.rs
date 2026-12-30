use velacord_sdk::{
   ToJson as _,
   screen::{
      Fixed,
      Fixture,
   },
   view::Button,
};
mod images;
mod view;

use std::collections::{
   HashMap,
   HashSet,
   VecDeque,
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Heard,
      Listener,
      Only,
   },
   options,
   options::{
      Control,
      IdKind,
      IdRow,
      OptionRow,
   },
   past,
   past::Cell,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   screen::Slot,
   store,
   view::{
      ButtonLook,
      Touch,
   },
};

const VAULT_KEY: &str = "vault";
const SERVERS_KEY: &str = "trackedGuilds";
const MEMORY_LIMIT: usize = 3000;
const RELEASED_LIMIT: usize = 200;
const LABEL_BATCH: usize = 40;

const HOOK_CREATE: u32 = 1;
const HOOK_UPDATE: u32 = 2;
const ON_DELETE: u32 = 3;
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
   #[json(leave_out)]
   proxy:  Option<String>,
   #[json(leave_out)]
   kind:   Option<String>,
   #[json(leave_out)]
   width:  Option<u32>,
   #[json(leave_out)]
   height: Option<u32>,
   #[json(leave_out)]
   cache:  Option<String>,
   #[json(leave_out)]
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
   #[json(leave_out)]
   avatar:   Option<String>,
   #[json(leave_out)]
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

#[derive(Default)]
struct Held {
   _hooks:       Vec<Listener>,
   _interceptor: Option<rest::Watch>,
}

velacord_sdk::memory! {
   OPTIONS: Options;
   MEMORY: Memory;
   VAULT: Option<Vec<Kept>>;
   PENDING: HashMap<u64, (u64, Option<u64>)>;
   RELEASED: VecDeque<u64>;
   LABELS: HashMap<u64, String>;
   HOMES: HashMap<u64, Home>;
   static BUTTON: Fixture = Fixture::new(Slot::ComposerActions, CHAT_BUTTON);
   HELD: Held;
}

fn switch(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

fn words(key: &str) -> String {
   match options::read(key) {
      options::Value::Text(text) => text,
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
   store::load::<Vec<u64>>(SERVERS_KEY)
      .map(|list| list.into_iter().collect())
      .unwrap_or_default()
}

pub(crate) fn tracks_dms() -> bool {
   switch("trackDms", true)
}

pub(crate) fn set_tracked_servers(servers: &HashSet<u64>) {
   let mut list = servers.iter().copied().collect::<Vec<_>>();
   list.sort_unstable();
   if let Err(err) = store::save(SERVERS_KEY, &list) {
      app::warn(&format!("saving tracked servers: {}", err.name()));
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
   if store::read(SERVERS_KEY).is_some() {
      return;
   }
   options::show(&[OptionRow::line(["servers", "Servers", ""], "")]);
   let earlier = ids("servers");
   set_tracked_servers(&earlier);
}

fn set_up_settings() {
   let switch_spec = |key: &str, title: &str, description: &str, default: bool| {
      OptionRow::switch([key, title, description], default)
   };
   let text_spec =
      |key: &str, title: &str, description: &str| OptionRow::line([key, title, description], "");
   let button_spec = |key: &str, title: &str, description: Option<&str>| {
      OptionRow {
         key:     key.to_owned(),
         title:   title.to_owned(),
         about:   description.map(str::to_owned),
         control: Control::Button(None),
      }
   };
   options::show(&[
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
      OptionRow::of(
         [
            "maxStored",
            "Max Stored",
            "How many deleted messages to keep before the oldest ones are pruned.",
         ],
         Control::Choice(options::Choice {
            offers: ["200", "500", "1000", "5000", "10000"]
               .into_iter()
               .map(|count| {
                  options::Offer {
                     value: count.to_owned(),
                     label: format!("{count} messages"),
                  }
               })
               .collect(),
            usual:  "1000".to_owned(),
         }),
      ),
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
   options::show_ids(&[
      IdRow {
         key:  "ignoredUsers".to_owned(),
         kind: IdKind::People,
      },
      IdRow {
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

fn is_local_copy(payload: &Heard) -> bool {
   payload.kind("guild_id") == Some(Kind::Nothing)
}

fn author_tracked(options: &Options, kept: &Kept) -> bool {
   if options.users.contains(&kept.author) {
      return false;
   }
   if options.ignore_bots && kept.bot {
      return false;
   }
   !(options.ignore_self && app::me() == Some(kept.author))
}

fn tracked(options: &Options, kept: &Kept) -> bool {
   place_tracked(options, Some(kept.channel), kept.guild) && author_tracked(options, kept)
}

fn its_size(json: &Tree, key: &str) -> Option<u32> {
   json
      .field(key)
      .and_then(|value| value.as_id())
      .and_then(|value| u32::try_from(value).ok())
      .filter(|&value| value > 0)
}

fn name_of_file(url: &str, fallback: &str) -> String {
   url.split(['?', '#'])
      .next()
      .and_then(|path| path.rsplit('/').next())
      .filter(|name| !name.is_empty() && !name.contains(':'))
      .unwrap_or(fallback)
      .to_owned()
}

fn files_of(json: &Tree) -> Vec<File> {
   let mut files = json
      .list("attachments")
      .iter()
      .filter_map(|attachment| {
         let url = attachment.word("url")?;
         Some(File {
            name: attachment
               .word("filename")
               .unwrap_or_else(|| "file".to_owned()),
            proxy: attachment.word("proxy_url"),
            kind: attachment.word("content_type"),
            width: its_size(attachment, "width"),
            height: its_size(attachment, "height"),
            cache: None,
            bytes: None,
            url,
         })
      })
      .collect::<Vec<_>>();
   for embed in json.list("embeds") {
      let picture = ["image", "thumbnail"].into_iter().find_map(|key| {
         let part = embed.field(key)?;
         let url = part.word("url")?;
         Some((part, url))
      });
      let Some((part, url)) = picture else {
         continue;
      };
      let proxy = part.word("proxy_url");
      let kind = images::guess_kind(&url)
         .or_else(|| proxy.as_deref().and_then(images::guess_kind))
         .unwrap_or("image/png");
      files.push(File {
         name: name_of_file(&url, "embed-image"),
         kind: Some(kind.to_owned()),
         width: its_size(&part, "width"),
         height: its_size(&part, "height"),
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

fn kept_from(json: &Tree) -> Option<Kept> {
   let id = json.id("id")?;
   let channel = json.channel()?;
   let author = json.at("author")?;
   let id_of_author = author.id("id")?;
   let name = author
      .word("global_name")
      .or_else(|| author.word("username"))
      .unwrap_or_else(|| "Unknown".to_owned());
   let stickers = json
      .at("sticker_items")
      .or_else(|| json.at("stickers"))
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|sticker| sticker.word("name"))
      .collect();
   Some(Kept {
      id,
      channel,
      guild: json.guild(),
      author: id_of_author,
      name,
      bot: author.truth("bot").unwrap_or(false),
      text: json.text("content").unwrap_or_default(),
      files: files_of(json),
      stickers,
      edits: Vec::new(),
      deleted: false,
      at: app::clock(),
      avatar: author.word("avatar"),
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
      let list =
         vault.get_or_insert_with(|| store::load::<Vec<Kept>>(VAULT_KEY).unwrap_or_default());
      work(list)
   })
}

pub(crate) fn save() {
   let json = with_vault(|vault| vault.to_json());
   if let Err(err) = store::write(VAULT_KEY, &json) {
      app::warn(&format!("saving the vault: {}", err.name()));
      screen::toast("Couldn't save the message vault");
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
      kept.at = app::clock();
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
      app::later(HOOK_LABELS, 0);
   }
}

fn known_deleted(id: u64) -> bool {
   with_vault(|vault| vault.iter().any(|entry| entry.id == id && entry.deleted))
}

fn on_update(payload: &Heard) {
   let json = payload;
   let Some(id) = json.id("id") else {
      return;
   };
   let content = json.text("content");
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
         at:   app::clock(),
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
   RELEASED
      .with_borrow_mut(|list| {
         let at = list.iter().position(|&known| known == id)?;
         list.remove(at)
      })
      .is_some()
}

fn on_delete(payload: &Heard) -> bool {
   let Some(id) = payload.id("id") else {
      return true;
   };
   if released(id) {
      return true;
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
      return true;
   }
   let Some(channel) = channel.filter(|_| place_tracked(&options, channel, guild)) else {
      return true;
   };
   if known_deleted(id) || PENDING.with_borrow(|pending| pending.contains_key(&id)) {
      return true;
   }
   PENDING.with_borrow_mut(|pending| pending.insert(id, (channel, guild)));
   app::later(HOOK_FETCH, id);
   false
}

fn on_bulk(payload: &Heard) {
   let json = payload;
   let guild = json.guild();
   let channel = json.channel();
   let options = options();
   if !place_tracked(&options, channel, guild) {
      return;
   }
   let found = json
      .list("ids")
      .iter()
      .filter_map(|id| id.as_id())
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
      && let Some(message) = past::message(id).await
      && let Some(kept) = kept_from(&message)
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
   if let Err(err) = events::remove_message(channel, id, guild) {
      app::warn(&format!("passing a delete on: {}", err.name()));
      screen::toast("A deleted message may still show until you switch channels");
   }
}

async fn home_of(channel: u64) -> Option<Home> {
   if let Some(known) = HOMES.with_borrow(|homes| homes.get(&channel).copied()) {
      return Some(known);
   }
   let row = past::first("SELECT k FROM channels WHERE k LIKE ? LIMIT 1", vec![
      format!("%:{channel:020}"),
   ])
   .await;
   let home = match row.text(0)?.split_once(':')?.0.parse().ok()? {
      0 => Home::Dm,
      server => Home::Server(server),
   };
   HOMES.with_borrow_mut(|homes| homes.insert(channel, home));
   Some(home)
}

async fn label_for(channel: u64, guild: Option<u64>) -> Option<String> {
   let row = past::first(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   if row.is_empty() {
      return None;
   }
   let name = row.text(0);
   let kind = match row.get(1) {
      Some(Cell::Whole(kind)) => Some(*kind),
      other => {
         other
            .and_then(Cell::text)
            .and_then(|kind| kind.parse().ok())
      },
   };
   Some(match kind {
      Some(1) => "Direct message".to_owned(),
      Some(3) => name.unwrap_or_else(|| "Group DM".to_owned()),
      _ => {
         let name = name.map_or_else(|| "channel".to_owned(), |name| format!("#{name}"));
         let server = match guild {
            Some(guild) => {
               past::first(
                  "SELECT COALESCE(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                      json_extract(CAST(v AS TEXT), '$.name')) \
                      FROM guilds WHERE k = ? LIMIT 1",
                  vec![format!("{guild:020}")],
               )
               .await
               .text(0)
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
         for entry in vault
            .iter_mut()
            .filter(|entry| entry.channel == channel && lacks_label(entry))
         {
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

pub(crate) fn take_entry_out(id: u64) {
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

async fn confirm_wipe() {
   if view::confirm("Really wipe every stored deleted message?").await {
      wipe_all();
   }
}

fn show_count() {
   let count = stored_count();
   app::note(&format!("It kept {count} deleted messages"));
   screen::toast(&format!(
      "It kept {count} deleted {}",
      if count == 1 { "message" } else { "messages" }
   ));
}

struct MessageVault;

#[velacord_sdk::plugin(
   description: "Stores messages deleted around you in a private local database and lets you browse, search and export them from a dedicated panel. Everything stays on your machine.",
   version: "1.2.7",
   author: "Velacord",
   warning: "Saves deleted and edited messages on this PC, from DMs and the servers you pick. Pictures in those chats are downloaded from Discord as they arrive. A link preview picture you open can load from its original site, which then sees your IP address",
   enabled: false,
)]
impl Plugin for MessageVault {
   async fn start() -> Result<(), String> {
      seed_servers();
      set_up_settings();
      OPTIONS.set(load_options());
      view::sync_saving();
      let all = Only::ALL;
      let hooks = vec![
         events::listen_first(HOOK_CREATE, events::Event::MessageCreate, all)?,
         events::listen_first(HOOK_UPDATE, events::Event::MessageUpdate, all)?,
         events::listen_first(ON_DELETE, events::Event::MessageDelete, all)?,
         events::listen_first(HOOK_BULK, events::Event::MessageDeleteBulk, all)?,
      ];
      let history = rest::follow(
         HOOK_HISTORY,
         &Route::to(Endpoint::Messages).only(Method::Get),
      );
      HELD.set(Held {
         _hooks:       hooks,
         _interceptor: Some(history),
      });
      BUTTON.show(true, || {
         Button::new("Message Vault", ButtonLook::Symbol)
            .drawn(VAULT_ICON)
            .into()
      });
      images::start();
      Ok(())
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      match tag {
         HOOK_CREATE | HOOK_UPDATE if is_local_copy(payload) => true,
         HOOK_CREATE => {
            if place_tracked(&options(), payload.channel(), payload.guild())
               && let Some(kept) = kept_from(payload)
            {
               if author_tracked(&options(), &kept) {
                  images::prefetch(&kept);
               }
               remember(kept);
            }
            true
         },
         HOOK_UPDATE => {
            if place_tracked(&options(), payload.channel(), payload.guild()) {
               on_update(payload);
            }
            true
         },
         ON_DELETE => on_delete(payload),
         HOOK_BULK => {
            on_bulk(payload);
            true
         },
         _ => true,
      }
   }

   async fn answered(_tag: u32, request: Request, status: u16, body: &Tree) {
      if status != 200 {
         return;
      }
      let found = body
         .messages()
         .iter()
         .filter_map(|message| kept_from(&message))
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

   async fn later(tag: u32, id: u64) {
      match tag {
         HOOK_FETCH => fetch_deleted(id).await,
         HOOK_LABELS => resolve_labels().await,
         HOOK_IMAGES => images::work().await,
         _ => {},
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      OPTIONS.set(load_options());
      view::sync_saving();
   }

   async fn pressed(key: String) {
      match key.as_str() {
         "open" => view::open_vault(&screen::here()),
         "pickServers" => view::open_servers().await,
         "count" => show_count(),
         "wipe" => confirm_wipe().await,
         _ => {},
      }
   }

   async fn touched(tag: u32, event: Touch, place: Spot) {
      if tag == CHAT_BUTTON {
         if matches!(event, Touch::Pressed) {
            view::open_vault(&place);
         }
         return;
      }
      view::event(tag, event).await;
   }
}
