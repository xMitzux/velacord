mod clock;
mod kit;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::{
   gateway_send_handler::Verdict,
   ui_handler::Event,
};
use velacord::plugin::{
   discord::get as discord_get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   gateway_send::{
      SendHook,
      intercept,
   },
   host::{
      defer,
      now,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      define,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      Dialog,
      DialogSize,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   Event as GatewayEvent,
   SendOp,
};

const HOOK_READY: u32 = 1;
const HOOK_SESSIONS: u32 = 2;
const HOOK_VOICE: u32 = 3;
const HOOK_RELATION_ADD: u32 = 4;
const HOOK_RELATION_REMOVE: u32 = 5;
const HOOK_GUILD_ADD: u32 = 6;
const HOOK_GUILD_REMOVE: u32 = 7;
const HOOK_PRESENCE_SENT: u32 = 8;
const HOOK_VOICE_SENT: u32 = 9;
const HOOK_CHANNEL_NAME: u32 = 10;
const HOOK_AUDIENCE: u32 = 11;
const HOOK_SERVERS: u32 = 12;
const HOOK_START: u32 = 13;
const PAGE_ROOT: u32 = 30;

const RED: u32 = 0xED_4245;
const GOLD: u32 = 0xF6_C453;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;


#[derive(Clone, Copy, PartialEq, Eq)]
enum Exposure {
   Sensitive,
   Visible,
   Hidden,
   Info,
}

struct Row {
   label: String,
   value: String,
   level: Exposure,
   hint:  Option<String>,
}

#[derive(Clone)]
struct Activity {
   kind:    i64,
   name:    String,
   details: Option<String>,
   state:   Option<String>,
   emoji:   Option<String>,
   start:   Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct VoiceNow {
   channel: u64,
   guild:   Option<u64>,
   mute:    bool,
   deaf:    bool,
   stream:  bool,
   video:   bool,
}

#[derive(Clone)]
struct Session {
   id:         String,
   client:     String,
   status:     String,
   activities: Vec<Activity>,
}

#[derive(Default)]
struct Footprint {
   me:             Option<u64>,
   sent_status:    Option<String>,
   sent_afk:       bool,
   sent_activities: Option<Vec<Activity>>,
   presence_at:    Option<u64>,
   voice:          Option<VoiceNow>,
   voice_at:       Option<u64>,
   sessions:       Vec<Session>,
   friends:        Option<usize>,
   servers:        Option<usize>,
   channel_names:  HashMap<u64, String>,
}

struct Page {
   _mounted: Mounted,
   body:     Node,
   content:  Option<Node>,
}

#[derive(Default)]
struct Held {
   _hooks: Vec<Subscription>,
   _sends: Vec<SendHook>,
}

thread_local! {
   static FOOTPRINT: RefCell<Footprint> = RefCell::default();
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Held> = RefCell::default();
}

fn define_settings() {
   define(&[Spec {
      key:         "open".to_owned(),
      title:       "Open LeakAudit".to_owned(),
      description: Some("See what your Discord client is broadcasting about you right now.".to_owned()),
      kind:        Kind::Button(None),
   }]);
}

fn text_of(json: &Value, key: &str) -> Option<String> {
   json
      .get(key)
      .and_then(|value| value.text())
      .filter(|text| !text.is_empty())
}

fn activities_from(json: Option<Value>) -> Vec<Activity> {
   json
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .map(|activity| {
         Activity {
            kind:    activity
               .get("type")
               .and_then(|kind| kind.integer())
               .unwrap_or(0),
            name:    text_of(activity, "name").unwrap_or_else(|| "something".to_owned()),
            details: text_of(activity, "details"),
            state:   text_of(activity, "state"),
            emoji:   activity
               .get("emoji")
               .and_then(|emoji| text_of(&emoji, "name")),
            start:   activity
               .get("timestamps")
               .and_then(|times| times.get("start"))
               .and_then(|start| start.unsigned()),
         }
      })
      .collect()
}

fn sessions_from(json: &Value) -> Vec<Session> {
   json
      .items()
      .iter()
      .map(|session| {
         let info = session.get("client_info");
         Session {
            id:         text_of(session, "session_id").unwrap_or_default(),
            client:     info
               .as_ref()
               .and_then(|info| text_of(info, "client"))
               .unwrap_or_default(),
            status:     text_of(session, "status").unwrap_or_default(),
            activities: activities_from(session.get("activities")),
         }
      })
      .collect()
}

fn voice_from(json: &Value) -> Option<VoiceNow> {
   let flag = |key: &str| {
      json
         .get(key)
         .and_then(|value| value.boolean())
         .unwrap_or(false)
   };
   Some(VoiceNow {
      channel: json.get("channel_id")?.unsigned()?,
      guild:   json.get("guild_id").and_then(|guild| guild.unsigned()),
      mute:    flag("self_mute"),
      deaf:    flag("self_deaf"),
      stream:  flag("self_stream"),
      video:   flag("self_video"),
   })
}

fn me() -> Option<u64> {
   FOOTPRINT
      .with_borrow(|footprint| footprint.me)
      .or_else(velacord::plugin::host::current_user)
}

fn own_voice(json: &Value, me: u64) -> Option<Value> {
   let mine = |place: &Value| {
      place
         .get("voice_states")?
         .items()
         .into_iter()
         .find(|state| state.get("user_id").and_then(|user| user.unsigned()) == Some(me))
   };
   mine(json).or_else(|| json.get("guilds")?.items().iter().find_map(mine))
}

fn learn_voice(json: &Value, sent: bool) {
   let voice = voice_from(json);
   let changed = FOOTPRINT.with_borrow_mut(|footprint| {
      let before = footprint.voice;
      footprint.voice = match (voice, before) {
         (Some(mut fresh), Some(old)) if sent && fresh.channel == old.channel => {
            fresh.stream = old.stream;
            Some(fresh)
         },
         (fresh, _) => fresh,
      };
      if sent {
         footprint.voice_at = Some(now());
      }
      let missing = footprint
         .voice
         .map(|voice| voice.channel)
         .filter(|channel| !footprint.channel_names.contains_key(channel));
      (before != footprint.voice, missing)
   });
   if let (_, Some(channel)) = changed {
      defer(HOOK_CHANNEL_NAME, channel);
   }
   if changed.0 || sent {
      redraw();
   }
}

fn learn_ready(json: &Value) {
   FOOTPRINT.with_borrow_mut(|footprint| {
      footprint.me = json
         .get("user")
         .and_then(|user| user.get("id"))
         .and_then(|id| id.unsigned())
         .or(footprint.me);
      if let Some(sessions) = json.get("sessions") {
         footprint.sessions = sessions_from(&sessions);
      }
      if let Some(relationships) = json.get("relationships") {
         footprint.friends = Some(
            relationships
               .items()
               .iter()
               .filter(|relation| relation.get("type").and_then(|kind| kind.integer()) == Some(1))
               .count(),
         );
      }
      if let Some(guilds) = json.get("guilds") {
         footprint.servers = Some(guilds.items().len());
      }
   });
   redraw();
}

fn count_friend(up: bool) {
   FOOTPRINT.with_borrow_mut(|footprint| {
      if let Some(count) = footprint.friends.as_mut() {
         *count = if up {
            *count + 1
         } else {
            count.saturating_sub(1)
         };
      }
   });
   redraw();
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

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn resolve_channel(channel: u64) {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let kind = cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok());
   let name = match (cell_text(row.first()), kind) {
      (_, Some(1)) => "a direct call".to_owned(),
      (Some(name), Some(3)) => format!("the group call {name}"),
      (None, Some(3)) => "a group call".to_owned(),
      (Some(name), _) => format!("#{name}"),
      (None, _) => "a voice channel".to_owned(),
   };
   FOOTPRINT.with_borrow_mut(|footprint| footprint.channel_names.insert(channel, name));
   redraw();
}

async fn resolve_audience() {
   count_servers().await;
   if let Ok(response) = discord_get("/users/@me/relationships".to_owned()).await
      && response.status == 200
      && let Some(list) = Value::parse(&response.body)
      && list.kind() == JsonKind::Array
   {
      let friends = list
         .items()
         .iter()
         .filter(|relation| relation.get("type").and_then(|kind| kind.integer()) == Some(1))
         .count();
      FOOTPRINT.with_borrow_mut(|footprint| footprint.friends = Some(friends));
   }
   redraw();
}

async fn count_servers() {
   let row = first_row("SELECT COUNT(*) FROM guilds", Vec::new()).await;
   if let Some(servers) = cell_text(row.first()).and_then(|count| count.parse::<usize>().ok())
      && servers > 0
   {
      FOOTPRINT.with_borrow_mut(|footprint| {
         footprint.servers = Some(servers);
      });
   }
   redraw();
}

fn verb(kind: i64) -> &'static str {
   match kind {
      1 => "Streaming",
      2 => "Listening to",
      3 => "Watching",
      5 => "Competing in",
      _ => "Playing",
   }
}

fn activity_rows(activities: &[Activity]) -> Vec<Row> {
   if activities.is_empty() {
      return vec![Row {
         label: "Activity".to_owned(),
         value: "nothing shared".to_owned(),
         level: Exposure::Hidden,
         hint:  None,
      }];
   }
   activities
      .iter()
      .map(|activity| {
         if activity.kind == 4 {
            let shown = [activity.emoji.clone(), activity.state.clone()]
               .into_iter()
               .flatten()
               .collect::<Vec<_>>()
               .join(" ");
            return Row {
               label: "Custom status".to_owned(),
               value: if shown.is_empty() {
                  "(set)".to_owned()
               } else {
                  shown
               },
               level: Exposure::Sensitive,
               hint:  Some(
                  "Free-text that everyone reads. IgnoreActivities / clearing it hides it."
                     .to_owned(),
               ),
            };
         }
         let mut value = activity.name.clone();
         if let Some(details) = &activity.details {
            value.push_str(", ");
            value.push_str(details);
         }
         if let Some(start) = activity.start {
            let minutes = (now().saturating_sub(start) + 30_000) / 60_000;
            if minutes > 0 && minutes < 60 * 24 {
               value.push_str(&format!(" ({minutes}m)"));
            }
         }
         Row {
            label: verb(activity.kind).to_owned(),
            value,
            level: Exposure::Visible,
            hint: Some("Others see what you're running, with a live timer.".to_owned()),
         }
      })
      .collect()
}

fn rows() -> Vec<Row> {
   FOOTPRINT.with_borrow(|footprint| {
      let mut rows = Vec::new();
      let merged = footprint.sessions.iter().find(|session| session.id == "all");
      let status = merged
         .map(|session| session.status.clone())
         .filter(|status| !status.is_empty())
         .or_else(|| footprint.sent_status.clone());
      match status {
         Some(status) => {
            let hidden = matches!(status.as_str(), "invisible" | "offline");
            rows.push(Row {
               label: "Status".to_owned(),
               value: status,
               level: if hidden {
                  Exposure::Hidden
               } else {
                  Exposure::Visible
               },
               hint:  (!hidden).then(|| {
                  "Everyone with access sees you're around. FakePresence can spoof this.".to_owned()
               }),
            });
         },
         None => {
            rows.push(Row {
               label: "Status".to_owned(),
               value: "not seen yet".to_owned(),
               level: Exposure::Info,
               hint:  Some("Shows up after your next status change or reconnect.".to_owned()),
            });
         },
      }
      let mut platforms = footprint
         .sessions
         .iter()
         .filter(|session| session.id != "all" && !session.client.is_empty())
         .map(|session| session.client.clone())
         .collect::<Vec<_>>();
      platforms.sort();
      platforms.dedup();
      if platforms.is_empty() {
         rows.push(Row {
            label: "Platform".to_owned(),
            value: "not seen yet".to_owned(),
            level: Exposure::Info,
            hint:  Some("Shows up when Discord next reports your sessions.".to_owned()),
         });
      } else {
         let mobile = footprint
            .sessions
            .iter()
            .any(|session| session.client == "mobile");
         rows.push(Row {
            label: "Platform".to_owned(),
            value: platforms.join(", "),
            level: Exposure::Visible,
            hint:  mobile
               .then(|| "Mobile is visible, so others can tell you're on your phone.".to_owned()),
         });
      }
      let activities = footprint
         .sent_activities
         .clone()
         .or_else(|| merged.map(|session| session.activities.clone()))
         .unwrap_or_default();
      rows.extend(activity_rows(&activities));
      match footprint.voice {
         Some(voice) => {
            let place = footprint
               .channel_names
               .get(&voice.channel)
               .cloned()
               .unwrap_or_else(|| "a channel".to_owned());
            let flags = [
               (voice.stream, "streaming"),
               (voice.video, "camera on"),
               (voice.mute, "muted"),
               (voice.deaf, "deafened"),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, what)| what)
            .collect::<Vec<_>>();
            let sensitive = voice.stream || voice.video;
            rows.push(Row {
               label: "Voice".to_owned(),
               value: if flags.is_empty() {
                  place
               } else {
                  format!("{place}: {}", flags.join(", "))
               },
               level: if sensitive {
                  Exposure::Sensitive
               } else {
                  Exposure::Visible
               },
               hint:  sensitive.then(|| {
                  "Camera/stream is the most revealing state you can broadcast.".to_owned()
               }),
            });
         },
         None => {
            rows.push(Row {
               label: "Voice".to_owned(),
               value: "not connected".to_owned(),
               level: Exposure::Hidden,
               hint:  None,
            });
         },
      }
      rows.push(Row {
         label: "Typing".to_owned(),
         value: "broadcast while you type".to_owned(),
         level: Exposure::Visible,
         hint:  Some("Each keystroke burst is visible. FakeTyping / SilentTyping stops it.".to_owned()),
      });
      let friends = footprint.friends.unwrap_or(0);
      let servers = footprint.servers.unwrap_or(0);
      rows.push(Row {
         label: "Audience".to_owned(),
         value: format!("{friends} friends + members of {servers} servers"),
         level: Exposure::Info,
         hint:  Some(
            "Everyone above can harvest your status, platform and activity over time.".to_owned(),
         ),
      });
      rows
   })
}

