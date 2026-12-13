use std::cell::RefCell;

use velacord::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::now,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::{
      PictureShape,
      notify,
      notify_picture,
   },
};

const INCOMING: u64 = 3;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Young {
   #[choice(value = "7", label = "7 days")]
   Week,
   #[choice(value = "30", label = "30 days")]
   Month,
   #[choice(value = "90", label = "90 days")]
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "every",
      title = "Check every request",
      description = "Send a summary for every friend request, not only for ones that look risky",
      default = false
   )]
   every: bool,
   #[setting(
      key = "young",
      title = "New account means younger than",
      description = "Accounts younger than this count as new",
      default = Young::Month
   )]
   young: Young,
}

thread_local! {
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

struct Facts {
   age_days:      u64,
   no_avatar:     bool,
   servers:       Option<usize>,
   friends:       Option<u64>,
   name:          String,
   avatar:        Option<String>,
}

fn created_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

fn text_of(value: Option<Value>) -> Option<String> {
   value.and_then(|value| value.text()).filter(|text| !text.is_empty())
}

fn cell_number(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Integer(number) => u64::try_from(*number).ok(),
      Cell::Text(text) => text.parse().ok(),
      _ => None,
   }
}

async fn cached_servers(user: u64) -> Option<usize> {
   let rows = sql(
      "SELECT COUNT(*) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{user:020}")],
   )
   .await
   .ok()?;
   cell_number(rows.rows.first()?.first()).and_then(|count| usize::try_from(count).ok())
}

async fn profile(user: u64) -> Option<Value> {
   let response = get(format!(
      "/users/{user}/profile?with_mutual_guilds=true&with_mutual_friends_count=true"
   ))
   .await
   .inspect_err(|err| write(Level::Info, &format!("friend-request-check: profile: {err:?}")))
   .ok()?;
   if response.status != 200 {
      write(Level::Info, &format!("friend-request-check: profile HTTP {}", response.status));
      return None;
   }
   Value::parse(&response.body)
}

async fn gather(user: u64, person: &Value) -> Facts {
   let name = text_of(person.get("global_name"))
      .or_else(|| text_of(person.get("username")))
      .unwrap_or_else(|| "Someone".to_owned());
   let avatar_hash = text_of(person.get("avatar"));
   let avatar = avatar_hash
      .as_ref()
      .map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"));
   let age_days = now().saturating_sub(created_at(user)) / DAY_MS;
   let fetched = profile(user).await;
   let servers = match fetched.as_ref().and_then(|profile| profile.get("mutual_guilds")) {
      Some(list) => Some(list.items().len()),
      None => cached_servers(user).await.filter(|count| *count > 0),
   };
   let friends = fetched
      .as_ref()
      .and_then(|profile| profile.get("mutual_friends_count"))
      .and_then(|count| count.unsigned());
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
      body.push_str(". Scammers often send requests like this, so be careful with links, files and offers.");
   }
   (risky, body)
}

async fn check(person: Value) {
   let Some(user) = person.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if person.get("bot").and_then(|bot| bot.boolean()).unwrap_or(false) {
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
      Some(url) => notify_picture(&title, Some(&body), false, &url, PictureShape::Circle),
      None => notify(&title, Some(&body), false),
   }
}

struct FriendRequestCheck;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   settings: Options,
   description: "Tells you when a friend request comes from a brand-new account or from someone you share no servers or friends with",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for FriendRequestCheck {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = subscribe(0, "RELATIONSHIP_ADD", all)?;
      HOOKS.set(vec![hook]);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if json.get("type").and_then(|kind| kind.unsigned()) != Some(INCOMING) {
         return;
      }
      if json.get("should_notify").and_then(|flag| flag.boolean()) == Some(false) {
         return;
      }
      let Some(person) = json.get("user") else {
         return;
      };
      check(person).await;
   }
}
