use std::cell::RefCell;

use velacord::plugin::{
   log::{
      Level,
      write,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::Decoration;

const CHAT: u32 = 1;
const MEMBERS: u32 = 2;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "chat", title = "Next to names in chat", description = "Show the ID after the author's name on messages", default = true)]
   chat:    bool,
   #[setting(key = "members", title = "In the member list", description = "Show the ID after names in the member list", default = false)]
   members: bool,
   #[setting(
      key = "short",
      title = "Short form",
      description = "Shows only the last 6 digits, enough to tell people apart",
      default = false
   )]
   short:   bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static DECORATORS: RefCell<Vec<Decorator>> = const { RefCell::new(Vec::new()) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn place(options: &Options) {
   let mut held = Vec::new();
   for (on, tag, decoration) in [
      (options.chat, CHAT, Decoration::AuthorName),
      (options.members, MEMBERS, Decoration::MemberName),
   ] {
      if !on {
         continue;
      }
      match decorate(tag, decoration.name(), -2) {
         Ok(decorator) => held.push(decorator),
         Err(err) => write(Level::Info, &format!("user-id-tags: {} not available: {}", decoration.name(), err.name())),
      }
   }
   DECORATORS.set(held);
}

struct UserIdTags;

#[velacord_sdk::plugin(
   grants: [],
   settings: Options,
   description: "Shows each person's user ID next to their name in chat, handy for moderators and for reports",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for UserIdTags {
   async fn init() -> Result<(), String> {
      place(&options());
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      if id == 0 {
         return None;
      }
      let full = id.to_string();
      let text = if options().short && full.len() > 6 {
         format!("…{}", &full[full.len() - 6..])
      } else {
         full
      };
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options.clone()));
      DECORATORS.set(Vec::new());
      place(&options);
   }
}
