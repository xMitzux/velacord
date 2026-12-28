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
   own_sessions,
};
use phoenix_sigs::registry::EventId;
pub use rewriting::{
   Parsed,
   Rewritten,
   before,
};
use serde_json::Value as Json;
use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::plugin::{
      gateway::{
         self,
         Filter,
         GatewayError,
         HostPayload,
         HostSubscription,
      },
      rewrite,
   },
   calls::{
      Registry,
      Target,
      lend,
   },
   entities::{
      Document,
      Entity,
      Lease,
      snowflake,
      text,
   },
   next_id,
};
use crate::permissions::Links;

struct Listener {
   event:    EventId,
   filter:   Filter,
   rewrites: bool,
}

static LISTENERS: Registry<Listener> = Registry::new();

fn fits(filter: &Filter, json: &Json) -> bool {
   let id = |json: Option<&Json>| json.and_then(snowflake);
   let is = |wanted: Option<u64>, found: Option<&Json>| wanted.is_none() || wanted == id(found);
   is(filter.channel, json.get("channel_id"))
      && is(filter.guild, json.get("guild_id"))
      && is(filter.author, json.pointer("/author/id"))
}

fn hooked(event: EventId, rewrites: bool) -> bool {
   LISTENERS.has(|listener| listener.event == event && listener.rewrites == rewrites)
}

fn listeners(event: EventId, rewrites: bool, json: &Json) -> Vec<Target> {
   LISTENERS.targets(|listener| {
      listener.event == event && listener.rewrites == rewrites && fits(&listener.filter, json)
   })
}

pub struct Subscription {
   id:    u64,
   event: EventId,
}

impl Drop for Subscription {
   fn drop(&mut self) {
      let mut listeners = LISTENERS.entries();
      listeners.retain(|entry| entry.id != self.id);
      if listeners.iter().all(|entry| entry.what.event != self.event) {
         crate::gateway::uninstall(self.event);
      }
   }
}

pub struct Payload {
   name:  String,
   lease: Lease,
}

impl Payload {
   fn new(name: &str, lease: &Lease) -> Self {
      Self {
         name:  name.to_owned(),
         lease: lease.clone(),
      }
   }

   fn read<R>(&self, path: &str, read: impl FnOnce(&Json) -> Option<R>) -> Option<R> {
      self.lease.document().read(|json| read(json.pointer(path)?))
   }
}

fn deliver(name: &str, doc: &Arc<Document>, targets: &[Target]) {
   for (session, tag) in targets.iter().filter_map(Target::reach) {
      let lease = Lease::reading(doc);
      let payload = Payload::new(name, &lease);
      session.run(Box::new(move |accessor, exports| {
         Box::pin(async move {
            let Some(handler) = &exports.gateway else {
               return Ok(());
            };
            let told = lend(accessor, payload, |payload| {
               handler.call_on_event(accessor, tag, payload)
            })
            .await;
            lease.end();
            told
         })
      }));
   }
}

pub fn after(event: EventId, name: &str, json: &str, parsed: Option<Parsed>) {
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
   deliver(name, &doc, &targets);
}

pub fn keep(event: EventId, name: &str, json: &str) {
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
   fn listen(
      &mut self,
      tag: u32,
      name: &str,
      filter: Filter,
      rewrites: bool,
   ) -> Result<Resource<Subscription>, GatewayError> {
      let event = crate::gateway::event(name).ok_or(GatewayError::NotInThisBuild)?;
      let id = next_id();
      let target = self.target(tag);
      let register = || {
         LISTENERS.add(id, target.clone(), Listener {
            event,
            filter,
            rewrites,
         })
      };
      let missed = if rewrites {
         register();
         Vec::new()
      } else {
         kept::catch_up(event, name, &filter, register)
      };
      crate::gateway::install(event);
      if !missed.is_empty() {
         log::info!("gateway: replayed {} {name} to a late plugin", missed.len());
      }
      for json in missed {
         deliver(name, &Document::new(json), std::slice::from_ref(&target));
      }
      let subscription = self.table.push(Subscription { id, event });
      subscription.map_err(|_| GatewayError::NotInThisBuild)
   }

   fn read_payload<R>(
      &self,
      payload: &Resource<Payload>,
      path: &str,
      read: impl FnOnce(&Json) -> Option<R>,
   ) -> Option<R> {
      self.table.get(payload).ok()?.read(path, read)
   }

   fn change_payload(
      &self,
      payload: &Resource<Payload>,
      change: impl FnOnce(&mut Json) -> Result<(), GatewayError>,
   ) -> Result<(), GatewayError> {
      let payload = self.table.get(payload).map_err(|_| GatewayError::TooLate)?;
      let mut refused = GatewayError::TooLate;
      let changed = payload
         .lease
         .root()
         .edit(|json| change(json).map_err(|err| refused = err).ok());
      changed.map_err(|_| refused)
   }
}

