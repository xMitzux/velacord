use velacord_sdk::{
   Tree,
   Trouble,
   app,
   chance::Dice,
   clock::{
      DAY,
      HOUR,
      MINUTE,
      SECOND,
   },
   presence::{
      self,
      Activity,
      Doing,
   },
   rest::{
      self,
      Answer,
      Method,
   },
   screen::{
      self,
      Note,
   },
};

use crate::{
   Options,
   Run,
   STATE,
   quest::{
      self,
      Quest,
      Task,
   },
   tell,
   window,
};

const LIST: &str = "/quests/@me";
const IDLE: &str = "No accepted quests right now. Accept one in Discord and it shows up here.";
const WAIT_MS: u32 = 30_000;
const VIDEO_MS: u32 = 7_000;
const BEAT_MS: u32 = 20_000;
const LOOK_MS: u32 = 10 * 60_000;
const STEP_AT_MOST: u64 = 10 * SECOND;
const REST: u64 = 30 * MINUTE;
const TRIES: u8 = 3;
const SERVERS: usize = 8;

enum Found {
   Quests(Vec<Quest>),
   Later(u32),
}

enum Sent {
   Yes(Option<Tree>),
   No,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
   Done,
   Failed,
   Stopped,
}

fn between(low: u32, high: u32) -> u32 {
   let more = Dice::default().below(u64::from(high - low) + 1);
   low + u32::try_from(more).unwrap_or(0)
}

fn vary(usual: u32, low: u32, high: u32) -> u32 {
   if Options::load().pauses {
      between(low, high)
   } else {
      usual
   }
}

fn video_pause() -> u32 {
   let step = vary(VIDEO_MS, 6_400, 8_100);
   if Options::load().pauses && Dice::default().one_in(40) {
      step + between(1_500, 7_000)
   } else {
      step
   }
}

fn played(elapsed: u64, share: u32) -> u64 {
   elapsed.min(STEP_AT_MOST) * u64::from(share) / 100
}

fn timestamp(ms: u64) -> String {
   format!("{}.{:03}", ms / SECOND, ms % SECOND)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "the wait is at most an hour"
)]
fn asked_to_wait(seconds: Option<f64>) -> u32 {
   let longest = HOUR as f64;
   let wait = seconds.map_or(f64::from(WAIT_MS), |seconds| seconds * SECOND as f64);
   if wait.is_finite() {
      wait.clamp(SECOND as f64, longest).ceil() as u32
   } else {
      longest as u32
   }
}

fn slow_down(answer: &Answer) -> u32 {
   let answer = answer.body.tree();
   asked_to_wait(answer.and_then(|answer| answer.number("retry_after")))
}

async fn quests() -> Found {
   let answer = match rest::get(LIST.to_owned()).await {
      Ok(answer) => answer,
      Err(Trouble::NotReady) => return Found::Later(WAIT_MS),
      Err(trouble) => {
         app::warn(&format!("the quest list didn't load: {}", trouble.name()));
         tell("Discord didn't send your quests. Trying again later.");
         return Found::Later(LOOK_MS);
      },
   };
   if answer.status == 429 {
      tell("Discord wants a break. Trying again later.");
      return Found::Later(slow_down(&answer));
   }
   let list = answer.body.tree().filter(|_| answer.went_well());
   let Some(list) = list.and_then(|answer| answer.at("quests")) else {
      app::warn(&format!(
         "the quest list: Discord answered {}",
         answer.status
      ));
      tell("Discord didn't send your quests. Trying again later.");
      return Found::Later(LOOK_MS);
   };
   Found::Quests(list.items().iter().filter_map(Quest::read).collect())
}

async fn post(run: Run, path: &str, body: &str) -> Sent {
   for _ in 0..TRIES {
      if !run.goes_on() {
         return Sent::No;
      }
      match rest::send(Method::Post, path.to_owned(), Some(body.to_owned())).await {
         Ok(answer) if answer.went_well() => return Sent::Yes(answer.body.tree()),
         Ok(answer) if answer.status == 429 => app::sleep(slow_down(&answer)).await,
         Ok(answer) => {
            app::warn(&format!("{path}: Discord's answer was {}", answer.status));
            return Sent::No;
         },
         Err(Trouble::NotReady) => app::sleep(WAIT_MS).await,
         Err(trouble) => {
            app::warn(&format!("{path}: {}", trouble.name()));
            return Sent::No;
         },
      }
   }
   app::warn(&format!("{path}: Discord asked to wait {TRIES} times"));
   Sent::No
}

fn is_completed(answer: Option<&Tree>) -> bool {
   answer.is_some_and(|answer| answer.word("completed_at").is_some())
}

fn follow(quest: &Quest, done: u64) {
   STATE.with_borrow_mut(|state| {
      let shown = state.quests.iter_mut().find(|shown| shown.id == quest.id);
      if let Some(shown) = shown {
         shown.done = done;
      }
   });
   window::redraw();
}

