mod cache;
mod clock;
mod notice;
mod opts;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::{
   commands_handler::Outcome as PlainOutcome,
   rewrite_handler::Verdict,
};
use velacord::plugin::{
   commands::{
      Argument,
      Command,
      Outcome,
      Parameter,
      ParameterKind,
      Value as CommandValue,
      declare,
      register,
   },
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
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   settings::{
      IdKind,
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
   ui::{
      notify,
      toast,
   },
};

const MESSAGES: u32 = 1;
const COUNT: u32 = 2;
const SNOOZE: u32 = 3;
const WAKE: u32 = 4;
const TIMER: u32 = 5;
const KEY: &str = "until";
const CHECK_MS: u32 = 15_000;
const LONGEST_MINUTES: i64 = 24 * 60;

#[derive(Default)]
struct State {
   hooks:    Vec<Subscription>,
   commands: Vec<Command>,
   until:    u64,
   allowed:  HashSet<u64>,
   tally:    notice::Tally,
   roles:    HashMap<u64, HashSet<u64>>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static TICKING: Flag<bool> = const { Flag::new(false) };
}

fn snoozing() -> bool {
   STATE.with_borrow(|state| state.until > now())
}

fn start(minutes: u64) -> String {
   let until = now() + minutes * 60_000;
   STATE.with_borrow_mut(|state| {
      if state.until <= now() {
         state.tally = notice::Tally::default();
      }
      state.until = until;
   });
   if let Err(err) = storage::set(KEY, &until.to_string()) {
      write(Level::Warn, &format!("saving the snooze: {}", err.name()));
   }
   if !TICKING.replace(true) {
      defer(TIMER, 0);
   }
   format!(
      "Notifications are snoozed until {}. Messages still arrive, they just won't ping you. Use /wake to end it early.",
      clock::time(until)
   )
}

fn finish(early: bool) {
   let tally = STATE.with_borrow_mut(|state| {
      state.until = 0;
      std::mem::take(&mut state.tally)
   });
   storage::delete(KEY);
   let title = if early { "Snooze ended" } else { "Snooze is over" };
   if tally.is_empty() {
      toast(&format!("{title}. Nothing that would have pinged you came in"));
   } else {
      notify(
         &format!(
            "{title}: you missed {}",
            cache::plural(tally.total, "notification", "notifications")
         ),
         Some(&tally.summary()),
         false,
      );
   }
}

fn hold_back(payload: &Payload) -> bool {
   if !snoozing() || notice::already_silent(payload) {
      return false;
   }
   let (Some(me), Some(author)) = (current_user(), payload.author()) else {
      return false;
   };
   author != me && !STATE.with_borrow(|state| state.allowed.contains(&author))
}

async fn my_roles(guild: u64, me: u64) -> HashSet<u64> {
   if let Some(roles) = STATE.with_borrow(|state| state.roles.get(&guild).cloned()) {
      return roles;
   }
   let roles = cache::my_roles(guild, me).await;
   STATE.with_borrow_mut(|state| state.roles.insert(guild, roles.clone()));
   roles
}

async fn count(payload: &Payload) {
   if !snoozing() {
      return;
   }
   let (Some(me), Some(author), Some(channel)) = (current_user(), payload.author(), payload.channel()) else {
      return;
   };
   if author == me || STATE.with_borrow(|state| state.allowed.contains(&author)) {
      return;
   }
   let json = payload.json();
   let ping = notice::classify(&json, me);
   match ping {
      notice::Ping::Direct | notice::Ping::Group => {
         let name = notice::author_name(&json);
         STATE.with_borrow_mut(|state| state.tally.add_person(&name));
      },
      notice::Ping::Mention | notice::Ping::Reply | notice::Ping::Everyone => {
         let place = cache::place_label(channel, notice::guild_of(&json)).await;
         STATE.with_borrow_mut(|state| state.tally.add_place(&place));
      },
      notice::Ping::Role => {
         let Some(guild) = notice::guild_of(&json) else {
            return;
         };
         let mine = my_roles(guild, me).await;
         if notice::role_mentions(&json).iter().any(|role| mine.contains(role)) {
            let place = cache::place_label(channel, Some(guild)).await;
            STATE.with_borrow_mut(|state| state.tally.add_place(&place));
         }
      },
      notice::Ping::Plain => {},
   }
}

fn minutes_from(arguments: &[Argument]) -> u64 {
   let chosen = arguments.iter().find_map(|argument| match argument.value {
      CommandValue::Integer(minutes) => Some(minutes),
      _ => None,
   });
   let default = i64::try_from(opts::count("minutes", 30)).unwrap_or(30);
   u64::try_from(chosen.unwrap_or(default).clamp(1, LONGEST_MINUTES)).unwrap_or(30)
}

struct Snooze;

#[velacord_sdk::plugin(
   grants: [rewrite],
   description: "Silences message notifications for as long as you like with /snooze, without changing your status, and tells you what you missed when it ends. Calls and friend requests still come through",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Snooze {
   async fn init() -> Result<(), String> {
      define(&[
         opts::picker(
            "minutes",
            "Snooze for",
            "How long /snooze lasts when you don't type a number of minutes",
            &[("15", "15 minutes"), ("30", "30 minutes"), ("60", "1 hour"), ("120", "2 hours")],
            "30",
         ),
         opts::text("allowed", "People who still notify you", "These people can still notify you while you snooze", ""),
      ]);
      opts::id_lists(&[("allowed", IdKind::Users)]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(MESSAGES, "MESSAGE_CREATE", all)?];
      match subscribe(COUNT, "MESSAGE_CREATE", all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("missed messages are not counted: {err:?}")),
      }
      let mut commands = Vec::new();
      match declare(
         SNOOZE,
         "snooze",
         "Snooze notifications for a while",
         None,
         &[Parameter {
            name:        "minutes".to_owned(),
            description: "How many minutes to snooze".to_owned(),
            kind:        ParameterKind::Integer,
            required:    false,
         }],
      ) {
         Ok(command) => commands.push(command),
         Err(err) => write(Level::Info, &format!("no /snooze: {err:?}")),
      }
      match register(WAKE, "wake", "End the snooze now", None) {
         Ok(command) => commands.push(command),
         Err(err) => write(Level::Info, &format!("no /wake: {err:?}")),
      }
      let until = storage::get(KEY).and_then(|text| text.trim().parse::<u64>().ok()).unwrap_or(0);
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.commands = commands;
         state.allowed = cache::id_list(&opts::words("allowed", ""));
         state.until = until;
      });
      if until > now() && !TICKING.replace(true) {
         defer(TIMER, 0);
      } else if until != 0 {
         storage::delete(KEY);
      }
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == MESSAGES && hold_back(payload) {
         notice::silence(payload);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      if tag == COUNT {
         count(payload).await;
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == TIMER {
         loop {
            sleep(CHECK_MS).await;
            let due = STATE.with_borrow(|state| state.until != 0 && state.until <= now());
            if due {
               finish(false);
            }
         }
      }
   }

   async fn command_with(_tag: u32, arguments: Vec<Argument>, _place: Place) -> Outcome {
      Outcome::Reply(start(minutes_from(&arguments)))
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> PlainOutcome {
      if snoozing() {
         finish(true);
         PlainOutcome::None
      } else {
         PlainOutcome::Reply("You are not snoozing right now.".to_owned())
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.allowed = cache::id_list(&opts::words("allowed", "")));
   }
}
