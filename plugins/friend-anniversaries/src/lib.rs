mod clock;
mod kit;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::get,
   host::{
      defer,
      now,
      sleep,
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
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      copy,
      notify,
      open_page,
      toast,
   },
};

const LOOP: u32 = 1;
const ROOT: u32 = 2;
const COPY_LIST: u32 = 3;
const FIRST_LOOK_MS: u32 = 90_000;
const LOOK_EVERY_MS: u32 = 3_600_000;
const DAY_MS: u64 = 86_400_000;
const SOON_DAYS: i64 = 30;
const MOST_ROWS: usize = 200;
const SEEN_KEY: &str = "notified";
const GOLD: u32 = 0xF0_B232;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "notify",
      title = "Notify me on anniversaries",
      description = "Sends a notification on the day you and a friend have been friends for another full year",
      default = true
   )]
   notify: bool,
}

#[derive(Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Notified {
   year:  i64,
   users: Vec<u64>,
}

#[derive(Clone)]
struct Friend {
   id:    u64,
   name:  String,
   since: u64,
}

struct Page {
   _mounted: Mounted,
   _nodes:   Vec<Node>,
   summary:  String,
}

#[derive(Default)]
struct State {
   notify:  Option<bool>,
   command: Option<Command>,
   page:    Option<Page>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn wants_notifications() -> bool {
   STATE.with_borrow_mut(|state| *state.notify.get_or_insert_with(|| Options::load().notify))
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let year = if month <= 2 { year - 1 } else { year };
   let era = year.div_euclid(400);
   let year_of_era = year - era * 400;
   let shifted_month = (month + 9) % 12;
   let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   era * 146_097 + day_of_era - 719_468
}

fn parse_iso(text: &str) -> Option<u64> {
   let year: i64 = text.get(0..4)?.parse().ok()?;
   let month: i64 = text.get(5..7)?.parse().ok()?;
   let day: i64 = text.get(8..10)?.parse().ok()?;
   let hour: i64 = text.get(11..13).and_then(|hour| hour.parse().ok()).unwrap_or(0);
   let minute: i64 = text.get(14..16).and_then(|minute| minute.parse().ok()).unwrap_or(0);
   let days = days_from_civil(year, month, day);
   u64::try_from(days * 86_400_000 + hour * 3_600_000 + minute * 60_000).ok()
}

fn is_leap(year: i64) -> bool {
   (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn month_day(at: u64) -> (i64, usize, i64) {
   clock::civil(clock::day(at))
}

fn anniversary_in(year: i64, month: usize, day: i64) -> i64 {
   let day = if month == 1 && day == 29 && !is_leap(year) { 28 } else { day };
   days_from_civil(year, i64::try_from(month).unwrap_or(0) + 1, day)
}

fn next_anniversary(friend: &Friend, today: i64) -> (i64, i64) {
   let (since_year, month, day) = month_day(friend.since);
   let (this_year, ..) = clock::civil(today);
   let mut year = this_year;
   let mut at = anniversary_in(year, month, day);
   if at < today {
      year += 1;
      at = anniversary_in(year, month, day);
   }
   (at - today, year - since_year)
}

fn years_text(years: i64) -> String {
   if years == 1 { "1 year".to_owned() } else { format!("{years} years") }
}

fn friendship_length(since: u64) -> String {
   let days = now().saturating_sub(since) / DAY_MS;
   if days < 31 {
      if days == 1 { "1 day".to_owned() } else { format!("{days} days") }
   } else if days < 365 {
      let months = days / 30;
      if months == 1 { "1 month".to_owned() } else { format!("{months} months") }
   } else {
      years_text(i64::try_from(days / 365).unwrap_or(0))
   }
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text().and_then(|text| text.parse().ok()))
}

fn text_of(value: Option<Value>) -> Option<String> {
   value.and_then(|value| value.text()).filter(|text| !text.trim().is_empty())
}

async fn friends() -> Result<Vec<Friend>, String> {
   let response = get("/users/@me/relationships".to_owned()).await.map_err(|err| format!("{err:?}"))?;
   if response.status != 200 {
      return Err(format!("status {}", response.status));
   }
   let list = Value::parse(&response.body).ok_or("unreadable")?;
   if list.kind() != Kind::Array {
      return Err("not a list".to_owned());
   }
   let mut found = Vec::new();
   for item in list.items() {
      if item.get("type").and_then(|kind| kind.integer()) != Some(1) {
         continue;
      }
      let Some(id) = id_of(item.get("id")).or_else(|| id_of(item.get("user").and_then(|user| user.get("id")))) else {
         continue;
      };
      let Some(since) = text_of(item.get("since")).and_then(|since| parse_iso(&since)) else {
         continue;
      };
      let user = item.get("user");
      let name = text_of(item.get("nickname"))
         .or_else(|| text_of(user.as_ref().and_then(|user| user.get("global_name"))))
         .or_else(|| text_of(user.as_ref().and_then(|user| user.get("username"))))
         .unwrap_or_else(|| format!("User {id}"));
      found.push(Friend {
         id,
         name,
         since,
      });
   }
   found.sort_by_key(|friend| friend.since);
   Ok(found)
}

fn load_notified() -> Option<Notified> {
   storage::get(SEEN_KEY).and_then(|json| Notified::parse(&json))
}

fn save_notified(notified: &Notified) {
   if let Err(err) = storage::set(SEEN_KEY, &notified.to_json()) {
      write(Level::Warn, &format!("friend-anniversaries: not saved: {err:?}"));
   }
}

async fn look_once() {
   let list = match friends().await {
      Ok(list) => list,
      Err(err) => {
         write(Level::Debug, &format!("friend-anniversaries: friends: {err}"));
         return;
      },
   };
   let today = clock::day(now());
   let (year, ..) = clock::civil(today);
   let first_run = load_notified().is_none();
   let mut notified = load_notified().filter(|notified| notified.year == year).unwrap_or(Notified {
      year,
      users: Vec::new(),
   });
   let mut changed = first_run;
   for friend in &list {
      let (in_days, years) = next_anniversary(friend, today);
      if in_days != 0 || years < 1 || notified.users.contains(&friend.id) {
         continue;
      }
      notified.users.push(friend.id);
      changed = true;
      if !first_run && wants_notifications() {
         notify(
            "Friendship anniversary",
            Some(&format!("You and {} have been friends for {} today", friend.name, years_text(years))),
            false,
         );
      }
   }
   if changed {
      save_notified(&notified);
   }
}

fn coming_up(list: &[Friend], today: i64) -> Vec<(i64, i64, &Friend)> {
   let mut soon: Vec<(i64, i64, &Friend)> = list
      .iter()
      .map(|friend| {
         let (in_days, years) = next_anniversary(friend, today);
         (in_days, years, friend)
      })
      .filter(|(in_days, years, _)| *in_days <= SOON_DAYS && *years >= 1)
      .collect();
   soon.sort_by_key(|(in_days, ..)| *in_days);
   soon
}

fn when(in_days: i64) -> String {
   match in_days {
      0 => "today".to_owned(),
      1 => "tomorrow".to_owned(),
      days => format!("in {days} days"),
   }
}

fn show(list: &[Friend]) -> Option<Page> {
   let today = clock::day(now());
   let root = kit::column(ROOT, Space::Md)?;
   let mut nodes = Vec::new();
   let soon = coming_up(list, today);
   let a_year_ago = now().saturating_sub(365 * DAY_MS);
   if let Some(row) = kit::row(0, Space::Md) {
      kit::add(&row, kit::stat("Friends", &list.len().to_string(), None, None));
      kit::add(
         &row,
         kit::stat(
            "Friends for over a year",
            &list.iter().filter(|friend| friend.since < a_year_ago).count().to_string(),
            None,
            None,
         ),
      );
      if let Some(oldest) = list.first() {
         kit::add(
            &row,
            kit::stat("Longest friendship", &friendship_length(oldest.since), Some(&oldest.name), Some(GOLD)),
         );
      }
      kit::add(&row, kit::stat("Anniversaries soon", &soon.len().to_string(), Some("in the next 30 days"), None));
      root.insert(&row, None);
      nodes.push(row);
   }
   if let Some(buttons) = kit::row(0, Space::Sm) {
      kit::add(&buttons, kit::button(COPY_LIST, "Copy the list", ButtonStyle::Secondary));
      root.insert(&buttons, None);
      nodes.push(buttons);
   }
   if let Some(card) = kit::card(Some("Coming up"), Some(GOLD)) {
      if soon.is_empty() {
         kit::add(&card, kit::text("No anniversaries in the next 30 days.", TextStyle::Muted));
      }
      for (in_days, years, friend) in &soon {
         kit::add(
            &card,
            kit::text(&format!("{}: {} {}", friend.name, years_text(*years), when(*in_days)), TextStyle::Body),
         );
      }
      root.insert(&card, None);
      nodes.push(card);
   }
   if let Some(card) = kit::card(Some("All friends, longest first"), None) {
      if list.is_empty() {
         kit::add(&card, kit::text("Discord didn't send any friends with a start date.", TextStyle::Muted));
      }
      for friend in list.iter().take(MOST_ROWS) {
         kit::add(&card, kit::text(&friend.name, TextStyle::Label));
         kit::add(
            &card,
            kit::text(
               &format!("Friends since {} · {}", clock::date(friend.since), friendship_length(friend.since)),
               TextStyle::Muted,
            ),
         );
      }
      if list.len() > MOST_ROWS {
         kit::add(&card, kit::text(&format!("and {} more", list.len() - MOST_ROWS), TextStyle::Muted));
      }
      root.insert(&card, None);
      nodes.push(card);
   }
   let summary = list
      .iter()
      .map(|friend| format!("{}: friends since {}", friend.name, clock::date(friend.since)))
      .collect::<Vec<_>>()
      .join("\n");
   let mounted = open_page("Friendships", &root)
      .inspect_err(|err| write(Level::Warn, &format!("friend-anniversaries: page: {}", err.name())))
      .ok()?;
   nodes.push(root);
   Some(Page {
      _mounted: mounted,
      _nodes: nodes,
      summary,
   })
}

async fn open() {
   let list = match friends().await {
      Ok(list) => list,
      Err(err) => {
         write(Level::Warn, &format!("friend-anniversaries: friends: {err}"));
         toast("Couldn't load your friends right now. Try again in a moment");
         return;
      },
   };
   STATE.with_borrow_mut(|state| state.page = None);
   match show(&list) {
      Some(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      None => toast("The friendships page could not be opened"),
   }
}

struct FriendAnniversaries;

#[velacord_sdk::plugin(
   grants: [discord_read],
   settings: Options,
   description: "Reminds you when a friendship has another birthday and shows how long you have been friends with everyone with /friendships",
   version: "1.0.2",
   warning: "Saves the IDs of friends you were already reminded about on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendAnniversaries {
   async fn init() -> Result<(), String> {
      let command = register(0, "friendships", "Shows how long you have been friends and which anniversaries are coming", None)
         .inspect_err(|err| write(Level::Info, &format!("friend-anniversaries: no /friendships: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| state.command = command);
      defer(LOOP, 0);
      Ok(())
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != LOOP {
         return;
      }
      sleep(FIRST_LOOK_MS).await;
      loop {
         look_once().await;
         sleep(LOOK_EVERY_MS).await;
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (COPY_LIST, Event::Press) => {
            let summary = STATE.with_borrow(|state| state.page.as_ref().map(|page| page.summary.clone()));
            if let Some(summary) = summary {
               copy(&summary);
               toast("List copied");
            }
         },
         (ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.notify = Some(options.notify));
      toast("Saved");
   }
}
