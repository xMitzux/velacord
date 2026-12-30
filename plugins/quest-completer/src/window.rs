use velacord_sdk::{
   app,
   build,
   clock,
   page::{
      self,
      Page,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      ButtonLook,
      Gap,
      Node,
      Part,
      Progress,
   },
};

use crate::{
   Hook,
   Options,
   STATE,
   State,
   is_running,
   quest::{
      Quest,
      Task,
   },
   work,
};

const GREEN: u32 = 0x3B_A55D;
const VIOLET: u32 = 0x8B_5CF6;
const GREY: u32 = 0x6D_6F78;

fn rank(quest: &Quest, options: &Options) -> u8 {
   if quest.completed {
      1
   } else if !quest.accepted {
      3
   } else if quest.is_open() && work::wanted(quest.task, options) {
      0
   } else {
      2
   }
}

fn place(quest: &Quest, options: &Options, now: u64) -> (u8, bool, u64) {
   let rank = rank(quest, options);
   let (waits, at) = if rank == 0 {
      quest.turn(now)
   } else {
      (true, quest.deadline())
   };
   (rank, waits, at)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
   Off,
   Now,
   Waits,
   Counting,
   Failed(u64),
}

fn step(quest: &Quest, state: &State) -> Step {
   let rest = state.resting.iter().rfind(|rest| rest.id == quest.id);
   if !is_running() {
      Step::Off
   } else if state.busy.as_ref() == Some(&quest.id) {
      Step::Now
   } else {
      match rest {
         Some(rest) if rest.failed => Step::Failed(rest.until),
         Some(_) => Step::Counting,
         None => Step::Waits,
      }
   }
}

fn words(step: Step, now: u64) -> String {
   match step {
      Step::Off => String::new(),
      Step::Now => ", being done now".to_owned(),
      Step::Waits => ", waiting for its turn".to_owned(),
      Step::Counting => ", waiting for Discord to count it".to_owned(),
      Step::Failed(until) => {
         let wait = clock::words(until.saturating_sub(now).max(clock::MINUTE));
         format!(", didn't work, next try in {wait}")
      },
   }
}

fn state_of(quest: &Quest, options: &Options, step: Step, now: u64) -> String {
   let left = quest.left(now);
   if quest.completed {
      return left.map_or_else(
         || "Done. Claim the reward in Discord".to_owned(),
         |left| format!("Done. Claim the reward within {left}"),
      );
   }
   let state = if !quest.accepted {
      "Not accepted yet".to_owned()
   } else if quest.task == Task::Stream {
      "Stream the game yourself, this can't be done for you".to_owned()
   } else if quest.task == Task::Console {
      "Play it yourself on a console linked to Discord, this can't be done for you".to_owned()
   } else if quest.task == Task::Unknown || quest.target == 0 {
      "This kind of quest can't be done for you".to_owned()
   } else if !work::wanted(quest.task, options) {
      format!("{}, turned off in the settings", quest.task.words())
   } else {
      let step = words(step, now);
      format!("{}, {}% done{step}", quest.task.words(), quest.percent())
   };
   left.map_or(state.clone(), |left| format!("{state}. Ends in {left}"))
}

fn card(quest: &Quest, options: &Options, step: Step, now: u64) -> Option<Node> {
   let edge = match rank(quest, options) {
      0 => VIOLET,
      1 => GREEN,
      _ => GREY,
   };
   let card = build::card(Some(&quest.name), Some(edge))?;
   if !quest.about.is_empty() {
      page::plain(&card, &quest.about);
   }
   if quest.is_open() {
      let percent = quest.percent();
      let bar = Part::Progress(Progress {
         done:  f32::from(percent) / 100.0,
         label: format!("{percent}%"),
      });
      build::add(&card, build::node(0, &bar));
   }
   page::quiet(&card, &state_of(quest, options, step, now));
   Some(card)
}

