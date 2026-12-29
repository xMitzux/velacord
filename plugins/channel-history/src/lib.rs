use velacord_sdk::{
   ToJson as _,
   build,
};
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

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Menu,
      On,
      Row,
   },
   options::{
      self,
      Control,
      OptionRow,
   },
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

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
   _mounted: Shown,
   holder:   Node,
   list:     Option<Node>,
   counter:  Node,
   guild:    Option<u64>,
}

#[derive(Default)]
struct Held {
   _hooks:   Vec<Listener>,
   _command: Option<Command>,
   _action:  Option<menus::Entry>,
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
   let days = match options::read(KEEP_DAYS_KEY) {
      options::Value::Number(days) if days.is_finite() => days,
      _ => DEFAULT_KEEP_DAYS,
   };
   days.clamp(1.0, 3650.0) as u64
}

fn with_history<R>(work: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
   HISTORY.with_borrow_mut(|history| {
      let list =
         history.get_or_insert_with(|| store::load::<Vec<Entry>>(HISTORY_KEY).unwrap_or_default());
      work(list)
   })
}

fn prune(history: &mut Vec<Entry>) {
   let oldest = app::clock().saturating_sub(KEEP_DAYS.get() * DAY_MS);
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
   if let Err(err) = store::write(HISTORY_KEY, &json) {
      app::warn(&format!("channel-history: saving: {}", err.name()));
      screen::toast("Couldn't save the channel history");
   }
}

fn save_soon() {
   if UNSAVED.get() >= SAVE_AFTER_CHANGES {
      save_now();
      return;
   }
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   app::sleep(SAVE_DELAY_MS).await;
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
            app::note("channel-history: channel memory is full, new channels are not followed");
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
         let nsfw = present(6)
            .then(|| cell_text(row.get(7)).is_some_and(|nsfw| nsfw == "1" || nsfw == "true"));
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
      app::sleep(0).await;
   }
   app::note(&format!("channel-history: following {learned} channels"));
}

fn snapshot_from(json: &Tree, guild: u64) -> Snapshot {
   let topic = json
      .at("topic")
      .map(|topic| topic_of(&topic.as_text().unwrap_or_default()));
   let slow = json
      .at("rate_limit_per_user")
      .map(|slow| slow.as_id().unwrap_or(0));
   let nsfw = json.at("nsfw").map(|nsfw| nsfw.as_truth().unwrap_or(false));
   let overwrites = json
      .at("permission_overwrites")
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
   if on {
      "on".to_owned()
   } else {
      "off".to_owned()
   }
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
      found.push((
         "Renamed".to_owned(),
         format!("#{}", old.name),
         format!("#{}", new.name),
      ));
   }
   if let (Some(before), Some(after)) = (&old.topic, &new.topic)
      && before.hash != after.hash
   {
      found.push((
         "Topic changed".to_owned(),
         topic_words(before),
         topic_words(after),
      ));
   }
   if let (Some(before), Some(after)) = (old.slow, new.slow)
      && before != after
   {
      found.push((
         "Slow mode changed".to_owned(),
         slow_words(before),
         slow_words(after),
      ));
   }
   if let (Some(before), Some(after)) = (old.nsfw, new.nsfw)
      && before != after
   {
      found.push((
         "Age restriction changed".to_owned(),
         on_off(before),
         on_off(after),
      ));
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
      name:       if new.name.is_empty() {
         old.name.clone()
      } else {
         new.name
      },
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
   let server = server_name(guild)
      .await
      .unwrap_or_else(|| format!("Server {guild}"));
   let at = app::clock();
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

fn kind_words(json: &Tree) -> &'static str {
   match json.id("type") {
      Some(2) => "voice channel",
      Some(4) => "category",
      Some(5) => "announcement channel",
      Some(13) => "stage channel",
      Some(15) => "forum",
      Some(16) => "media channel",
      _ => "text channel",
   }
}

async fn on_event(tag: u32, payload: &Heard) {
   let json = payload;
   let Some(channel) = snowflake(json.at("id")) else {
      return;
   };
   let Some(guild) = snowflake(json.at("guild_id")).or_else(|| payload.guild()) else {
      return;
   };
   if json
      .id("type")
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
   let card = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Small)?;
   build::add(
      &head,
      build::text(&format!("#{}", entry.name), Lettering::Label),
   );
   let color = match entry.change.as_str() {
      "Created" => GREEN,
      "Deleted" => RED,
      "Permission overrides changed" | "Age restriction changed" => YELLOW,
      _ => BLUE,
   };
   build::add(&head, build::badge(&entry.change, color));
   card.put(&head, None);
   let body = match (entry.before.is_empty(), entry.after.is_empty()) {
      (true, _) => entry.after.clone(),
      (_, true) => format!("Was {}", entry.before),
      _ => format!("{} → {}", entry.before, entry.after),
   };
   build::add(&card, build::text(&body, Lettering::Normal));
   build::add(
      &card,
      build::text(
         &format!("{} · {}", stamp(entry.at), entry.server),
         Lettering::Quiet,
      ),
   );
   build::add(&card, build::line());
   Some(card)
}

