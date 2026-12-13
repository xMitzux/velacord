use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::gateway_send_handler::Verdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      observe,
   },
   entities::Body,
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
      current_user,
      defer,
      local_offset,
      now,
      sleep,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::notify,
};
use velacord_sdk::{
   Event,
   SendOp,
};

const OWN_CHANGE_MS: u64 = 60_000;
const OWN_VOICE_MS: u64 = 8_000;
const SETTLE_MS: u32 = 2_500;
const NOT_READY_RETRY_MS: u32 = 10_000;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "timeouts",
      title = "Timeouts",
      description = "Tell you when a server times you out and when the timeout is lifted early",
      default = true
   )]
   timeouts:  bool,
   #[setting(
      key = "nicknames",
      title = "Nickname changes",
      description = "Tell you when someone else changes your nickname in a server",
      default = true
   )]
   nicknames: bool,
   #[setting(
      key = "voice",
      title = "Voice actions",
      description = "Tell you when a moderator mutes, deafens, moves or disconnects you in voice",
      default = true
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
   hooks:     Vec<Subscription>,
   observer:  Option<Interceptor>,
   sender:    Option<SendHook>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.trim().parse().ok())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn digits(text: &str) -> Option<i64> {
   if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   text.parse().ok()
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let year = if month <= 2 { year - 1 } else { year };
   let era = year.div_euclid(400);
   let year_of_era = year - era * 400;
   let shifted_month = if month > 2 { month - 3 } else { month + 9 };
   let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   era * 146_097 + day_of_era - 719_468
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
   let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - zone_minutes * 60;
   u64::try_from(seconds).ok().map(|seconds| seconds * 1000)
}

fn stamp(at: u64) -> String {
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0) + offset;
   let days = local.div_euclid(DAY_MS) + 719_468;
   let era = days.div_euclid(146_097);
   let day_of_era = days.rem_euclid(146_097);
   let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let month_index = (5 * day_of_year + 2) / 153;
   let day = day_of_year - (153 * month_index + 2) / 5 + 1;
   let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
   let year = year_of_era + era * 400 + i64::from(month <= 2);
   let month_name = usize::try_from(month - 1).ok().and_then(|index| MONTHS.get(index)).copied().unwrap_or("");
   let ms = local.rem_euclid(DAY_MS);
   format!("{day} {month_name} {year}, {:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}

fn membership_of(member: &Value) -> Membership {
   let nick = member
      .get("nick")
      .filter(|nick| nick.kind() == Kind::Text)
      .and_then(|nick| nick.text())
      .filter(|nick| !nick.is_empty());
   let timeout_until = member
      .get("communication_disabled_until")
      .and_then(|until| until.text())
      .and_then(|until| parse_time(&until));
   Membership { nick, timeout_until }
}

async fn learn_everything() {
   let me = loop {
      if let Some(me) = current_user() {
         break me;
      }
      sleep(NOT_READY_RETRY_MS).await;
   };
   match sql(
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
               let member = Value::parse(&text_of(row.get(1))?)?;
               Some((guild, membership_of(&member)))
            })
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| {
            for (guild, membership) in learned {
               state.members.entry(guild).or_insert(membership);
            }
         });
      },
      Err(err) => write(Level::Warn, &format!("mod-watch: reading memberships: {err}")),
   }
   STATE.with_borrow_mut(|state| state.learned = true);
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = sql(query.to_owned(), vec![key]).await.ok()?;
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

async fn member_updated(json: Value) {
   let Some(me) = current_user() else {
      return;
   };
   if json.get("user").and_then(|user| number(&user.get("id")?)) != Some(me) {
      return;
   }
   let Some(guild) = json.get("guild_id").and_then(|id| number(&id)) else {
      return;
   };
   let fresh = membership_of(&json);
   let before = STATE.with_borrow_mut(|state| {
      let learned = state.learned;
      state.members.insert(guild, fresh.clone()).filter(|_| learned)
   });
   let Some(before) = before else {
      return;
   };
   let options = Options::load();
   let current = now();
   if options.timeouts {
      let was_active = before.timeout_until.is_some_and(|until| until > current);
      let is_active = fresh.timeout_until.is_some_and(|until| until > current);
      if let Some(until) = fresh.timeout_until.filter(|_| is_active)
         && (!was_active || before.timeout_until != Some(until))
      {
         let name = server_name(guild).await;
         notify(
            &format!("You were timed out in {name}"),
            Some(&format!("You can't send messages, react or talk there until {}.", stamp(until))),
            false,
         );
      } else if was_active && !is_active {
         let name = server_name(guild).await;
         notify(
            &format!("Your timeout in {name} was lifted"),
            Some("You can send messages there again."),
            false,
         );
      }
   }
   if options.nicknames && before.nick != fresh.nick {
      sleep(SETTLE_MS).await;
      let own = STATE.with_borrow(|state| {
         state
            .own_nick
            .get(&guild)
            .is_some_and(|at| now().saturating_sub(*at) < OWN_CHANGE_MS)
      });
      if !own {
         let name = server_name(guild).await;
         notify(
            &format!("Your nickname in {name} was changed"),
            Some(&format!(
               "It is now {}, it was {}. Someone with the rights to do so changed it.",
               quoted(fresh.nick.as_ref()),
               quoted(before.nick.as_ref())
            )),
            false,
         );
      }
   }
}

