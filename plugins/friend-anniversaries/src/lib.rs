mod clock;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Tree,
   app::{
      self,
      Level,
   },
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data::Kind,
   rest,
   screen::{
      self,
      Note,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "notify",
      title = "Notify me on anniversaries",
      about = "Sends a notification on the day you and a friend have been friends for another full year",
      usual = true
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
   _mounted: Shown,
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
   let before = usize::try_from(month - 1).unwrap_or(0);
   clock::new_year(year) + clock::month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn parse_iso(text: &str) -> Option<u64> {
   let year: i64 = text.get(0..4)?.parse().ok()?;
   let month: i64 = text.get(5..7)?.parse().ok()?;
   let day: i64 = text.get(8..10)?.parse().ok()?;
   let hour: i64 = text
      .get(11..13)
      .and_then(|hour| hour.parse().ok())
      .unwrap_or(0);
   let minute: i64 = text
      .get(14..16)
      .and_then(|minute| minute.parse().ok())
      .unwrap_or(0);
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
   let day = if month == 1 && day == 29 && !is_leap(year) {
      28
   } else {
      day
   };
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
   if years == 1 {
      "1 year".to_owned()
   } else {
      format!("{years} years")
   }
}

fn friendship_length(since: u64) -> String {
   let days = app::clock().saturating_sub(since) / DAY_MS;
   if days < 31 {
      if days == 1 {
         "1 day".to_owned()
      } else {
         format!("{days} days")
      }
   } else if days < 365 {
      let months = days / 30;
      if months == 1 {
         "1 month".to_owned()
      } else {
         format!("{months} months")
      }
   } else {
      years_text(i64::try_from(days / 365).unwrap_or(0))
   }
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_id()
      .or_else(|| value.as_text().and_then(|text| text.parse().ok()))
}

fn text_of(value: Option<Tree>) -> Option<String> {
   value
      .and_then(|value| value.as_text())
      .filter(|text| !text.trim().is_empty())
}

async fn friends() -> Result<Vec<Friend>, String> {
   let response = rest::get("/users/@me/relationships".to_owned())
      .await
      .map_err(|err| format!("{err:?}"))?;
   if response.status != 200 {
      return Err(format!("status {}", response.status));
   }
   let list = response.body.tree().ok_or("unreadable")?;
   if list.sort() != Kind::List {
      return Err("not a list".to_owned());
   }
   let mut found = Vec::new();
   for item in list.items() {
      if item.whole("type") != Some(1) {
         continue;
      }
      let Some(id) =
         id_of(item.at("id")).or_else(|| id_of(item.at("user").and_then(|user| user.at("id"))))
      else {
         continue;
      };
      let Some(since) = text_of(item.at("since")).and_then(|since| parse_iso(&since)) else {
         continue;
      };
      let user = item.at("user");
      let name = text_of(item.at("nickname"))
         .or_else(|| text_of(user.as_ref().and_then(|user| user.at("global_name"))))
         .or_else(|| text_of(user.as_ref().and_then(|user| user.at("username"))))
         .unwrap_or_else(|| format!("User {id}"));
      found.push(Friend { id, name, since });
   }
   found.sort_by_key(|friend| friend.since);
   Ok(found)
}

fn load_notified() -> Option<Notified> {
   store::load::<Notified>(SEEN_KEY)
}

fn save_notified(notified: &Notified) {
   if let Err(err) = store::save(SEEN_KEY, notified) {
      app::warn(&format!("friend-anniversaries: not saved: {err:?}"));
   }
}

async fn look_once() {
   let list = match friends().await {
      Ok(list) => list,
      Err(err) => {
         app::log(
            Level::Debug,
            &format!("friend-anniversaries: friends: {err}"),
         );
         return;
      },
   };
   let today = clock::day(app::clock());
   let (year, ..) = clock::civil(today);
   let first_run = load_notified().is_none();
   let mut notified = load_notified()
      .filter(|notified| notified.year == year)
      .unwrap_or(Notified {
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
         screen::notify(&Note::new(
            "Friendship anniversary",
            &format!(
               "You and {} have been friends for {} today",
               friend.name,
               years_text(years)
            ),
         ));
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
   let today = clock::day(app::clock());
   let root = build::column(ROOT, Gap::Medium)?;
   let mut nodes = Vec::new();
   let soon = coming_up(list, today);
   let a_year_ago = app::clock().saturating_sub(365 * DAY_MS);
   if let Some(row) = build::row(0, Gap::Medium) {
      build::add(
         &row,
         build::stat("Friends", &list.len().to_string(), None, None),
      );
      build::add(
         &row,
         build::stat(
            "Friends for over a year",
            &list
               .iter()
               .filter(|friend| friend.since < a_year_ago)
               .count()
               .to_string(),
            None,
            None,
         ),
      );
      if let Some(oldest) = list.first() {
         build::add(
            &row,
            build::stat(
               "Longest friendship",
               &friendship_length(oldest.since),
               Some(&oldest.name),
               Some(GOLD),
            ),
         );
      }
      build::add(
         &row,
         build::stat(
            "Anniversaries soon",
            &soon.len().to_string(),
            Some("in the next 30 days"),
            None,
         ),
      );
      root.put(&row, None);
      nodes.push(row);
   }
   if let Some(buttons) = build::row(0, Gap::Small) {
      build::add(
         &buttons,
         build::button(COPY_LIST, "Copy the list", ButtonLook::Second),
      );
      root.put(&buttons, None);
      nodes.push(buttons);
   }
   if let Some(card) = build::card(Some("Coming up"), Some(GOLD)) {
      if soon.is_empty() {
         build::add(
            &card,
            build::text("No anniversaries in the next 30 days.", Lettering::Quiet),
         );
      }
      for (in_days, years, friend) in &soon {
         build::add(
            &card,
            build::text(
               &format!("{}: {} {}", friend.name, years_text(*years), when(*in_days)),
               Lettering::Normal,
            ),
         );
      }
      root.put(&card, None);
      nodes.push(card);
   }
   if let Some(card) = build::card(Some("All friends, longest first"), None) {
      if list.is_empty() {
         build::add(
            &card,
            build::text(
               "Discord didn't send any friends with a start date.",
               Lettering::Quiet,
            ),
         );
      }
      for friend in list.iter().take(MOST_ROWS) {
         build::add(&card, build::text(&friend.name, Lettering::Label));
         build::add(
            &card,
            build::text(
               &format!(
                  "Friends since {} · {}",
                  clock::date(friend.since),
                  friendship_length(friend.since)
               ),
               Lettering::Quiet,
            ),
         );
      }
      if list.len() > MOST_ROWS {
         build::add(
            &card,
            build::text(
               &format!("and {} more", list.len() - MOST_ROWS),
               Lettering::Quiet,
            ),
         );
      }
      root.put(&card, None);
      nodes.push(card);
   }
   let summary = list
      .iter()
      .map(|friend| {
         format!(
            "{}: friends since {}",
            friend.name,
            clock::date(friend.since)
         )
      })
      .collect::<Vec<_>>()
      .join("\n");
   let mounted = screen::open_page("Friendships", &root)
      .inspect_err(|err| app::warn(&format!("friend-anniversaries: page: {}", err.name())))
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
         app::warn(&format!("friend-anniversaries: friends: {err}"));
         screen::toast("Couldn't load your friends right now. Try again in a moment");
         return;
      },
   };
   STATE.with_borrow_mut(|state| state.page = None);
   match show(&list) {
      Some(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      None => screen::toast("The friendships page could not be opened"),
   }
}

struct FriendAnniversaries;

#[velacord_sdk::plugin(
   options: Options,
   description: "Reminds you when a friendship has another birthday and shows how long you have been friends with everyone with /friendships",
   version: "1.0.3",
   warning: "Saves the IDs of friends you were already reminded about on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendAnniversaries {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "friendships",
         "Shows how long you have been friends and which anniversaries are coming",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("friend-anniversaries: no /friendships: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| state.command = command);
      app::later(LOOP, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      if tag != LOOP {
         return;
      }
      app::sleep(FIRST_LOOK_MS).await;
      loop {
         look_once().await;
         app::sleep(LOOK_EVERY_MS).await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (COPY_LIST, Touch::Pressed) => {
            let summary =
               STATE.with_borrow(|state| state.page.as_ref().map(|page| page.summary.clone()));
            if let Some(summary) = summary {
               screen::copy(&summary);
               screen::toast("List copied");
            }
         },
         (ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.notify = Some(options.notify));
      screen::toast("Saved");
   }
}
