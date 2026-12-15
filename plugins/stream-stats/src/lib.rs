mod clock;
mod kit;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      BTreeSet,
      HashMap,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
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
      define,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      ButtonStyle,
      Choice,
      Mounted,
      Node,
      Space,
      TextStyle,
      choose,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const STREAMS_KEY: &str = "streams";
const RUNNING_KEY: &str = "running";
const STREAM_CREATE: &str = "STREAM_CREATE";
const STREAM_UPDATE: &str = "STREAM_UPDATE";
const STREAM_DELETE: &str = "STREAM_DELETE";
const STREAM_LIMIT: usize = 50;
const VIEWER_LIMIT: usize = 200;
const SHOWN_VIEWERS: usize = 5;
const TICK_MS: u32 = 60_000;
const STALE_MS: u64 = 180_000;
const SAVE_DELAY_MS: u32 = 5000;

const HOOK_STREAM: u32 = 1;
const HOOK_READY: u32 = 2;
const HOOK_SAVE: u32 = 3;
const HOOK_TICK: u32 = 4;
const PAGE_ROOT: u32 = 10;
const WIPE: u32 = 11;

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF0_B232;
const RED: u32 = 0xED_4245;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Viewer {
   user:  u64,
   #[json(default)]
   name:  String,
   ms:    u64,
   #[json(default)]
   since: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stream {
   key:       String,
   #[json(default)]
   guild:     u64,
   #[json(default)]
   channel:   u64,
   start:     u64,
   end:       u64,
   #[json(default)]
   last_seen: u64,
   peak:      u64,
   viewers:   Vec<Viewer>,
}

impl Stream {
   fn close_viewers(&mut self, at: u64) {
      for viewer in &mut self.viewers {
         if viewer.since != 0 {
            viewer.ms += at.saturating_sub(viewer.since);
            viewer.since = 0;
         }
      }
   }

   fn watch_ms(&self, viewer: &Viewer, at: u64) -> u64 {
      if viewer.since == 0 || self.end != 0 {
         viewer.ms
      } else {
         viewer.ms + at.saturating_sub(viewer.since)
      }
   }

   fn length(&self, at: u64) -> u64 {
      let end = if self.end == 0 { at } else { self.end };
      end.saturating_sub(self.start)
   }
}

struct Page {
   _mounted: Mounted,
   body:     Node,
   content:  Option<Node>,
}

#[derive(Default)]
struct State {
   hooks: Vec<Subscription>,
   names: HashMap<u64, String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static STREAMS: RefCell<Option<Vec<Stream>>> = const { RefCell::new(None) };
   static RUNNING: RefCell<Option<Vec<Stream>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn define_settings() {
   let button = |key: &str, title: &str| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: None,
         kind:        Kind::Button(None),
      }
   };
   define(&[button("open", "Open stream stats"), button("wipe", "Delete all stream stats")]);
}