fn level_color(level: Exposure) -> u32 {
   match level {
      Exposure::Sensitive => RED,
      Exposure::Visible => GOLD,
      Exposure::Hidden => GREEN,
      Exposure::Info => BLUE,
   }
}

fn content_node() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let rows = rows();
   let count = |level| rows.iter().filter(|row| row.level == level).count();
   let head = kit::column(0, Space::Xs)?;
   kit::add(&head, kit::text("Your live footprint", TextStyle::Heading));
   kit::add(
      &head,
      kit::text(
         "This is what your Discord client is broadcasting about you right now, updated live.",
         TextStyle::Muted,
      ),
   );
   column.insert(&head, None);
   let summary = kit::row(0, Space::Sm)?;
   kit::add(&summary, kit::badge(&format!("{} sensitive", count(Exposure::Sensitive)), RED));
   kit::add(&summary, kit::badge(&format!("{} exposed", count(Exposure::Visible)), GOLD));
   kit::add(&summary, kit::badge(&format!("{} hidden", count(Exposure::Hidden)), GREEN));
   column.insert(&summary, None);
   let list = kit::column(0, Space::Sm)?;
   for row in &rows {
      let card = kit::card(None, Some(level_color(row.level)))?;
      let line = kit::row(0, Space::Sm)?;
      kit::add(&line, kit::tinted("\u{25cf}", TextStyle::Label, level_color(row.level)));
      kit::add(&line, kit::text(&row.label, TextStyle::Label));
      kit::add(&line, kit::text(&row.value, TextStyle::Body));
      card.insert(&line, None);
      if let Some(hint) = &row.hint {
         kit::add(&card, kit::text(hint, TextStyle::Muted));
      }
      list.insert(&card, None);
   }
   column.insert(&list, None);
   let legend = kit::row(0, Space::Md)?;
   for (level, words) in [
      (Exposure::Sensitive, "high-value leak"),
      (Exposure::Visible, "visible to others"),
      (Exposure::Hidden, "hidden"),
   ] {
      let item = kit::row(0, Space::Xs)?;
      kit::add(&item, kit::tinted("\u{25cf}", TextStyle::Label, level_color(level)));
      kit::add(&item, kit::text(words, TextStyle::Muted));
      legend.insert(&item, None);
   }
   column.insert(&legend, None);
   Some(column)
}

