use std::cell::RefCell;

use velacord_sdk::{
   app,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
};

const CHAT: u32 = 1;
const MEMBERS: u32 = 2;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "chat",
      title = "Next to names in chat",
      about = "Show the ID after the author's name on messages",
      usual = true
   )]
   chat:    bool,
   #[option(
      key = "members",
      title = "In the member list",
      about = "Show the ID after names in the member list",
      usual = false
   )]
   members: bool,
   #[option(
      key = "short",
      title = "Short form",
      about = "Shows only the last 6 digits, enough to tell people apart",
      usual = false
   )]
   short:   bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static DECORATORS: RefCell<Vec<Marker>> = const { RefCell::new(Vec::new()) };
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
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options.clone()));
      DECORATORS.set(Vec::new());
      place(&options);
   }
}
