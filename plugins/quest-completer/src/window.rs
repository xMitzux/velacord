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

const fn rank(quest: &Quest) -> u8 {
   match (quest.completed, quest.accepted) {
      (false, true) => 0,
      (true, _) => 1,
      (false, false) => 2,
   }
}

fn state_of(quest: &Quest, options: &Options, now: u64) -> String {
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
   } else if quest.task == Task::Unknown || quest.target == 0 {
      "This kind of quest can't be done for you".to_owned()
   } else if !work::wanted(quest.task, options) {
      format!("{}, turned off in the settings", quest.task.words())
   } else {
      format!("{}, {}% done", quest.task.words(), quest.percent())
   };
   left.map_or(state.clone(), |left| format!("{state}, {left} left"))
}

fn card(quest: &Quest, options: &Options, now: u64) -> Option<Node> {
   let edge = match rank(quest) {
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
   page::quiet(&card, &state_of(quest, options, now));
   Some(card)
}

fn content() -> Option<Node> {
   let list = build::column(0, Gap::Medium)?;
   let now = app::clock();
   let options = Options::load();
   let (label, look) = if is_running() {
      ("Stop", ButtonLook::Second)
   } else {
      ("Start", ButtonLook::Main)
   };
   page::actions(&list, &[(Hook::Switch.into(), label, look)]);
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
      quests.sort_by_key(|quest| (rank(quest), quest.deadline()));
      for quest in quests {
         build::add(&list, card(quest, &options, now));
      }
   });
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
         state_of(&quest, &options(true), 0),
         "Watch the video, 50% done, 3 hours left"
      );
      assert_eq!(
         state_of(&quest, &options(false), 0),
         "Watch the video, turned off in the settings, 3 hours left"
      );
      let quest = Quest {
         task: Task::Stream,
         ends: 0,
         ..video()
      };
      assert_eq!(
         state_of(&quest, &options(true), 0),
         "Stream the game yourself, this can't be done for you"
      );
      let quest = Quest {
         completed: true,
         ..video()
      };
      assert_eq!(
         state_of(&quest, &options(true), clock::HOUR),
         "Done. Claim the reward within 2 hours"
      );
   }

   #[test]
   fn what_is_being_done_comes_first() {
      let quest = |accepted, completed| {
         Quest {
            accepted,
            completed,
            ..Quest::default()
         }
      };
      assert_eq!(rank(&quest(true, false)), 0);
      assert_eq!(rank(&quest(true, true)), 1);
      assert_eq!(rank(&quest(false, false)), 2);
   }
}
