use std::cell::Cell as Flag;

use velacord_sdk::{
   Trouble,
   app,
   presence::{
      self,
      Activity,
      Doing,
   },
   rest,
   screen,
   since,
   store,
};

const SETTLE_MS: u32 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Start,
   Changed,
   KeepTime,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "game",
      title = "Game application ID",
      about = "The ID of a game Discord knows, for example from its store page link",
      usual = ""
   )]
   game: String,
}

thread_local! {
   static STARTED: Flag<u64> = const { Flag::new(0) };
   static ROUND: Flag<u64> = const { Flag::new(0) };
}

fn game_id(options: &Options) -> Option<u64> {
   options
      .game
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0)
}

async fn game_name(id: u64) -> Option<String> {
   let response = rest::get(format!("/applications/{id}/rpc")).await.ok()?;
   if !(200..300).contains(&response.status) {
      app::note(&format!(
         "game-idler: application lookup returned {}",
         response.status
      ));
      return None;
   }
   response
      .body
      .tree()?
      .at("name")?
      .as_text()
      .filter(|name| !name.trim().is_empty())
}

async fn apply(asked: bool) {
   let Some(game) = game_id(&Options::load()) else {
      presence::clear().await;
      if asked {
         screen::toast("Add a game application ID to start");
      }
      return;
   };
   let name = game_name(game).await;
   let activity = Activity {
      doing:   Doing::Playing,
      details: None,
      state:   None,
      since:   Some(STARTED.get()),
      until:   None,
      picture: None,
      badge:   None,
      links:   Vec::new(),
   };
   match presence::show(game, activity).await {
      Ok(()) => {
         if asked {
            screen::toast(&match name {
               Some(name) => format!("Now playing {name}"),
               None => "Now playing that game".to_owned(),
            });
         }
      },
      Err(err) => {
         app::warn(&format!("game-idler: {}", err.name()));
         if asked {
            screen::toast(match err {
               Trouble::Invalid => "Discord doesn't know a game with that ID",
               Trouble::NotAllowed => "Discord's rich presence isn't running right now",
               _ => "Couldn't show the game",
            });
         }
      },
   }
}

async fn keep_time() {
   loop {
      if let Err(err) = store::write(since::KEY, &since::note(STARTED.get(), app::clock())) {
         app::warn(&format!(
            "game-idler: the time was not kept: {}",
            err.name()
         ));
      }
      app::sleep(since::BEAT_MS).await;
   }
}

struct GameIdler;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Shows any game Discord knows as being played, without starting it",
   warning: "Shows everyone a game you are not playing for as long as the plugin is on. Saves the start time on this PC, so the time goes on after a restart",
   version: "1.0.2",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for GameIdler {
   async fn start() -> Result<(), String> {
      STARTED.set(since::resume(
         store::read(since::KEY).as_deref(),
         app::clock(),
      ));
      app::later(Hook::Start, 0);
      app::later(Hook::KeepTime, 0);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      match tag {
         Hook::Start => apply(false).await,
         Hook::KeepTime => keep_time().await,
         Hook::Changed => {
            app::sleep(SETTLE_MS).await;
            if ROUND.get() == id {
               STARTED.set(app::clock());
               apply(true).await;
            }
         },
      }
   }

   async fn stop() {
      store::forget(since::KEY);
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Changed, round);
   }
}
