use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   rest,
   screen::{
      self,
      Note,
      PictureShape,
   },
};

const INCOMING: u64 = 3;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Young {
   #[offer(value = "7", label = "7 days")]
   Week,
   #[offer(value = "30", label = "30 days")]
   Month,
   #[offer(value = "90", label = "90 days")]
   Quarter,
}

impl Young {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "every",
      title = "Check every request",
      about = "Send a summary for every friend request, not only for ones that look risky",
      usual = false
   )]
   every: bool,
   #[option(
      key = "young",
      title = "New account means younger than",
      about = "Accounts younger than this count as new",
      usual = Young::Month
   )]
   young: Young,
}

thread_local! {
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

struct Facts {
   age_days:  u64,
   no_avatar: bool,
   servers:   Option<usize>,
   friends:   Option<u64>,
   name:      String,
   avatar:    Option<String>,
}

fn created_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

fn text_of(value: Option<Tree>) -> Option<String> {
   value
      .and_then(|value| value.as_text())
      .filter(|text| !text.is_empty())
}

fn cell_number(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Whole(number) => u64::try_from(*number).ok(),
      Cell::Text(text) => text.parse().ok(),
      _ => None,
   }
}

async fn cached_servers(user: u64) -> Option<usize> {
   let rows = past::ask(
      "SELECT COUNT(*) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{user:020}")],
   )
   .await
   .ok()?;
   cell_number(rows.rows.first()?.first()).and_then(|count| usize::try_from(count).ok())
}

async fn profile(user: u64) -> Option<Tree> {
   let response = rest::get(format!(
      "/users/{user}/profile?with_mutual_guilds=true&with_mutual_friends_count=true"
   ))
   .await
   .inspect_err(|err| app::note(&format!("friend-request-check: profile: {err:?}")))
   .ok()?;
   if response.status != 200 {
      app::note(&format!(
         "friend-request-check: profile HTTP {}",
         response.status
      ));
      return None;
   }
   response.body.tree()
}

async fn gather(user: u64, person: &Tree) -> Facts {
   let name = text_of(person.at("global_name"))
      .or_else(|| text_of(person.at("username")))
      .unwrap_or_else(|| "Someone".to_owned());
   let avatar_hash = text_of(person.at("avatar"));
   let avatar = avatar_hash
      .as_ref()
      .map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"));
   let age_days = app::clock().saturating_sub(created_at(user)) / DAY_MS;
   let fetched = profile(user).await;
   let servers = match fetched
      .as_ref()
      .and_then(|profile| profile.at("mutual_guilds"))
   {
      Some(list) => Some(list.items().len()),
      None => cached_servers(user).await.filter(|count| *count > 0),
   };
   let friends = fetched
      .as_ref()
      .and_then(|profile| profile.at("mutual_friends_count"))
      .and_then(|count| count.as_id());
   Facts {
      age_days,
      no_avatar: avatar_hash.is_none(),
      servers,
      friends,
      name,
      avatar,
   }
}

fn age_words(days: u64) -> String {
   match days {
      0 => "created today".to_owned(),
      1 => "1 day old".to_owned(),
      2..=60 => format!("{days} days old"),
      61..=729 => format!("{} months old", days / 30),
      _ => format!("{} years old", days / 365),
   }
}

fn plural(count: u64, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

fn summary(facts: &Facts, young_days: u64) -> (bool, String) {
   let young = facts.age_days < young_days;
   let no_ties = facts.servers == Some(0) && facts.friends.unwrap_or(0) == 0;
   let mut parts = vec![format!("Account {}", age_words(facts.age_days))];
   match facts.servers {
      Some(0) => parts.push("no shared servers".to_owned()),
      Some(count) => parts.push(plural(count as u64, "shared server", "shared servers")),
      None => {},
   }
   match facts.friends {
      Some(0) => parts.push("no shared friends".to_owned()),
      Some(count) => parts.push(plural(count, "shared friend", "shared friends")),
      None => {},
   }
   if facts.no_avatar {
      parts.push("no profile picture".to_owned());
   }
   let mut body = parts.join(" · ");
   let risky = young || no_ties;
   if risky {
      body.push_str(
         ". Scammers often send requests like this, so be careful with links, files and offers.",
      );
   }
   (risky, body)
}

async fn check(person: Tree) {
   let Some(user) = person.id("id") else {
      return;
   };
   if person.truth("bot").unwrap_or(false) {
      return;
   }
   let options = Options::load();
   let facts = gather(user, &person).await;
   let (risky, body) = summary(&facts, options.young.days());
   if !risky && !options.every {
      return;
   }
   let title = if risky {
      format!("Careful with the friend request from {}", facts.name)
   } else {
      format!("Friend request from {}", facts.name)
   };
   match facts.avatar {
      Some(url) => screen::notify(&Note::new(&title, &body).with(&url, PictureShape::Circle)),
      None => screen::notify(&Note::new(&title, &body)),
   }
}

struct FriendRequestCheck;

#[velacord_sdk::plugin(
   options: Options,
   description: "Tells you when a friend request comes from a brand-new account or from someone you share no servers or friends with",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for FriendRequestCheck {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hook = events::listen(0u32, "RELATIONSHIP_ADD", all)?;
      HOOKS.set(vec![hook]);
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      if json.id("type") != Some(INCOMING) {
         return;
      }
      if json.truth("should_notify") == Some(false) {
         return;
      }
      let Some(person) = json.at("user") else {
         return;
      };
      check(person).await;
   }
}
