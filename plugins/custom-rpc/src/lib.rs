use std::cell::Cell as Flag;

use velacord_sdk::{
   Trouble,
   app,
   presence::{
      self,
      Activity,
      Doing,
      Link,
   },
   screen,
   since,
   store,
};

const SETTLE_MS: u32 = 1500;
const SHOW: u32 = 1;
const KEEP_TIME: u32 = 2;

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
      about = "From discord.com/developers/applications. Its name becomes the activity name",
      usual = ""
   )]
   application:   String,
   #[option(key = "kind", title = "Activity type", usual = Kind::Playing)]
   kind:          Kind,
   #[option(key = "details", title = "First line", usual = "")]
   details:       String,
   #[option(key = "state", title = "Second line", usual = "")]
   state:         String,
   #[option(
      key = "largeImage",
      title = "Big picture",
      about = "An image link or an art asset name of the application",
      usual = ""
   )]
   large_image:   String,
   #[option(key = "largeText", title = "Big picture hover text", usual = "")]
   large_text:    String,
   #[option(
      key = "smallImage",
      title = "Small picture",
      about = "An image link or an art asset name of the application",
      usual = ""
   )]
   small_image:   String,
   #[option(key = "smallText", title = "Small picture hover text", usual = "")]
   small_text:    String,
   #[option(key = "button1Label", title = "First button text", usual = "")]
   button1_label: String,
   #[option(key = "button1Url", title = "First button link", usual = "")]
   button1_url:   String,
   #[option(key = "button2Label", title = "Second button text", usual = "")]
   button2_label: String,
   #[option(key = "button2Url", title = "Second button link", usual = "")]
   button2_url:   String,
   #[option(
      key = "elapsed",
      title = "Show time elapsed",
      about = "Keeps counting after a restart if Discord is back within 15 minutes",
      usual = true
   )]
   elapsed:       bool,
   #[option(
      key = "front",
      title = "Show it next to your games",
      about = "Discord shows only one \"Playing\" at a time. While a game runs, yours says \"Competing in\", so people can see both",
      usual = true
   )]
   front:         bool,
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
      Some(Link {
         label: text(label)?,
         url:   text(url)?,
      })
   })
   .collect();
   Activity {
      doing:   match options.kind {
         Kind::Playing => Doing::Playing,
         Kind::Listening => Doing::Listening,
         Kind::Watching => Doing::Watching,
         Kind::Competing => Doing::Competing,
      },
      details: text(&options.details),
      state:   text(&options.state),
      since:   options.elapsed.then(|| STARTED.get()),
      until:   None,
      picture: text(&options.large_image).map(|picture| (picture, text(&options.large_text))),
      badge:   text(&options.small_image).map(|picture| (picture, text(&options.small_text))),
      links:   buttons,
   }
}

fn problem(err: Trouble) -> &'static str {
   match err {
      Trouble::Invalid => "Discord didn't accept that application ID",
      Trouble::NotAllowed => "Discord turned this activity down, check the links and pictures",
      Trouble::NotReady => "Discord's rich presence isn't running right now",
      Trouble::OtherSystem => "Custom activities only work on desktop",
      _ => "Couldn't show your activity",
   }
}

async fn show(asked: bool) {
   let options = Options::load();
   let Some(application) = application(&options) else {
      presence::clear().await;
      if asked {
         screen::toast("Add an application ID to show your activity");
      }
      return;
   };
   presence::stay_on_top(options.front);
   match presence::show(application, activity(&options)).await {
      Ok(()) => {
         if asked {
            screen::toast("Activity updated");
         }
      },
      Err(err) => {
         app::warn(&format!("custom-rpc: {}", err.name()));
         if asked {
            screen::toast(problem(err));
         }
      },
   }
}

async fn keep_time() {
   loop {
      if let Err(err) = store::write(since::KEY, &since::note(STARTED.get(), app::clock())) {
         app::warn(&format!(
            "custom-rpc: the time was not kept: {}",
            err.name()
         ));
      }
      app::sleep(since::BEAT_MS).await;
   }
}

struct CustomRpc;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows an activity of your own on your profile, with text, pictures and buttons",
   warning: "Everyone who can see your activity sees the text, pictures and buttons you enter. Saves the start time on this PC, so the time goes on after a restart",
   version: "1.0.3",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for CustomRpc {
   async fn start() -> Result<(), String> {
      STARTED.set(since::resume(
         store::read(since::KEY).as_deref(),
         app::clock(),
      ));
      app::later(SHOW, 0);
      app::later(KEEP_TIME, 0);
      Ok(())
   }

   async fn later(tag: u32, id: u64) {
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
      app::sleep(SETTLE_MS).await;
      if u64::from(ROUND.get()) == id {
         show(true).await;
      }
   }

   async fn stop() {
      store::forget(since::KEY);
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      let round = ROUND.get().wrapping_add(1).max(1);
      ROUND.set(round);
      app::later(SHOW, u64::from(round));
   }
}
