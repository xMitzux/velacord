use std::cell::{
   Cell as Counter,
   RefCell,
};

use velacord::plugin::{
   commands::{
      Argument,
      Command,
      Outcome,
      Parameter,
      ParameterKind,
      Value as CommandValue,
      declare,
   },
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
   types::Place,
   ui::toast,
};

const MINUTE_MS: u64 = 60_000;
const DAY_MS: i64 = 86_400_000;
const MOST_MINUTES: i64 = 24 * 60;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "application",
      title = "Application ID",
      description = "From discord.com/developers/applications. Name the application Away for the nicest look. Only one activity of your own shows at a time",
      default = ""
   )]
   application: String,
   #[setting(
      key = "minutes",
      title = "Default time away (minutes)",
      description = "Used when /away is given no time, from 1 to 1440",
      default = 30.0
   )]
   minutes:     f64,
   #[setting(
      key = "reason",
      title = "Default reason",
      description = "Shown when /away is given no reason",
      default = "Away from the keyboard"
   )]
   reason:      String,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Away,
   Back,
   End,
}

thread_local! {
   static COMMANDS: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
   static ROUND: Counter<u64> = const { Counter::new(0) };
   static UNTIL: Counter<u64> = const { Counter::new(0) };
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
   reason = "clamped to 1..=1440 first"
)]
fn default_minutes(options: &Options) -> i64 {
   if options.minutes.is_finite() {
      options.minutes.clamp(1.0, 1440.0).round() as i64
   } else {
      30
   }
}

fn clock(at: u64) -> String {
   let offset = i64::from(local_offset(at).unwrap_or(0));
   let local = i64::try_from(at).unwrap_or(0) + offset * 1000;
   let minutes = local.rem_euclid(DAY_MS) / 60_000;
   format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn problem(err: PresenceError) -> &'static str {
   match err {
      PresenceError::BadApplication => "Discord didn't accept that application ID",
      PresenceError::Refused => "Discord turned this activity down",
      PresenceError::NoRichPresence => "Discord's rich presence isn't running right now",
      PresenceError::NotOnThisPlatform => "Away activities only work on desktop",
      PresenceError::Failed => "Couldn't show that you are away",
   }
}

fn arguments(arguments: &[Argument]) -> (Option<i64>, Option<String>) {
   let mut minutes = None;
   let mut reason = None;
   for argument in arguments {
      match (&argument.value, argument.name.as_str()) {
         (CommandValue::Integer(value), "minutes") => minutes = Some(*value),
         (CommandValue::Number(value), "minutes") if value.is_finite() => {
            minutes = format!("{value:.0}").parse().ok();
         },
         (CommandValue::Text(value), "minutes") => minutes = value.trim().parse().ok(),
         (CommandValue::Text(value), "reason") => {
            let value = value.trim();
            if !value.is_empty() {
               reason = Some(value.chars().take(100).collect());
            }
         },
         _ => {},
      }
   }
   (minutes, reason)
}

async fn go_away(minutes: Option<i64>, reason: Option<String>) {
   let options = Options::load();
   let Some(application) = application(&options) else {
      toast("Add an application ID in the Away Presence settings first");
      return;
   };
   let minutes = minutes.unwrap_or_else(|| default_minutes(&options));
   if !(1..=MOST_MINUTES).contains(&minutes) {
      toast("Pick between 1 and 1440 minutes");
      return;
   }
   let reason = reason
      .or_else(|| {
         let fallback = options.reason.trim();
         (!fallback.is_empty()).then(|| fallback.to_owned())
      })
      .unwrap_or_else(|| "Away".to_owned());
   let started = now();
   let until = started + u64::try_from(minutes).unwrap_or(30) * MINUTE_MS;
   let back = clock(until);
   let activity = Activity {
      kind:        ActivityKind::Playing,
      details:     Some(reason),
      state:       Some(format!("Back around {back}")),
      started_at:  None,
      ends_at:     Some(until),
      large_image: None,
      large_text:  None,
      small_image: None,
      small_text:  None,
      buttons:     Vec::new(),
   };
   match show_activity(application, activity).await {
      Ok(()) => {
         UNTIL.set(until);
         let round = ROUND.get() + 1;
         ROUND.set(round);
         defer(Hook::End.into(), round);
         toast(&format!("You're away until {back}. Type /back when you return"));
      },
      Err(err) => {
         write(Level::Warn, &format!("away-presence: {}", err.name()));
         toast(problem(err));
      },
   }
}

async fn come_back(said: bool) {
   ROUND.set(ROUND.get() + 1);
   let was_away = UNTIL.replace(0) != 0;
   clear_activity().await;
   if said {
      if was_away {
         toast("Welcome back, your away activity is gone");
      } else {
         toast("You weren't marked as away");
      }
   } else if was_away {
      toast("Your away time is over, the activity is gone");
   }
}

struct AwayPresence;

#[velacord_sdk::plugin(
   settings: Options,
   tags: Hook,
   grants: [presence],
   description: "Shows friends you are away with a reason and a countdown, set with /away and cleared with /back",
   version: "1.0.1",
   warning: "Everyone who can see your activity sees your away reason and when you are back. It replaces your other activity while it shows",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for AwayPresence {
   async fn init() -> Result<(), String> {
      let mut commands = Vec::new();
      match declare(Hook::Away.into(), "away", "Show friends that you are away for a while", None, &[
         Parameter {
            name:        "minutes".to_owned(),
            description: "How long you will be away".to_owned(),
            kind:        ParameterKind::Integer,
            required:    false,
         },
         Parameter {
            name:        "reason".to_owned(),
            description: "Like Lunch or Walking the dog".to_owned(),
            kind:        ParameterKind::Text,
            required:    false,
         },
      ]) {
         Ok(command) => commands.push(command),
         Err(err) => write(Level::Info, &format!("away-presence: no /away: {err:?}")),
      }
      match declare(Hook::Back.into(), "back", "Clear your away activity", None, &[]) {
         Ok(command) => commands.push(command),
         Err(err) => write(Level::Info, &format!("away-presence: no /back: {err:?}")),
      }
      if commands.is_empty() {
         return Err("Commands are not available here".to_owned());
      }
      COMMANDS.set(commands);
      Ok(())
   }

   async fn command_with(tag: Hook, given: Vec<Argument>, _place: Place) -> Outcome {
      match tag {
         Hook::Away => {
            let (minutes, reason) = arguments(&given);
            go_away(minutes, reason).await;
         },
         Hook::Back => come_back(true).await,
         Hook::End => {},
      }
      Outcome::None
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::End {
         return;
      }
      while ROUND.get() == id {
         let left = UNTIL.get().saturating_sub(now());
         if left == 0 {
            come_back(false).await;
            return;
         }
         sleep(u32::try_from(left.min(5000)).unwrap_or(5000)).await;
      }
   }
}
