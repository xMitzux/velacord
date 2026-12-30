use velacord_sdk::{
   Tree,
   clock,
   wording,
};

const KINDS: [(&str, Task); 7] = [
   ("WATCH_VIDEO", Task::Video),
   ("WATCH_VIDEO_ON_MOBILE", Task::Video),
   ("PLAY_ACTIVITY", Task::Activity),
   ("PLAY_ON_DESKTOP", Task::Game),
   ("STREAM_ON_DESKTOP", Task::Stream),
   ("PLAY_ON_XBOX", Task::Console),
   ("PLAY_ON_PLAYSTATION", Task::Console),
];
const LISTS: [&str; 2] = ["config/task_config_v2/tasks", "config/task_config/tasks"];
const HURRY: u64 = 3 * clock::HOUR;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Task {
   Video,
   Activity,
   Game,
   Stream,
   Console,
   #[default]
   Unknown,
}

#[derive(Clone, Debug, Default)]
pub struct Quest {
   pub id:        String,
   pub name:      String,
   pub about:     String,
   pub kind:      String,
   pub task:      Task,
   pub game:      Option<u64>,
   pub done:      u64,
   pub target:    u64,
   pub ends:      u64,
   pub claim_by:  u64,
   pub since:     u64,
   pub accepted:  bool,
   pub completed: bool,
   pub claimed:   bool,
}

impl Task {
   pub const fn words(self) -> &'static str {
      match self {
         Self::Video => "Watch the video",
         Self::Activity => "Play the activity",
         Self::Game => "Play the game",
         Self::Stream => "Stream the game",
         Self::Console => "Play the game on your console",
         Self::Unknown => "See the quest in Discord",
      }
   }
}

fn best(offered: &[String]) -> Option<(&'static str, Task)> {
   let known = |(kind, _): &(&str, Task)| offered.iter().any(|offer| offer == kind);
   KINDS.into_iter().find(known)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "progress counts whole seconds and is never negative"
)]
pub fn seconds(value: &Tree, path: &str) -> Option<u64> {
   value.number(path).map(|number| number.max(0.0) as u64)
}

fn time(value: &Tree, path: &str) -> u64 {
   let text = value.word(path);
   text.and_then(|text| clock::read(&text)).unwrap_or(0)
}

fn about(quest: &Tree) -> String {
   let rewards = quest.list("config/rewards_config/rewards");
   let rewards = rewards
      .iter()
      .filter_map(|reward| reward.word("messages/name"));
   let rewards = wording::filled(rewards.collect::<Vec<_>>().join(", "));
   let game = quest.word("config/messages/game_title");
   let parts = game.into_iter().chain(rewards);
   parts.collect::<Vec<_>>().join(" · ")
}

impl Quest {
   pub fn read(value: &Tree) -> Option<Self> {
      let id = value.word("id")?;
      let tasks = LISTS.into_iter().find_map(|list| {
         let tasks = value.fields(list);
         (!tasks.is_empty()).then_some(tasks)
      });
      let tasks = tasks.unwrap_or_default();
      let offered = tasks
         .iter()
         .map(|(kind, _)| kind.clone())
         .collect::<Vec<_>>();
      let (kind, task) = best(&offered).unwrap_or_default();
      let details = tasks
         .iter()
         .find_map(|(offer, details)| (offer == kind).then_some(details));
      let target = details.and_then(|details| seconds(details, "target"));
      let played = details.and_then(|details| {
         let games = details.list("applications");
         games.iter().find_map(|game| game.id("id"))
      });
      let done = seconds(value, &format!("user_status/progress/{kind}/value"));
      Some(Self {
         name: value
            .word("config/messages/quest_name")
            .unwrap_or_else(|| "Quest".to_owned()),
         about: about(value),
         kind: kind.to_owned(),
         task,
         game: value.id("config/application/id").or(played),
         done: done.unwrap_or(0),
         target: target.unwrap_or(0),
         ends: time(value, "config/expires_at"),
         claim_by: time(value, "config/rewards_config/rewards_expire_at"),
         since: time(value, "user_status/enrolled_at"),
         accepted: value.word("user_status/enrolled_at").is_some(),
         completed: value.word("user_status/completed_at").is_some(),
         claimed: value.word("user_status/claimed_at").is_some(),
         id,
      })
   }