fn redraw() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(fresh) = content_node() else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.remove(&old);
      }
      page.body.insert(&fresh, None);
      page.content = Some(fresh);
   });
}

fn open_audit() {
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_dialog(
         &Dialog {
            title:    "LeakAudit".to_owned(),
            subtitle: None,
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )
      .ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         redraw();
         defer(HOOK_AUDIENCE, 0);
      },
      None => toast("Couldn't open LeakAudit"),
   }
}

struct LeakAudit;

#[velacord_sdk::plugin(
   grants: [gateway, gateway_send, discord_read],
   description: "Shows exactly what your Discord client is broadcasting about you right now: status, platform (desktop/mobile/web), activities, custom status, voice and streaming state, plus who can see it. A live mirror of your own footprint so you know how visible you are. It only reads. It sends nothing to anyone.",
   version: "1.1.4",
   author: "Velacord",
)]
impl Plugin for LeakAudit {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (HOOK_READY, GatewayEvent::Ready.name()),
         (HOOK_SESSIONS, "SESSIONS_REPLACE"),
         (HOOK_START, GatewayEvent::ReadySupplemental.name()),
         (HOOK_VOICE, GatewayEvent::VoiceStateUpdate.name()),
         (HOOK_RELATION_ADD, GatewayEvent::RelationshipAdd.name()),
         (HOOK_RELATION_REMOVE, GatewayEvent::RelationshipRemove.name()),
         (HOOK_GUILD_ADD, GatewayEvent::GuildCreate.name()),
         (HOOK_GUILD_REMOVE, GatewayEvent::GuildDelete.name()),
      ] {
         match subscribe(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      let mut sends = Vec::new();
      for (hook, op) in [
         (HOOK_PRESENCE_SENT, SendOp::PresenceUpdate),
         (HOOK_VOICE_SENT, SendOp::VoiceStateUpdate),
      ] {
         match intercept(hook, op.op()) {
            Ok(send) => sends.push(send),
            Err(err) => write(Level::Info, &format!("cannot watch op {}: {err:?}", op.op())),
         }
      }
      FOOTPRINT.with_borrow_mut(|footprint| {
         footprint.me = velacord::plugin::host::current_user();
      });
      HELD.set(Held {
         _hooks: hooks,
         _sends: sends,
      });
      Ok(())
   }

   fn gateway_send(tag: u32, _op: u32, d: String) -> Verdict {
      let Some(json) = Value::parse(&d) else {
         return Verdict::Keep;
      };
      match tag {
         HOOK_PRESENCE_SENT => {
            FOOTPRINT.with_borrow_mut(|footprint| {
               if let Some(status) = text_of(&json, "status") {
                  footprint.sent_status = Some(status);
               }
               footprint.sent_afk = json
                  .get("afk")
                  .and_then(|afk| afk.boolean())
                  .unwrap_or(false);
               if json.get("activities").is_some() {
                  footprint.sent_activities = Some(activities_from(json.get("activities")));
               }
               footprint.presence_at = Some(now());
            });
            redraw();
         },
         HOOK_VOICE_SENT => {
            let joined = json
               .get("channel_id")
               .is_some_and(|channel| channel.kind() != JsonKind::Null);
            if joined {
               learn_voice(&json, true);
            } else {
               FOOTPRINT.with_borrow_mut(|footprint| {
                  footprint.voice = None;
                  footprint.voice_at = Some(now());
               });
               redraw();
            }
         },
         _ => {},
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      match tag {
         HOOK_READY => learn_ready(&json),
         HOOK_SESSIONS => {
            if json.kind() == JsonKind::Array {
               FOOTPRINT.with_borrow_mut(|footprint| footprint.sessions = sessions_from(&json));
               redraw();
            }
         },
         HOOK_START => {
            if let Some(voice) = me().and_then(|me| own_voice(&json, me)) {
               learn_voice(&voice, false);
            }
         },
         HOOK_VOICE => {
            let me = me();
            if me.is_some() && json.get("user_id").and_then(|user| user.unsigned()) == me {
               learn_voice(&json, false);
            }
         },
         HOOK_RELATION_ADD | HOOK_RELATION_REMOVE => {
            let friend = json.get("type").and_then(|kind| kind.integer()) == Some(1);
            if friend || tag == HOOK_RELATION_REMOVE {
               count_friend(tag == HOOK_RELATION_ADD);
            }
         },
         HOOK_GUILD_ADD | HOOK_GUILD_REMOVE => {
            let open = PAGE.with_borrow(Option::is_some);
            if open && json.get("unavailable").and_then(|flag| flag.boolean()) != Some(true) {
               defer(HOOK_SERVERS, 0);
            }
         },
         _ => {},
      }
   }

   async fn deferred(tag: u32, id: u64) {
      match tag {
         HOOK_CHANNEL_NAME => resolve_channel(id).await,
         HOOK_AUDIENCE => resolve_audience().await,
         HOOK_SERVERS => {
            count_servers().await;
            redraw();
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open_audit();
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         _ => {},
      }
   }
}
