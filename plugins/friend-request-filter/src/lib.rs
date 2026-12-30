use velacord_sdk::{
   Hold,
   app,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   rest,
   rest::Method,
   screen,
   screen::Note,
   store,
};

const ONE_DAY: u64 = 86_400_000;
const INCOMING: i64 = 3;
const LOG: &str = "log";
const MOST_KEPT: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Requests,
   List,
}

velacord_sdk::options! {
   rule = one_of Rule {
      *Both "New account and nothing in common",
      Young "Any new account",
      Stranger "Nothing in common, any age",
   },
      "Filter requests from",
      "Nothing in common means no shared server and no shared friend";

   days = number(30.0),
      "New account means younger than (days)",
      "Anything from 1 to 365 days";

   act = one_of Act {
      *Decline "Decline the request",
      Tell "Only tell me",
   },
      "What to do",
      "Declined requests are listed with /filteredrequests, so you can still add someone by hand";

   notify = switch(off),
      "Notify me each time",
      "Send a notification for every filtered request";
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   user:     u64,
   name:     String,
   reason:   String,
   at:       u64,
   declined: bool,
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
   app::clock().saturating_sub(clock::made(user)) / ONE_DAY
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
      events::listen(Hook::Requests, Event::RelationshipAdd, all).hold()?;
      Slash::new(
         "filteredrequests",
         "List the friend requests that were filtered",
      )
      .offer(Hook::List);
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
         .find_map(|key| person.text(key).filter(|name| !name.trim().is_empty()))
         .unwrap_or_else(|| "Someone".to_owned());
      judge(user, name).await;
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      commands::Answer::Reply(listing())
   }
}
