use velacord_sdk::{
   Tree,
   data::Kind,
};

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
   Ready,
   Running,
   Open,
   Claimed,
}

#[derive(Clone, Debug, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Quest {
   pub id:        String,
   pub name:      String,
   pub game:      String,
   pub reward:    String,
   pub task:      String,
   pub kind:      String,
   pub done:      u64,
   pub target:    u64,
   pub ends:      u64,
   pub claim_by:  u64,
   pub enrolled:  bool,
   pub completed: bool,
   pub claimed:   bool,
}

pub fn field(value: &Tree, path: &[&str]) -> Option<Tree> {
   let start = value.field(path.first()?)?;
   path
      .iter()
      .skip(1)
      .try_fold(start, |inner, key| inner.field(key))
}

fn text(value: &Tree, path: &[&str]) -> Option<String> {
   field(value, path)?
      .as_text()
      .filter(|text| !text.trim().is_empty())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "progress counts whole seconds and is never negative"
)]
fn count(value: &Tree, path: &[&str]) -> Option<u64> {
   field(value, path)?
      .as_number()
      .map(|number| number.max(0.0) as u64)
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

pub fn time(text: &str) -> Option<u64> {
   let part = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
   let days = days_from_civil(part(0, 4)?, part(5, 7)?, part(8, 10)?);
   let seconds = days * 86_400 + part(11, 13)? * 3_600 + part(14, 16)? * 60 + part(17, 19)?;
   let offset = text
      .get(19..)
      .and_then(|rest| rest.rfind(['+', '-']).map(|at| &rest[at..]))
      .and_then(|zone| {
         let hours = zone.get(1..3)?.parse::<i64>().ok()?;
         let minutes = zone.get(4..6)?.parse::<i64>().ok()?;
         let distance = hours * 3_600 + minutes * 60;
         Some(if zone.starts_with('-') {
            -distance
         } else {
            distance
         })
      })
      .unwrap_or(0);
   u64::try_from((seconds - offset) * 1_000).ok()
}

fn time_at(value: &Tree, path: &[&str]) -> u64 {
   text(value, path).and_then(|text| time(&text)).unwrap_or(0)
}

fn task_name(key: &str) -> &'static str {
   if key.starts_with("WATCH_VIDEO") {
      "Watch the video"
   } else if key.starts_with("STREAM") {
      "Stream the game"
   } else if key.starts_with("PLAY_ACTIVITY") {
      "Play the activity"
   } else if key.starts_with("PLAY") {
      "Play the game"
   } else if key.starts_with("ACHIEVEMENT") {
      "Reach the goal in the activity"
   } else {
      "See the quest page"
   }
}

fn rewards(quest: &Tree) -> String {
   field(quest, &["config", "rewards_config", "rewards"])
      .map(|rewards| rewards.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|reward| text(reward, &["messages", "name"]))
      .collect::<Vec<_>>()
      .join(", ")
}

fn tasks(quest: &Tree) -> Vec<(String, u64)> {
   ["task_config_v2", "task_config"]
      .into_iter()
      .filter_map(|config| field(quest, &["config", config, "tasks"]))
      .find(|tasks| tasks.sort() == Kind::Object)
      .map(|tasks| {
         tasks
            .entries()
            .into_iter()
            .map(|(key, task)| (key, count(&task, &["target"]).unwrap_or(0)))
            .collect()
      })
      .unwrap_or_default()
}

fn share(done: u64, target: u64) -> u64 {
   (done.min(target) * 100).checked_div(target).unwrap_or(0)
}

impl Quest {
   pub fn read(value: &Tree) -> Option<Self> {
      let id = text(value, &["id"])?;
      let tasks = tasks(value);
      let furthest = tasks
         .iter()
         .map(|(key, target)| {
            let done = count(value, &["user_status", "progress", key, "value"]).unwrap_or(0);
            (key, done, *target)
         })
         .reduce(|best, next| {
            if share(next.1, next.2) > share(best.1, best.2) {
               next
            } else {
               best
            }
         });
      let (kind, done, target) = furthest.map_or((String::new(), 0, 0), |(key, done, target)| {
         (key.clone(), done, target)
      });
      Some(Self {
         name: text(value, &["config", "messages", "quest_name"])
            .unwrap_or_else(|| "Quest".to_owned()),
         game: text(value, &["config", "messages", "game_title"]).unwrap_or_default(),
         reward: rewards(value),
         task: task_name(&kind).to_owned(),
         kind,
         done,
         target,
         ends: time_at(value, &["config", "expires_at"]),
         claim_by: time_at(value, &["config", "rewards_config", "rewards_expire_at"]),
         enrolled: text(value, &["user_status", "enrolled_at"]).is_some(),
         completed: text(value, &["user_status", "completed_at"]).is_some(),
         claimed: text(value, &["user_status", "claimed_at"]).is_some(),
         id,
      })
   }

   pub fn follow(&mut self, status: &Tree) {
      if let Some(done) = count(status, &["progress", &self.kind, "value"]) {
         self.done = done;
      }
      self.enrolled = text(status, &["enrolled_at"]).is_some();
      self.completed = text(status, &["completed_at"]).is_some();
      self.claimed = text(status, &["claimed_at"]).is_some();
   }

   pub const fn stage(&self) -> Stage {
      if self.claimed {
         Stage::Claimed
      } else if self.completed {
         Stage::Ready
      } else if self.enrolled {
         Stage::Running
      } else {
         Stage::Open
      }
   }

   pub fn percent(&self) -> u64 {
      if self.completed {
         100
      } else {
         share(self.done, self.target)
      }
   }

   pub const fn deadline(&self) -> u64 {
      if self.completed && self.claim_by > 0 {
         self.claim_by
      } else {
         self.ends
      }
   }

   pub fn over(&self, now: u64) -> bool {
      let deadline = self.deadline();
      deadline > 0 && deadline <= now
   }
}

pub fn left(until: u64, now: u64) -> String {
   let left = until.saturating_sub(now);
   let (amount, unit) = if left >= 2 * DAY_MS {
      (left / DAY_MS, "day")
   } else if left >= HOUR_MS {
      (left / HOUR_MS, "hour")
   } else {
      ((left / MINUTE_MS).max(1), "minute")
   };
   if amount == 1 {
      format!("1 {unit}")
   } else {
      format!("{amount} {unit}s")
   }
}
