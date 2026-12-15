use std::cell::Cell as Counter;

use velacord::plugin::{
   host::{
      defer,
      local_offset,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   presence::{
      Activity,
      ActivityKind,
      PresenceError,
      clear_activity,
      show_activity,
   },
   ui::toast,
};

const TICK: u32 = 1;
const SETTLE_MS: u32 = 1500;
const MINUTE_MS: u64 = 60_000;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "application",
      title = "Application ID",
      description = "From discord.com/developers/applications. Its name becomes the activity name. Only one activity of your own shows at a time",
      default = ""
   )]
   application: String,
   #[setting(
      key = "place",
      title = "Your place",
      description = "Optional, like Berlin. Shown next to the time",
      default = ""
   )]
   place:       String,
   #[setting(
      key = "offset",
      title = "Show the UTC offset",
      description = "Adds UTC+1 or similar, handy for friends in other time zones",
      default = true
   )]
   offset:      bool,
   #[setting(
      key = "twelve",
      title = "Use the 12-hour clock",
      default = false
   )]
   twelve:      bool,
   #[setting(
      key = "largeImage",
      title = "Big picture",
      description = "An image link or an art asset name of the application",
      default = ""
   )]
   large_image: String,
}

thread_local! {
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn text(value: &str) -> Option<String> {
   let value = value.trim();
   (!value.is_empty()).then(|| value.chars().take(64).collect())
}

fn application(options: &Options) -> Option<u64> {
   options
      .application
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0)
}

fn clock(at: u64, offset_seconds: i32, twelve: bool) -> String {
   let local = i64::try_from(at).unwrap_or(0) + i64::from(offset_seconds) * 1000;
   let minutes_today = local.rem_euclid(DAY_MS) / 60_000;
   let hour = minutes_today / 60;
   let minute = minutes_today % 60;
   if twelve {
      let suffix = if hour < 12 { "AM" } else { "PM" };
      let shown = match hour % 12 {
         0 => 12,
         other => other,
      };
      format!("{shown}:{minute:02} {suffix}")
   } else {
      format!("{hour:02}:{minute:02}")
   }
}

fn utc_label(offset_seconds: i32) -> String {
   let sign = if offset_seconds < 0 { '-' } else { '+' };
   let total = offset_seconds.unsigned_abs() / 60;
   let (hours, minutes) = (total / 60, total % 60);
   match (hours, minutes) {
      (0, 0) => "UTC".to_owned(),
      (hours, 0) => format!("UTC{sign}{hours}"),
      (hours, minutes) => format!("UTC{sign}{hours}:{minutes:02}"),
   }
}

fn activity(options: &Options, at: u64) -> Activity {
   let offset = local_offset(at).unwrap_or(0);
   let mut parts = Vec::new();
   if let Some(place) = text(&options.place) {
      parts.push(place);
   }
   if options.offset {
      parts.push(utc_label(offset));
   }
   Activity {
      kind:        ActivityKind::Playing,
      details:     Some(format!("{} local time", clock(at, offset, options.twelve))),
      state:       (!parts.is_empty()).then(|| parts.join(" · ")),
      started_at:  None,
      ends_at:     None,
      large_image: text(&options.large_image),
      large_text:  None,
      small_image: None,
      small_text:  None,
      buttons:     Vec::new(),
   }
}

fn problem(err: PresenceError) -> &'static str {
   match err {
      PresenceError::BadApplication => "Discord didn't accept that application ID",
      PresenceError::Refused => "Discord turned this activity down, check the picture",
      PresenceError::NoRichPresence => "Discord's rich presence isn't running right now",
      PresenceError::NotOnThisPlatform => "Showing your local time only works on desktop",
      PresenceError::Failed => "Couldn't show your local time",
   }
}

async fn run(round: u64, asked: bool) {
   if asked {
      sleep(SETTLE_MS).await;
      if ROUND.get() != round {
         return;
      }
   }
   let options = Options::load();
   let Some(application) = application(&options) else {
      clear_activity().await;
      if asked {
         toast("Add an application ID to show your local time");
      }
      return;
   };
   let mut first = true;
   while ROUND.get() == round {
      let at = now();
      match show_activity(application, activity(&options, at)).await {
         Ok(()) => {
            if first && asked {
               toast("Your local time is on your profile");
            }
         },
         Err(err) => {
            write(Level::Warn, &format!("local-time-presence: {}", err.name()));
            if first && asked {
               toast(problem(err));
            }
            if matches!(err, PresenceError::BadApplication | PresenceError::NotOnThisPlatform) {
               return;
            }
         },
      }
      first = false;
      let until_next_minute = MINUTE_MS - now() % MINUTE_MS + 200;
      let mut waited = 0_u64;
      while waited < until_next_minute && ROUND.get() == round {
         let step = (until_next_minute - waited).min(1000);
         sleep(u32::try_from(step).unwrap_or(1000)).await;
         waited += step;
      }
   }
}

fn restart(asked: bool) {
   let round = ROUND.get() + 1;
   ROUND.set(round);
   defer(TICK, round * 2 + u64::from(asked));
}

struct LocalTimePresence;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [presence],
   description: "Shows your local time as an activity on your profile, so friends abroad know when it's late for you",
   version: "1.0.1",
   author: "Velacord",
   warning: "Shows your local time on your Discord profile, so others can tell your time zone",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for LocalTimePresence {
   async fn init() -> Result<(), String> {
      restart(false);
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      if tag != TICK {
         return;
      }
      run(id / 2, id % 2 == 1).await;
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      restart(true);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn formats_the_clock() {
      let at = 1_700_000_000_000;
      assert_eq!(clock(at, 0, false), "22:13");
      assert_eq!(clock(at, 3600, false), "23:13");
      assert_eq!(clock(at, 7200, true), "12:13 AM");
      assert_eq!(utc_label(3600), "UTC+1");
      assert_eq!(utc_label(-12_600), "UTC-3:30");
      assert_eq!(utc_label(0), "UTC");
   }
}