fn content() -> Option<Node> {
   let list = build::column(0, Gap::Medium)?;
   let now = app::clock();
   let options = Options::load();
   let switch = Hook::Switch.into();
   if is_running() {
      page::actions(&list, &[
         (switch, "Stop", ButtonLook::Second),
         (Hook::Look.into(), "Look now", ButtonLook::Second),
      ]);
   } else {
      page::actions(&list, &[(switch, "Start", ButtonLook::Main)]);
   }
   STATE.with_borrow(|state| {
      page::plain(&list, &state.status);
      if state.seen > 0 {
         let seen = clock::short_ago(state.seen);
         page::quiet(&list, &format!("Last looked: {seen}"));
      }
      let mut quests = state
         .quests
         .iter()
         .filter(|quest| !quest.claimed && !quest.over(now))
         .collect::<Vec<_>>();
      quests.sort_by_key(|quest| place(quest, &options, now));
      for quest in quests {
         build::add(&list, card(quest, &options, step(quest, state), now));
      }
   });
   page::quiet(
      &list,
      "One quest at a time, the one you accepted first goes first. Only one with less than 3 hours left is done before it.",
   );
   page::quiet(
      &list,
      "You accept quests and claim the rewards yourself in Discord.",
   );
   Some(list)
}

pub fn redraw() {
   if STATE.with_borrow(|state| state.page.is_none()) {
      return;
   }
   if let Some(content) = content() {
      STATE.with_borrow_mut(|state| {
         if let Some(page) = &mut state.page {
            page.fill(content);
         }
      });
   }
}

pub fn open() {
   let about = Dialog {
      title:    "Quest Completer".to_owned(),
      subtitle: Some("Works through the quests you accepted, one after the other".to_owned()),
      size:     DialogSize::Medium,
   };
   let page = content().and_then(|content| Page::dialog(&about, Hook::Window.into(), content));
   if page.is_none() {
      screen::toast("Quest Completer couldn't be opened");
      return;
   }
   let before = STATE.with_borrow_mut(|state| std::mem::replace(&mut state.page, page));
   drop(before);
}

pub fn close() {
   let page = STATE.with_borrow_mut(|state| state.page.take());
   drop(page);
}

#[cfg(test)]
mod tests {
   use super::*;

   fn options(video: bool) -> Options {
      Options {
         auto: true,
         notify: true,
         video,
         activity: true,
         desktop: true,
         pauses: true,
      }
   }

   fn video() -> Quest {
      Quest {
         accepted: true,
         task: Task::Video,
         done: 15,
         target: 30,
         ends: 3 * clock::HOUR,
         ..Quest::default()
      }
   }

   #[test]
   fn a_card_says_what_happens_to_the_quest() {
      let quest = video();
      assert_eq!(
         state_of(&quest, &options(true), Step::Waits, 0),
         "Watch the video, 50% done, waiting for its turn. Ends in 3 hours"
      );
      assert_eq!(
         state_of(&quest, &options(false), Step::Waits, 0),
         "Watch the video, turned off in the settings. Ends in 3 hours"
      );
      let quest = Quest {
         task: Task::Stream,
         ends: 0,
         ..video()
      };
      assert_eq!(
         state_of(&quest, &options(true), Step::Waits, 0),
         "Stream the game yourself, this can't be done for you"
      );
      let quest = Quest {
         task: Task::Console,
         ..video()
      };
      assert_eq!(
         state_of(&quest, &options(true), Step::Waits, 0),
         "Play it yourself on a console linked to Discord, this can't be done for you. Ends in 3 hours"
      );
      let quest = Quest {
         completed: true,
         ..video()
      };
      assert_eq!(
         state_of(&quest, &options(true), Step::Waits, clock::HOUR),
         "Done. Claim the reward within 2 hours"
      );
   }

   #[test]
   fn what_is_being_done_comes_first() {
      let options = options(true);
      let place = |quest: &Quest| place(quest, &options, 0);
      let first = Quest {
         since: 10,
         ends: 9 * clock::DAY,
         ..video()
      };
      let second = Quest {
         since: 20,
         ends: clock::DAY,
         ..video()
      };
      let done = Quest {
         completed: true,
         ..video()
      };
      let console = Quest {
         task: Task::Console,
         ..video()
      };
      let new = Quest {
         accepted: false,
         ..video()
      };
      assert!(place(&first) < place(&second));
      assert!(place(&second) < place(&done));
      assert!(place(&done) < place(&console));
      assert!(place(&console) < place(&new));
   }
}
