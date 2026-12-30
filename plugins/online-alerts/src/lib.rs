use std::collections::{
   BTreeSet,
   HashMap,
};

use velacord_sdk::{
   Hold,
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
   },
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   names,
   screen,
   screen::{
      Note,
      PictureShape,
   },
   store,
};

const PICKED_KEY: &str = "picked";
const CALM_DOWN: u64 = 30_000;
const QUIET_MS: u64 = 180_000;

velacord_sdk::options! {
   users = line,
      "People to watch (user IDs)",
      "User IDs separated by commas. You can also right-click someone and pick Online alerts";

   offline = switch(off),
      "Also when they go offline",
      "Get an alert when someone you watch goes offline too";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Presence,
   Menu,
}

#[derive(Default)]
struct State {
   picked:     BTreeSet<u64>,
   statuses:   HashMap<u64, String>,
   last_alert: HashMap<u64, u64>,
   started:    u64,
   seeded:     bool,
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

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(PICKED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| {
               item
                  .as_text()
                  .and_then(|id| id.parse().ok())
                  .or_else(|| item.as_id())
            })
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(PICKED_KEY, &format!("[{list}]")) {
      app::warn(&format!("online-alerts: saving failed: {err:?}"));
      screen::toast("Couldn't save who you watch");
   }
}

fn watched(user: u64) -> bool {
   ids_in(&Options::load().users).contains(&user)
      || STATE.with_borrow(|state| state.picked.contains(&user))
}

async fn who(user: u64) -> (String, Option<String>) {
   let person = names::profile(user).await.unwrap_or_default();
   let name = person
      .name()
      .unwrap_or_else(|| "Someone you watch".to_owned());
   (name, person.picture())
}

fn status_words(status: &str) -> &'static str {
   match status {
      "idle" => "is online and idle",
      "dnd" => "is online on do not disturb",
      "offline" => "went offline",
      _ => "is online",
   }
}

async fn alert(user: u64, status: &str) {
   let (name, avatar) = who(user).await;
   let title = format!("{name} {}", status_words(status));
   let body = if status == "offline" {
      "You get this because you turned on online alerts for them"
   } else {
      "Say hi while they are around"
   };
   match avatar {
      Some(url) => screen::notify(&Note::new(&title, body).with(&url, PictureShape::Circle)),
      None => screen::notify(&Note::new(&title, body)),
   }
}

fn change(user: u64, status: String) -> Option<String> {
   if Some(user) == app::me() {
      return None;
   }
   let offline_too = Options::load().offline;
   let is_watched = watched(user);
   STATE.with_borrow_mut(|state| {
      let settled = state.seeded || app::clock().saturating_sub(state.started) > CALM_DOWN;
      let previous = state.statuses.insert(user, status.clone());
      if !is_watched {
         return None;
      }
      let was_online = previous
         .as_deref()
         .map_or(!settled, |before| before != "offline");
      let is_online = status != "offline";
      let wanted = (is_online && !was_online)
         || (offline_too && !is_online && was_online && previous.is_some());
      if !wanted {
         return None;
      }
      let at = app::clock();
      if state
         .last_alert
         .get(&user)
         .is_some_and(|last| at.saturating_sub(*last) < QUIET_MS)
         && is_online
      {
         return None;
      }
      state.last_alert.insert(user, at);
      Some(status)
   })
}

fn seed(presence: &Tree) {
   let user = presence.id("user_id").or_else(|| {
      presence
         .at("user")
         .and_then(|user| user.at("id"))
         .and_then(|value| value.id(""))
   });
   let status = presence.text("status");
   if let (Some(user), Some(status)) = (user, status) {
      STATE.with_borrow_mut(|state| {
         state.statuses.insert(user, status);
      });
   }
}

fn seed_all(json: &Tree) {
   if json.sort() == Kind::List {
      for presence in json.items() {
         seed(&presence);
      }
      return;
   }
   let Some(merged) = json.at("merged_presences") else {
      return;
   };
   if let Some(friends) = merged.at("friends") {
      for presence in friends.items() {
         seed(&presence);
      }
   }
   if let Some(guilds) = merged.at("guilds") {
      for guild in guilds.items() {
         for presence in guild.items() {
            seed(&presence);
         }
      }
   }
   STATE.with_borrow_mut(|state| state.seeded = true);
}

fn row_for_menu() -> Row {
   Row::new("Online alerts", "UserStatus")
      .asking()
      .with(vec![Choice::new("Alert me when they come online")])
}

struct OnlineAlerts;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Sends you an alert when people you pick come online",
   warning: "Saves the IDs of the people you pick with a right click on this PC. Nothing is sent anywhere",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for OnlineAlerts {
   async fn start() -> Result<(), String> {
      if !events::watch(
         [
            "PRESENCE_UPDATE",
            "PRESENCES_REPLACE",
            Event::ReadySupplemental.name(),
         ]
         .map(|event| (Hook::Presence, event)),
      ) {
         return Err("who comes online can't be followed here".to_owned());
      }
      menus::add(Hook::Menu, On::Person, &row_for_menu()).offer("the menu stays without its row");
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.started = app::clock();
      });
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      if payload.name.clone() != "PRESENCE_UPDATE" {
         seed_all(&json);
         return;
      }
      let Some(user) = json
         .at("user")
         .and_then(|user| user.at("id"))
         .and_then(|value| value.id(""))
      else {
         return;
      };
      let Some(status) = json.text("status") else {
         return;
      };
      if let Some(status) = change(user, status) {
         alert(user, &status).await;
      }
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      Some(id) != app::me()
   }

   fn row_children(_tag: Hook, _target: On, id: u64) -> Vec<Choice> {
      let label = if watched(id) {
         "Stop online alerts for them"
      } else {
         "Alert me when they come online"
      };
      vec![Choice::new(label)]
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         screen::toast("This person is in the plugin settings. Remove them there to stop alerts");
         return;
      }
      let now_watched = STATE.with_borrow_mut(|state| {
         let added = if state.picked.remove(&id) {
            false
         } else {
            state.picked.insert(id);
            true
         };
         save_picked(&state.picked);
         added
      });
      if now_watched {
         screen::toast("You will get an alert when they come online");
      } else {
         screen::toast("Online alerts for this person are off");
      }
   }
}
