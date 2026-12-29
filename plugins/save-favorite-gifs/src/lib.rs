use std::cell::RefCell;

use velacord_sdk::{
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Takes,
   },
   rest::{
      self,
      SavedGif,
   },
   screen,
   web,
};

const WORKING_OPTION: &str = "only_working";

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

async fn still_works(gif: &SavedGif) -> bool {
   let url = if gif.src.is_empty() {
      gif.url.clone()
   } else {
      gif.src.clone()
   };
   match web::fetch(web::Request {
      method: web::Method::Head,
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

fn failure_text(err: Trouble) -> &'static str {
   match err {
      Trouble::NotReady => "Discord is still starting up. Try again in a moment",
      Trouble::Offline => "Couldn't reach Discord to load your favorite GIFs",
      _ => "Couldn't read your favorite GIFs",
   }
}

struct SaveFavoriteGifs;

#[velacord_sdk::plugin(
   description: "Copies the links of all your favorite GIFs with /savegifs, so you can keep a backup",
   warning: "Only if you turn on the only_working option of /savegifs, contacts the website of each favorite GIF to see if its link still works. Those sites see your IP address",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for SaveFavoriteGifs {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "savegifs",
         "Copies the links of all your favorite GIFs",
         None,
         &Form::Fields(vec![Field {
            name: WORKING_OPTION.to_owned(),
            about: "Skip GIFs whose link no longer works. Takes a while with many GIFs".to_owned(),
            takes: Takes::Truth,
            needed: false,
            ..Field::default()
         }]),
      )
      .map_err(|err| format!("no /savegifs: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(
      _tag: u32,
      Call {
         given: arguments, ..
      }: Call,
   ) -> commands::Answer {
      let only_working = arguments.iter().any(|argument| {
         argument.0 == WORKING_OPTION && matches!(argument.1, commands::Given::Truth(true))
      });
      let gifs = match rest::saved_gifs().await {
         Ok(gifs) => gifs,
         Err(err) => {
            app::warn(&format!("save-favorite-gifs: {err:?}"));
            screen::toast(failure_text(err));
            return commands::Answer::Nothing;
         },
      };
      if gifs.is_empty() {
         screen::toast("You have no favorite GIFs yet");
         return commands::Answer::Nothing;
      }
      let total = gifs.len();
      let mut kept = Vec::with_capacity(total);
      if only_working {
         screen::toast(&format!("Checking {total} GIFs, this can take a moment"));
         for gif in &gifs {
            if still_works(gif).await {
               kept.push(gif.url.clone());
            }
         }
      } else {
         kept.extend(gifs.iter().map(|gif| gif.url.clone()));
      }
      if kept.is_empty() {
         screen::toast("None of your favorite GIFs work anymore, nothing copied");
         return commands::Answer::Nothing;
      }
      screen::copy(&kept.join("\n"));
      let broken = total - kept.len();
      let text = match (only_working, broken) {
         (true, 0) => {
            format!(
               "All {total} GIF links work and were copied. Paste them into a file to keep a backup"
            )
         },
         (true, broken) => {
            format!(
               "Copied {} working GIF links. {broken} no longer work and were left out",
               kept.len()
            )
         },
         (false, _) => format!("Copied {total} GIF links. Paste them into a file to keep a backup"),
      };
      screen::toast(&text);
      commands::Answer::Reply(text)
   }
}
