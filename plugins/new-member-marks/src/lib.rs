use std::collections::BTreeMap;

use velacord_sdk::{
   app,
   clock,
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   past,
   screen,
};

const LOOK_EVERY_MS: u32 = 2_000;
const REFRESH_EVERY_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;
const ONE_DAY: u64 = 86_400_000;
const FRESH_GREEN: u32 = 0xFF2E_CC71;
const MOST_MARKS: usize = 5_000;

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

velacord_sdk::options! {
   recent = one_of Recent {
      Day as "1" "1 day",
      ThreeDays as "3" "3 days",
      *Week as "7" "1 week",
      Month as "30" "30 days",
   },
      "Count as new for",
      "How long after joining someone keeps the new mark";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Watch,
}

#[derive(Default)]
struct State {
   rules:      Option<RuleSet>,
   server:     Option<u64>,
   checked_at: u64,
   days:       u64,
   shown:      Vec<(u64, String)>,
}

velacord_sdk::memory! {
   STATE: State;
   ROUND: Cell<u64>;
}

fn label(age_ms: u64) -> String {
   if age_ms < HOUR_MS {
      "new · just now".to_owned()
   } else if age_ms < ONE_DAY {
      format!("new · {}h", age_ms / HOUR_MS)
   } else {
      format!("new · {}d", age_ms / ONE_DAY)
   }
}

async fn newcomers(server: u64, days: u64) -> BTreeMap<u64, String> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.joined_at') FROM members \
                WHERE k > ? AND k < ?";
   let rows = match past::ask(query.to_owned(), vec![
      format!("{server:020}:"),
      format!("{server:020};"),
   ])
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("reading server members: {err}"));
         return BTreeMap::new();
      },
   };
   let at = app::clock();
   let me = app::me();
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let user = row.id(0)?;
         let joined = clock::read(&row.any_text(1)?)?;
         let age = at.saturating_sub(joined);
         (Some(user) != me && age < days * ONE_DAY).then(|| (user, label(age)))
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
            Label {
               about: *user,
               text:  text.clone(),
               color: Some(FRESH_GREEN),
            }
         })
         .collect::<Vec<_>>();
      match rules.label(&list) {
         Ok(()) => state.shown = wanted,
         Err(err) => app::warn(&format!("marking new members: {}", err.name())),
      }
   });
}

async fn look() {
   let server = screen::here().guild;
   let at = app::clock();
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
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Marks people in the member list who joined the open server recently, like new · 2d",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NewMemberMarks {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Members).mark {
         app::note("this Discord build cannot label the member list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Members).map_err(|err| err.name().to_owned())?;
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
      app::later(Hook::Watch, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Watch {
         return;
      }
      while ROUND.get() == id {
         look().await;
         screen::moved(LOOK_EVERY_MS).await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.days = options.recent.days();
         state.checked_at = 0;
      });
      look().await;
   }
}
