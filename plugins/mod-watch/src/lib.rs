use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   Verdict,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Note,
   },
   wire::{
      self,
      Op,
   },
};

const OWN_CHANGE_MS: u64 = 60_000;
const OWN_VOICE_MS: u64 = 8_000;
const SETTLE_MS: u32 = 2_500;
const NOT_READY_RETRY_MS: u32 = 10_000;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "timeouts",
      title = "Timeouts",
      about = "Tell you when a server times you out and when the timeout is lifted early",
      usual = true
   )]
   timeouts:  bool,
   #[option(
      key = "nicknames",
      title = "Nickname changes",
      about = "Tell you when someone else changes your nickname in a server",
      usual = true
   )]
   nicknames: bool,
   #[option(
      key = "voice",
      title = "Voice actions",
      about = "Tell you when a moderator mutes, deafens, moves or disconnects you in voice",
      usual = true
   )]
   voice:     bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Learn,
   MemberUpdate,
   VoiceState,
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
   hooks:     Vec<Listener>,
   observer:  Option<rest::Watch>,
   sender:    Option<wire::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(value: &Tree) -> Option<u64> {
   value
      .as_id()
      .or_else(|| value.as_text()?.trim().parse().ok())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

fn digits(text: &str) -> Option<i64> {
   if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   text.parse().ok()
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn civil_from_days(days: i64) -> (i64, usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

fn parse_time(text: &str) -> Option<u64> {
   let (date, rest) = text.split_once('T')?;
   let mut date_parts = date.split('-');
   let year = digits(date_parts.next()?)?;
   let month = digits(date_parts.next()?)?;
   let day = digits(date_parts.next()?)?;
   let clock_end = rest.find(['+', '-', 'Z']).unwrap_or(rest.len());
   let (clock, zone) = rest.split_at(clock_end);
   let clock = clock.split('.').next()?;
   let mut clock_parts = clock.split(':');
   let hour = digits(clock_parts.next()?)?;
   let minute = digits(clock_parts.next()?)?;
   let second = clock_parts.next().and_then(digits).unwrap_or(0);
   let zone_minutes = match zone.as_bytes().first() {
      Some(b'+' | b'-') => {
         let sign = if zone.starts_with('-') { -1 } else { 1 };
         let (hours, minutes) = zone[1..].split_once(':').unwrap_or((&zone[1..], "0"));
         sign * (digits(hours)? * 60 + digits(minutes)?)
      },
      _ => 0,
   };
   let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
      - zone_minutes * 60;
   u64::try_from(seconds).ok().map(|seconds| seconds * 1000)
}

fn stamp(at: u64) -> String {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0) + offset;
   let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
   let month_name = MONTHS.get(month).copied().unwrap_or("");
   let ms = local.rem_euclid(DAY_MS);
   format!(
      "{day} {month_name} {year}, {:02}:{:02}",
      ms / 3_600_000,
      ms / 60_000 % 60
   )
}

fn membership_of(member: &Tree) -> Membership {
   let nick = member
      .at("nick")
      .filter(|nick| nick.sort() == Kind::Text)
      .and_then(|nick| nick.as_text())
      .filter(|nick| !nick.is_empty());
   let timeout_until = member
      .text("communication_disabled_until")
      .and_then(|until| parse_time(&until));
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
      app::sleep(NOT_READY_RETRY_MS).await;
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
               let key = text_of(row.first())?;
               let guild = key.split(':').next()?.trim().parse::<u64>().ok()?;
               let member = Tree::parse(&text_of(row.get(1))?)?;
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
   text_of(rows.rows.first()?.first()).filter(|text| !text.is_empty())
}

async fn server_name(guild: u64) -> String {
   lookup(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.name')) FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await
   .unwrap_or_else(|| "a server".to_owned())
}

async fn channel_name(channel: u64) -> Option<String> {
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
   if json.at("user").and_then(|user| number(&user.at("id")?)) != Some(me) {
      return;
   }
   let Some(guild) = json.at("guild_id").and_then(|id| number(&id)) else {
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
               stamp(until)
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
      app::sleep(SETTLE_MS).await;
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
      channel: json.at("channel_id").and_then(|id| number(&id)),
      guild:   json.at("guild_id").and_then(|id| number(&id)),
      mute:    json.truth("mute").unwrap_or(false),
      deaf:    json.truth("deaf").unwrap_or(false),
   })
}

async fn place_name(voice: &Voice) -> String {
   let channel = match voice.channel {
      Some(channel) => channel_name(channel).await,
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
   if json.at("user_id").and_then(|id| number(&id)) != Some(me) {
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
   app::sleep(SETTLE_MS).await;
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
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::MemberUpdate, Event::GuildMemberUpdate),
         (Hook::VoiceState, Event::VoiceStateUpdate),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("mod-watch: no {}: {err:?}", event.name())),
         }
      }
      if hooks.is_empty() {
         return Err("no server events".to_owned());
      }
      let sender = wire::follow(Hook::OwnVoice, Op::Voice)
         .inspect_err(|err| app::note(&format!("mod-watch: own voice changes unseen: {err:?}")))
         .ok();
      let observer = rest::follow(Hook::OwnNick, &nick_route());
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.observer = Some(observer);
         state.sender = sender;
      });
      app::later(Hook::Learn, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Learn {
         learn_everything().await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::MemberUpdate => member_updated(json).await,
         Hook::VoiceState => voice_updated(json).await,
         _ => {},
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
