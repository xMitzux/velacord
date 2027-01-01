use std::collections::HashMap;

use velacord_sdk::{
   Spot,
   Tree,
   Verdict,
   app,
   build,
   data,
   events,
   events::{
      Heard,
      Listener,
      Only,
   },
   options,
   options::OptionRow,
   past,
   rest,
   screen,
   screen::{
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wire,
   wire::Op,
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
const ON_START: u32 = 13;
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
   me:              Option<u64>,
   sent_status:     Option<String>,
   sent_afk:        bool,
   sent_activities: Option<Vec<Activity>>,
   presence_at:     Option<u64>,
   voice:           Option<VoiceNow>,
   voice_at:        Option<u64>,
   sessions:        Vec<Session>,
   friends:         Option<usize>,
   servers:         Option<usize>,
   channel_names:   HashMap<u64, String>,
}

struct Page {
   _mounted: Shown,
   body:     Node,
   content:  Option<Node>,
}

#[derive(Default)]
struct Held {
   _hooks: Vec<Listener>,
   _sends: Vec<wire::Watch>,
}

velacord_sdk::memory! {
   FOOTPRINT: Footprint;
   PAGE: Option<Page>;
   HELD: Held;
}

fn set_up_settings() {
   options::show(&[OptionRow::button([
      "open",
      "Open LeakAudit",
      "See what your Discord client is broadcasting about you right now.",
   ])]);
}

fn activities_from(json: Option<Tree>) -> Vec<Activity> {
   json
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .map(|activity| {
         Activity {
            kind:    activity.whole("type").unwrap_or(0),
            name:    activity
               .word("name")
               .unwrap_or_else(|| "something".to_owned()),
            details: activity.word("details"),
            state:   activity.word("state"),
            emoji:   activity.word("emoji/name"),
            start:   activity.id("timestamps/start"),
         }
      })
      .collect()
}

fn sessions_from(json: &Tree) -> Vec<Session> {
   json
      .items()
      .iter()
      .map(|session| {
         let info = session.at("client_info");
         Session {
            id:         session.word("session_id").unwrap_or_default(),
            client:     info
               .as_ref()
               .and_then(|info| info.word("client"))
               .unwrap_or_default(),
            status:     session.word("status").unwrap_or_default(),
            activities: activities_from(session.at("activities")),
         }
      })
      .collect()
}

fn voice_from(json: &Tree) -> Option<VoiceNow> {
   let channel = json.channel()?;
   let on = |what: &str| json.truth(&format!("self_{what}")) == Some(true);
   Some(VoiceNow {
      channel,
      guild: json.guild(),
      mute: on("mute"),
      deaf: on("deaf"),
      stream: on("stream"),
      video: on("video"),
   })
}

fn me() -> Option<u64> {
   FOOTPRINT
      .with_borrow(|footprint| footprint.me)
      .or_else(app::me)
}

fn own_voice(json: &Tree, me: u64) -> Option<Tree> {
   let mine = |place: &Tree| {
      place
         .at("voice_states")?
         .items()
         .into_iter()
         .find(|state| state.id("user_id") == Some(me))
   };
   mine(json).or_else(|| json.at("guilds")?.items().iter().find_map(mine))
}

fn learn_voice(json: &Tree, sent: bool) {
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
         footprint.voice_at = Some(app::clock());
      }
      let missing = footprint
         .voice
         .map(|voice| voice.channel)
         .filter(|channel| !footprint.channel_names.contains_key(channel));
      (before != footprint.voice, missing)
   });
   if let (_, Some(channel)) = changed {
      app::later(HOOK_CHANNEL_NAME, channel);
   }
   if changed.0 || sent {
      redraw();
   }
}

