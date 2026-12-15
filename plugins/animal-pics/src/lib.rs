mod web;

use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Command,
      CommandShape,
      Invocation,
      Outcome,
      declare_command,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      insert_composer,
      toast,
   },
};

use crate::web::get_json;

const CAT: u32 = 1;
const DOG: u32 = 2;
const FOX: u32 = 3;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "sendRightAway",
      title = "Send right away",
      description = "Send the picture at once. When off, the link goes into the message box so you can add text first",
      default = true
   )]
   send_right_away: bool,
}

thread_local! {
   static COMMANDS: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
}

fn picture_in(tag: u32, json: &Value) -> Option<String> {
   let link = match tag {
      CAT => json.items().into_iter().next()?.get("url")?.text(),
      DOG => json.get("message")?.text(),
      FOX => json.get("image")?.text(),
      _ => None,
   }?;
   link.starts_with("https://").then_some(link)
}

const fn source(tag: u32) -> &'static str {
   match tag {
      CAT => "https://api.thecatapi.com/v1/images/search",
      DOG => "https://dog.ceo/api/breeds/image/random",
      _ => "https://randomfox.ca/floof/",
   }
}

const fn animal(tag: u32) -> &'static str {
   match tag {
      CAT => "cat",
      DOG => "dog",
      _ => "fox",
   }
}

struct AnimalPics;

#[velacord_sdk::plugin(
   grants: [http],
   settings: Options,
   description: "Adds /cat, /dog and /fox, which send a random cute animal picture",
   warning: "Asks thecatapi.com, dog.ceo or randomfox.ca for a picture each time you use /cat, /dog or /fox",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for AnimalPics {
   async fn init() -> Result<(), String> {
      let mut held = Vec::new();
      for (tag, name, description) in [
         (CAT, "cat", "Send a random cat picture"),
         (DOG, "dog", "Send a random dog picture"),
         (FOX, "fox", "Send a random fox picture"),
      ] {
         match declare_command(tag, name, description, None, &CommandShape::Options(Vec::new())) {
            Ok(command) => held.push(command),
            Err(err) => write(Level::Warn, &format!("/{name} was not added: {err:?}")),
         }
      }
      if held.is_empty() {
         return Err("none of the commands could be added".to_owned());
      }
      COMMANDS.set(held);
      Ok(())
   }

   async fn invoked(tag: u32, _invocation: Invocation, _place: Place) -> Outcome {
      let picture = match get_json(source(tag)).await {
         Ok(json) => picture_in(tag, &json),
         Err(failure) => {
            toast(failure.text());
            return Outcome::None;
         },
      };
      let Some(picture) = picture else {
         toast(&format!("No {} turned up this time. Try again", animal(tag)));
         return Outcome::None;
      };
      if Options::load().send_right_away {
         return Outcome::Send(picture);
      }
      if insert_composer(&picture).is_err() {
         toast("Couldn't put the picture in the message box");
      }
      Outcome::None
   }
}
