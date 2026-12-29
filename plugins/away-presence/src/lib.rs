use std::cell::{
   Cell as Counter,
   RefCell,
};

use velacord_sdk::{
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Takes,
   },
   presence::{
      self,
      Activity,
      Doing,
   },
   screen,
};

const MINUTE_MS: u64 = 60_000;
const DAY_MS: i64 = 86_400_000;
const MOST_MINUTES: i64 = 24 * 60;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "application",
      title = "Application ID",
      about = "From discord.com/developers/applications. Name the application Away for the nicest look. Only one activity of your own shows at a time",
      usual = ""
   )]
   application: String,
   #[option(
      key = "minutes",
      title = "Default time away (minutes)",
      about = "Used when /away is given no time, from 1 to 1440",
      usual = 30.0
   )]
   minutes:     f64,
   #[option(
      key = "reason",
      title = "Default reason",
      about = "Shown when /away is given no reason",
      usual = "Away from the keyboard"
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

#[expect(clippy::cast_possible_truncation, reason = "clamped to 1..=1440 first")]
fn default_minutes(options: &Options) -> i64 {
   if options.minutes.is_finite() {
      options.minutes.clamp(1.0, 1440.0).round() as i64
   } else {
      30
   }
}

fn clock(at: u64) -> String {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0));
   let local = i64::try_from(at).unwrap_or(0) + offset * 1000;
   let minutes = local.rem_euclid(DAY_MS) / 60_000;
   format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn problem(err: Trouble) -> &'static str {
   match err {
      Trouble::Invalid => "Discord didn't accept that application ID",
      Trouble::NotAllowed => "Discord turned this activity down",
      Trouble::NotReady => "Discord's rich presence isn't running right now",
      Trouble::OtherSystem => "Away activities only work on desktop",
      _ => "Couldn't show that you are away",
   }
}

fn arguments(arguments: &[(String, Given)]) -> (Option<i64>, Option<String>) {
   let mut minutes = None;
   let mut reason = None;
   for argument in arguments {
      match (&argument.1, argument.0.as_str()) {
         (commands::Given::Whole(value), "minutes") => minutes = Some(*value),
         (commands::Given::Number(value), "minutes") if value.is_finite() => {
            minutes = format!("{value:.0}").parse().ok();
         },
         (commands::Given::Text(value), "minutes") => minutes = value.trim().parse().ok(),
         (commands::Given::Text(value), "reason") => {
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
      screen::toast("Add an application ID in the Away Presence settings first");
      return;
   };
   let minutes = minutes.unwrap_or_else(|| default_minutes(&options));
   if !(1..=MOST_MINUTES).contains(&minutes) {
      screen::toast("Pick between 1 and 1440 minutes");
      return;
   }
   let reason = reason
      .or_else(|| {
         let fallback = options.reason.trim();
         (!fallback.is_empty()).then(|| fallback.to_owned())
      })
      .unwrap_or_else(|| "Away".to_owned());
   let started = app::clock();
   let until = started + u64::try_from(minutes).unwrap_or(30) * MINUTE_MS;
   let back = clock(until);
   let activity = Activity {
      doing:   Doing::Playing,
      details: Some(reason),
      state:   Some(format!("Back around {back}")),
      since:   None,
      until:   Some(until),
      picture: None,
      badge:   None,
      links:   Vec::new(),
   };
   match presence::show(application, activity).await {
      Ok(()) => {
         UNTIL.set(until);
         let round = ROUND.get() + 1;
         ROUND.set(round);
         app::later(Hook::End, round);
         screen::toast(&format!(
            "You're away until {back}. Type /back when you return"
         ));
      },
      Err(err) => {
         app::warn(&format!("away-presence: {}", err.name()));
         screen::toast(problem(err));
      },
   }
}

async fn come_back(said: bool) {
   ROUND.set(ROUND.get() + 1);
   let was_away = UNTIL.replace(0) != 0;
   presence::clear().await;
   if said {
      if was_away {
         screen::toast("Welcome back, your away activity is gone");
      } else {
         screen::toast("You weren't marked as away");
      }
   } else if was_away {
      screen::toast("Your away time is over, the activity is gone");
   }
}

struct AwayPresence;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows friends you are away with a reason and a countdown, set with /away and cleared with /back",
   version: "1.0.1",
   warning: "Everyone who can see your activity sees your away reason and when you are back. It replaces your other activity while it shows",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for AwayPresence {
   async fn start() -> Result<(), String> {
      let mut commands = Vec::new();
      match commands::add(
         Hook::Away,
         "away",
         "Show friends that you are away for a while",
         None,
         &Form::Fields(vec![
            Field {
               name: "minutes".to_owned(),
               about: "How long you will be away".to_owned(),
               takes: Takes::Whole,
               needed: false,
               ..Field::default()
            },
            Field {
               name: "reason".to_owned(),
               about: "Like Lunch or Walking the dog".to_owned(),
               takes: Takes::Text,
               needed: false,
               ..Field::default()
            },
         ]),
      ) {
         Ok(command) => commands.push(command),
         Err(err) => app::note(&format!("away-presence: no /away: {err:?}")),
      }
      match commands::add(
         Hook::Back,
         "back",
         "Clear your away activity",
         None,
         &Form::Fields(vec![]),
      ) {
         Ok(command) => commands.push(command),
         Err(err) => app::note(&format!("away-presence: no /back: {err:?}")),
      }
      if commands.is_empty() {
         return Err("Commands are not available here".to_owned());
      }
      COMMANDS.set(commands);
      Ok(())
   }

   async fn run(tag: Hook, Call { given, .. }: Call) -> commands::Answer {
      match tag {
         Hook::Away => {
            let (minutes, reason) = arguments(&given);
            go_away(minutes, reason).await;
         },
         Hook::Back => come_back(true).await,
         Hook::End => {},
      }
      commands::Answer::Nothing
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::End {
         return;
      }
      while ROUND.get() == id {
         let left = UNTIL.get().saturating_sub(app::clock());
         if left == 0 {
            come_back(false).await;
            return;
         }
         app::sleep(u32::try_from(left.min(5000)).unwrap_or(5000)).await;
      }
   }
}
