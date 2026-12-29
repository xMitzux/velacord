use std::cell::Cell as Counter;

use velacord_sdk::{
   Trouble,
   app,
   presence::{
      self,
      Activity,
      Doing,
   },
   screen,
   since,
   store,
};

const ROTATE: u32 = 1;
const KEEP_TIME: u32 = 2;
const SETTLE_MS: u32 = 1500;
const MINUTE_MS: u64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Kind {
   #[offer(value = "playing", label = "Playing")]
   Playing,
   #[offer(value = "listening", label = "Listening to")]
   Listening,
   #[offer(value = "watching", label = "Watching")]
   Watching,
   #[offer(value = "competing", label = "Competing in")]
   Competing,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "application",
      title = "Application ID",
      about = "From discord.com/developers/applications. Its name becomes the activity name. Only one activity of your own shows at a time",
      usual = ""
   )]
   application: String,
   #[option(key = "kind", title = "Activity type", usual = Kind::Playing)]
   kind:        Kind,
   #[option(
      key = "lines",
      title = "Activities",
      about = "One per line. Use | to add a second line, like: Building a bot | Day 3",
      usual = "",
      lines
   )]
   lines:       String,
   #[option(
      key = "minutes",
      title = "Change every (minutes)",
      about = "From 1 to 120",
      usual = 5.0
   )]
   minutes:     f64,
   #[option(key = "shuffle", title = "Random order", usual = false)]
   shuffle:     bool,
   #[option(
      key = "largeImage",
      title = "Big picture",
      about = "An image link or an art asset name of the application",
      usual = ""
   )]
   large_image: String,
   #[option(
      key = "elapsed",
      title = "Show time elapsed",
      about = "Keeps counting after a restart if Discord is back within 15 minutes",
      usual = false
   )]
   elapsed:     bool,
   #[option(
      key = "front",
      title = "Show it next to your games",
      about = "Discord shows only one \"Playing\" at a time. While a game runs, yours says \"Competing in\", so people can see both",
      usual = true
   )]
   front:       bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
   details: String,
   state:   Option<String>,
}

thread_local! {
   static ROUND: Counter<u64> = const { Counter::new(0) };
   static STARTED: Counter<u64> = const { Counter::new(0) };
}

fn text(value: &str) -> Option<String> {
   let value = value.trim();
   (!value.is_empty()).then(|| value.chars().take(128).collect())
}

fn entries(lines: &str) -> Vec<Entry> {
   lines
      .lines()
      .filter_map(|line| {
         let (details, state) = match line.split_once('|') {
            Some((details, state)) => (details, text(state)),
            None => (line, None),
         };
         Some(Entry {
            details: text(details)?,
            state,
         })
      })
      .collect()
}

fn application(options: &Options) -> Option<u64> {
   options
      .application
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 1..=120 first"
)]
fn every_ms(options: &Options) -> u64 {
   let minutes = if options.minutes.is_finite() {
      options.minutes.clamp(1.0, 120.0)
   } else {
      5.0
   };
   (minutes * 60.0).round() as u64 * 1000
}

const fn kind(kind: Kind) -> Doing {
   match kind {
      Kind::Playing => Doing::Playing,
      Kind::Listening => Doing::Listening,
      Kind::Watching => Doing::Watching,
      Kind::Competing => Doing::Competing,
   }
}

fn activity(options: &Options, entry: &Entry) -> Activity {
   Activity {
      doing:   kind(options.kind),
      details: Some(entry.details.clone()),
      state:   entry.state.clone(),
      since:   options.elapsed.then(|| STARTED.get()),
      until:   None,
      picture: text(&options.large_image).map(|picture| (picture, None)),
      badge:   None,
      links:   Vec::new(),
   }
}

fn problem(err: Trouble) -> &'static str {
   match err {
      Trouble::Invalid => "Discord didn't accept that application ID",
      Trouble::NotAllowed => "Discord turned this activity down, check the picture",
      Trouble::NotReady => "Discord's rich presence isn't running right now",
      Trouble::OtherSystem => "Rotating activities only work on desktop",
      _ => "Couldn't show your activity",
   }
}

