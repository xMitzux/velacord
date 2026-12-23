use std::cell::Cell as Flag;

use velacord::plugin::{
   discord::get,
   host::{
      defer,
      now,
      sleep,
   },
   json::Value,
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
   storage,
   ui::toast,
};
use velacord_sdk::since;

const SETTLE_MS: u32 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Start,
   Changed,
   KeepTime,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "game",
      title = "Game application ID",
      description = "The ID of a game Discord knows, for example from its store page link",
      default = ""
   )]
   game: String,
}

thread_local! {
   static STARTED: Flag<u64> = const { Flag::new(0) };
   static ROUND: Flag<u64> = const { Flag::new(0) };
}

fn game_id(options: &Options) -> Option<u64> {
   options.game.trim().parse::<u64>().ok().filter(|&id| id != 0)
}

async fn game_name(id: u64) -> Option<String> {
   let response = get(format!("/applications/{id}/rpc")).await.ok()?;
   if !(200..300).contains(&response.status) {
      write(Level::Info, &format!("game-idler: application lookup returned {}", response.status));
      return None;
   }
   Value::parse(&response.body)?
      .get("name")?
      .text()
      .filter(|name| !name.trim().is_empty())
}

async fn apply(asked: bool) {
   let Some(game) = game_id(&Options::load()) else {
      clear_activity().await;
      if asked {
         toast("Add a game application ID to start");
      }
      return;
   };
   let name = game_name(game).await;
   let activity = Activity {
      kind:        ActivityKind::Playing,
      details:     None,
      state:       None,
      started_at:  Some(STARTED.get()),
      ends_at:     None,
      large_image: None,
      large_text:  None,
      small_image: None,
      small_text:  None,
      buttons:     Vec::new(),
   };
   match show_activity(game, activity).await {
      Ok(()) => {
         if asked {
            toast(&match name {
               Some(name) => format!("Now playing {name}"),
               None => "Now playing that game".to_owned(),
            });
         }
      },
      Err(err) => {
         write(Level::Warn, &format!("game-idler: {}", err.name()));
         if asked {
            toast(match err {
               PresenceError::BadApplication => "Discord doesn't know a game with that ID",
               PresenceError::NoRichPresence => "Discord's rich presence isn't running right now",
               _ => "Couldn't show the game",
            });
         }
      },
   }
}

async fn keep_time() {
   loop {
      if let Err(err) = storage::set(since::KEY, &since::note(STARTED.get(), now())) {
         write(Level::Warn, &format!("game-idler: the time was not kept: {}", err.name()));
      }
      sleep(since::BEAT_MS).await;
   }
}

struct GameIdler;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [discord_read, presence],
   description: "Shows any game Discord knows as being played, without starting it",
   warning: "Shows everyone a game you are not playing for as long as the plugin is on",
   version: "1.0.2",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for GameIdler {
   async fn init() -> Result<(), String> {
      STARTED.set(since::resume(storage::get(since::KEY).as_deref(), now()));
      defer(Hook::Start.into(), 0);
      defer(Hook::KeepTime.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      match tag {
         Hook::Start => apply(false).await,
         Hook::KeepTime => keep_time().await,
         Hook::Changed => {
            sleep(SETTLE_MS).await;
            if ROUND.get() == id {
               STARTED.set(now());
               apply(true).await;
            }
         },
      }
   }

   async fn stopping() {
      storage::delete(since::KEY);
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      let round = ROUND.get() + 1;
      ROUND.set(round);
      defer(Hook::Changed.into(), round);
   }
}
