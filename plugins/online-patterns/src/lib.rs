mod clock;
mod kit;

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

use exports::velacord::plugin::ui_handler::Event;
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
      define,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Choice,
      Mounted,
      Node,
      ProfileTab,
      Progress,
      Space,
      TextStyle,
      add_profile_tab,
      choose,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const SAVED_KEY: &str = "online";
const KEEP_DAYS: i64 = 28;
const WEEK_DAYS: i64 = 7;
const FRIEND_LIMIT: usize = 300;
const HOURS: usize = 24;
const WINDOW: usize = 3;
const TICK_MS: u32 = 60_000;
const STALE_MS: u64 = 180_000;
const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;
const SAVE_DELAY_MS: u32 = 30_000;
const FRIEND: i64 = 1;
const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const HOOK_READY: u32 = 1;
const HOOK_SUPPLEMENTAL: u32 = 2;
const HOOK_PRESENCES: u32 = 3;
const HOOK_PRESENCE: u32 = 4;
const HOOK_FRIEND_ADD: u32 = 5;
const HOOK_FRIEND_REMOVE: u32 = 6;
const HOOK_SAVE: u32 = 7;
const HOOK_TICK: u32 = 8;
const TAB: u32 = 20;

const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DaySlots {
   day:   i64,
   slots: String,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Friend {
   user: u64,
   days: Vec<DaySlots>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   since:    u64,
   observed: Vec<i64>,
   friends:  Vec<Friend>,
}

#[derive(Default)]
struct State {
   friends: HashSet<u64>,
   open:    HashMap<u64, u64>,
   pending: HashMap<(u64, i64, usize), u64>,
   hooks:   Vec<Subscription>,
   tab:     Option<ProfileTab>,
}

thread_local! {
   static SAVED: RefCell<Option<Saved>> = const { RefCell::new(None) };
   static STATE: RefCell<State> = RefCell::default();
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static TAB_VIEW: RefCell<Option<Mounted>> = const { RefCell::new(None) };
}

fn define_settings() {
   define(&[Spec {
      key:         "wipe".to_owned(),
      title:       "Delete all online times".to_owned(),
      description: Some("Deletes everything this plugin recorded about when your friends are online".to_owned()),
      kind:        Kind::Button(None),
   }]);
}

fn with_saved<R>(work: impl FnOnce(&mut Saved) -> R) -> R {
   SAVED.with_borrow_mut(|saved| {
      let saved = saved.get_or_insert_with(|| {
         storage::get(SAVED_KEY)
            .and_then(|text| Saved::parse(&text))
            .unwrap_or_default()
      });
      if saved.since == 0 {
         saved.since = now();
      }
      work(saved)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   sleep(SAVE_DELAY_MS).await;
   SAVING.set(false);
   save_now();
}

fn last_day(friend: &Friend) -> i64 {
   friend.days.iter().map(|entry| entry.day).max().unwrap_or(0)
}

fn save_now() {
   let json = with_saved(|saved| {
      let oldest = clock::day(now()) - KEEP_DAYS;
      saved.observed.retain(|day| *day > oldest);
      for friend in &mut saved.friends {
         friend.days.retain(|entry| entry.day > oldest);
      }
      saved.friends.retain(|friend| !friend.days.is_empty());
      if saved.friends.len() > FRIEND_LIMIT {
         saved.friends.sort_by_key(|friend| std::cmp::Reverse(last_day(friend)));
         saved.friends.truncate(FRIEND_LIMIT);
      }
      saved.to_json()
   });
   if let Err(err) = storage::set(SAVED_KEY, &json) {
      write(Level::Warn, &format!("saving online times: {}", err.name()));
      toast("Couldn't save online times");
   }
}

fn slot_value(letter: u8) -> u64 {
   DIGITS
      .iter()
      .position(|digit| *digit == letter)
      .map_or(0, |at| at as u64)
}

fn slots_of(text: &str) -> [u64; HOURS] {
   let mut slots = [0; HOURS];
   for (slot, letter) in slots.iter_mut().zip(text.bytes()) {
      *slot = slot_value(letter);
   }
   slots
}

fn slots_text(slots: &[u64; HOURS]) -> String {
   slots
      .iter()
      .map(|minutes| char::from(DIGITS[usize::try_from((*minutes).min(60)).unwrap_or(60)]))
      .collect()
}

fn add_span(user: u64, from: u64, to: u64) {
   if to <= from || to - from > STALE_MS {
      return;
   }
   STATE.with_borrow_mut(|state| {
      let mut cursor = from;
      while cursor < to {
         let end = to.min(cursor + HOUR_MS - clock::into_hour(cursor));
         let end = if end <= cursor { to } else { end };
         *state
            .pending
            .entry((user, clock::day(cursor), clock::hour(cursor)))
            .or_insert(0) += end - cursor;
         cursor = end;
      }
   });
}

fn commit() {
   let today = clock::day(now());
   let ready = STATE.with_borrow_mut(|state| {
      let mut ready = Vec::new();
      for ((user, day, hour), ms) in &mut state.pending {
         if *ms >= MINUTE_MS {
            ready.push((*user, *day, *hour, *ms / MINUTE_MS));
            *ms %= MINUTE_MS;
         }
      }
      state.pending.retain(|(_, day, _), ms| *ms > 0 && *day >= today - 1);
      ready
   });
   let changed = with_saved(|saved| {
      let new_day = !saved.observed.contains(&today);
      if new_day {
         saved.observed.push(today);
      }
      let counted = !ready.is_empty();
      for (user, day, hour, minutes) in ready {
         let index = match saved.friends.iter().position(|friend| friend.user == user) {
            Some(index) => index,
            None => {
               saved.friends.push(Friend {
                  user,
                  days: Vec::new(),
               });
               saved.friends.len() - 1
            },
         };
         let friend = &mut saved.friends[index];
         let entry = match friend.days.iter().position(|entry| entry.day == day) {
            Some(at) => &mut friend.days[at],
            None => {
               friend.days.push(DaySlots {
                  day,
                  slots: slots_text(&[0; HOURS]),
               });
               let last = friend.days.len() - 1;
               &mut friend.days[last]
            },
         };
         let mut slots = slots_of(&entry.slots);
         slots[hour.min(HOURS - 1)] = (slots[hour.min(HOURS - 1)] + minutes).min(60);
         entry.slots = slots_text(&slots);
      }
      new_day || counted
   });
   if changed {
      save_soon();
   }
}

fn tick() {
   let at = now();
   let spans = STATE.with_borrow_mut(|state| {
      state
         .open
         .iter_mut()
         .map(|(user, since)| {
            let from = *since;
            *since = at;
            (*user, from)
         })
         .collect::<Vec<_>>()
   });
   for (user, from) in spans {
      add_span(user, from, at);
   }
   commit();
}

fn stop_all() {
   tick();
   STATE.with_borrow_mut(|state| state.open.clear());
}

fn set_online(user: u64, online: bool) {
   let at = now();
   let closed = STATE.with_borrow_mut(|state| {
      if online {
         state.open.entry(user).or_insert(at);
         None
      } else {
         state.open.remove(&user)
      }
   });
   if let Some(from) = closed {
      add_span(user, from, at);
   }
}

fn user_of(presence: &Value) -> Option<u64> {
   presence
      .get("user_id")
      .and_then(|id| id.unsigned())
      .or_else(|| presence.get("user").and_then(|user| user.get("id")).and_then(|id| id.unsigned()))
}

fn read_presence(presence: &Value) {
   let Some(user) = user_of(presence) else {
      return;
   };
   if Some(user) == current_user() || !STATE.with_borrow(|state| state.friends.contains(&user)) {
      return;
   }
   let Some(status) = presence.get("status").and_then(|status| status.text()) else {
      return;
   };
   set_online(user, matches!(status.as_str(), "online" | "idle" | "dnd"));
}

fn read_presences(json: &Value) {
   if json.kind() == JsonKind::Array {
      for presence in json.items() {
         read_presence(&presence);
      }
      return;
   }
   if let Some(friends) = json.get("merged_presences").and_then(|merged| merged.get("friends")) {
      for presence in friends.items() {
         read_presence(&presence);
      }
   }
}

fn read_friends(list: &Value) {
   let friends = list
      .items()
      .iter()
      .filter(|relation| relation.get("type").and_then(|kind| kind.integer()) == Some(FRIEND))
      .filter_map(|relation| {
         relation
            .get("id")
            .and_then(|id| id.unsigned())
            .or_else(|| relation.get("user_id").and_then(|id| id.unsigned()))
      })
      .collect::<HashSet<_>>();
   STATE.with_borrow_mut(|state| state.friends = friends);
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn load_friends() {
   let rows = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Info, &format!("reading friends: {err}"));
         return;
      },
   };
   let friends = rows
      .rows
      .iter()
      .filter(|row| cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok()) == Some(FRIEND))
      .filter_map(|row| cell_text(row.first())?.parse::<u64>().ok())
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.friends.extend(friends));
}

