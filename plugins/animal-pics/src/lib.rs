use velacord_sdk::{
   Tree,
   commands,
   commands::{
      Call,
      Slash,
   },
   screen,
   web,
};

const CAT: u32 = 1;
const DOG: u32 = 2;
const FOX: u32 = 3;

velacord_sdk::options! {
   send_right_away = switch(on),
      "Send right away",
      "Send the picture at once. When off, the link goes into the message box so you can add text first";
}

fn picture_in(tag: u32, json: &Tree) -> Option<String> {
   let link = match tag {
      CAT => json.items().into_iter().next()?.text("url"),
      DOG => json.text("message"),
      FOX => json.text("image"),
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
   options: Options,
   description: "Adds /cat, /dog and /fox, which send a random cute animal picture",
   warning: "Asks thecatapi.com, dog.ceo or randomfox.ca for a picture each time you use /cat, /dog or /fox",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for AnimalPics {
   async fn start() -> Result<(), String> {
      let added = [
         (CAT, "cat", "Send a random cat picture"),
         (DOG, "dog", "Send a random dog picture"),
         (FOX, "fox", "Send a random fox picture"),
      ]
      .map(|(tag, name, description)| Slash::new(name, description).asks([]).offer(tag));
      if !added.contains(&true) {
         return Err("none of the commands could be added".to_owned());
      }
      Ok(())
   }

   async fn run(tag: u32, _invocation: Call) -> commands::Answer {
      let picture = match web::load::<Tree>(source(tag)).await {
         Ok(json) => picture_in(tag, &json),
         Err(failure) => {
            screen::toast(failure.sentence());
            return commands::Answer::Nothing;
         },
      };
      let Some(picture) = picture else {
         screen::toast(&format!(
            "No {} turned up this time. Try again",
            animal(tag)
         ));
         return commands::Answer::Nothing;
      };
      if Options::load().send_right_away {
         return commands::Answer::Send(picture);
      }
      if screen::write(&picture).is_err() {
         screen::toast("Couldn't put the picture in the message box");
      }
      commands::Answer::Nothing
   }
}
