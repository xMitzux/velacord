use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Tree,
   Verdict,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   past,
   screen,
   screen::{
      Note,
      PictureShape,
   },
   store,
   wire,
   wire::Op,
};

const SILENT_FLAG: u64 = 1 << 12;
const SNIPPET_CHARS: usize = 160;

velacord_sdk::options! {
   status as "statusToUse" = one_of Status {
      *Dnd "Do not disturb",
      Idle "Idle",
      Online "Online",
      Invisible "Invisible",
   },
      "Works while my status is",
      "Alerts from the people and places below only come through while you have this status";

   users = people,
      "People",
      "Their DMs always come through";

   channels = channels,
      "Channels",
      "Mentions of you in these channels come through";

   guilds = servers,
      "Servers",
      "Mentions of you anywhere in these servers come through";

   allow_outside_dms as "allowOutsideOfDms" = switch(off),
      "People also outside DMs",
      "Let the people above through when they mention you in a server too";

   respect_silent as "respectSilentPings" = switch(on),
      "Respect silent messages",
      "Skip messages sent with @silent";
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
}

velacord_sdk::memory! {
   STATE: State;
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

fn stands_in_settings(target: On, id: u64) -> bool {
   let options = Options::load();
   let text = match target {
      On::Person => options.users,
      On::Channel => options.channels,
      On::Guild => options.guilds,
   };
   ids_in(&text).contains(&id)
}

fn bypassed(target: On, id: Option<u64>) -> bool {
   id.is_some_and(|id| picked(target, id) || stands_in_settings(target, id))
}

fn status_from(value: &Tree) -> Option<String> {
   value
      .text("status")
      .filter(|status| ["online", "idle", "dnd", "invisible"].contains(&status.as_str()))
}

fn use_status(status: Option<String>) {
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

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = past::ask(query.to_owned(), vec![key]).await.ok()?;
   rows.rows.first()?.text(0)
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
   let name_of_channel =
      match channel {
         Some(channel) => lookup(
            "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
            format!("%:{channel:020}"),
         )
         .await,
         None => None,
      };
   let how_server_is_called = lookup(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await;
   match (name_of_channel, how_server_is_called) {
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
   let id_of_author = author.id("id");
   let content = payload.content().unwrap_or_default();
   if id_of_author == Some(me) || content.trim().is_empty() {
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
   let guild = payload.guild().or_else(|| json.guild());
   let place_bypassed = bypassed(On::Guild, guild) || bypassed(On::Channel, channel);
   let person_bypassed = bypassed(On::Person, id_of_author);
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
   match (id_of_author, author.text("avatar")) {
      (Some(id), Some(avatar)) if !avatar.is_empty() => {
         let url = format!("https://cdn.discordapp.com/avatars/{id}/{avatar}.png?size=128");
         screen::notify(&Note::new(&title, &body).with(&url, PictureShape::Circle));
      },
      _ => screen::notify(&Note::new(&title, &body)),
   }
}

fn row_for_menu(target: On) -> Row {
   Row::new("Let them through do not disturb", "Bell")
      .asking()
      .with(vec![Choice::new(child_label(target, false).to_owned())])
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
      events::listen(Hook::Created, Event::MessageCreate, all).needed("no message events")?;
      events::watch([
         (Hook::Ready, Event::Ready.name()),
         (Hook::Sessions, "SESSIONS_REPLACE"),
      ]);
      wire::follow(Hook::Presence, Op::Presence).offer("status changes are not tracked");
      for (hook, target) in [
         (Hook::UserMenu, On::Person),
         (Hook::ChannelMenu, On::Channel),
         (Hook::GuildMenu, On::Guild),
      ] {
         menus::add(hook, target, &row_for_menu(target)).offer("the menu stays without its row");
      }
      let (users, channels, guilds) = (
         load_list(On::Person),
         load_list(On::Channel),
         load_list(On::Guild),
      );
      STATE.with_borrow_mut(|state| {
         state.users = users;
         state.channels = channels;
         state.guilds = guilds;
      });
      Ok(())
   }

   fn leaving(_tag: Hook, _op: u32, d: String) -> Verdict {
      use_status(Tree::parse(&d).as_ref().and_then(status_from));
      Verdict::Keep
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Created => handle(payload).await,
         Hook::Sessions => use_status(sessions_status(payload)),
         Hook::Ready => {
            let json = payload;
            let from_sessions = json
               .at("sessions")
               .and_then(|sessions| sessions_status(&sessions));
            use_status(from_sessions);
         },
         _ => {},
      }
   }

   fn row_fits(_tag: Hook, target: On, id: u64) -> bool {
      !(target == On::Person && Some(id) == app::me())
   }

   fn row_children(_tag: Hook, target: On, id: u64) -> Vec<Choice> {
      vec![Choice::new(
         child_label(target, bypassed(target, Some(id))).to_owned(),
      )]
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, target: On, id: u64) {
      if stands_in_settings(target, id) {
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