async fn watch(run: Run, quest: &Quest) -> Outcome {
   let path = format!("/quests/{}/video-progress", quest.id);
   let target = quest.target * SECOND;
   let mut at = target.min(quest.done * SECOND);
   let mut since = app::clock();
   loop {
      app::sleep(video_pause()).await;
      if !run.goes_on() {
         return Outcome::Stopped;
      }
      let now = app::clock();
      let was_last = at >= target;
      at = target.min(at + played(now.saturating_sub(since), vary(100, 84, 99)));
      since = now;
      let body = format!(r#"{{"timestamp":{}}}"#, timestamp(at));
      let Sent::Yes(answer) = post(run, &path, &body).await else {
         return Outcome::Failed;
      };
      follow(quest, at / SECOND);
      if is_completed(answer.as_ref()) {
         return Outcome::Done;
      }
      if was_last {
         return Outcome::Failed;
      }
   }
}

fn any(ids: &[u64]) -> Option<u64> {
   if Options::load().pauses {
      Dice::default().pick(ids).copied()
   } else {
      ids.first().copied()
   }
}

async fn ids(path: &str, subject: &str, fits: impl Fn(&Tree) -> bool) -> Vec<u64> {
   let Ok(list) = rest::load(path, subject).await else {
      return Vec::new();
   };
   let list = list.items();
   let fitting = list.iter().filter(|entry| fits(entry));
   fitting.filter_map(|entry| entry.id("id")).collect()
}

async fn voice_channel() -> Option<u64> {
   let mut servers = ids("/users/@me/guilds", "your servers", |_| true).await;
   if Options::load().pauses {
      let start = Dice::default().place_in(&servers);
      servers.rotate_left(start);
   }
   for server in servers.into_iter().take(SERVERS) {
      let path = format!("/guilds/{server}/channels");
      let voice = |channel: &Tree| channel.whole("type") == Some(2);
      let channels = ids(&path, "the channels of a server", voice).await;
      if let Some(channel) = any(&channels) {
         return Some(channel);
      }
   }
   None
}

async fn place() -> Option<u64> {
   let known = STATE.with_borrow(|state| state.place);
   if known.is_some() {
      return known;
   }
   let chats = ids("/users/@me/channels", "your chats", |_| true).await;
   let place = match any(&chats) {
      Some(chat) => chat,
      None => voice_channel().await?,
   };
   STATE.with_borrow_mut(|state| state.place = Some(place));
   Some(place)
}

async fn play(run: Run, quest: &Quest) -> Outcome {
   let Some(place) = place().await else {
      app::warn("there's no chat or voice channel to name to Discord");
      return Outcome::Failed;
   };
   let path = format!("/quests/{}/heartbeat", quest.id);
   let body = |last: bool| format!(r#"{{"stream_key":"call:{place}:1","terminal":{last}}}"#);
   let progress = format!("progress/{}/value", quest.kind);
   for _ in 0..quest.target / 20 + 60 {
      if quest.over(app::clock()) {
         return Outcome::Failed;
      }
      let Sent::Yes(answer) = post(run, &path, &body(false)).await else {
         return Outcome::Failed;
      };
      let done = answer
         .as_ref()
         .and_then(|answer| quest::seconds(answer, &progress));
      if let Some(done) = done {
         follow(quest, done.min(quest.target));
      }
      if is_completed(answer.as_ref()) || done.is_some_and(|done| done >= quest.target) {
         app::sleep(vary(SECOND as u32, 1_200, 4_600)).await;
         return match post(run, &path, &body(true)).await {
            Sent::Yes(_) => Outcome::Done,
            Sent::No => Outcome::Failed,
         };
      }
      app::sleep(vary(BEAT_MS, 18_400, 22_800)).await;
      if !run.goes_on() {
         return Outcome::Stopped;
      }
   }
   Outcome::Failed
}

async fn play_shown(run: Run, quest: &Quest) -> Outcome {
   let Some(game) = quest.game else {
      app::warn("the quest names no game");
      return Outcome::Failed;
   };
   let activity = Activity {
      doing:   Doing::Playing,
      details: None,
      state:   None,
      since:   Some(app::clock()),
      until:   None,
      picture: None,
      badge:   None,
      links:   Vec::new(),
   };
   presence::stay_on_top(false);
   if let Err(trouble) = presence::show(game, activity).await {
      app::warn(&format!("the game can't be shown: {}", trouble.name()));
   }
   let outcome = play(run, quest).await;
   if run.goes_on() {
      presence::clear().await;
   }
   outcome
}

pub fn wanted(task: Task, options: &Options) -> bool {
   match task {
      Task::Video => options.video,
      Task::Activity => options.activity,
      Task::Game => options.desktop,
      Task::Stream | Task::Unknown => false,
   }
}

fn mix(quests: &mut [Quest]) {
   let mut dice = Dice::default();
   for at in (1..quests.len()).rev() {
      let other = dice.below(at as u64 + 1);
      quests.swap(at, usize::try_from(other).unwrap_or(at));
   }
}

fn to_do() -> Vec<Quest> {
   let options = Options::load();
   let now = app::clock();
   let mut quests = STATE.with_borrow_mut(|state| {
      state.resting.retain(|(_, until)| *until > now);
      let rests = |quest: &Quest| state.resting.iter().any(|(id, _)| *id == quest.id);
      let open = state
         .quests
         .iter()
         .filter(|quest| quest.is_open() && !quest.over(now))
         .filter(|quest| wanted(quest.task, &options) && !rests(quest));
      open.cloned().collect::<Vec<_>>()
   });
   quests.sort_by_key(|quest| {
      if quest.ends == 0 {
         u64::MAX
      } else {
         quest.ends
      }
   });
   if options.pauses {
      let soon = quests.partition_point(|quest| quest.ends > 0 && quest.ends <= now + DAY);
      mix(&mut quests[soon..]);
   }
   quests
}

async fn complete(run: Run, quest: &Quest) {
   app::note(&format!(
      "working on {} ({}, {} of {} s)",
      quest.name, quest.kind, quest.done, quest.target
   ));
   tell(&format!("Working on: {}", quest.name));
   STATE.with_borrow_mut(|state| state.is_busy = true);
   let outcome = match quest.task {
      Task::Video => watch(run, quest).await,
      Task::Activity => play(run, quest).await,
      Task::Game => play_shown(run, quest).await,
      Task::Stream | Task::Unknown => Outcome::Failed,
   };
   if outcome == Outcome::Stopped || !run.goes_on() {
      return;
   }
   STATE.with_borrow_mut(|state| state.is_busy = false);
   let until = app::clock() + REST;
   STATE.with_borrow_mut(|state| {
      state.resting.push((quest.id.clone(), until));
      let shown = state.quests.iter_mut().find(|shown| shown.id == quest.id);
      if let Some(shown) = shown {
         shown.completed = outcome == Outcome::Done;
      }
   });
   if outcome == Outcome::Failed {
      tell(&format!(
         "{} didn't work. Trying again in 30 minutes.",
         quest.name
      ));
      return;
   }
   app::note(&format!("finished {}", quest.name));
   tell(&format!(
      "Done: {}. Claim the reward in Discord.",
      quest.name
   ));
   if Options::load().notify {
      let text = format!("{}: claim your reward in Discord", quest.name);
      screen::notify(&Note::new("Quest completed", &text));
   }
}

pub async fn go(run: Run) {
   app::sleep(vary(0, 4_000, 16_000)).await;
   while run.goes_on() {
      let found = match quests().await {
         Found::Quests(found) => found,
         Found::Later(wait) => {
            app::sleep(wait).await;
            continue;
         },
      };
      if !run.goes_on() {
         return;
      }
      STATE.with_borrow_mut(|state| {
         state.quests = found;
         state.seen = app::clock();
      });
      let quests = to_do();
      if quests.is_empty() {
         tell(IDLE);
         app::sleep(vary(LOOK_MS, 720_000, 1_800_000)).await;
         continue;
      }
      for quest in quests {
         complete(run, &quest).await;
         app::sleep(vary(SECOND as u32, 40_000, 150_000)).await;
         if !run.goes_on() {
            return;
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_video_never_runs_ahead_of_the_clock() {
      assert_eq!(played(7000, 100), 7000);
      assert_eq!(played(7000, 84), 5880);
      assert_eq!(played(3 * HOUR, 100), STEP_AT_MOST);
      assert_eq!(played(0, 99), 0);
      let mut at = 0;
      let mut steps = 0;
      while at < 900 * SECOND {
         at += played(8100, 99);
         steps += 1;
      }
      assert!(steps * 8100 >= 900 * SECOND);
   }

   #[test]
   fn a_timestamp_is_written_in_seconds() {
      assert_eq!(timestamp(30_000), "30.000");
      assert_eq!(timestamp(5_042), "5.042");
      assert_eq!(timestamp(0), "0.000");
   }

   #[test]
   fn a_wait_from_discord_is_kept() {
      assert_eq!(asked_to_wait(Some(1.5)), 1500);
      assert_eq!(asked_to_wait(Some(600.0)), 600_000);
      assert_eq!(asked_to_wait(Some(-3.0)), 1000);
      assert_eq!(asked_to_wait(Some(1e12)), 3_600_000);
      assert_eq!(asked_to_wait(Some(f64::NAN)), 3_600_000);
      assert_eq!(asked_to_wait(None), WAIT_MS);
   }

   #[test]
   fn the_switches_pick_what_runs() {
      let options = |on: bool| {
         Options {
            auto:     on,
            notify:   on,
            video:    on,
            activity: on,
            desktop:  on,
            pauses:   on,
         }
      };
      for task in [Task::Video, Task::Activity, Task::Game] {
         assert!(wanted(task, &options(true)));
         assert!(!wanted(task, &options(false)));
      }
      for task in [Task::Stream, Task::Unknown] {
         assert!(!wanted(task, &options(true)));
      }
   }
}