fn voice_of(json: &Value) -> Option<Voice> {
   Some(Voice {
      session: json.get("session_id")?.text()?,
      channel: json.get("channel_id").and_then(|id| number(&id)),
      guild:   json.get("guild_id").and_then(|id| number(&id)),
      mute:    json.get("mute").and_then(|mute| mute.boolean()).unwrap_or(false),
      deaf:    json.get("deaf").and_then(|deaf| deaf.boolean()).unwrap_or(false),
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

async fn voice_updated(json: Value) {
   let Some(me) = current_user() else {
      return;
   };
   if json.get("user_id").and_then(|id| number(&id)) != Some(me) {
      return;
   }
   let Some(fresh) = voice_of(&json) else {
      return;
   };
   let before = STATE.with_borrow_mut(|state| state.voice.replace(fresh.clone()));
   let Some(before) = before.filter(|before| before.session == fresh.session && before.channel.is_some()) else {
      return;
   };
   if !Options::load().voice {
      return;
   }
   if fresh.channel == before.channel {
      if fresh.mute && !before.mute {
         notify("You were server muted", Some(&format!("A moderator muted you in {}.", place_name(&fresh).await)), false);
      } else if !fresh.mute && before.mute {
         notify("Your server mute was lifted", Some(&format!("You can talk in {} again.", place_name(&fresh).await)), false);
      }
      if fresh.deaf && !before.deaf {
         notify("You were server deafened", Some(&format!("A moderator deafened you in {}.", place_name(&fresh).await)), false);
      } else if !fresh.deaf && before.deaf {
         notify("Your server deafen was lifted", Some(&format!("You can hear {} again.", place_name(&fresh).await)), false);
      }
      return;
   }
   sleep(SETTLE_MS).await;
   let own = STATE.with_borrow(|state| now().saturating_sub(state.own_voice) < OWN_VOICE_MS);
   if own {
      return;
   }
   if fresh.channel.is_some() {
      notify("You were moved to another voice channel", Some(&format!("You are now in {}.", place_name(&fresh).await)), false);
   } else {
      notify(
         "You were disconnected from voice",
         Some(&format!("Someone removed you from {}.", place_name(&before).await)),
         false,
      );
   }
}

fn nick_route() -> Route {
   Route {
      method:   Some(Method::Patch),
      endpoint: Endpoint::Path(Pattern {
         prefix: "/guilds/".to_owned(),
         suffix: None,
      }),
   }
}

fn nick_guild(request: &Request) -> Option<u64> {
   let rest = request.path.strip_prefix("/guilds/")?;
   let (guild, tail) = rest.split_once('/')?;
   tail.starts_with("members/@me").then(|| guild.parse().ok())?
}

struct ModWatch;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, gateway_send],
   settings: Options,
   tags: Hook,
   description: "Tells you when a server times you out, changes your nickname, or a moderator mutes, moves or disconnects you in voice",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for ModWatch {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::MemberUpdate, Event::GuildMemberUpdate), (Hook::VoiceState, Event::VoiceStateUpdate)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("mod-watch: no {}: {err:?}", event.name())),
         }
      }
      if hooks.is_empty() {
         return Err("no server events".to_owned());
      }
      let sender = intercept(Hook::OwnVoice.into(), SendOp::VoiceStateUpdate.op())
         .inspect_err(|err| write(Level::Info, &format!("mod-watch: own voice changes unseen: {err:?}")))
         .ok();
      let observer = observe(Hook::OwnNick.into(), &nick_route());
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.observer = Some(observer);
         state.sender = sender;
      });
      defer(Hook::Learn.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::Learn {
         learn_everything().await;
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::MemberUpdate => member_updated(json).await,
         Hook::VoiceState => voice_updated(json).await,
         _ => {},
      }
   }

   fn gateway_send(_tag: Hook, op: u32, _d: String) -> Verdict {
      if op == SendOp::VoiceStateUpdate.op() {
         STATE.with_borrow_mut(|state| state.own_voice = now());
      }
      Verdict::Keep
   }

   async fn discord_response(tag: Hook, request: Request, status: u16, _body: &Body) {
      if tag != Hook::OwnNick || !(200..300).contains(&status) {
         return;
      }
      if let Some(guild) = nick_guild(&request) {
         STATE.with_borrow_mut(|state| state.own_nick.insert(guild, now()));
      }
   }
}
