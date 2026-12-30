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

const CALM_DOWN: u32 = 1500;
const SHOW: u32 = 1;
const KEEP_TIME: u32 = 2;

velacord_sdk::options! {
   application = line,
      "Application ID",
      "From discord.com/developers/applications. Its name becomes the activity name";

   kind = one_of Kind {
      *Playing "Playing",
      Listening "Listening to",
      Watching "Watching",
      Competing "Competing in",
   },
      "Activity type";

   details = line,
      "First line";

   state = line,
      "Second line";

   large_image = line,
      "Big picture",
      "An image link or an art asset name of the application";

   large_text = line,
      "Big picture hover text";

   small_image = line,
      "Small picture",
      "An image link or an art asset name of the application";

   small_text = line,
      "Small picture hover text";

   button1_label = line,
      "First button text";

   button1_url = line,
      "First button link";

   button2_label = line,
      "Second button text";

   button2_url = line,
      "Second button link";

   elapsed = switch(on),
      "Show time elapsed",
      "Keeps counting after a restart if Discord is back within 15 minutes";

   front = switch(on),
      "Show it next to your games",
      "Discord shows only one \"Playing\" at a time. While a game runs, yours says \"Competing in\", so people can see both";
}

velacord_sdk::memory! {
   STARTED: Cell<u64>;
   ROUND: Cell<u32>;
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
      app::sleep(CALM_DOWN).await;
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
