mod keepers;
mod kept;
mod latest;
mod rewriting;

use std::sync::Arc;

use keepers::KEEPERS;
use kept::Kind;
pub use kept::{
   KEPT_EVENT,
   keeps,
   may_keep,
   of_another_account,
   own_sessions,
};
use phoenix_sigs::registry::EventNumber;
pub use rewriting::{
   Parsed,
   Rewritten,
   before,
};
use serde_json::Value as Json;
use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      events::{
         self,
         HostListener,
         Only,
      },
      events_edit,
   },
   calls::{
      Registry,
      Target,
   },
   data::{
      Document,
      Lease,
      snowflake,
   },
   links::{
      came_from_discord,
      remember,
   },
   next_id,
   session::Call,
   trouble::Trouble,
};
use crate::permissions::Links;

struct Wish {
   event:    EventNumber,
   only:     Only,
   rewrites: bool,
}

static WISHES: Registry<Wish> = Registry::new();

fn fits(only: &Only, json: &Json) -> bool {
   let id = |json: Option<&Json>| json.and_then(snowflake);
   let is = |wanted: Option<u64>, found: Option<&Json>| wanted.is_none() || wanted == id(found);
   is(only.channel, json.get("channel_id"))
      && is(only.guild, json.get("guild_id"))
      && is(only.author, json.pointer("/author/id"))
}

fn hooked(event: EventNumber, rewrites: bool) -> bool {
   WISHES.has(|wish| wish.event == event && wish.rewrites == rewrites)
}

fn listeners(event: EventNumber, rewrites: bool, json: &Json) -> Vec<Target> {
   WISHES.targets(|wish| wish.event == event && wish.rewrites == rewrites && fits(&wish.only, json))
}

pub struct Listener {
   id:    u64,
   event: EventNumber,
}

impl Drop for Listener {
   fn drop(&mut self) {
      let mut wishes = WISHES.entries();
      wishes.retain(|entry| entry.id != self.id);
      if wishes.iter().all(|entry| entry.what.event != self.event) {
         crate::gateway::uninstall(self.event);
      }
   }
}

fn is_a_message(event: &str) -> bool {
   matches!(event, "MESSAGE_CREATE" | "MESSAGE_UPDATE")
}

fn remember_links(event: &str, json: &Json) {
   if is_a_message(event) {
      remember(&Links::inside(json));
   }
}

fn on_screen(event: &str, json: &Json) -> Links {
   let message = json.get("id").filter(|_| is_a_message(event));
   let shown = message
      .and_then(snowflake)
      .and_then(|id| crate::platform()?.message_on_screen(id));
   shown.map_or_else(Links::default, |shown| Links::inside_payload(&shown))
}

fn deliver(name: &str, doc: &Arc<Document>, targets: &[Target]) {
   for (session, tag) in targets.iter().filter_map(Target::reach) {
      session.run(Call::Heard {
         tag,
         event: name.to_owned(),
         data: Lease::reading(doc),
      });
   }
}

pub fn after(event: EventNumber, name: &str, json: &str, parsed: Option<Parsed>) {
   if !hooked(event, false) {
      keep(event, name, json);
      return;
   }
   let parsed = parsed.map(|Parsed(doc)| doc);
   let Some(doc) = parsed.or_else(|| serde_json::from_str(json).ok().map(Document::new)) else {
      return;
   };
   if let Some(kind) = Kind::of(name)
      && kept::store(kind, event, json, || Some(doc.read(Json::clone)))
   {
      log::info!(
         "gateway: kept {name} ({} bytes) for late plugins",
         json.len()
      );
   }
   let targets = doc.read(|json| listeners(event, false, json));
   if !targets.is_empty() {
      doc.read(|json| remember_links(name, json));
   }
   deliver(name, &doc, &targets);
}

pub fn keep(event: EventNumber, name: &str, json: &str) {
   if let Some(kind) = Kind::of(name)
      && kept::store(kind, event, json, || serde_json::from_str(json).ok())
   {
      log::info!(
         "gateway: kept {name} ({} bytes), no plugin uses it right now",
         json.len()
      );
   }
}

impl Guest {
   fn add_listener(
      &mut self,
      tag: u32,
      name: &str,
      only: Only,
      rewrites: bool,
   ) -> Result<Resource<Listener>, Trouble> {
      let event = crate::gateway::event(name).ok_or(Trouble::OtherBuild)?;
      let id = next_id();
      let target = self.target(tag);
      let register = || {
         WISHES.add(id, target.clone(), Wish {
            event,
            only,
            rewrites,
         })
      };
      let missed = if rewrites {
         register();
         Vec::new()
      } else {
         kept::catch_up(event, name, &only, register)
      };
      crate::gateway::install(event);
      if !missed.is_empty() {
         log::info!("gateway: replayed {} {name} to a late plugin", missed.len());
      }
      for json in missed {
         deliver(name, &Document::new(json), std::slice::from_ref(&target));
      }
      self.keep(Listener { id, event })
   }
}

impl events::Host for Guest {
   fn listen(
      &mut self,
      tag: u32,
      event: String,
      only: Only,
   ) -> Result<Resource<Listener>, Trouble> {
      self.add_listener(tag, &event, only, false)
   }
}

impl HostListener for Guest {
   fn drop(&mut self, listener: Resource<Listener>) -> wasmtime::Result<()> {
      self.release(listener)
   }
}

impl events_edit::Host for Guest {
   fn listen_first(
      &mut self,
      tag: u32,
      event: String,
      only: Only,
   ) -> Result<Resource<Listener>, Trouble> {
      self.add_listener(tag, &event, only, true)
   }

   fn feed(&mut self, event: String, json: String) -> Result<(), Trouble> {
      let id = crate::gateway::event(&event).ok_or(Trouble::OtherBuild)?;
      let parsed = serde_json::from_str::<Json>(&json).map_err(|_| Trouble::Invalid)?;
      let shown = on_screen(&event, &parsed);
      let stranger = self
         .plugin
         .permissions
         .added(&shown, &Links::scan(&json), came_from_discord);
      if let Some(host) = stranger {
         log::warn!(
            "[{}] an event that adds {host:?} is refused",
            self.plugin.name
         );
         return Err(Trouble::NotAllowed);
      }
      remember(&shown);
      if let Some(message) = keepers::deleted(&event, &parsed)
         && KEEPERS.others_keep(message, &self.session)
      {
         log::debug!("[{}] lets go of a message others keep", self.plugin.name);
         return Ok(());
      }
      let account = if event.starts_with("CHANNEL_") {
         crate::account::person_signed_in()
      } else {
         None
      };
      crate::gateway::line_up_for(id, json, account);
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn a_filter_wants_every_id_it_names() {
      let only = |channel, guild, author| {
         Only {
            channel,
            guild,
            author,
         }
      };
      let message = json!({ "channel_id": "1", "guild_id": "2", "author": { "id": "3" } });
      assert!(fits(&only(None, None, None), &message));
      assert!(fits(&only(Some(1), Some(2), Some(3)), &message));
      assert!(!fits(&only(Some(1), Some(9), Some(3)), &message));
      let private = json!({ "channel_id": "1" });
      assert!(fits(&only(Some(1), None, None), &private));
      assert!(!fits(&only(None, Some(2), None), &private));
      assert!(!fits(&only(None, None, Some(3)), &private));
   }
}
