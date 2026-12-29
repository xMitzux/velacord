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

use velacord_sdk::{
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Takes,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      IdKind,
   },
   screen::{
      self,
      Note,
   },
   store,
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
   hooks:    Vec<Listener>,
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
   STATE.with_borrow(|state| state.until > app::clock())
}

fn start(minutes: u64) -> String {
   let until = app::clock() + minutes * 60_000;
   STATE.with_borrow_mut(|state| {
      if state.until <= app::clock() {
         state.tally = notice::Tally::default();
      }
      state.until = until;
   });
   if let Err(err) = store::write(KEY, &until.to_string()) {
      app::warn(&format!("saving the snooze: {}", err.name()));
   }
   if !TICKING.replace(true) {
      app::later(TIMER, 0);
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
   store::forget(KEY);
   let title = if early {
      "Snooze ended"
   } else {
      "Snooze is over"
   };
   if tally.is_empty() {
      screen::toast(&format!(
         "{title}. Nothing that would have pinged you came in"
      ));
   } else {
      screen::notify(&Note::new(
         &format!(
            "{title}: you missed {}",
            cache::plural(tally.total, "notification", "notifications")
         ),
         &tally.summary(),
      ));
   }
}

fn hold_back(payload: &Heard) -> bool {
   if !snoozing() || notice::already_silent(payload) {
      return false;
   }
   let (Some(me), Some(author)) = (app::me(), payload.author()) else {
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

async fn count(payload: &Heard) {
   if !snoozing() {
      return;
   }
   let (Some(me), Some(author), Some(channel)) = (app::me(), payload.author(), payload.channel())
   else {
      return;
   };
   if author == me || STATE.with_borrow(|state| state.allowed.contains(&author)) {
      return;
   }
   let json = payload;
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
         if notice::role_mentions(&json)
            .iter()
            .any(|role| mine.contains(role))
         {
            let place = cache::place_label(channel, Some(guild)).await;
            STATE.with_borrow_mut(|state| state.tally.add_place(&place));
         }
      },
      notice::Ping::Plain => {},
   }
}

fn minutes_from(arguments: &[(String, Given)]) -> u64 {
   let chosen = arguments.iter().find_map(|argument| {
      match argument.1 {
         commands::Given::Whole(minutes) => Some(minutes),
         _ => None,
      }
   });
   let default = i64::try_from(opts::count("minutes", 30)).unwrap_or(30);
   u64::try_from(chosen.unwrap_or(default).clamp(1, LONGEST_MINUTES)).unwrap_or(30)
}

struct Snooze;

#[velacord_sdk::plugin(
   description: "Silences message notifications for as long as you like with /snooze, without changing your status, and tells you what you missed when it ends. Calls and friend requests still come through",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Snooze {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::picker(
            "minutes",
            "Snooze for",
            "How long /snooze lasts when you don't type a number of minutes",
            &[
               ("15", "15 minutes"),
               ("30", "30 minutes"),
               ("60", "1 hour"),
               ("120", "2 hours"),
            ],
            "30",
         ),
         opts::text(
            "allowed",
            "People who still notify you",
            "These people can still notify you while you snooze",
            "",
         ),
      ]);
      opts::id_lists(&[("allowed", IdKind::People)]);
      let all = Only::ALL;
      let mut hooks = vec![events::listen_first(MESSAGES, "MESSAGE_CREATE", all)?];
      match events::listen(COUNT, "MESSAGE_CREATE", all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => app::note(&format!("missed messages are not counted: {err:?}")),
      }
      let mut commands = Vec::new();
      match commands::add(
         SNOOZE,
         "snooze",
         "Snooze notifications for a while",
         None,
         &Form::Fields(vec![Field {
            name: "minutes".to_owned(),
            about: "How many minutes to snooze".to_owned(),
            takes: Takes::Whole,
            needed: false,
            ..Field::default()
         }]),
      ) {
         Ok(command) => commands.push(command),
         Err(err) => app::note(&format!("no /snooze: {err:?}")),
      }
      match commands::add(WAKE, "wake", "End the snooze now", None, &Form::Words) {
         Ok(command) => commands.push(command),
         Err(err) => app::note(&format!("no /wake: {err:?}")),
      }
      let until = store::read(KEY)
         .and_then(|text| text.trim().parse::<u64>().ok())
         .unwrap_or(0);
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.commands = commands;
         state.allowed = cache::id_list(&opts::words("allowed", ""));
         state.until = until;
      });
      if until > app::clock() && !TICKING.replace(true) {
         app::later(TIMER, 0);
      } else if until != 0 {
         store::forget(KEY);
      }
      Ok(())
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      if tag == MESSAGES && hold_back(payload) {
         notice::silence(payload);
      }
      true
   }

   async fn heard(tag: u32, payload: &Heard) {
      if tag == COUNT {
         count(payload).await;
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == TIMER {
         loop {
            app::sleep(CHECK_MS).await;
            let due = STATE.with_borrow(|state| state.until != 0 && state.until <= app::clock());
            if due {
               finish(false);
            }
         }
      }
   }

   async fn run(tag: u32, call: Call) -> commands::Answer {
      if tag == SNOOZE {
         commands::Answer::Reply(start(minutes_from(&call.given)))
      } else if snoozing() {
         finish(true);
         commands::Answer::Nothing
      } else {
         commands::Answer::Reply("You are not snoozing right now.".to_owned())
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.allowed = cache::id_list(&opts::words("allowed", "")));
   }
}