fn pick(count: usize, step: u64, shuffle: bool) -> usize {
   let count_u64 = u64::try_from(count).unwrap_or(1).max(1);
   let index = if shuffle {
      let mut mixed = app::clock() ^ step.wrapping_mul(0x9E37_79B9_7F4A_7C15);
      mixed ^= mixed >> 33;
      mixed = mixed.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
      mixed ^= mixed >> 33;
      mixed % count_u64
   } else {
      step % count_u64
   };
   usize::try_from(index).unwrap_or(0)
}

async fn rotate(round: u64, asked: bool) {
   if asked {
      app::sleep(SETTLE_MS).await;
      if ROUND.get() != round {
         return;
      }
   }
   let options = Options::load();
   let list = entries(&options.lines);
   let Some(application) = application(&options) else {
      presence::clear().await;
      if asked {
         screen::toast("Add an application ID to rotate your activities");
      }
      return;
   };
   if list.is_empty() {
      presence::clear().await;
      if asked {
         screen::toast("Add at least one activity, one per line");
      }
      return;
   }
   let every = every_ms(&options);
   let mut step = 0_u64;
   let mut last = usize::MAX;
   let mut first = true;
   presence::stay_on_top(options.front);
   while ROUND.get() == round {
      let mut index = pick(list.len(), step, options.shuffle);
      if list.len() > 1 && index == last {
         index = (index + 1) % list.len();
      }
      last = index;
      match presence::show(application, activity(&options, &list[index])).await {
         Ok(()) => {
            if first && asked {
               let minutes = every / MINUTE_MS;
               if list.len() == 1 {
                  screen::toast("Activity updated");
               } else if minutes == 1 {
                  screen::toast(&format!("Rotating {} activities every minute", list.len()));
               } else {
                  screen::toast(&format!(
                     "Rotating {} activities every {minutes} minutes",
                     list.len()
                  ));
               }
            }
         },
         Err(err) => {
            app::warn(&format!("rpc-rotation: {}", err.name()));
            if first && asked {
               screen::toast(problem(err));
            }
            if matches!(err, Trouble::Invalid | Trouble::OtherSystem) {
               return;
            }
         },
      }
      first = false;
      if list.len() == 1 {
         return;
      }
      step += 1;
      let mut waited = 0_u64;
      while waited < every && ROUND.get() == round {
         app::sleep(1000).await;
         waited += 1000;
      }
   }
}

fn restart(asked: bool) {
   let round = ROUND.get() + 1;
   ROUND.set(round);
   app::later(ROTATE, round * 2 + u64::from(asked));
}

async fn keep_time() {
   loop {
      if let Err(err) = store::write(since::KEY, &since::note(STARTED.get(), app::clock())) {
         app::warn(&format!(
            "rpc-rotation: the time was not kept: {}",
            err.name()
         ));
      }
      app::sleep(since::BEAT_MS).await;
   }
}

struct RpcRotation;

#[velacord_sdk::plugin(
   options: Options,
   description: "Rotates your own activity through a list of lines you write, changing every few minutes",
   warning: "Changes the activity on your profile by itself, using the lines you write. Saves the start time on this PC, so the time goes on after a restart",
   version: "1.0.3",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for RpcRotation {
   async fn start() -> Result<(), String> {
      STARTED.set(since::resume(
         store::read(since::KEY).as_deref(),
         app::clock(),
      ));
      restart(false);
      app::later(KEEP_TIME, 0);
      Ok(())
   }

   async fn later(tag: u32, id: u64) {
      if tag == KEEP_TIME {
         keep_time().await;
         return;
      }
      if tag != ROTATE {
         return;
      }
      rotate(id / 2, id % 2 == 1).await;
   }

   async fn stop() {
      store::forget(since::KEY);
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      restart(true);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_lines_with_a_second_part() {
      let list = entries("Building a bot | Day 3\n\n  Reading  \n| no first part");
      assert_eq!(list, vec![
         Entry {
            details: "Building a bot".to_owned(),
            state:   Some("Day 3".to_owned()),
         },
         Entry {
            details: "Reading".to_owned(),
            state:   None,
         },
      ]);
   }
}
