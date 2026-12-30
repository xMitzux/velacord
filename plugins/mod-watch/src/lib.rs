use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   Tree,
   Verdict,
   app,
   clock,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
   },
   past,
   rest,
   rest::{
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   screen::Note,
   stay,
   wire,
   wire::Op,
};

const OWN_CHANGE_MS: u64 = 60_000;
const OWN_VOICE_MS: u64 = 8_000;
const CALM_DOWN: u32 = 2_500;
const UNTIL_ACCOUNT_IS_THERE: u32 = 10_000;
velacord_sdk::options! {
   timeouts = switch(on),
      "Timeouts",
      "Tell you when a server times you out and when the timeout is lifted early";

   nicknames = switch(on),
      "Nickname changes",
      "Tell you when someone else changes your nickname in a server";

   voice = switch(on),
      "Voice actions",
      "Tell you when a moderator mutes, deafens, moves or disconnects you in voice";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Learn,
   MemberUpdate,
   StateOfVoice,
   OwnNick,
   OwnVoice,
}

#[derive(Clone, Default)]
struct Membership {
   nick:          Option<String>,
   timeout_until: Option<u64>,
}

#[derive(Clone)]
struct Voice {
   session: String,
   channel: Option<u64>,
   guild:   Option<u64>,
   mute:    bool,
   deaf:    bool,
}

#[derive(Default)]
struct State {
   members:   HashMap<u64, Membership>,
   learned:   bool,
   voice:     Option<Voice>,
   own_nick:  HashMap<u64, u64>,
   own_voice: u64,
}

velacord_sdk::memory! {
   STATE: State;
}

fn membership_of(member: &Tree) -> Membership {
   let nick = member
      .at("nick")
      .filter(|nick| nick.sort() == Kind::Text)
      .and_then(|nick| nick.as_text())
      .filter(|nick| !nick.is_empty());
   let timeout_until = member
      .text("communication_disabled_until")
      .and_then(|until| clock::read(&until));
   Membership {
      nick,
      timeout_until,
   }
}

async fn learn_everything() {
   let me = loop {
      if let Some(me) = app::me() {
         break me;
      }
      app::sleep(UNTIL_ACCOUNT_IS_THERE).await;
   };
   match past::ask(
      "SELECT k, CAST(v AS TEXT) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await
   {
      Ok(rows) => {
         let learned = rows
            .rows
            .iter()
            .filter_map(|row| {
               let key = row.any_text(0)?;
               let guild = key.split(':').next()?.trim().parse::<u64>().ok()?;
               let member = row.tree(1)?;
               Some((guild, membership_of(&member)))
            })
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| {
            for (guild, membership) in learned {
               state.members.entry(guild).or_insert(membership);
            }
         });
      },
      Err(err) => app::warn(&format!("mod-watch: reading memberships: {err}")),
   }
   STATE.with_borrow_mut(|state| state.learned = true);
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = past::ask(query.to_owned(), vec![key]).await.ok()?;
   rows.rows.first()?.text(0)
}

