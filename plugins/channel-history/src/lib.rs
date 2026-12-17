mod kit;
mod shared;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      hash_map::DefaultHasher,
   },
   hash::{
      Hash,
      Hasher,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      Value as SettingValue,
      define,
      get,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      UiError,
      add_menu_action,
      add_message_action,
      choose,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

use crate::shared::{
   BLUE,
   DAY_MS,
   GREEN,
   GREY,
   LIST_CAP,
   RED,
   VIOLET,
   YELLOW,
   cell_text,
   more_line,
   plural,
   rows,
   server_name,
   shorten,
   snowflake,
   stamp,
   word,
};

const HISTORY_KEY: &str = "history";
const KEEP_DAYS_KEY: &str = "keepDays";
const DEFAULT_KEEP_DAYS: f64 = 30.0;
const MOST_ENTRIES: usize = 500;
const MOST_SNAPSHOTS: usize = 30_000;
const LEARN_CHUNK: u32 = 500;
const SAVE_DELAY_MS: u32 = 30_000;
const SAVE_AFTER_CHANGES: usize = 25;
const TOPIC_KEPT: usize = 160;
const FIRST_SERVER_KEY: &str = "00000000000000000001";

const HOOK_CREATE: u32 = 1;
const HOOK_UPDATE: u32 = 2;
const HOOK_DELETE: u32 = 3;
const HOOK_LEARN: u32 = 4;
const HOOK_SAVE: u32 = 5;
const COMMAND: u32 = 6;
const MENU: u32 = 7;
const PAGE_ROOT: u32 = 10;
const CLEAR: u32 = 11;

const SKIPPED_KINDS: [u64; 5] = [1, 3, 10, 11, 12];

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   at:      u64,
   guild:   u64,
   server:  String,
   channel: u64,
   name:    String,
   change:  String,
   before:  String,
   after:   String,
}

#[derive(Clone, PartialEq, Eq)]
struct Topic {
   hash:  u64,
   short: String,
}

#[derive(Clone)]
struct Snapshot {
   guild:      u64,
   name:       String,
   topic:      Option<Topic>,
   slow:       Option<u64>,
   nsfw:       Option<bool>,
   overwrites: Option<usize>,
}

struct Page {
   _mounted: Mounted,
   holder:   Node,
   list:     Option<Node>,
   counter:  Node,
   guild:    Option<u64>,
}

#[derive(Default)]
struct Held {
   _hooks:   Vec<Subscription>,
   _command: Option<Command>,
   _action:  Option<Action>,
}

