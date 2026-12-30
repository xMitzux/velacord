use velacord_sdk::{
   app,
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
};

const CHAT: u32 = 1;
const MEMBERS: u32 = 2;
const MUTED: u32 = 0xFF94_9BA4;

velacord_sdk::options! {
   chat = switch(on),
      "Next to names in chat",
      "Show the ID after the author's name on messages";

   members = switch(off),
      "IDs in the member list",
      "Show the ID after names in the member list";

   short = switch(off),
      "Short form",
      "Shows only the last 6 digits, enough to tell people apart";
}

velacord_sdk::memory! {
   OPTIONS: Option<Options>;
   DECORATORS: Vec<Marker>;
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn place(options: &Options) {
   let mut held = Vec::new();
   for (on, tag, decoration) in [
      (options.chat, CHAT, Place::AuthorName),
      (options.members, MEMBERS, Place::MemberName),
   ] {
      if !on {
         continue;
      }
      match marks::add(tag, decoration, -2) {
         Ok(decorator) => held.push(decorator),
         Err(err) => {
            app::note(&format!(
               "user-id-tags: {} not available: {}",
               decoration.name(),
               err.name()
            ))
         },
      }
   }
   DECORATORS.set(held);
}

struct UserIdTags;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows each person's user ID next to their name in chat, handy for moderators and for reports",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for UserIdTags {
   async fn start() -> Result<(), String> {
      place(&options());
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if id == 0 {
         return None;
      }
      let full = id.to_string();
      let text = if options().short && full.len() > 6 {
         format!("…{}", &full[full.len() - 6..])
      } else {
         full
      };
      Some(Drawing::words(text, MUTED))
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options.clone()));
      DECORATORS.set(Vec::new());
      place(&options);
   }
}