impl gateway::Host for Guest {
   fn subscribe(
      &mut self,
      tag: u32,
      event: String,
      filter: Filter,
   ) -> Result<Resource<Subscription>, GatewayError> {
      self.listen(tag, &event, filter, false)
   }
}

impl HostSubscription for Guest {
   fn drop(&mut self, subscription: Resource<Subscription>) -> wasmtime::Result<()> {
      self.table.delete(subscription)?;
      Ok(())
   }
}

impl HostPayload for Guest {
   fn event(&mut self, payload: Resource<Payload>) -> String {
      let payload = self.table.get(&payload);
      payload
         .map(|payload| payload.name.clone())
         .unwrap_or_default()
   }

   fn id(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.read_payload(&payload, "/id", snowflake)
   }

   fn guild(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.read_payload(&payload, "/guild_id", snowflake)
   }

   fn channel(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.read_payload(&payload, "/channel_id", snowflake)
   }

   fn author(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.read_payload(&payload, "/author/id", snowflake)
   }

   fn content(&mut self, payload: Resource<Payload>) -> Option<String> {
      self.read_payload(&payload, "/content", text)
   }

   fn message(&mut self, payload: Resource<Payload>) -> Option<Resource<Entity>> {
      let payload = self.table.get(&payload).ok()?;
      let message = matches!(payload.name.as_str(), "MESSAGE_CREATE" | "MESSAGE_UPDATE");
      let root = message.then(|| payload.lease.root())?;
      self.table.push(root).ok()
   }

   fn channels(&mut self, payload: Resource<Payload>) -> Vec<Resource<Entity>> {
      let channels = self
         .table
         .get(&payload)
         .map(|payload| payload.lease.root().channels(&payload.name));
      self.hand_out(channels.unwrap_or_default())
   }

   fn json(&mut self, payload: Resource<Payload>) -> wasmtime::Result<Resource<Entity>> {
      let root = self.table.get(&payload)?.lease.root();
      Ok(self.table.push(root)?)
   }

   fn drop(&mut self, payload: Resource<Payload>) -> wasmtime::Result<()> {
      self.table.delete(payload)?;
      Ok(())
   }
}

impl rewrite::Host for Guest {
   fn intercept(
      &mut self,
      tag: u32,
      event: String,
      filter: Filter,
   ) -> Result<Resource<Subscription>, GatewayError> {
      self.listen(tag, &event, filter, true)
   }

   fn set_content(&mut self, payload: Resource<Payload>, text: String) -> Result<(), GatewayError> {
      self.change_payload(&payload, |json| {
         let fields = json.as_object_mut().ok_or(GatewayError::BadJson)?;
         fields.insert("content".to_owned(), Json::String(text));
         Ok(())
      })
   }

   fn set_raw_json(
      &mut self,
      payload: Resource<Payload>,
      json: String,
   ) -> Result<(), GatewayError> {
      let new = serde_json::from_str(&json).map_err(|_| GatewayError::BadJson)?;
      self.change_payload(&payload, |json| {
         *json = new;
         Ok(())
      })
   }

   fn enqueue(&mut self, event: String, json: String) -> Result<(), GatewayError> {
      let id = crate::gateway::event(&event).ok_or(GatewayError::NotInThisBuild)?;
      let parsed = serde_json::from_str::<Json>(&json).map_err(|_| GatewayError::BadJson)?;
      let stranger = self
         .plugin
         .permissions
         .foreign(&Links::scan(&json), |_| false);
      if stranger.is_some() {
         return Err(GatewayError::Refused);
      }
      if let Some(message) = keepers::deleted(&event, &parsed)
         && KEEPERS.others_keep(message, &self.session)
      {
         log::debug!("[{}] lets go of a message others keep", self.plugin.name);
         return Ok(());
      }
      let account = if event.starts_with("CHANNEL_") {
         crate::account::current_user()
      } else {
         None
      };
      crate::gateway::enqueue_for(id, json, account);
      Ok(())
   }

   fn enqueue_update(&mut self, message: Resource<Entity>) -> Result<(), GatewayError> {
      let json = self.table.get(&message).ok().and_then(Entity::text);
      self.enqueue(
         "MESSAGE_UPDATE".to_owned(),
         json.ok_or(GatewayError::TooLate)?,
      )
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn a_filter_wants_every_id_it_names() {
      let filter = |channel, guild, author| {
         Filter {
            channel,
            guild,
            author,
         }
      };
      let message = json!({ "channel_id": "1", "guild_id": "2", "author": { "id": "3" } });
      assert!(fits(&filter(None, None, None), &message));
      assert!(fits(&filter(Some(1), Some(2), Some(3)), &message));
      assert!(!fits(&filter(Some(1), Some(9), Some(3)), &message));
      let private = json!({ "channel_id": "1" });
      assert!(fits(&filter(Some(1), None, None), &private));
      assert!(!fits(&filter(None, Some(2), None), &private));
      assert!(!fits(&filter(None, None, Some(3)), &private));
   }
}