async fn server_name(guild: u64) -> String {
   lookup(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.name')) FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await
   .unwrap_or_else(|| "a server".to_owned())
}

async fn name_of_channel(channel: u64) -> Option<String> {
   lookup(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
      format!("%:{channel:020}"),
   )
   .await
}

fn quoted(name: Option<&String>) -> String {
   name.map_or_else(|| "no nickname".to_owned(), |name| format!("\"{name}\""))
}

async fn member_updated(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.id("user/id") != Some(me) {
      return;
   }
   let Some(guild) = json.guild() else {
      return;
   };
   let fresh = membership_of(&json);
   let before = STATE.with_borrow_mut(|state| {
      let learned = state.learned;
      state
         .members
         .insert(guild, fresh.clone())
         .filter(|_| learned)
   });
   let Some(before) = before else {
      return;
   };
   let options = Options::load();
   let current = app::clock();
   if options.timeouts {
      let was_active = before.timeout_until.is_some_and(|until| until > current);
      let is_active = fresh.timeout_until.is_some_and(|until| until > current);
      if let Some(until) = fresh.timeout_until.filter(|_| is_active)
         && (!was_active || before.timeout_until != Some(until))
      {
         let name = server_name(guild).await;
         screen::notify(&Note::new(
            &format!("You were timed out in {name}"),
            &format!(
               "You can't send messages, react or talk there until {}.",
               clock::short_stamp(until)
            ),
         ));
      } else if was_active && !is_active {
         let name = server_name(guild).await;
         screen::notify(&Note::new(
            &format!("Your timeout in {name} was lifted"),
            "You can send messages there again.",
         ));
      }
   }
   if options.nicknames && before.nick != fresh.nick {
      app::sleep(CALM_DOWN).await;
      let own = STATE.with_borrow(|state| {
         state
            .own_nick
            .get(&guild)
            .is_some_and(|at| app::clock().saturating_sub(*at) < OWN_CHANGE_MS)
      });
      if !own {
         let name = server_name(guild).await;
         screen::notify(&Note::new(
            &format!("Your nickname in {name} was changed"),
            &format!(
               "It is now {}, it was {}. Someone with the rights to do so changed it.",
               quoted(fresh.nick.as_ref()),
               quoted(before.nick.as_ref())
            ),
         ));
      }
   }
}

fn voice_of(json: &Tree) -> Option<Voice> {
   Some(Voice {
      session: json.text("session_id")?,
      channel: json.channel(),
      guild:   json.guild(),
      mute:    json.truth("mute").unwrap_or(false),
      deaf:    json.truth("deaf").unwrap_or(false),
   })
}

async fn place_name(voice: &Voice) -> String {
   let channel = match voice.channel {
      Some(channel) => name_of_channel(channel).await,
      None => None,
   };
   match (channel, voice.guild) {
      (Some(channel), Some(guild)) => format!("{channel} in {}", server_name(guild).await),
      (Some(channel), None) => channel,
      (None, Some(guild)) => server_name(guild).await,
      (None, None) => "a call".to_owned(),
   }
}

async fn voice_updated(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.id("user_id") != Some(me) {
      return;
   }
   let Some(fresh) = voice_of(&json) else {
      return;
   };
   let before = STATE.with_borrow_mut(|state| state.voice.replace(fresh.clone()));
   let Some(before) =
      before.filter(|before| before.session == fresh.session && before.channel.is_some())
   else {
      return;
   };
   if !Options::load().voice {
      return;
   }
   if fresh.channel == before.channel {
      if fresh.mute && !before.mute {
         screen::notify(&Note::new(
            "You were server muted",
            &format!("A moderator muted you in {}.", place_name(&fresh).await),
         ));
      } else if !fresh.mute && before.mute {
         screen::notify(&Note::new(
            "Your server mute was lifted",
            &format!("You can talk in {} again.", place_name(&fresh).await),
         ));
      }
      if fresh.deaf && !before.deaf {
         screen::notify(&Note::new(
            "You were server deafened",
            &format!("A moderator deafened you in {}.", place_name(&fresh).await),
         ));
      } else if !fresh.deaf && before.deaf {
         screen::notify(&Note::new(
            "Your server deafen was lifted",
            &format!("You can hear {} again.", place_name(&fresh).await),
         ));
      }
      return;
   }
   app::sleep(CALM_DOWN).await;
   let own = STATE.with_borrow(|state| app::clock().saturating_sub(state.own_voice) < OWN_VOICE_MS);
   if own {
      return;
   }
   if fresh.channel.is_some() {
      screen::notify(&Note::new(
         "You were moved to another voice channel",
         &format!("You are now in {}.", place_name(&fresh).await),
      ));
   } else {
      screen::notify(&Note::new(
         "You were disconnected from voice",
         &format!("Someone removed you from {}.", place_name(&before).await),
      ));
   }
}

fn nick_route() -> Route {
   Route::to(Target::Path("/guilds/".to_owned())).only(Method::Patch)
}

fn nick_guild(request: &Request) -> Option<u64> {
   let rest = request.path.strip_prefix("/guilds/")?;
   let (guild, tail) = rest.split_once('/')?;
   tail
      .starts_with("members/@me")
      .then(|| guild.parse().ok())?
}

struct ModWatch;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Tells you when a server times you out, changes your nickname, or a moderator mutes, moves or disconnects you in voice",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ModWatch {
   async fn start() -> Result<(), String> {
      if !events::watch([
         (Hook::MemberUpdate, Event::GuildMemberUpdate),
         (Hook::StateOfVoice, Event::VoiceStateUpdate),
      ]) {
         return Err("no server events".to_owned());
      }
      wire::follow(Hook::OwnVoice, Op::Voice).offer("own voice changes unseen");
      stay(rest::follow(Hook::OwnNick, &nick_route()));
      app::later(Hook::Learn, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Learn {
         learn_everything().await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::MemberUpdate {
         member_updated(payload).await;
      } else {
         voice_updated(payload).await;
      }
   }

   fn leaving(_tag: Hook, op: u32, _d: String) -> Verdict {
      if op == Op::Voice.number() {
         STATE.with_borrow_mut(|state| state.own_voice = app::clock());
      }
      Verdict::Keep
   }

   async fn answered(tag: Hook, request: Request, status: u16, _body: &Tree) {
      if tag != Hook::OwnNick || !(200..300).contains(&status) {
         return;
      }
      if let Some(guild) = nick_guild(&request) {
         STATE.with_borrow_mut(|state| state.own_nick.insert(guild, app::clock()));
      }
   }
}
