use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      PictureShape,
      add_menu_action,
      notify,
      notify_picture,
      toast,
   },
};
use velacord_sdk::Event;

const PICKED_KEY: &str = "picked";
const SETTLE_MS: u64 = 30_000;
const QUIET_MS: u64 = 180_000;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "users",
      title = "People to watch (user IDs)",
      description = "User IDs separated by commas. You can also right-click someone and pick Online alerts",
      default = ""
   )]
   users:   String,
   #[setting(
      key = "offline",
      title = "Also when they go offline",
      description = "Get an alert when someone you watch goes offline too",
      default = false
   )]
   offline: bool,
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
   hooks:      Vec<Subscription>,
   menu:       Option<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   storage::get(PICKED_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.text().and_then(|id| id.parse().ok()).or_else(|| item.unsigned()))
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(PICKED_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("online-alerts: saving failed: {err:?}"));
      toast("Couldn't save who you watch");
   }
}

fn watched(user: u64) -> bool {
   ids_in(&Options::load().users).contains(&user) || STATE.with_borrow(|state| state.picked.contains(&user))
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|id| id.parse().ok()).or_else(|| value.unsigned())
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()).filter(|text| !text.is_empty()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok().filter(|text| !text.is_empty()),
      _ => None,
   }
}

async fn who(user: u64) -> (String, Option<String>) {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
       '$.username'), json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{user:020}")],
   )
   .await
   .ok();
   let row = rows.as_ref().and_then(|rows| rows.rows.first());
   let name = row
      .and_then(|row| cell_text(row.first()).or_else(|| cell_text(row.get(1))))
      .unwrap_or_else(|| "Someone you watch".to_owned());
   let avatar = row
      .and_then(|row| cell_text(row.get(2)))
      .map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"));
   (name, avatar)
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
      Some(url) => notify_picture(&title, Some(body), false, &url, PictureShape::Circle),
      None => notify(&title, Some(body), false),
   }
}

fn change(user: u64, status: String) -> Option<String> {
   if Some(user) == current_user() {
      return None;
   }
   let offline_too = Options::load().offline;
   let is_watched = watched(user);
   STATE.with_borrow_mut(|state| {
      let settled = state.seeded || now().saturating_sub(state.started) > SETTLE_MS;
      let previous = state.statuses.insert(user, status.clone());
      if !is_watched {
         return None;
      }
      let was_online = previous.as_deref().map_or(!settled, |before| before != "offline");
      let is_online = status != "offline";
      let wanted = (is_online && !was_online) || (offline_too && !is_online && was_online && previous.is_some());
      if !wanted {
         return None;
      }
      let at = now();
      if state.last_alert.get(&user).is_some_and(|last| at.saturating_sub(*last) < QUIET_MS) && is_online {
         return None;
      }
      state.last_alert.insert(user, at);
      Some(status)
   })
}

fn seed(presence: &Value) {
   let user = id_of(presence.get("user_id")).or_else(|| id_of(presence.get("user").and_then(|user| user.get("id"))));
   let status = presence.get("status").and_then(|status| status.text());
   if let (Some(user), Some(status)) = (user, status) {
      STATE.with_borrow_mut(|state| {
         state.statuses.insert(user, status);
      });
   }
}

fn seed_all(json: &Value) {
   if json.kind() == Kind::Array {
      for presence in json.items() {
         seed(&presence);
      }
      return;
   }
   let Some(merged) = json.get("merged_presences") else {
      return;
   };
   if let Some(friends) = merged.get("friends") {
      for presence in friends.items() {
         seed(&presence);
      }
   }
   if let Some(guilds) = merged.get("guilds") {
      for guild in guilds.items() {
         for presence in guild.items() {
            seed(&presence);
         }
      }
   }
   STATE.with_borrow_mut(|state| state.seeded = true);
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Online alerts".to_owned(),
         icon:   Some(Icon::Mana("UserStatus".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![Choice {
         label:  "Alert me when they come online".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

struct OnlineAlerts;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Sends you an alert when people you pick come online",
   warning: "Saves the IDs of the people you pick with a right click on this PC. Nothing is sent anywhere",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for OnlineAlerts {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = ["PRESENCE_UPDATE", "PRESENCES_REPLACE", Event::ReadySupplemental.name()]
         .into_iter()
         .filter_map(|event| {
            subscribe(Hook::Presence.into(), event, all)
               .inspect_err(|err| write(Level::Info, &format!("online-alerts: no {event}: {err:?}")))
               .ok()
         })
         .collect::<Vec<_>>();
      if hooks.is_empty() {
         return Err("no presence events in this build".to_owned());
      }
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &menu_row())
         .inspect_err(|err| write(Level::Info, &format!("online-alerts: no menu row: {}", err.name())))
         .ok();
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.started = now();
         state.hooks = hooks;
         state.menu = menu;
      });
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      if payload.event() != "PRESENCE_UPDATE" {
         seed_all(&json);
         return;
      }
      let Some(user) = id_of(json.get("user").and_then(|user| user.get("id"))) else {
         return;
      };
      let Some(status) = json.get("status").and_then(|status| status.text()) else {
         return;
      };
      if let Some(status) = change(user, status) {
         alert(user, &status).await;
      }
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      Some(id) != current_user()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      let label = if watched(id) {
         "Stop online alerts for them"
      } else {
         "Alert me when they come online"
      };
      vec![Choice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      }]
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         toast("This person is in the plugin settings. Remove them there to stop alerts");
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
         toast("You will get an alert when they come online");
      } else {
         toast("Online alerts for this person are off");
      }
   }
}