fn build_list(page: &Page) -> Option<Node> {
   let list = build::column(0, Gap::Small)?;
   let entries = with_history(|history| {
      prune(history);
      history
         .iter()
         .filter(|entry| page.guild.is_none_or(|guild| entry.guild == guild))
         .cloned()
         .collect::<Vec<_>>()
   });
   let _ = page.counter.change(&build::words(
      &match entries.len() {
         0 => "No changes recorded yet".to_owned(),
         count => format!("{} recorded", plural(count, "change", "changes")),
      },
      Lettering::Quiet,
      None,
   ));
   if entries.is_empty() {
      build::add(
         &list,
         build::text(
            "Renamed channels, new topics, slow mode and permission changes show up here as they happen.",
            Lettering::Quiet,
         ),
      );
   }
   for entry in entries.iter().take(LIST_CAP) {
      build::add(&list, entry_node(entry));
   }
   if entries.len() > LIST_CAP {
      build::add(
         &list,
         build::text(&more_line(entries.len() - LIST_CAP), Lettering::Quiet),
      );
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
         page.holder.take(&old);
      }
      page.holder.put(&list, None);
      page.list = Some(list);
   });
}

async fn open_history(guild: Option<u64>) {
   let title = match guild {
      Some(guild) => {
         format!(
            "Channel history in {}",
            server_name(guild)
               .await
               .unwrap_or_else(|| "this server".to_owned())
         )
      },
      None => "Channel history".to_owned(),
   };
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let counter = build::text("", Lettering::Quiet)?;
      let head = build::row(0, Gap::Small)?;
      build::add(
         &head,
         build::stat(
            "Kept for",
            &plural(
               usize::try_from(KEEP_DAYS.get()).unwrap_or(30),
               "day",
               "days",
            ),
            None,
            Some(VIOLET),
         ),
      );
      build::add(
         &head,
         build::button(CLEAR, "Clear history", ButtonLook::Danger),
      );
      root.put(&head, None);
      root.put(&counter, None);
      build::add(
         &root,
         build::colored(
            "Only changes seen while Discord was open are recorded.",
            Lettering::Quiet,
            GREY,
         ),
      );
      let holder = build::scroll()?;
      root.put(&holder, None);
      let mounted = screen::open_page(&title, &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         counter,
         guild,
      };
      let list = build_list(&page)?;
      page.holder.put(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the channel history"),
   }
}

async fn clear_history() {
   let picked = screen::ask(
      Some("Clear the channel history?".to_owned()),
      Some("This deletes every recorded channel change.".to_owned()),
      screen::risky_or_cancel("Clear"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was cleared");
      return;
   }
   with_history(Vec::clear);
   save_now();
   redraw();
   screen::toast("History cleared");
}

fn define_settings() {
   options::show(&[OptionRow {
      key:     KEEP_DAYS_KEY.to_owned(),
      title:   "Keep entries for (days)".to_owned(),
      about:   Some("Older changes are removed from the history".to_owned()),
      control: Control::Number(DEFAULT_KEEP_DAYS),
   }]);
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Channel history".to_owned(),
         icon:   Some(Icon::Named("Clock".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

struct ChannelHistory;

#[velacord_sdk::plugin(
   description: "Keeps a history of renamed, created and deleted channels and of changed topics, slow mode and permissions",
   warning: "Saves channel changes with server and channel names on this PC, for 30 days unless you change it",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ChannelHistory {
   async fn start() -> Result<(), String> {
      define_settings();
      KEEP_DAYS.set(read_keep_days());
      let all = Only::ALL;
      let mut held = Held::default();
      for (hook, event) in [
         (HOOK_CREATE, events::Event::ChannelCreate.name()),
         (HOOK_UPDATE, events::Event::ChannelUpdate.name()),
         (HOOK_DELETE, events::Event::ChannelDelete.name()),
      ] {
         held._hooks.push(
            events::listen(hook, event, all)
               .map_err(|err| format!("{event} is not available: {err:?}"))?,
         );
      }
      match commands::add(
         COMMAND,
         "channelhistory",
         "Show recent channel changes in your servers",
         None,
         &Form::Words,
      ) {
         Ok(command) => held._command = Some(command),
         Err(err) => app::note(&format!("channel-history: no command: {}", err.name())),
      }
      let entry = menu_row();
      let action = match menus::add(MENU, On::Guild, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(MENU, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      };
      match action {
         Ok(action) => held._action = Some(action),
         Err(err) => {
            app::note(&format!(
               "channel-history: no server menu row: {}",
               err.name()
            ))
         },
      }
      HELD.set(held);
      app::later(HOOK_LEARN, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      match tag {
         HOOK_LEARN => learn_from_cache().await,
         HOOK_SAVE => save_later().await,
         _ => {},
      }
   }

   async fn heard(tag: u32, payload: &Heard) {
      on_event(tag, payload).await;
   }

   async fn changed(key: String, _value: options::Value) {
      if key == KEEP_DAYS_KEY {
         KEEP_DAYS.set(read_keep_days());
         save_now();
         redraw();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_history(None).await;
      commands::Answer::Nothing
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open_history(Some(id)).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      open_history(message.guild()).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (CLEAR, Touch::Pressed) => clear_history().await,
         _ => {},
      }
   }
}
