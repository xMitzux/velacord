use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::BTreeMap,
};

use velacord::plugin::{
   host::{
      current_user,
      defer,
      now,
   },
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::{
      current_place,
      place_moved,
   },
};

const LOOK_EVERY_MS: u32 = 2_000;
const REFRESH_EVERY_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;
const FRESH_GREEN: u32 = 0xFF2E_CC71;
const MOST_MARKS: usize = 5_000;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Recent {
   #[choice(value = "1", label = "1 day")]
   Day,
   #[choice(value = "3", label = "3 days")]
   ThreeDays,
   #[default]
   #[choice(value = "7", label = "1 week")]
   Week,
   #[choice(value = "30", label = "30 days")]
   Month,
}

impl Recent {
   const fn days(self) -> u64 {
      match self {
         Self::Day => 1,
         Self::ThreeDays => 3,
         Self::Week => 7,
         Self::Month => 30,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "recent",
      title = "Count as new for",
      description = "How long after joining someone keeps the new mark",
      default = Recent::Week
   )]
   recent: Recent,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Watch,
}

#[derive(Default)]
struct State {
   rules:      Option<Rules>,
   server:     Option<u64>,
   checked_at: u64,
   days:       u64,
   shown:      Vec<(u64, String)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   cell_text(cell)?.trim().parse().ok()
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn iso_millis(text: &str) -> Option<u64> {
   let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
   let days = days_from_civil(number(0, 4)?, number(5, 7)?, number(8, 10)?);
   let seconds = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
   let zone = text
      .get(19..)?
      .trim_start_matches(|letter: char| letter == '.' || letter.is_ascii_digit());
   let offset = match zone.as_bytes().first() {
      Some(sign @ (b'+' | b'-')) => {
         let hours = zone.get(1..3)?.parse::<i64>().ok()?;
         let minutes = zone.get(4..6)?.parse::<i64>().ok()?;
         let size = hours * 3600 + minutes * 60;
         if *sign == b'-' { -size } else { size }
      },
      _ => 0,
   };
   u64::try_from((days * 86_400 + seconds - offset) * 1000).ok()
}

fn label(age_ms: u64) -> String {
   if age_ms < HOUR_MS {
      "new · just now".to_owned()
   } else if age_ms < DAY_MS {
      format!("new · {}h", age_ms / HOUR_MS)
   } else {
      format!("new · {}d", age_ms / DAY_MS)
   }
}

async fn newcomers(server: u64, days: u64) -> BTreeMap<u64, String> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.joined_at') FROM members \
                WHERE k > ? AND k < ?";
   let rows = match sql(query.to_owned(), vec![
      format!("{server:020}:"),
      format!("{server:020};"),
   ])
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("reading server members: {err}"));
         return BTreeMap::new();
      },
   };
   let at = now();
   let me = current_user();
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let user = cell_id(row.first())?;
         let joined = iso_millis(&cell_text(row.get(1))?)?;
         let age = at.saturating_sub(joined);
         (Some(user) != me && age < days * DAY_MS).then(|| (user, label(age)))
      })
      .take(MOST_MARKS)
      .collect()
}

fn publish(marks: BTreeMap<u64, String>) {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = marks.into_iter().collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let list = wanted
         .iter()
         .map(|(user, text)| {
            Marked {
               id:   *user,
               mark: Mark {
                  text:  text.clone(),
                  color: Some(FRESH_GREEN),
               },
            }
         })
         .collect::<Vec<_>>();
      match rules.mark(&list) {
         Ok(()) => state.shown = wanted,
         Err(err) => write(Level::Warn, &format!("marking new members: {}", err.name())),
      }
   });
}

async fn look() {
   let server = current_place().guild;
   let at = now();
   let (due, days) = STATE.with_borrow(|state| {
      (
         state.server != server || at.saturating_sub(state.checked_at) >= REFRESH_EVERY_MS,
         state.days,
      )
   });
   if !due {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.server = server;
      state.checked_at = at;
   });
   let marks = match server {
      Some(server) => newcomers(server, days).await,
      None => BTreeMap::new(),
   };
   if STATE.with_borrow(|state| state.server) == server {
      publish(marks);
   }
}

struct NewMemberMarks;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   platform: "desktop",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Marks people in the member list who joined the open server recently, like new · 2d",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NewMemberMarks {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::Members).mark {
         write(Level::Info, "this Discord build cannot label the member list");
         return Ok(());
      }
      let list_rules = rules_for(SideList::Members).map_err(|err| err.name().to_owned())?;
      let days = Options::load().recent.days();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.days = days;
         state.server = None;
         state.checked_at = 0;
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      defer(Hook::Watch.into(), round);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Watch {
         return;
      }
      while ROUND.get() == id {
         look().await;
         place_moved(LOOK_EVERY_MS).await;
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.days = options.recent.days();
         state.checked_at = 0;
      });
      look().await;
   }
}
