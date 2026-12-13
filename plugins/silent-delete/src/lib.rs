use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::Message,
   host::{
      current_user,
      sleep,
   },
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      toast,
   },
};

const WAIT_BEFORE_DELETE_MS: u32 = 800;
const LONGEST_FILLER: usize = 2000;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "filler",
      title = "Text to write over the message",
      description = "The message is changed to this right before it is deleted",
      default = "."
   )]
   filler: String,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static IN_FLIGHT: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for character in text.chars() {
      match character {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         control if u32::from(control) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(control))),
         other => out.push(other),
      }
   }
   out.push('"');
   out
}

fn own(message: &Message) -> bool {
   let me = current_user();
   me.is_some() && message.author().and_then(|author| author.id()) == me
}

async fn call(method: WriteMethod, path: String, body: Option<String>) -> Result<(), String> {
   match send(Write { method, path, body }).await {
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
   call(WriteMethod::Patch, path.clone(), Some(body)).await.map_err(|err| {
      write(Level::Warn, &format!("silent-delete: wipe: {err}"));
      "Couldn't write over this message, so it was not deleted"
   })?;
   sleep(WAIT_BEFORE_DELETE_MS).await;
   call(WriteMethod::Delete, path, None).await.map_err(|err| {
      write(Level::Warn, &format!("silent-delete: delete: {err}"));
      "The message was written over but couldn't be deleted. Please delete it yourself."
   })
}

struct SilentDelete;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write],
   description: "Writes over your message before deleting it, so message loggers keep the new text instead of what you wrote",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for SilentDelete {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Write over and delete".to_owned(),
            icon:   Some(Icon::Mana("Trash".to_owned())),
            danger: true,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      own(message)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
         toast("Couldn't read this message");
         return;
      };
      if !own(message) {
         toast("You can only do this with your own messages");
         return;
      }
      if !IN_FLIGHT.with_borrow_mut(|pending| pending.insert(id)) {
         return;
      }
      let result = wipe_and_delete(channel, id).await;
      IN_FLIGHT.with_borrow_mut(|pending| pending.remove(&id));
      match result {
         Ok(()) => toast("Message written over and deleted"),
         Err(problem) => toast(problem),
      }
   }
}