thread_local! {
   static SNAPSHOTS: RefCell<HashMap<u64, Snapshot>> = RefCell::default();
   static FULL_WARNED: Flag<bool> = const { Flag::new(false) };
   static HISTORY: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
   static UNSAVED: Flag<usize> = const { Flag::new(0) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static KEEP_DAYS: Flag<u64> = const { Flag::new(30) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Held> = RefCell::default();
}

fn topic_of(text: &str) -> Topic {
   let mut hasher = DefaultHasher::new();
   text.hash(&mut hasher);
   Topic {
      hash:  hasher.finish(),
      short: shorten(text, TOPIC_KEPT),
   }
}

fn read_keep_days() -> u64 {
   let days = match get(KEEP_DAYS_KEY) {
      SettingValue::Number(days) if days.is_finite() => days,
      _ => DEFAULT_KEEP_DAYS,
   };
   days.clamp(1.0, 3650.0) as u64
}

fn with_history<R>(work: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
   HISTORY.with_borrow_mut(|history| {
      let list = history.get_or_insert_with(|| {
         storage::get(HISTORY_KEY)
            .and_then(|text| Vec::<Entry>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn prune(history: &mut Vec<Entry>) {
   let oldest = now().saturating_sub(KEEP_DAYS.get() * DAY_MS);
   history.retain(|entry| entry.at >= oldest);
   history.sort_by_key(|entry| std::cmp::Reverse(entry.at));
   history.truncate(MOST_ENTRIES);
}

fn save_now() {
   UNSAVED.set(0);
   let json = with_history(|history| {
      prune(history);
      history.to_json()
   });
   if let Err(err) = storage::set(HISTORY_KEY, &json) {
      write(Level::Warn, &format!("channel-history: saving: {}", err.name()));
      toast("Couldn't save the channel history");
   }
}

fn save_soon() {
   if UNSAVED.get() >= SAVE_AFTER_CHANGES {
      save_now();
      return;
   }
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   sleep(SAVE_DELAY_MS).await;
   SAVING.set(false);
   if UNSAVED.get() > 0 {
      save_now();
   }
}

fn remember(channel: u64, snapshot: Snapshot, only_if_new: bool) {
   SNAPSHOTS.with_borrow_mut(|known| {
      if known.contains_key(&channel) {
         if !only_if_new {
            known.insert(channel, snapshot);
         }
         return;
      }
      if known.len() >= MOST_SNAPSHOTS {
         if !FULL_WARNED.replace(true) {
            write(Level::Info, "channel-history: channel memory is full, new channels are not followed");
         }
         return;
      }
      known.insert(channel, snapshot);
   });
}

async fn learn_from_cache() {
   let mut cursor = FIRST_SERVER_KEY.to_owned();
   let mut learned = 0usize;
   loop {
      let found = rows(
         "SELECT k, json_extract(t, '$.name'), COALESCE(json_type(t, '$.topic'), 'text'), \
          COALESCE(json_extract(t, '$.topic'), \
          (SELECT json_extract(CAST(s.v AS TEXT), '$') FROM channel_topics s WHERE s.k = c.k)), \
          json_type(t, '$.rate_limit_per_user'), json_extract(t, '$.rate_limit_per_user'), \
          json_type(t, '$.nsfw'), json_extract(t, '$.nsfw'), \
          json_array_length(t, '$.permission_overwrites'), json_extract(t, '$.type') \
          FROM (SELECT k, CAST(v AS TEXT) AS t FROM channels WHERE k > ? ORDER BY k LIMIT ?) c",
         vec![cursor.clone(), LEARN_CHUNK.to_string()],
      )
      .await;
      let Some(last) = found.last().and_then(|row| cell_text(row.first())) else {
         break;
      };
      for row in &found {
         let Some((guild, channel)) = cell_text(row.first()).and_then(|key| {
            let (guild, channel) = key.split_once(':')?;
            Some((guild.parse::<u64>().ok()?, channel.parse::<u64>().ok()?))
         }) else {
            continue;
         };
         let kind = cell_text(row.get(9)).and_then(|kind| kind.parse::<u64>().ok());
         if guild == 0 || kind.is_some_and(|kind| SKIPPED_KINDS.contains(&kind)) {
            continue;
         }
         let present = |index: usize| cell_text(row.get(index)).is_some();
         let topic = present(2).then(|| topic_of(&cell_text(row.get(3)).unwrap_or_default()));
         let slow = present(4).then(|| {
            cell_text(row.get(5))
               .and_then(|slow| slow.parse::<u64>().ok())
               .unwrap_or(0)
         });
         let nsfw = present(6).then(|| cell_text(row.get(7)).is_some_and(|nsfw| nsfw == "1" || nsfw == "true"));
         let overwrites = cell_text(row.get(8)).and_then(|count| count.parse::<usize>().ok());
         remember(
            channel,
            Snapshot {
               guild,
               name: cell_text(row.get(1)).unwrap_or_default(),
               topic,
               slow,
               nsfw,
               overwrites,
            },
            true,
         );
         learned += 1;
      }
      if found.len() < LEARN_CHUNK as usize {
         break;
      }
      cursor = last;
      sleep(0).await;
   }
   write(Level::Info, &format!("channel-history: following {learned} channels"));
}

fn snapshot_from(json: &Value, guild: u64) -> Snapshot {
   let topic = json.get("topic").map(|topic| topic_of(&topic.text().unwrap_or_default()));
   let slow = json
      .get("rate_limit_per_user")
      .map(|slow| slow.unsigned().unwrap_or(0));
   let nsfw = json.get("nsfw").map(|nsfw| nsfw.boolean().unwrap_or(false));
   let overwrites = json
      .get("permission_overwrites")
      .map(|list| list.items().len());
   Snapshot {
      guild,
      name: word(json, "name").unwrap_or_default(),
      topic,
      slow,
      nsfw,
      overwrites,
   }
}

fn slow_words(seconds: u64) -> String {
   match seconds {
      0 => "off".to_owned(),
      1..60 => format!("{seconds} s"),
      60..3600 => format!("{} min", seconds / 60),
      _ => format!("{} h", seconds / 3600),
   }
}

fn on_off(on: bool) -> String {
   if on { "on".to_owned() } else { "off".to_owned() }
}

fn topic_words(topic: &Topic) -> String {
   if topic.short.is_empty() {
      "(no topic)".to_owned()
   } else {
      topic.short.clone()
   }
}

fn differences(old: &Snapshot, new: &Snapshot) -> Vec<(String, String, String)> {
   let mut found = Vec::new();
   if !old.name.is_empty() && !new.name.is_empty() && old.name != new.name {
      found.push(("Renamed".to_owned(), format!("#{}", old.name), format!("#{}", new.name)));
   }
   if let (Some(before), Some(after)) = (&old.topic, &new.topic)
      && before.hash != after.hash
   {
      found.push(("Topic changed".to_owned(), topic_words(before), topic_words(after)));
   }
   if let (Some(before), Some(after)) = (old.slow, new.slow)
      && before != after
   {
      found.push(("Slow mode changed".to_owned(), slow_words(before), slow_words(after)));
   }
   if let (Some(before), Some(after)) = (old.nsfw, new.nsfw)
      && before != after
   {
      found.push(("Age restriction changed".to_owned(), on_off(before), on_off(after)));
   }
   if let (Some(before), Some(after)) = (old.overwrites, new.overwrites)
      && before != after
   {
      found.push((
         "Permission overrides changed".to_owned(),
         plural(before, "override", "overrides"),
         plural(after, "override", "overrides"),
      ));
   }
   found
}

fn merged(old: &Snapshot, new: Snapshot) -> Snapshot {
   Snapshot {
      guild:      new.guild,
      name:       if new.name.is_empty() { old.name.clone() } else { new.name },
      topic:      new.topic.or_else(|| old.topic.clone()),
      slow:       new.slow.or(old.slow),
      nsfw:       new.nsfw.or(old.nsfw),
      overwrites: new.overwrites.or(old.overwrites),
   }
}

async fn record(guild: u64, channel: u64, name: &str, changes: Vec<(String, String, String)>) {
   if changes.is_empty() {
      return;
   }
   let server = server_name(guild).await.unwrap_or_else(|| format!("Server {guild}"));
   let at = now();
   let count = changes.len();
   with_history(|history| {
      for (change, before, after) in changes {
         history.insert(0, Entry {
            at,
            guild,
            server: server.clone(),
            channel,
            name: name.to_owned(),
            change,
            before,
            after,
         });
      }
      history.truncate(MOST_ENTRIES);
   });
   UNSAVED.set(UNSAVED.get() + count);
   save_soon();
   redraw();
}

fn kind_words(json: &Value) -> &'static str {
   match json.get("type").and_then(|kind| kind.unsigned()) {
      Some(2) => "voice channel",
      Some(4) => "category",
      Some(5) => "announcement channel",
      Some(13) => "stage channel",
      Some(15) => "forum",
      Some(16) => "media channel",
      _ => "text channel",
   }
}

async fn on_event(tag: u32, payload: &Payload) {
   let json = payload.json();
   let Some(channel) = snowflake(json.get("id")) else {
      return;
   };
   let Some(guild) = snowflake(json.get("guild_id")).or_else(|| payload.guild()) else {
      return;
   };
   if json
      .get("type")
      .and_then(|kind| kind.unsigned())
      .is_some_and(|kind| SKIPPED_KINDS.contains(&kind))
   {
      return;
   }
   let fresh = snapshot_from(&json, guild);
   match tag {
      HOOK_CREATE => {
         let name = fresh.name.clone();
         let kind = kind_words(&json);
         remember(channel, fresh, false);
         record(guild, channel, &name, vec![(
            "Created".to_owned(),
            String::new(),
            format!("New {kind} #{name}"),
         )])
         .await;
      },
      HOOK_DELETE => {
         let old = SNAPSHOTS.with_borrow_mut(|known| known.remove(&channel));
         let name = old
            .map(|old| old.name)
            .filter(|name| !name.is_empty())
            .unwrap_or(fresh.name);
         record(guild, channel, &name, vec![(
            "Deleted".to_owned(),
            format!("#{name}"),
            String::new(),
         )])
         .await;
      },
      _ => {
         let old = SNAPSHOTS.with_borrow(|known| known.get(&channel).cloned());
         match old {
            Some(old) => {
               let changes = differences(&old, &fresh);
               let combined = merged(&old, fresh);
               let name = combined.name.clone();
               remember(channel, combined, false);
               record(guild, channel, &name, changes).await;
            },
            None => remember(channel, fresh, false),
         }
      },
   }
}

fn entry_node(entry: &Entry) -> Option<Node> {
   let card = kit::column(0, Space::Xs)?;
   let head = kit::row(0, Space::Sm)?;
   kit::add(&head, kit::text(&format!("#{}", entry.name), TextStyle::Label));
   let color = match entry.change.as_str() {
      "Created" => GREEN,
      "Deleted" => RED,
      "Permission overrides changed" | "Age restriction changed" => YELLOW,
      _ => BLUE,
   };
   kit::add(&head, kit::badge(&entry.change, color));
   card.insert(&head, None);
   let body = match (entry.before.is_empty(), entry.after.is_empty()) {
      (true, _) => entry.after.clone(),
      (_, true) => format!("Was {}", entry.before),
      _ => format!("{} → {}", entry.before, entry.after),
   };
   kit::add(&card, kit::text(&body, TextStyle::Body));
   kit::add(
      &card,
      kit::text(&format!("{} · {}", stamp(entry.at), entry.server), TextStyle::Muted),
   );
   kit::add(&card, kit::divider());
   Some(card)
}

fn build_list(page: &Page) -> Option<Node> {
   let list = kit::column(0, Space::Sm)?;
   let entries = with_history(|history| {
      prune(history);
      history
         .iter()
         .filter(|entry| page.guild.is_none_or(|guild| entry.guild == guild))
         .cloned()
         .collect::<Vec<_>>()
   });
   let _ = page.counter.update(&kit::line(
      &match entries.len() {
         0 => "No changes recorded yet".to_owned(),
         count => format!("{} recorded", plural(count, "change", "changes")),
      },
      TextStyle::Muted,
      None,
   ));
   if entries.is_empty() {
      kit::add(
         &list,
         kit::text(
            "Renamed channels, new topics, slow mode and permission changes show up here as they happen.",
            TextStyle::Muted,
         ),
      );
   }
   for entry in entries.iter().take(LIST_CAP) {
      kit::add(&list, entry_node(entry));
   }
   if entries.len() > LIST_CAP {
      kit::add(&list, kit::text(&more_line(entries.len() - LIST_CAP), TextStyle::Muted));
   }
   Some(list)
}

fn redraw() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(list) = build_list(page) else {
         return;
      };
      if let Some(old) = page.list.take() {
         page.holder.remove(&old);
      }
      page.holder.insert(&list, None);
      page.list = Some(list);
   });
}

async fn open_history(guild: Option<u64>) {
   let title = match guild {
      Some(guild) => {
         format!(
            "Channel history in {}",
            server_name(guild).await.unwrap_or_else(|| "this server".to_owned())
         )
      },
      None => "Channel history".to_owned(),
   };
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let counter = kit::text("", TextStyle::Muted)?;
      let head = kit::row(0, Space::Sm)?;
      kit::add(
         &head,
         kit::stat(
            "Kept for",
            &plural(usize::try_from(KEEP_DAYS.get()).unwrap_or(30), "day", "days"),
            None,
            Some(VIOLET),
         ),
      );
      kit::add(&head, kit::button(CLEAR, "Clear history", ButtonStyle::Danger));
      root.insert(&head, None);
      root.insert(&counter, None);
      kit::add(
         &root,
         kit::tinted(
            "Only changes seen while Discord was open are recorded.",
            TextStyle::Muted,
            GREY,
         ),
      );
      let holder = kit::scroll()?;
      root.insert(&holder, None);
      let mounted = open_page(&title, &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         counter,
         guild,
      };
      let list = build_list(&page)?;
      page.holder.insert(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the channel history"),
   }
}

async fn clear_history() {
   let picked = choose(
      Some("Clear the channel history?".to_owned()),
      Some("This deletes every recorded channel change.".to_owned()),
      vec![
         Choice {
            label:  "Clear".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      toast("Nothing was cleared");
      return;
   }
   with_history(Vec::clear);
   save_now();
   redraw();
   toast("History cleared");
}

fn define_settings() {
   define(&[Spec {
      key:         KEEP_DAYS_KEY.to_owned(),
      title:       "Keep entries for (days)".to_owned(),
      description: Some("Older changes are removed from the history".to_owned()),
      kind:        Kind::Number(DEFAULT_KEEP_DAYS),
   }]);
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Channel history".to_owned(),
         icon:   Some(Icon::Mana("Clock".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

struct ChannelHistory;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Keeps a history of renamed, created and deleted channels and of changed topics, slow mode and permissions",
   warning: "Saves channel changes with server and channel names on this PC, for 30 days unless you change it",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ChannelHistory {
   async fn init() -> Result<(), String> {
      define_settings();
      KEEP_DAYS.set(read_keep_days());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut held = Held::default();
      for (hook, event) in [
         (HOOK_CREATE, GatewayEvent::ChannelCreate.name()),
         (HOOK_UPDATE, GatewayEvent::ChannelUpdate.name()),
         (HOOK_DELETE, GatewayEvent::ChannelDelete.name()),
      ] {
         held._hooks.push(
            subscribe(hook, event, all).map_err(|err| format!("{event} is not available: {err:?}"))?,
         );
      }
      match register(COMMAND, "channelhistory", "Show recent channel changes in your servers", None) {
         Ok(command) => held._command = Some(command),
         Err(err) => write(Level::Info, &format!("channel-history: no command: {}", err.name())),
      }
      let entry = menu_row();
      let action = match add_menu_action(MENU, MenuTarget::Guild, &entry) {
         Err(UiError::NotOnThisPlatform) => {
            add_message_action(MENU, &MenuAction {
               conditional: true,
               ..entry
            })
         },
         placed => placed,
      };
      match action {
         Ok(action) => held._action = Some(action),
         Err(err) => write(Level::Info, &format!("channel-history: no server menu row: {}", err.name())),
      }
      HELD.set(held);
      defer(HOOK_LEARN, 0);
      Ok(())
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         HOOK_LEARN => learn_from_cache().await,
         HOOK_SAVE => save_later().await,
         _ => {},
      }
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      on_event(tag, payload).await;
   }

   async fn setting_changed(key: String, _value: SettingValue) {
      if key == KEEP_DAYS_KEY {
         KEEP_DAYS.set(read_keep_days());
         save_now();
         redraw();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_history(None).await;
      Outcome::None
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open_history(Some(id)).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      open_history(message.guild()).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (CLEAR, Event::Press) => clear_history().await,
         _ => {},
      }
   }
}
