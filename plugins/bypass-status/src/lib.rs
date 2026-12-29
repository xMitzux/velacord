use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Tree,
   Verdict,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Note,
      PictureShape,
   },
   store,
   wire::{
      self,
      Op,
   },
};

const SILENT_FLAG: u64 = 1 << 12;
const SNIPPET_CHARS: usize = 160;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Offers)]
enum Status {
   #[default]
   #[offer(value = "dnd", label = "Do not disturb")]
   Dnd,
   #[offer(value = "idle", label = "Idle")]
   Idle,
   #[offer(value = "online", label = "Online")]
   Online,
   #[offer(value = "invisible", label = "Invisible")]
   Invisible,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "statusToUse",
      title = "Works while my status is",
      about = "Alerts from the people and places below only come through while you have this status",
      usual = Status::Dnd
   )]
   status:            Status,
   #[option(
      key = "users",
      title = "People",
      about = "Their DMs always come through",
      usual = "",
      ids = "people"
   )]
   users:             String,
   #[option(
      key = "channels",
      title = "Channels",
      about = "Mentions of you in these channels come through",
      usual = "",
      ids = "channels"
   )]
   channels:          String,
   #[option(
      key = "guilds",
      title = "Servers",
      about = "Mentions of you anywhere in these servers come through",
      usual = "",
      ids = "servers"
   )]
   guilds:            String,
   #[option(
      key = "allowOutsideOfDms",
      title = "People also outside DMs",
      about = "Let the people above through when they mention you in a server too",
      usual = false
   )]
   allow_outside_dms: bool,
   #[option(
      key = "respectSilentPings",
      title = "Respect silent messages",
      about = "Skip messages sent with @silent",
      usual = true
   )]
   respect_silent:    bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Sessions,
   Ready,
   Presence,
   UserMenu,
   ChannelMenu,
   GuildMenu,
}

#[derive(Default)]
struct State {
   status:   Option<String>,
   users:    BTreeSet<u64>,
   channels: BTreeSet<u64>,
   guilds:   BTreeSet<u64>,
   hooks:    Vec<Listener>,
   send:     Option<wire::Watch>,
   menus:    Vec<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn storage_key(target: On) -> &'static str {
   match target {
      On::Person => "users",
      On::Channel => "channels",
      On::Guild => "guilds",
   }
}

fn load_list(target: On) -> BTreeSet<u64> {
   store::load::<Tree>(storage_key(target))
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_list(target: On, ids: &BTreeSet<u64>) {
   let list = ids
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(storage_key(target), &format!("[{list}]")) {
      app::warn(&format!("saving the bypass list: {err:?}"));
   }
}

fn picked(target: On, id: u64) -> bool {
   STATE.with_borrow(|state| {
      match target {
         On::Person => state.users.contains(&id),
         On::Channel => state.channels.contains(&id),
         On::Guild => state.guilds.contains(&id),
      }
   })
}

fn in_settings(target: On, id: u64) -> bool {
   let options = Options::load();
   let text = match target {
      On::Person => options.users,
      On::Channel => options.channels,
      On::Guild => options.guilds,
   };
   ids_in(&text).contains(&id)
}

fn bypassed(target: On, id: Option<u64>) -> bool {
   id.is_some_and(|id| picked(target, id) || in_settings(target, id))
}

fn status_from(value: &Tree) -> Option<String> {
   value
      .text("status")
      .filter(|status| ["online", "idle", "dnd", "invisible"].contains(&status.as_str()))
}

fn set_status(status: Option<String>) {
   if let Some(status) = status {
      STATE.with_borrow_mut(|state| state.status = Some(status));
   }
}

fn sessions_status(value: &Tree) -> Option<String> {
   let sessions = value.items();
   sessions
      .iter()
      .find(|session| session.text("session_id").as_deref() == Some("all"))
      .or_else(|| sessions.first())
      .and_then(status_from)
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = past::ask(query.to_owned(), vec![key]).await.ok()?;
   text_of(rows.rows.first()?.first()).filter(|text| !text.is_empty())
}

async fn my_roles(guild: u64, me: u64) -> BTreeSet<u64> {
   lookup(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1",
      format!("{guild:020}:{me:020}"),
   )
   .await
   .and_then(|text| Tree::parse(&text))
   .and_then(|member| member.at("roles"))
   .map(|roles| roles.items().iter().filter_map(Tree::as_id).collect())
   .unwrap_or_default()
}

async fn mentions_me(json: &Tree, me: u64, guild: Option<u64>) -> bool {
   let direct = json
      .list("mentions")
      .iter()
      .any(|user| user.id("id") == Some(me));
   if direct {
      return true;
   }
   if json.truth("mention_everyone") == Some(true) {
      return true;
   }
   let roles = json
      .at("mention_roles")
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(Tree::as_id)
            .collect::<Vec<_>>()
      })
      .unwrap_or_default();
   match guild {
      Some(guild) if !roles.is_empty() => {
         let mine = my_roles(guild, me).await;
         roles.iter().any(|role| mine.contains(role))
      },
      _ => false,
   }
}

fn snippet(content: &str) -> String {
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= SNIPPET_CHARS {
      return flat;
   }
   let cut = flat.chars().take(SNIPPET_CHARS).collect::<String>();
   format!("{}…", cut.trim_end())
}

