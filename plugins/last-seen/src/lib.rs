use std::collections::{
   BTreeMap,
   HashMap,
};

use velacord_sdk::{
   ToJson as _,
   Tree,
   app,
   clock,
   data,
   events,
   events::Heard,
   marks,
   marks::{
      Drawing,
      Marker,
   },
   options,
   options::OptionRow,
   screen,
   store,
};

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
   section: Option<Marker>,
}

velacord_sdk::memory! {
   STATE: State;
   SAVING: Cell<bool>;
}

fn load_seen() -> HashMap<u64, u64> {
   store::load::<BTreeMap<String, u64>>(SEEN_KEY)
      .unwrap_or_default()
      .into_iter()
      .filter_map(|(id, at)| Some((id.parse().ok()?, at)))
      .collect()
}

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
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
   if let Err(err) = store::write(SEEN_KEY, &json) {
      app::warn(&format!("last-seen: saving failed: {}", err.name()));
   }
}

fn set_up_settings() {
   options::show(&[OptionRow::button([
      "forget",
      "Forget all last seen times",
      "Deletes every last seen time saved on this device",
   ])]);
}

fn presence_user(presence: &Tree) -> Option<u64> {
   presence
      .id("user_id")
      .or_else(|| presence.at("user")?.id("id"))
}

fn is_online(status: &str) -> bool {
   status != "offline" && status != "invisible"
}

fn invalidate(user: u64) {
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.refresh(Some(user));
      }
   });
}

fn observe(user: u64, status: &str) {
   if Some(user) == app::me() {
      return;
   }
   let online = is_online(status);
   let (went_offline, came_online) = STATE.with_borrow_mut(|state| {
      let before = state.online.insert(user, online);
      let went_offline = before == Some(true) && !online;
      if went_offline {
         state.seen.insert(user, app::clock());
      }
      (went_offline, online && before != Some(true))
   });
   if went_offline {
      write_shortly();
   }
   if went_offline || came_online {
      invalidate(user);
   }
}

fn seed(presence: &Tree) {
   let (Some(user), Some(status)) = (presence_user(presence), presence.text("status")) else {
      return;
   };
   if Some(user) == app::me() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.online.insert(user, is_online(&status));
   });
}

fn seed_all(json: &Tree) {
   match json.sort() {
      data::Kind::List => {
         for presence in json.items() {
            seed(&presence);
         }
      },
      data::Kind::Object => {
         if let Some(presences) = json
            .at("presences")
            .filter(|list| list.sort() == data::Kind::List)
         {
            seed_all(&presences);
         }
         let Some(merged) = json.at("merged_presences") else {
            return;
         };
         if let Some(friends) = merged.at("friends") {
            seed_all(&friends);
         }
         if let Some(guilds) = merged.at("guilds") {
            for guild in guilds.items() {
               seed_all(&guild);
            }
         }
      },
      _ => {},
   }
}

fn words_of_section(user: u64) -> Option<String> {
   STATE.with_borrow(|state| {
      if state.online.get(&user) == Some(&true) {
         return None;
      }
      state.seen.get(&user).map(|&at| clock::short_recent(at))
   })
}

async fn forget_all() {
   let picked = screen::ask(
      Some("Forget all last seen times?".to_owned()),
      Some("This deletes every last seen time saved on this device.".to_owned()),
      screen::risky_or_cancel("Forget"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("All of it is still there");
      return;
   }
   STATE.with_borrow_mut(|state| state.seen.clear());
   store::forget(SEEN_KEY);
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.refresh(None);
      }
   });
   screen::toast("All last seen times deleted");
}

struct LastSeen;

#[velacord_sdk::plugin(
   description: "Shows on someone's profile when they were last online, learned while Discord is open",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves on this PC when people you come across were last online",
   enabled: false,
)]
impl Plugin for LastSeen {
   async fn start() -> Result<(), String> {
      set_up_settings();
      if !events::watch([
         (HOOK_UPDATE, "PRESENCE_UPDATE"),
         (HOOK_SEED, "PRESENCES_REPLACE"),
         (HOOK_SEED, events::Event::ReadySupplemental.name()),
      ]) {
         return Err("who comes online can't be followed here".to_owned());
      }
      let section = marks::add_section(SECTION, "Last seen", 62)
         .map_err(|err| format!("the profile stays without its section: {}", err.name()))?;
      let seen = load_seen();
      STATE.with_borrow_mut(|state| {
         state.seen = seen;
         state.section = Some(section);
      });
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      if tag == HOOK_SEED {
         seed_all(&json);
         return;
      }
      let Some(user) = presence_user(&json) else {
         return;
      };
      let Some(status) = json.text("status") else {
         return;
      };
      observe(user, &status);
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn pressed(key: String) {
      if key == "forget" {
         forget_all().await;
      }
   }

   async fn changed(_key: String, _value: options::Value) {}

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = words_of_section(id)?;
      Some(Drawing::words(text, None))
   }
}
