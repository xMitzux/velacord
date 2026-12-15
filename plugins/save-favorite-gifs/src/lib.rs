use std::cell::RefCell;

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
   discord::{
      FavoriteGif,
      FavoritesError,
      favorite_gifs,
   },
   http::{
      Method,
      Request,
      fetch,
   },
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      copy,
      toast,
   },
};

const WORKING_OPTION: &str = "only_working";

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

async fn still_works(gif: &FavoriteGif) -> bool {
   let url = if gif.src.is_empty() { gif.url.clone() } else { gif.src.clone() };
   match fetch(Request {
      method: Method::Head,
      url,
      headers: Vec::new(),
      body: None,
   })
   .await
   {
      Ok(response) => (200..400).contains(&response.status),
      Err(_) => false,
   }
}

fn failure_text(err: FavoritesError) -> &'static str {
   match err {
      FavoritesError::NoSessionYet => "Discord is still starting up. Try again in a moment",
      FavoritesError::Network => "Couldn't reach Discord to load your favorite GIFs",
      FavoritesError::Unreadable => "Couldn't read your favorite GIFs",
   }
}

struct SaveFavoriteGifs;

#[velacord_sdk::plugin(
   grants: [discord_read, http],
   description: "Copies the links of all your favorite GIFs with /savegifs, so you can keep a backup",
   warning: "Only if you turn on the only_working option of /savegifs, contacts the website of each favorite GIF to see if its link still works. Those sites see your IP address",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for SaveFavoriteGifs {
   async fn init() -> Result<(), String> {
      let command = declare(
         0,
         "savegifs",
         "Copies the links of all your favorite GIFs",
         None,
         &[Parameter {
            name:        WORKING_OPTION.to_owned(),
            description: "Skip GIFs whose link no longer works. Takes a while with many GIFs".to_owned(),
            kind:        ParameterKind::Boolean,
            required:    false,
         }],
      )
      .map_err(|err| format!("no /savegifs: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn command_with(_tag: u32, arguments: Vec<Argument>, _place: Place) -> Outcome {
      let only_working = arguments.iter().any(|argument| {
         argument.name == WORKING_OPTION && matches!(argument.value, CommandValue::Boolean(true))
      });
      let gifs = match favorite_gifs().await {
         Ok(gifs) => gifs,
         Err(err) => {
            write(Level::Warn, &format!("save-favorite-gifs: {err:?}"));
            toast(failure_text(err));
            return Outcome::None;
         },
      };
      if gifs.is_empty() {
         toast("You have no favorite GIFs yet");
         return Outcome::None;
      }
      let total = gifs.len();
      let mut kept = Vec::with_capacity(total);
      if only_working {
         toast(&format!("Checking {total} GIFs, this can take a moment"));
         for gif in &gifs {
            if still_works(gif).await {
               kept.push(gif.url.clone());
            }
         }
      } else {
         kept.extend(gifs.iter().map(|gif| gif.url.clone()));
      }
      if kept.is_empty() {
         toast("None of your favorite GIFs work anymore, nothing copied");
         return Outcome::None;
      }
      copy(&kept.join("\n"));
      let broken = total - kept.len();
      let text = match (only_working, broken) {
         (true, 0) => format!("All {total} GIF links work and were copied. Paste them into a file to keep a backup"),
         (true, broken) => format!(
            "Copied {} working GIF links. {broken} no longer work and were left out",
            kept.len()
         ),
         (false, _) => format!("Copied {total} GIF links. Paste them into a file to keep a backup"),
      };
      toast(&text);
      Outcome::Reply(text)
   }
}