   pub const fn is_open(&self) -> bool {
      self.accepted && !self.completed && self.target > 0
   }

   pub fn percent(&self) -> u8 {
      if self.completed {
         return 100;
      }
      let share = (self.done.min(self.target) * 100).checked_div(self.target);
      share
         .and_then(|share| u8::try_from(share).ok())
         .unwrap_or(0)
   }

   pub const fn deadline(&self) -> u64 {
      if self.completed && self.claim_by > 0 {
         self.claim_by
      } else {
         self.ends
      }
   }

   pub const fn over(&self, now: u64) -> bool {
      let deadline = self.deadline();
      deadline > 0 && deadline <= now
   }

   pub const fn turn(&self, now: u64) -> (bool, u64) {
      let hurries = self.ends > 0 && self.ends <= now.saturating_add(HURRY);
      (!hurries, if hurries { self.ends } else { self.since })
   }

   pub fn left(&self, now: u64) -> Option<String> {
      let left = self.deadline().checked_sub(now)?;
      (left > 0).then(|| clock::words(left))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn offered(kinds: &[&str]) -> Vec<String> {
      kinds.iter().map(|kind| (*kind).to_owned()).collect()
   }

   #[test]
   fn a_task_it_can_do_comes_before_one_it_cannot() {
      let task = |kinds: &[&str]| best(&offered(kinds)).map(|(_, task)| task);
      assert_eq!(
         task(&["STREAM_ON_DESKTOP", "PLAY_ACTIVITY"]),
         Some(Task::Activity)
      );
      assert_eq!(task(&["PLAY_ON_DESKTOP", "WATCH_VIDEO"]), Some(Task::Video));
      assert_eq!(task(&["STREAM_ON_DESKTOP"]), Some(Task::Stream));
      assert_eq!(task(&["PLAY_ON_XBOX", "PLAY_ON_DESKTOP"]), Some(Task::Game));
      assert_eq!(task(&["PLAY_ON_XBOX"]), Some(Task::Console));
      assert_eq!(task(&["PLAY_ON_PLAYSTATION"]), Some(Task::Console));
      assert_eq!(task(&["ACHIEVEMENT_IN_ACTIVITY"]), None);
      assert_eq!(task(&[]), None);
   }

   #[test]
   fn the_first_accepted_quest_goes_first_unless_one_is_about_to_end() {
      let quest = |id: &str, since, ends| {
         Quest {
            id: id.to_owned(),
            since,
            ends,
            ..Quest::default()
         }
      };
      let day = clock::DAY;
      let mut quests = [
         quest("third", 30, 2 * day),
         quest("first", 10, 9 * day),
         quest("ends soon", 40, clock::HOUR),
         quest("second", 20, 0),
         quest("ends sooner", 50, clock::MINUTE),
      ];
      quests.sort_by_key(|quest| quest.turn(0));
      let order = quests.iter().map(|quest| quest.id.as_str());
      assert_eq!(order.collect::<Vec<_>>(), [
         "ends sooner",
         "ends soon",
         "first",
         "second",
         "third"
      ]);
   }

   #[test]
   fn progress_never_passes_a_hundred() {
      let share = |done, target| {
         Quest {
            done,
            target,
            ..Quest::default()
         }
         .percent()
      };
      assert_eq!(share(0, 900), 0);
      assert_eq!(share(450, 900), 50);
      assert_eq!(share(1000, 900), 100);
      assert_eq!(share(5, 0), 0);
   }

   #[test]
   fn a_reward_can_be_claimed_after_the_quest_ended() {
      let mut quest = Quest {
         ends: 2000,
         claim_by: 9000,
         ..Quest::default()
      };
      assert!(!quest.over(1999));
      assert!(quest.over(2000));
      quest.completed = true;
      assert!(!quest.over(2000));
      assert!(quest.over(9000));
      assert!(!Quest::default().over(u64::MAX));
   }
}