async fn place_label(channel: Option<u64>, guild: Option<u64>) -> Option<String> {
   let guild = guild?;
   let channel_name =
      match channel {
         Some(channel) => lookup(
            "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
            format!("%:{channel:020}"),
         )
         .await,
         None => None,
      };
   let guild_name = lookup(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await;
   match (channel_name, guild_name) {
      (Some(channel), Some(guild)) => Some(format!("#{channel}, {guild}")),
      (Some(channel), None) => Some(format!("#{channel}")),
      (None, Some(guild)) => Some(guild),
      (None, None) => None,
   }
}

async fn handle(payload: &Heard) {
   let Some(me) = app::me() else {
      return;
   };
   let options = Options::load();
   let wanted = options.status.name();
   if STATE.with_borrow(|state| state.status.as_deref() != Some(wanted)) {
      return;
   }
   let json = payload;
   let Some(author) = json.at("author") else {
      return;
   };
   let author_id = author.id("id");
   let content = payload.content().unwrap_or_default();
   if author_id == Some(me) || content.trim().is_empty() {
      return;
   }
   let flags = json.id("flags").unwrap_or(0);
   if options.respect_silent && flags & SILENT_FLAG != 0 {
      return;
   }
   let channel = payload.channel();
   if channel.is_some() && screen::here().channel == channel {
      return;
   }
   let guild = payload.guild().or_else(|| json.id("guild_id"));
   let place_bypassed = bypassed(On::Guild, guild) || bypassed(On::Channel, channel);
   let person_bypassed = bypassed(On::Person, author_id);
   if !place_bypassed && !person_bypassed {
      return;
   }
   let mentioned = mentions_me(&json, me, guild).await;
   let through = (place_bypassed && mentioned)
      || (person_bypassed && (guild.is_none() || (mentioned && options.allow_outside_dms)));
   if !through {
      return;
   }
   let name = ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         author
            .field(key)
            .and_then(|value| value.as_text())
            .filter(|text| !text.is_empty())
      })
      .unwrap_or_else(|| "New message".to_owned());
   let title = match place_label(channel, guild).await {
      Some(place) => format!("{name} ({place})"),
      None => name,
   };
   let body = snippet(&content);
   match (author_id, author.text("avatar")) {
      (Some(id), Some(avatar)) if !avatar.is_empty() => {
         let url = format!("https://cdn.discordapp.com/avatars/{id}/{avatar}.png?size=128");
         screen::notify(&Note::new(&title, &body).with(&url, PictureShape::Circle));
      },
      _ => screen::notify(&Note::new(&title, &body)),
   }
}

fn menu_row(target: On) -> Row {
   Row {
      face:       Choice {
         label:  "Bypass do not disturb".to_owned(),
         icon:   Some(Icon::Named("Bell".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   vec![Choice {
         label:  child_label(target, false).to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

const fn child_label(target: On, on: bool) -> &'static str {
   match (target, on) {
      (On::Person, false) => "Let this person through",
      (On::Person, true) => "Stop letting this person through",
      (On::Channel, false) => "Let this channel through",
      (On::Channel, true) => "Stop letting this channel through",
      (On::Guild, false) => "Let this server through",
      (On::Guild, true) => "Stop letting this server through",
   }
}

struct BypassStatus;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Still alerts you about chosen people, channels and servers while you are on do not disturb",
   warning: "Saves the IDs of the people, channels and servers you pick on this PC",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for BypassStatus {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen(Hook::Created, Event::MessageCreate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      for (hook, event) in [
         (Hook::Ready, Event::Ready.name()),
         (Hook::Sessions, "SESSIONS_REPLACE"),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not tracked: {err:?}")),
         }
      }
      let send = wire::follow(Hook::Presence, Op::Presence)
         .inspect_err(|err| app::note(&format!("status changes are not tracked: {err:?}")))
         .ok();
      let menus = [
         (Hook::UserMenu, On::Person),
         (Hook::ChannelMenu, On::Channel),
         (Hook::GuildMenu, On::Guild),
      ]
      .into_iter()
      .filter_map(|(hook, target)| {
         menus::add(hook, target, &menu_row(target))
            .inspect_err(|err| app::note(&format!("no menu row: {}", err.name())))
            .ok()
      })
      .collect();
      let (users, channels, guilds) = (
         load_list(On::Person),
         load_list(On::Channel),
         load_list(On::Guild),
      );
      STATE.with_borrow_mut(|state| {
         state.users = users;
         state.channels = channels;
         state.guilds = guilds;
         state.hooks = hooks;
         state.send = send;
         state.menus = menus;
      });
      Ok(())
   }

   fn leaving(_tag: Hook, _op: u32, d: String) -> Verdict {
      set_status(Tree::parse(&d).as_ref().and_then(status_from));
      Verdict::Keep
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Created => handle(payload).await,
         Hook::Sessions => set_status(sessions_status(payload)),
         Hook::Ready => {
            let json = payload;
            let from_sessions = json
               .at("sessions")
               .and_then(|sessions| sessions_status(&sessions));
            set_status(from_sessions);
         },
         _ => {},
      }
   }

   fn row_fits(_tag: Hook, target: On, id: u64) -> bool {
      !(target == On::Person && Some(id) == app::me())
   }

   fn row_children(_tag: Hook, target: On, id: u64) -> Vec<Choice> {
      vec![Choice {
         label:  child_label(target, bypassed(target, Some(id))).to_owned(),
         icon:   None,
         danger: false,
      }]
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, target: On, id: u64) {
      if in_settings(target, id) {
         screen::toast("This one is in the plugin settings. Remove it there to stop the bypass");
         return;
      }
      let added = STATE.with_borrow_mut(|state| {
         let list = match target {
            On::Person => &mut state.users,
            On::Channel => &mut state.channels,
            On::Guild => &mut state.guilds,
         };
         let added = if list.remove(&id) {
            false
         } else {
            list.insert(id);
            true
         };
         save_list(target, list);
         added
      });
      screen::toast(if added {
         "Added to the do not disturb bypass"
      } else {
         "Removed from the do not disturb bypass"
      });
   }
}