fn with_streams<R>(work: impl FnOnce(&mut Vec<Stream>) -> R) -> R {
   STREAMS.with_borrow_mut(|streams| {
      let list = streams.get_or_insert_with(|| {
         storage::get(STREAMS_KEY)
            .and_then(|text| Vec::<Stream>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn with_running<R>(work: impl FnOnce(&mut Vec<Stream>) -> R) -> R {
   RUNNING.with_borrow_mut(|running| {
      let list = running.get_or_insert_with(|| {
         storage::get(RUNNING_KEY)
            .and_then(|text| Vec::<Stream>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   sleep(SAVE_DELAY_MS).await;
   SAVING.set(false);
   save_now();
}

fn save_now() {
   let streams = with_streams(|streams| {
      if streams.len() > STREAM_LIMIT {
         let extra = streams.len() - STREAM_LIMIT;
         streams.drain(..extra);
      }
      streams.to_json()
   });
   let running = with_running(|running| running.to_json());
   for (key, json) in [(STREAMS_KEY, streams), (RUNNING_KEY, running)] {
      if let Err(err) = storage::set(key, &json) {
         write(Level::Warn, &format!("saving {key}: {}", err.name()));
         toast("Couldn't save stream stats");
         return;
      }
   }
}

fn parts(key: &str) -> Option<(u64, u64, u64)> {
   let pieces = key.split(':').collect::<Vec<_>>();
   match pieces.as_slice() {
      ["guild", guild, channel, user] => {
         Some((guild.parse().ok()?, channel.parse().ok()?, user.parse().ok()?))
      },
      ["call", channel, user] => Some((0, channel.parse().ok()?, user.parse().ok()?)),
      _ => None,
   }
}

fn finish(mut stream: Stream, end: u64) {
   stream.end = end.max(stream.start);
   stream.close_viewers(stream.end);
   stream
      .viewers
      .sort_by_key(|viewer| std::cmp::Reverse(viewer.ms));
   with_streams(|streams| {
      streams.push(stream);
      if streams.len() > STREAM_LIMIT {
         let extra = streams.len() - STREAM_LIMIT;
         streams.drain(..extra);
      }
   });
}

fn finish_all(at: Option<u64>) {
   let ended = with_running(std::mem::take);
   if ended.is_empty() {
      return;
   }
   for stream in ended {
      let end = at.unwrap_or(stream.last_seen).max(stream.start);
      finish(stream, end);
   }
   save_soon();
   refresh_page();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn learn_names(ids: &BTreeSet<u64>) {
   let missing = STATE.with_borrow(|state| {
      ids.iter()
         .copied()
         .filter(|id| !state.names.contains_key(id))
         .collect::<Vec<_>>()
   });
   if missing.is_empty() {
      return;
   }
   let marks = vec!["?"; missing.len()].join(",");
   let query = format!(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k IN ({marks})"
   );
   let keys = missing.iter().map(|id| format!("{id:020}")).collect();
   let rows = match sql(query, keys).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("reading viewer names: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?.parse::<u64>().ok()?;
         let name = cell_text(row.get(1)).or_else(|| cell_text(row.get(2)))?;
         Some((id, name))
      })
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.names.extend(found));
}

fn update(key: &str, watching: &BTreeSet<u64>) {
   let at = now();
   let names = STATE.with_borrow(|state| state.names.clone());
   let stale = with_running(|running| {
      let mut stale = Vec::new();
      let mut index = 0;
      while index < running.len() {
         if running[index].key == key && at.saturating_sub(running[index].last_seen) > STALE_MS {
            stale.push(running.remove(index));
         } else {
            index += 1;
         }
      }
      stale
   });
   for stream in stale {
      let end = stream.last_seen;
      finish(stream, end);
   }
   with_running(|running| {
      let at_index = match running.iter().position(|stream| stream.key == key) {
         Some(found) => found,
         None => {
            let (guild, channel, _) = parts(key).unwrap_or_default();
            running.push(Stream {
               key: key.to_owned(),
               guild,
               channel,
               start: at,
               last_seen: at,
               ..Stream::default()
            });
            running.len() - 1
         },
      };
      let stream = &mut running[at_index];
      stream.last_seen = at;
      for viewer in &mut stream.viewers {
         let present = watching.contains(&viewer.user);
         if present && viewer.since == 0 {
            viewer.since = at;
         } else if !present && viewer.since != 0 {
            viewer.ms += at.saturating_sub(viewer.since);
            viewer.since = 0;
         }
         if let Some(name) = names.get(&viewer.user) {
            viewer.name.clone_from(name);
         }
      }
      for user in watching {
         if stream.viewers.iter().any(|viewer| viewer.user == *user) {
            continue;
         }
         if stream.viewers.len() >= VIEWER_LIMIT {
            break;
         }
         stream.viewers.push(Viewer {
            user:  *user,
            name:  names.get(user).cloned().unwrap_or_default(),
            ms:    0,
            since: at,
         });
      }
      stream.peak = stream.peak.max(watching.len() as u64);
   });
   save_soon();
   refresh_page();
}

fn end_stream(key: &str) {
   let at = now();
   let ended = with_running(|running| {
      running
         .iter()
         .position(|stream| stream.key == key)
         .map(|index| running.remove(index))
   });
   if let Some(stream) = ended {
      let end = if at.saturating_sub(stream.last_seen) > STALE_MS {
         stream.last_seen
      } else {
         at
      };
      finish(stream, end);
      save_soon();
      refresh_page();
   }
}

fn tick() {
   let at = now();
   let touched = with_running(|running| {
      for stream in running.iter_mut() {
         if at.saturating_sub(stream.last_seen) <= STALE_MS {
            stream.last_seen = at;
         }
      }
      !running.is_empty()
   });
   if touched {
      save_soon();
   }
}

fn viewers_in(json: &Value) -> BTreeSet<u64> {
   let me = current_user();
   json
      .get("viewer_ids")
      .map(|list| {
         list
            .items()
            .into_iter()
            .filter_map(|id| id.unsigned())
            .filter(|id| Some(*id) != me)
            .collect()
      })
      .unwrap_or_default()
}

fn mine(key: &str) -> bool {
   let Some(me) = current_user() else {
      return false;
   };
   key.rsplit(':').next().and_then(|user| user.parse::<u64>().ok()) == Some(me)
}

async fn place_name(stream: &Stream) -> String {
   if stream.channel == 0 {
      return "A stream".to_owned();
   }
   let row = match sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{:020}", stream.channel)],
   )
   .await
   {
      Ok(rows) => rows.rows.into_iter().next().unwrap_or_default(),
      Err(_) => Vec::new(),
   };
   match cell_text(row.first()) {
      Some(name) => format!("In {name}"),
      None if stream.guild == 0 => "In a call".to_owned(),
      None => "In a voice channel".to_owned(),
   }
}

fn plural(count: u64, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

async fn content_node() -> Option<Node> {
   let at = now();
   let mut all = with_streams(|streams| streams.clone());
   let live = with_running(|running| running.clone());
   all.extend(live.iter().cloned());
   let column = kit::column(0, Space::Md)?;
   let total_ms = all.iter().map(|stream| stream.length(at)).sum::<u64>();
   let average_peak = if all.is_empty() {
      0
   } else {
      let sum = all.iter().map(|stream| stream.peak).sum::<u64>();
      (sum * 10 / all.len() as u64 + 5) / 10
   };
   let mut loyalty: HashMap<u64, (String, u64, u64)> = HashMap::new();
   for stream in &all {
      for viewer in &stream.viewers {
         let entry = loyalty.entry(viewer.user).or_insert_with(|| (viewer.name.clone(), 0, 0));
         if entry.0.is_empty() {
            entry.0.clone_from(&viewer.name);
         }
         entry.1 += stream.watch_ms(viewer, at);
         entry.2 += 1;
      }
   }
   let loyal = loyalty
      .iter()
      .max_by_key(|(user, (_, ms, count))| (*ms, *count, std::cmp::Reverse(**user)))
      .map(|(user, (name, ms, count))| (*user, name.clone(), *ms, *count));
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(
      &tiles,
      kit::stat(
         "Streams",
         &all.len().to_string(),
         Some(if live.is_empty() { "last 50 are kept" } else { "one is live now" }),
         Some(VIOLET),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Time streamed",
         &if total_ms == 0 { "\u{2014}".to_owned() } else { clock::span(total_ms) },
         None,
         Some(BLUE),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Average peak",
         &plural(average_peak, "viewer", "viewers"),
         Some("most people watching at once"),
         Some(GREEN),
      ),
   );
   let (loyal_name, loyal_hint) = match &loyal {
      Some((user, name, ms, count)) => {
         let name = if name.is_empty() {
            STATE
               .with_borrow(|state| state.names.get(user).cloned())
               .unwrap_or_else(|| "Someone".to_owned())
         } else {
            name.clone()
         };
         (name, Some(format!("watched {} over {}", clock::span(*ms), plural(*count, "stream", "streams"))))
      },
      None => ("\u{2014}".to_owned(), Some("nobody watched yet".to_owned())),
   };
   kit::add(
      &tiles,
      kit::stat("Most loyal viewer", &loyal_name, loyal_hint.as_deref(), Some(GOLD)),
   );
   column.insert(&tiles, None);
   kit::add(
      &column,
      kit::text(
         "Counts only while your Discord is open. A stream that was already running when the plugin started counts from that moment.",
         TextStyle::Muted,
      ),
   );
   if all.is_empty() {
      kit::add(
         &column,
         kit::text(
            "No streams yet. Share your screen in a voice channel or call and the stats show up here.",
            TextStyle::Muted,
         ),
      );
   }
   all.sort_by_key(|stream| std::cmp::Reverse(stream.start));
   for stream in &all {
      let running = stream.end == 0;
      let title = format!("{} \u{b7} {}", clock::stamp(stream.start), place_name(stream).await);
      let Some(card) = kit::card(Some(&title), Some(if running { RED } else { VIOLET })) else {
         continue;
      };
      let summary = format!(
         "{} {} \u{b7} peak {} \u{b7} {}",
         if running { "Live for" } else { "Lasted" },
         clock::span(stream.length(at)),
         plural(stream.peak, "viewer", "viewers"),
         plural(stream.viewers.len() as u64, "different viewer", "different viewers"),
      );
      kit::add(&card, kit::text(&summary, TextStyle::Body));
      let mut viewers = stream
         .viewers
         .iter()
         .map(|viewer| (viewer, stream.watch_ms(viewer, at)))
         .collect::<Vec<_>>();
      viewers.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
      if !viewers.is_empty() {
         let shown = viewers
            .iter()
            .take(SHOWN_VIEWERS)
            .map(|(viewer, ms)| {
               let name = if viewer.name.is_empty() {
                  STATE
                     .with_borrow(|state| state.names.get(&viewer.user).cloned())
                     .unwrap_or_else(|| "Someone".to_owned())
               } else {
                  viewer.name.clone()
               };
               format!("{name} {}", clock::span(*ms))
            })
            .collect::<Vec<_>>()
            .join(", ");
         let more = viewers.len().saturating_sub(SHOWN_VIEWERS);
         let line = if more > 0 {
            format!("Watched by {shown} and {more} more")
         } else {
            format!("Watched by {shown}")
         };
         kit::add(&card, kit::text(&line, TextStyle::Muted));
      }
      column.insert(&card, None);
   }
   kit::add(&column, kit::divider());
   kit::add(&column, kit::button(WIPE, "Delete all stream stats", ButtonStyle::Danger));
   Some(column)
}

fn refresh_page() {
   if PAGE.with_borrow(Option::is_some) {
      defer(PAGE_ROOT, 0);
   }
}

async fn redraw() {
   let Some(fresh) = content_node().await else {
      return;
   };
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.remove(&old);
      }
      page.body.insert(&fresh, None);
      page.content = Some(fresh);
   });
}

async fn open_stats() {
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_page("Stream stats", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         redraw().await;
      },
      None => toast("Couldn't open stream stats"),
   }
}

async fn wipe_all() {
   let picked = choose(
      Some("Delete all stream stats?".to_owned()),
      Some("This deletes every saved stream and all viewer times.".to_owned()),
      vec![
         Choice {
            label:  "Delete".to_owned(),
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
      toast("Nothing was deleted");
      return;
   }
   with_streams(Vec::clear);
   save_now();
   redraw().await;
   toast("All stream stats deleted");
}

struct StreamStats;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Keeps stats for your streams: how long they ran, how many people watched and who watched the longest",
   warning: "Saves who watched your streams and for how long on this PC",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for StreamStats {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in [STREAM_CREATE, STREAM_UPDATE, STREAM_DELETE] {
         match subscribe(HOOK_STREAM, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Warn, &format!("{event} is not tracked: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord build doesn't share stream events".to_owned());
      }
      if let Ok(ready) = subscribe(HOOK_READY, GatewayEvent::Ready.name(), all) {
         hooks.push(ready);
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      let at = now();
      let stale = with_running(|running| {
         running.iter().any(|stream| at.saturating_sub(stream.last_seen) > STALE_MS)
      });
      if stale {
         let (old, fresh): (Vec<_>, Vec<_>) = with_running(std::mem::take)
            .into_iter()
            .partition(|stream| at.saturating_sub(stream.last_seen) > STALE_MS);
         with_running(|running| *running = fresh);
         for stream in old {
            let end = stream.last_seen;
            finish(stream, end);
         }
         save_soon();
      }
      defer(HOOK_TICK, 0);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      if tag == HOOK_READY {
         finish_all(None);
         return;
      }
      let json = payload.json();
      let Some(key) = json.get("stream_key").and_then(|key| key.text()) else {
         return;
      };
      if !mine(&key) {
         return;
      }
      if payload.event() == STREAM_DELETE {
         end_stream(&key);
         return;
      }
      let watching = viewers_in(&json);
      learn_names(&watching).await;
      update(&key, &watching);
   }

   async fn account_switched(_user: u64) {
      finish_all(None);
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => save_later().await,
         HOOK_TICK => {
            loop {
               sleep(TICK_MS).await;
               tick();
            }
         },
         PAGE_ROOT => redraw().await,
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => open_stats().await,
         "wipe" => wipe_all().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (WIPE, Event::Press) => wipe_all().await,
         _ => {},
      }
   }
}
