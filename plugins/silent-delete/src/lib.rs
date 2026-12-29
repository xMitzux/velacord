use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Icon,
   Message,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest::{
      self,
      Method,
   },
   screen,
};

const WAIT_BEFORE_DELETE_MS: u32 = 800;
const LONGEST_FILLER: usize = 2000;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "filler",
      title = "Text to write over the message",
      about = "The message is changed to this right before it is deleted",
      usual = "."
   )]
   filler: String,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static IN_FLIGHT: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn own(message: &Message) -> bool {
   let me = app::me();
   me.is_some() && message.author() == me
}

async fn call(method: Method, path: String, body: Option<String>) -> Result<(), String> {
   match rest::send(method, path, body).await {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => Err(format!("HTTP {}", response.status)),
      Err(err) => Err(format!("{err:?}")),
   }
}

fn filler() -> String {
   let chosen = Options::load().filler;
   let trimmed = chosen.trim();
   if trimmed.is_empty() {
      ".".to_owned()
   } else {
      trimmed.chars().take(LONGEST_FILLER).collect()
   }
}

async fn wipe_and_delete(channel: u64, id: u64) -> Result<(), &'static str> {
   let path = format!("/channels/{channel}/messages/{id}");
   let body = format!(r#"{{"content":{},"attachments":[]}}"#, quoted(&filler()));
   call(Method::Patch, path.clone(), Some(body))
      .await
      .map_err(|err| {
         app::warn(&format!("silent-delete: wipe: {err}"));
         "Couldn't write over this message, so it was not deleted"
      })?;
   app::sleep(WAIT_BEFORE_DELETE_MS).await;
   call(Method::Delete, path, None).await.map_err(|err| {
      app::warn(&format!("silent-delete: delete: {err}"));
      "The message was written over but couldn't be deleted. Please delete it yourself."
   })
}

struct SilentDelete;

#[velacord_sdk::plugin(
   options: Options,
   description: "Writes over your message before deleting it, so message loggers keep the new text instead of what you wrote",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for SilentDelete {
   async fn start() -> Result<(), String> {
      let row = Row {
         face:       Choice {
            label:  "Write over and delete".to_owned(),
            icon:   Some(Icon::Named("Trash".to_owned())),
            danger: true,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      };
      ACTION.set(Some(menus::add(0u32, Menu::Message, &row)?));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      own(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
         screen::toast("Couldn't read this message");
         return;
      };
      if !own(message) {
         screen::toast("You can only do this with your own messages");
         return;
      }
      if !IN_FLIGHT.with_borrow_mut(|pending| pending.insert(id)) {
         return;
      }
      let result = wipe_and_delete(channel, id).await;
      IN_FLIGHT.with_borrow_mut(|pending| pending.remove(&id));
      match result {
         Ok(()) => screen::toast("Message written over and deleted"),
         Err(problem) => screen::toast(problem),
      }
   }
}
