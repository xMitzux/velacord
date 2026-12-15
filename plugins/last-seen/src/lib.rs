mod clock;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      BTreeMap,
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
      defer,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      Value as SettingValue,
      define,
   },
   storage,
   ui::{
      Choice,
      Decorator,
      Piece,
      Rendered,
      add_profile_section,
      choose,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const SEEN_KEY: &str = "seen";
const PEOPLE_LIMIT: usize = 10_000;
const SAVE_DELAY_MS: u32 = 30_000;

const HOOK_UPDATE: u32 = 1;
const HOOK_SEED: u32 = 2;
const HOOK_SAVE: u32 = 3;
const SECTION: u32 = 4;

#[derive(Default)]
struct State {
   online:  HashMap<u64, bool>,
   seen:    HashMap<u64, u64>,
   _hooks:  Vec<Subscription>,
   section: Option<Decorator>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn load_seen() -> HashMap<u64, u64> {
   storage::get(SEEN_KEY)
      .and_then(|text| BTreeMap::<String, u64>::parse(&text))
      .unwrap_or_default()
      .into_iter()
      .filter_map(|(id, at)| Some((id.parse().ok()?, at)))
      .collect()
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = STATE.with_borrow_mut(|state| {
      if state.seen.len() > PEOPLE_LIMIT {
         let mut times = state.seen.values().copied().collect::<Vec<_>>();
         times.sort_unstable_by(|left, right| right.cmp(left));
         let cutoff = times[PEOPLE_LIMIT - 1];
         state.seen.retain(|_, at| *at >= cutoff);
      }
      state
         .seen
         .iter()
         .map(|(id, at)| (id.to_string(), *at))
         .collect::<BTreeMap<_, _>>()
         .to_json()
   });
   if let Err(err) = storage::set(SEEN_KEY, &json) {
      write(Level::Warn, &format!("last-seen: saving failed: {}", err.name()));
   }
}

fn define_settings() {
   define(&[Spec {
      key:         "forget".to_owned(),
      title:       "Forget all last seen times".to_owned(),
      description: Some("Deletes every last seen time saved on this device".to_owned()),
      kind:        Kind::Button(None),
   }]);
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value?.unsigned()
}

fn presence_user(presence: &Value) -> Option<u64> {
   id_of(presence.get("user_id")).or_else(|| id_of(presence.get("user")?.get("id")))
}

fn is_online(status: &str) -> bool {
   status != "offline" && status != "invisible"
}

fn invalidate(user: u64) {
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.invalidate(Some(user));
      }
   });
}

fn observe(user: u64, status: &str) {
   if Some(user) == current_user() {
      return;
   }
   let online = is_online(status);
   let (went_offline, came_online) = STATE.with_borrow_mut(|state| {
      let before = state.online.insert(user, online);
      let went_offline = before == Some(true) && !online;
      if went_offline {
         state.seen.insert(user, now());
      }
      (went_offline, online && before != Some(true))
   });
   if went_offline {
      save_soon();
   }
   if went_offline || came_online {
      invalidate(user);
   }
}

fn seed(presence: &Value) {
   let (Some(user), Some(status)) = (presence_user(presence), presence.get("status").and_then(|status| status.text())) else {
      return;
   };
   if Some(user) == current_user() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.online.insert(user, is_online(&status));
   });
}

fn seed_all(json: &Value) {
   match json.kind() {
      JsonKind::Array => {
         for presence in json.items() {
            seed(&presence);
         }
      },
      JsonKind::Object => {
         if let Some(presences) = json.get("presences").filter(|list| list.kind() == JsonKind::Array) {
            seed_all(&presences);
         }
         let Some(merged) = json.get("merged_presences") else {
            return;
         };
         if let Some(friends) = merged.get("friends") {
            seed_all(&friends);
         }
         if let Some(guilds) = merged.get("guilds") {
            for guild in guilds.items() {
               seed_all(&guild);
            }
         }
      },
      _ => {},
   }
}

fn section_text(user: u64) -> Option<String> {
   STATE.with_borrow(|state| {
      if state.online.get(&user) == Some(&true) {
         return None;
      }
      state.seen.get(&user).map(|&at| clock::stamp(at))
   })
}

async fn forget_all() {
   let picked = choose(
      Some("Forget all last seen times?".to_owned()),
      Some("This deletes every last seen time saved on this device.".to_owned()),
      vec![
         Choice {
            label:  "Forget".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      toast("Nothing was deleted");
      return;
   }
   STATE.with_borrow_mut(|state| state.seen.clear());
   storage::delete(SEEN_KEY);
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.invalidate(None);
      }
   });
   toast("All last seen times deleted");
}

struct LastSeen;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows on someone's profile when they were last online, learned while Discord is open",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves on this PC when people you come across were last online",
   enabled: false,
)]
impl Plugin for LastSeen {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (tag, event) in [
         (HOOK_UPDATE, "PRESENCE_UPDATE"),
         (HOOK_SEED, "PRESENCES_REPLACE"),
         (HOOK_SEED, GatewayEvent::ReadySupplemental.name()),
      ] {
         match subscribe(tag, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("last-seen: no {event}: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("no presence events in this build".to_owned());
      }
      let section = add_profile_section(SECTION, "Last seen", 62)
         .map_err(|err| format!("no profile section: {}", err.name()))?;
      let seen = load_seen();
      STATE.with_borrow_mut(|state| {
         state.seen = seen;
         state._hooks = hooks;
         state.section = Some(section);
      });
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      if tag == HOOK_SEED {
         seed_all(&json);
         return;
      }
      let Some(user) = presence_user(&json) else {
         return;
      };
      let Some(status) = json.get("status").and_then(|status| status.text()) else {
         return;
      };
      observe(user, &status);
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn setting_pressed(key: String) {
      if key == "forget" {
         forget_all().await;
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {}

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let text = section_text(id)?;
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }
}
