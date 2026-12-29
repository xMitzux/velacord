use std::cell::RefCell;

use velacord_sdk::{
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Note,
   },
   store,
};

const DAY_MS: u64 = 86_400_000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const INCOMING: i64 = 3;
const LOG: &str = "log";
const MOST_KEPT: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Requests,
   List,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Rule {
   #[offer(value = "both", label = "New account and nothing in common")]
   Both,
   #[offer(value = "young", label = "Any new account")]
   Young,
   #[offer(value = "stranger", label = "Nothing in common, any age")]
   Stranger,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Act {
   #[offer(value = "decline", label = "Decline the request")]
   Decline,
   #[offer(value = "tell", label = "Only tell me")]
   Tell,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "rule",
      title = "Filter requests from",
      about = "Nothing in common means no shared server and no shared friend",
      usual = Rule::Both
   )]
   rule:   Rule,
   #[option(
      key = "days",
      title = "New account means younger than (days)",
      about = "From 1 to 365 days",
      usual = 30.0
   )]
   days:   f64,
   #[option(
      key = "act",
      title = "What to do",
      about = "Declined requests are listed with /filteredrequests, so you can still add someone by hand",
      usual = Act::Decline
   )]
   act:    Act,
   #[option(
      key = "notify",
      title = "Notify me each time",
      about = "Send a notification for every filtered request",
      usual = false
   )]
   notify: bool,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   user:     u64,
   name:     String,
   reason:   String,
   at:       u64,
   declined: bool,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   command: Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_log() -> Vec<Entry> {
   store::load::<Vec<Entry>>(LOG).unwrap_or_default()
}

fn add_log(entry: Entry) {
   let mut log = load_log();
   log.push(entry);
   if log.len() > MOST_KEPT {
      let extra = log.len() - MOST_KEPT;
      log.drain(..extra);
   }
   if let Err(err) = store::save(LOG, &log) {
      app::warn(&format!("friend-request-filter: saving: {}", err.name()));
   }
}

fn age_days(user: u64) -> u64 {
   app::clock().saturating_sub((user >> 22) + DISCORD_EPOCH) / DAY_MS
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped first"
)]
fn young_limit(days: f64) -> u64 {
   if days.is_finite() {
      days.clamp(1.0, 365.0) as u64
   } else {
      30
   }
}

async fn in_common(user: u64) -> Option<bool> {
   let response = rest::get(format!(
      "/users/{user}/profile?with_mutual_guilds=true&with_mutual_friends_count=true"
   ))
   .await
   .ok()?;
   if response.status != 200 {
      return None;
   }
   let profile = response.body.tree()?;
   let servers = profile
      .at("mutual_guilds")
      .map_or(0, |list| list.items().len());
   let friends = profile.id("mutual_friends_count").unwrap_or(0);
   Some(servers > 0 || friends > 0)
}

async fn decline(user: u64) -> bool {
   match rest::send(
      Method::Delete,
      format!("/users/@me/relationships/{user}"),
      None,
   )
   .await
   {
      Ok(response) => response.status < 300,
      Err(err) => {
         app::warn(&format!("friend-request-filter: declining: {err:?}"));
         false
      },
   }
}

async fn judge(user: u64, name: String) {
   let options = Options::load();
   let limit = young_limit(options.days);
   let days = age_days(user);
   let young = days < limit;
   if options.rule == Rule::Both && !young {
      return;
   }
   let common = if options.rule == Rule::Young {
      None
   } else {
      in_common(user).await
   };
   let stranger = common == Some(false);
   let filtered = match options.rule {
      Rule::Both => young && stranger,
      Rule::Young => young,
      Rule::Stranger => stranger,
   };
   if !filtered {
      return;
   }
   let reason = match (young, stranger) {
      (true, true) => format!("account {days} days old, nothing in common"),
      (true, false) => format!("account {days} days old"),
      _ => "no shared server or friend".to_owned(),
   };
   let declined = options.act == Act::Decline && decline(user).await;
   add_log(Entry {
      user,
      name: name.clone(),
      reason: reason.clone(),
      at: app::clock(),
      declined,
   });
   if options.notify {
      let what = if declined {
         "Declined a friend request"
      } else {
         "Suspicious friend request"
      };
      screen::notify(&Note::new(what, &format!("{name}: {reason}")));
   }
}

fn listing() -> String {
   let log = load_log();
   if log.is_empty() {
      return "No friend requests were filtered yet.".to_owned();
   }
   let mut lines = vec![format!("**Filtered friend requests** ({})", log.len())];
   for entry in log.iter().rev().take(25) {
      let hours = app::clock().saturating_sub(entry.at) / 3_600_000;
      let when = match hours {
         0 => "just now".to_owned(),
         1..=47 => format!("{hours} h ago"),
         _ => format!("{} days ago", hours / 24),
      };
      let what = if entry.declined { "declined" } else { "kept" };
      lines.push(format!(
         "<@{}> {}, {}, {what} {when}",
         entry.user, entry.name, entry.reason
      ));
   }
   lines.join("\n")
}

struct FriendRequestFilter;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Declines friend requests from brand new accounts you have nothing in common with, and lists them with /filteredrequests",
   warning: "Declines matching friend requests by itself. The last 100 are listed on this PC with name and reason",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendRequestFilter {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hook = events::listen(Hook::Requests, Event::RelationshipAdd, all)?;
      let command = match commands::add(
         Hook::List,
         "filteredrequests",
         "List the friend requests that were filtered",
         None,
         &Form::Words,
      ) {
         Ok(command) => Some(command),
         Err(err) => {
            app::note(&format!(
               "friend-request-filter: no /filteredrequests: {}",
               err.name()
            ));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = vec![hook];
         state.command = command;
      });
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      if json.whole("type") != Some(INCOMING) {
         return;
      }
      let Some(person) = json.at("user") else {
         return;
      };
      let Some(user) = person.id("id") else {
         return;
      };
      if person.truth("bot") == Some(true) {
         return;
      }
      let name = ["global_name", "username"]
         .into_iter()
         .find_map(|key| {
            person
               .field(key)?
               .as_text()
               .filter(|name| !name.trim().is_empty())
         })
         .unwrap_or_else(|| "Someone".to_owned());
      judge(user, name).await;
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      commands::Answer::Reply(listing())
   }
}