fn hour_label(hour: usize) -> String {
   format!("{:02}:00", hour % HOURS)
}

fn per_day(minutes: u64, days: u64) -> String {
   let average = minutes * MINUTE_MS / days.max(1);
   if average < MINUTE_MS {
      "under 1 min".to_owned()
   } else {
      clock::span(average)
   }
}

fn tab_content(user: u64) -> Option<Node> {
   let root = kit::column(0, Space::Md)?;
   let is_friend = STATE.with_borrow(|state| state.friends.contains(&user));
   let (since, observed, friend) = with_saved(|saved| {
      (
         saved.since,
         saved.observed.clone(),
         saved.friends.iter().find(|friend| friend.user == user).cloned(),
      )
   });
   let today = clock::day(now());
   let oldest = today - KEEP_DAYS;
   let days = friend
      .map(|friend| friend.days)
      .unwrap_or_default()
      .into_iter()
      .filter(|entry| entry.day > oldest)
      .collect::<Vec<_>>();
   if days.is_empty() {
      let message = if Some(user) == current_user() {
         "Online times are recorded for your friends, not for you."
      } else if is_friend {
         "Nothing recorded yet. Online times fill in while your Discord is open and this friend is online."
      } else {
         "Online times are only recorded for friends."
      };
      kit::add(&root, kit::text(message, TextStyle::Muted));
      return Some(root);
   }
   let mut hours = [0u64; HOURS];
   let mut week = 0;
   let mut week_days = 0;
   for entry in &days {
      let slots = slots_of(&entry.slots);
      let sum = slots.iter().sum::<u64>();
      for (total, minutes) in hours.iter_mut().zip(slots) {
         *total += minutes;
      }
      if entry.day > today - WEEK_DAYS && sum > 0 {
         week += sum;
         week_days += 1;
      }
   }
   let observed_days = observed
      .iter()
      .filter(|day| **day > oldest)
      .count()
      .max(1) as u64;
   let total = hours.iter().sum::<u64>();
   let best = (0..HOURS)
      .max_by_key(|start| (0..WINDOW).map(|step| hours[(start + step) % HOURS]).sum::<u64>())
      .unwrap_or(0);
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(
      &tiles,
      kit::stat(
         "Usually online",
         &if total == 0 {
            "\u{2014}".to_owned()
         } else {
            format!("{}\u{2013}{}", hour_label(best), hour_label(best + WINDOW))
         },
         Some("the 3 hours they are online most"),
         Some(GREEN),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Online per day",
         &per_day(total, observed_days),
         Some(&format!(
            "average over {observed_days} {} with Discord open",
            if observed_days == 1 { "day" } else { "days" }
         )),
         Some(BLUE),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Last 7 days",
         &if week == 0 {
            "\u{2014}".to_owned()
         } else {
            clock::span(week * MINUTE_MS)
         },
         Some(&format!(
            "online on {week_days} {}",
            if week_days == 1 { "day" } else { "days" }
         )),
         Some(VIOLET),
      ),
   );
   root.insert(&tiles, None);
   let card = kit::card(Some("Online by hour of day"), Some(GREEN))?;
   let peak = hours.iter().copied().max().unwrap_or(0).max(1);
   for (hour, minutes) in hours.iter().enumerate() {
      let label = format!("{}  {} a day", hour_label(hour), per_day(*minutes, observed_days));
      #[expect(clippy::cast_precision_loss, reason = "a bar length")]
      let value = *minutes as f32 / peak as f32;
      kit::add(&card, kit::text(&label, TextStyle::Body));
      kit::add(&card, Node::create_progress(0, &Progress { value, label }).ok());
   }
   root.insert(&card, None);
   kit::add(
      &root,
      kit::text(
         &format!(
            "Counts only while your Discord is open, so a quiet hour can also mean you were offline. \
             Your local time, last 28 days, counting since {}.",
            clock::date(since)
         ),
         TextStyle::Muted,
      ),
   );
   Some(root)
}

