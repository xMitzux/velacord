use std::cell::Cell as Flag;

use velacord::plugin::{
   host::{
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   presence::{
      Activity,
      ActivityButton,
      ActivityKind,
      PresenceError,
      clear_activity,
      keep_first,
      show_activity,
   },
   storage,
   ui::toast,
};
use velacord_sdk::since;

const SETTLE_MS: u32 = 1500;
const SHOW: u32 = 1;
const KEEP_TIME: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Kind {
   #[choice(value = "playing", label = "Playing")]
   Playing,
   #[choice(value = "listening", label = "Listening to")]
   Listening,
   #[choice(value = "watching", label = "Watching")]
   Watching,
   #[choice(value = "competing", label = "Competing in")]
   Competing,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "application",
      title = "Application ID",
      description = "From discord.com/developers/applications. Its name becomes the activity name",
      default = ""
   )]
   application:  String,
   #[setting(key = "kind", title = "Activity type", default = Kind::Playing)]
   kind:         Kind,
   #[setting(key = "details", title = "First line", default = "")]
   details:      String,
   #[setting(key = "state", title = "Second line", default = "")]
   state:        String,
   #[setting(
      key = "largeImage",
      title = "Big picture",
      description = "An image link or an art asset name of the application",
      default = ""
   )]
   large_image:  String,
   #[setting(key = "largeText", title = "Big picture hover text", default = "")]
   large_text:   String,
   #[setting(
      key = "smallImage",
      title = "Small picture",
      description = "An image link or an art asset name of the application",
      default = ""
   )]
   small_image:  String,
   #[setting(key = "smallText", title = "Small picture hover text", default = "")]
   small_text:   String,
   #[setting(key = "button1Label", title = "First button text", default = "")]
   button1_label: String,
   #[setting(key = "button1Url", title = "First button link", default = "")]
   button1_url:  String,
   #[setting(key = "button2Label", title = "Second button text", default = "")]
   button2_label: String,
   #[setting(key = "button2Url", title = "Second button link", default = "")]
   button2_url:  String,
   #[setting(
      key = "elapsed",
      title = "Show time elapsed",
      description = "Keeps counting after a restart if Discord is back within 15 minutes",
      default = true
   )]
   elapsed:      bool,
   #[setting(
      key = "front",
      title = "Show it next to your games",
      description = "Discord shows only one \"Playing\" at a time. While a game runs, yours says \"Competing in\", so people can see both",
      default = true
   )]
   front:        bool,
}

thread_local! {
   static STARTED: Flag<u64> = const { Flag::new(0) };
   static ROUND: Flag<u32> = const { Flag::new(0) };
}

fn text(value: &str) -> Option<String> {
   let value = value.trim();
   (!value.is_empty()).then(|| value.to_owned())
}

fn application(options: &Options) -> Option<u64> {
   options
      .application
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0)
}

fn activity(options: &Options) -> Activity {
   let buttons = [
      (&options.button1_label, &options.button1_url),
      (&options.button2_label, &options.button2_url),
   ]
   .into_iter()
   .filter_map(|(label, url)| {
      Some(ActivityButton {
         label: text(label)?,
         url:   text(url)?,
      })
   })
   .collect();
   Activity {
      kind: match options.kind {
         Kind::Playing => ActivityKind::Playing,
         Kind::Listening => ActivityKind::Listening,
         Kind::Watching => ActivityKind::Watching,
         Kind::Competing => ActivityKind::Competing,
      },
      details: text(&options.details),
      state: text(&options.state),
      started_at: options.elapsed.then(|| STARTED.get()),
      ends_at: None,
      large_image: text(&options.large_image),
      large_text: text(&options.large_text),
      small_image: text(&options.small_image),
      small_text: text(&options.small_text),
      buttons,
   }
}

fn problem(err: PresenceError) -> &'static str {
   match err {
      PresenceError::BadApplication => "Discord didn't accept that application ID",
      PresenceError::Refused => "Discord turned this activity down, check the links and pictures",
      PresenceError::NoRichPresence => "Discord's rich presence isn't running right now",
      PresenceError::NotOnThisPlatform => "Custom activities only work on desktop",
      PresenceError::Failed => "Couldn't show your activity",
   }
}

async fn show(asked: bool) {
   let options = Options::load();
   let Some(application) = application(&options) else {
      clear_activity().await;
      if asked {
         toast("Add an application ID to show your activity");
      }
      return;
   };
   keep_first(options.front);
   match show_activity(application, activity(&options)).await {
      Ok(()) => {
         if asked {
            toast("Activity updated");
         }
      },
      Err(err) => {
         write(Level::Warn, &format!("custom-rpc: {}", err.name()));
         if asked {
            toast(problem(err));
         }
      },
   }
}

async fn keep_time() {
   loop {
      if let Err(err) = storage::set(since::KEY, &since::note(STARTED.get(), now())) {
         write(Level::Warn, &format!("custom-rpc: the time was not kept: {}", err.name()));
      }
      sleep(since::BEAT_MS).await;
   }
}

struct CustomRpc;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [presence],
   description: "Shows an activity of your own on your profile, with text, pictures and buttons",
   warning: "Everyone who can see your activity sees the text, pictures and buttons you enter",
   min_velacord: "2026.12.24.0030",
   version: "1.0.3",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for CustomRpc {
   async fn init() -> Result<(), String> {
      STARTED.set(since::resume(storage::get(since::KEY).as_deref(), now()));
      defer(SHOW, 0);
      defer(KEEP_TIME, 0);
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      if tag == KEEP_TIME {
         keep_time().await;
         return;
      }
      if tag != SHOW {
         return;
      }
      if id == 0 {
         show(false).await;
         return;
      }
      sleep(SETTLE_MS).await;
      if u64::from(ROUND.get()) == id {
         show(true).await;
      }
   }

   async fn stopping() {
      storage::delete(since::KEY);
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      let round = ROUND.get().wrapping_add(1).max(1);
      ROUND.set(round);
      defer(SHOW, u64::from(round));
   }
}