fn learn_ready(json: &Tree) {
   FOOTPRINT.with_borrow_mut(|footprint| {
      footprint.me = json.id("user/id").or(footprint.me);
      if let Some(sessions) = json.at("sessions") {
         footprint.sessions = sessions_from(&sessions);
      }
      if let Some(relationships) = json.at("relationships") {
         footprint.friends = Some(
            relationships
               .items()
               .iter()
               .filter(|relation| relation.whole("type") == Some(1))
               .count(),
         );
      }
      if let Some(guilds) = json.at("guilds") {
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

async fn resolve_channel(channel: u64) {
   let row = past::first(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let kind = row.number::<i64>(1);
   let name = match (row.text(0), kind) {
      (_, Some(1)) => "called directly".to_owned(),
      (Some(name), Some(3)) => format!("the group call {name}"),
      (None, Some(3)) => "a group call".to_owned(),
      (Some(name), _) => format!("#{name}"),
      (None, _) => "a voice channel".to_owned(),
   };
   FOOTPRINT.with_borrow_mut(|footprint| footprint.channel_names.insert(channel, name));
   redraw();
}

async fn resolve_audience() {
   servers_counted().await;
   if let Ok(response) = rest::get("/users/@me/relationships".to_owned()).await
      && response.status == 200
      && let Some(list) = response.body.tree()
      && list.sort() == data::Kind::List
   {
      let friends = list
         .items()
         .iter()
         .filter(|relation| relation.whole("type") == Some(1))
         .count();
      FOOTPRINT.with_borrow_mut(|footprint| footprint.friends = Some(friends));
   }
   redraw();
}

async fn servers_counted() {
   let row = past::first("SELECT COUNT(*) FROM guilds", Vec::new()).await;
   if let Some(servers) = row.number::<usize>(0)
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
            let minutes = (app::clock().saturating_sub(start) + 30_000) / 60_000;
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
      let merged = footprint
         .sessions
         .iter()
         .find(|session| session.id == "all");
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
               value: "not so far".to_owned(),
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
            value: "not so far".to_owned(),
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
         hint:  Some(
            "Each keystroke burst is visible. FakeTyping / SilentTyping stops it.".to_owned(),
         ),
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
   let column = build::column(0, Gap::Medium)?;
   let rows = rows();
   let count = |level| rows.iter().filter(|row| row.level == level).count();
   let head = build::column(0, Gap::Tiny)?;
   build::add(&head, build::text("Your live footprint", Lettering::Title));
   build::add(
      &head,
      build::text(
         "This is what your Discord client is broadcasting about you right now, updated live.",
         Lettering::Quiet,
      ),
   );
   column.put(&head, None);
   let summary = build::row(0, Gap::Small)?;
   build::add(
      &summary,
      build::badge(&format!("{} sensitive", count(Exposure::Sensitive)), RED),
   );
   build::add(
      &summary,
      build::badge(&format!("{} exposed", count(Exposure::Visible)), GOLD),
   );
   build::add(
      &summary,
      build::badge(&format!("{} hidden", count(Exposure::Hidden)), GREEN),
   );
   column.put(&summary, None);
   let list = build::column(0, Gap::Small)?;
   for row in &rows {
      let card = build::card(None, Some(level_color(row.level)))?;
      let line = build::row(0, Gap::Small)?;
      build::add(
         &line,
         build::colored("\u{25cf}", Lettering::Label, level_color(row.level)),
      );
      build::add(&line, build::text(&row.label, Lettering::Label));
      build::add(&line, build::text(&row.value, Lettering::Normal));
      card.put(&line, None);
      if let Some(hint) = &row.hint {
         build::add(&card, build::text(hint, Lettering::Quiet));
      }
      list.put(&card, None);
   }
   column.put(&list, None);
   let legend = build::row(0, Gap::Medium)?;
   for (level, words) in [
      (Exposure::Sensitive, "high-value leak"),
      (Exposure::Visible, "visible to others"),
      (Exposure::Hidden, "hidden"),
   ] {
      let item = build::row(0, Gap::Tiny)?;
      build::add(
         &item,
         build::colored("\u{25cf}", Lettering::Label, level_color(level)),
      );
      build::add(&item, build::text(words, Lettering::Quiet));
      legend.put(&item, None);
   }
   column.put(&legend, None);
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
         page.body.take(&old);
      }
      page.body.put(&fresh, None);
      page.content = Some(fresh);
   });
}

fn open_audit() {
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_dialog(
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
         app::later(HOOK_AUDIENCE, 0);
      },
      None => screen::toast("Couldn't open LeakAudit"),
   }
}

struct LeakAudit;

#[velacord_sdk::plugin(
   description: "Shows exactly what your Discord client is broadcasting about you right now: status, platform (desktop/mobile/web), activities, custom status, voice and streaming state, plus who can see it. A live mirror of your own footprint so you know how visible you are. It only reads. It sends nothing to anyone.",
   version: "1.1.5",
   author: "Velacord",
)]
impl Plugin for LeakAudit {
   async fn start() -> Result<(), String> {
      set_up_settings();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (HOOK_READY, events::Event::Ready.name()),
         (HOOK_SESSIONS, "SESSIONS_REPLACE"),
         (ON_START, events::Event::ReadySupplemental.name()),
         (HOOK_VOICE, events::Event::VoiceStateUpdate.name()),
         (HOOK_RELATION_ADD, events::Event::RelationshipAdd.name()),
         (
            HOOK_RELATION_REMOVE,
            events::Event::RelationshipRemove.name(),
         ),
         (HOOK_GUILD_ADD, events::Event::GuildCreate.name()),
         (HOOK_GUILD_REMOVE, events::Event::GuildDelete.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      let mut sends = Vec::new();
      for (hook, op) in [
         (HOOK_PRESENCE_SENT, Op::Presence),
         (HOOK_VOICE_SENT, Op::Voice),
      ] {
         match wire::follow(hook, op) {
            Ok(send) => sends.push(send),
            Err(err) => app::note(&format!("cannot watch op {}: {err:?}", op.number())),
         }
      }
      FOOTPRINT.with_borrow_mut(|footprint| {
         footprint.me = app::me();
      });
      HELD.set(Held {
         _hooks: hooks,
         _sends: sends,
      });
      Ok(())
   }

   fn leaving(tag: u32, _op: u32, d: String) -> Verdict {
      let Some(json) = Tree::parse(&d) else {
         return Verdict::Keep;
      };
      match tag {
         HOOK_PRESENCE_SENT => {
            FOOTPRINT.with_borrow_mut(|footprint| {
               if let Some(status) = json.word("status") {
                  footprint.sent_status = Some(status);
               }
               footprint.sent_afk = json.truth("afk").unwrap_or(false);
               if json.at("activities").is_some() {
                  footprint.sent_activities = Some(activities_from(json.at("activities")));
               }
               footprint.presence_at = Some(app::clock());
            });
            redraw();
         },
         HOOK_VOICE_SENT => {
            let joined = json
               .at("channel_id")
               .is_some_and(|channel| channel.sort() != data::Kind::Nothing);
            if joined {
               learn_voice(&json, true);
            } else {
               FOOTPRINT.with_borrow_mut(|footprint| {
                  footprint.voice = None;
                  footprint.voice_at = Some(app::clock());
               });
               redraw();
            }
         },
         _ => {},
      }
      Verdict::Keep
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      match tag {
         HOOK_READY if app::is_other_login(json) => {},
         HOOK_READY => learn_ready(&json),
         HOOK_SESSIONS => {
            if json.sort() == data::Kind::List {
               FOOTPRINT.with_borrow_mut(|footprint| footprint.sessions = sessions_from(&json));
               redraw();
            }
         },
         ON_START => {
            if let Some(voice) = me().and_then(|me| own_voice(&json, me)) {
               learn_voice(&voice, false);
            }
         },
         HOOK_VOICE => {
            let me = me();
            if me.is_some() && json.id("user_id") == me {
               learn_voice(&json, false);
            }
         },
         HOOK_RELATION_ADD | HOOK_RELATION_REMOVE => {
            let friend = json.whole("type") == Some(1);
            if friend || tag == HOOK_RELATION_REMOVE {
               count_friend(tag == HOOK_RELATION_ADD);
            }
         },
         HOOK_GUILD_ADD | HOOK_GUILD_REMOVE => {
            let open = PAGE.with_borrow(Option::is_some);
            if open && json.truth("unavailable") != Some(true) {
               app::later(HOOK_SERVERS, 0);
            }
         },
         _ => {},
      }
   }

   async fn later(tag: u32, id: u64) {
      match tag {
         HOOK_CHANNEL_NAME => resolve_channel(id).await,
         HOOK_AUDIENCE => resolve_audience().await,
         HOOK_SERVERS => {
            servers_counted().await;
            redraw();
         },
         _ => {},
      }
   }

   async fn pressed(key: String) {
      if key == "open" {
         open_audit();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         _ => {},
      }
   }
}