fn show_tab(user: u64) {
   tick();
   let view = (|| {
      let root = tab_content(user)?;
      STATE
         .with_borrow(|state| state.tab.as_ref().map(|tab| tab.show(user, &root)))?
         .ok()
   })();
   TAB_VIEW.set(view);
}

async fn wipe_all() {
   let picked = choose(
      Some("Delete all online times?".to_owned()),
      Some("This deletes everything recorded about when your friends are online.".to_owned()),
      vec![
         Choice {
            label:  "Delete".to_owned(),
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
   let at = now();
   STATE.with_borrow_mut(|state| {
      state.pending.clear();
      for since in state.open.values_mut() {
         *since = at;
      }
   });
   SAVED.set(Some(Saved {
      since: at,
      ..Saved::default()
   }));
   save_now();
   toast("All online times deleted");
}

struct OnlinePatterns;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.22.0400",
   grants: [gateway],
   description: "Shows at which hours your friends are usually online. On a computer, right-click one of their messages and pick Online times. On a phone, open the Online times tab on their profile",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves on this PC at which times your friends were online, for the last 28 days",
   enabled: false,
)]
impl Plugin for OnlinePatterns {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let presence = subscribe(HOOK_PRESENCE, "PRESENCE_UPDATE", all)
         .map_err(|_| "This Discord version doesn't share when friends come online".to_owned())?;
      let mut hooks = vec![presence];
      for (hook, event) in [
         (HOOK_READY, GatewayEvent::Ready.name()),
         (HOOK_SUPPLEMENTAL, GatewayEvent::ReadySupplemental.name()),
         (HOOK_PRESENCES, "PRESENCES_REPLACE"),
         (HOOK_FRIEND_ADD, GatewayEvent::RelationshipAdd.name()),
         (HOOK_FRIEND_REMOVE, GatewayEvent::RelationshipRemove.name()),
      ] {
         match subscribe(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      let tab = add_profile_tab(TAB, "Online times", 0)
         .inspect_err(|err| write(Level::Info, &format!("no profile tab: {}", err.name())))
         .ok();
      if let Some(Err(err)) = tab.as_ref().map(|tab| tab.set_icon(&Icon::Mana("UserClock".to_owned()))) {
         write(Level::Info, &format!("no icon for the Online times row: {}", err.name()));
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.tab = tab;
      });
      load_friends().await;
      defer(HOOK_TICK, 0);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      match tag {
         HOOK_READY => {
            stop_all();
            if let Some(list) = json.get("relationships") {
               read_friends(&list);
            }
         },
         HOOK_SUPPLEMENTAL | HOOK_PRESENCES => read_presences(&json),
         HOOK_PRESENCE => read_presence(&json),
         HOOK_FRIEND_ADD => {
            if json.get("type").and_then(|kind| kind.integer()) == Some(FRIEND)
               && let Some(id) = json.get("id").and_then(|id| id.unsigned())
            {
               STATE.with_borrow_mut(|state| state.friends.insert(id));
            }
         },
         HOOK_FRIEND_REMOVE => {
            if let Some(id) = json.get("id").and_then(|id| id.unsigned()) {
               set_online(id, false);
               STATE.with_borrow_mut(|state| state.friends.remove(&id));
            }
         },
         _ => {},
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => save_later().await,
         HOOK_TICK => {
            loop {
               sleep(TICK_MS).await;
               tick();
            }
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      if key == "wipe" {
         wipe_all().await;
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if let (TAB, Event::Opened(user)) = (tag, event) {
         show_tab(user);
      }
   }
}
