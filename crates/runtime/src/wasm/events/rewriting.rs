use std::sync::Arc;

use phoenix_sigs::registry::EventId;

use super::{
   Payload,
   keepers::{
      self,
      KEEPERS,
   },
   listeners,
};
use crate::{
   permissions::Links,
   wasm::{
      Shared,
      bindings::exports::velacord::plugin::rewrite_handler::Verdict,
      calls::lend,
      entities::{
         Document,
         Lease,
      },
      links::{
         Vouched,
         text_discord_can_read,
      },
   },
};

pub struct Parsed(pub(super) Arc<Document>);

pub enum Rewritten {
   Dropped,
   Kept(Option<Parsed>),
   Replaced(String, Option<Parsed>),
}

struct Rewrite<'event> {
   original: &'event str,
   accepted: Option<String>,
   vouched:  Vouched,
   doc:      Arc<Document>,
}

struct Unreadable;

impl Rewrite<'_> {
   fn text(&self) -> &str {
      self.accepted.as_deref().unwrap_or(self.original)
   }

   fn undo(&self) -> Result<(), Unreadable> {
      let json = serde_json::from_str(self.text()).map_err(|_| Unreadable)?;
      self.doc.put_back(json);
      Ok(())
   }

   fn accept(&mut self, plugin: &Shared) -> bool {
      let Some(text) = self.doc.read(text_discord_can_read) else {
         log::warn!("[{}] dropped a rewrite nested too deep", plugin.name);
         return false;
      };
      let before = self.accepted.as_deref().unwrap_or(self.original);
      let stranger =
         self
            .vouched
            .stranger(&plugin.permissions, || Links::in_payload(before), &text);
      if let Some(host) = stranger {
         log::warn!("[{}] dropped a rewrite adding {host:?}", plugin.name);
         return false;
      }
      self.accepted = Some(text);
      true
   }

   fn finish(self, readable: bool) -> Rewritten {
      let parsed = readable.then_some(Parsed(self.doc));
      match self.accepted {
         Some(text) => Rewritten::Replaced(text, parsed),
         None => Rewritten::Kept(parsed),
      }
   }
}

#[must_use]
pub fn before(event: EventId, name: &str, json: &str) -> Rewritten {
   if !super::hooked(event, true) {
      return Rewritten::Kept(None);
   }
   let Ok(parsed) = serde_json::from_str(json) else {
      return Rewritten::Kept(None);
   };
   let everyone_sees_it = matches!(name, "MESSAGE_DELETE" | "MESSAGE_DELETE_BULK");
   let targets = listeners(event, true, &parsed);
   let deleted = keepers::deleted(name, &parsed);
   if let Some(message) = deleted {
      KEEPERS.ask(
         message,
         targets.iter().map(super::Target::session).collect(),
      );
   }
   let mut dropped = false;
   let mut rewrite = Rewrite {
      original: json,
      accepted: None,
      vouched:  Vouched::default(),
      doc:      Document::new(parsed),
   };
   for (session, tag) in targets.iter().filter_map(super::Target::reach) {
      let doc = Document::for_a_writer(&mut rewrite.doc);
      let lease = Lease::writing(&doc);
      let verdict = session.blocking(async |accessor, exports| {
         let Some(handler) = &exports.rewrite else {
            return Ok(Verdict::Keep);
         };
         let payload = Payload::new(name, &lease);
         lend(accessor, payload, |payload| {
            handler.call_on_event(accessor, tag, payload)
         })
         .await
      });
      lease.end();
      if matches!(verdict, Some(Verdict::Drop)) {
         if !everyone_sees_it {
            return Rewritten::Dropped;
         }
         dropped = true;
      } else if let Some(message) = deleted {
         KEEPERS.declined(message, &Arc::downgrade(&session));
      }
      if !doc.edited() {
         continue;
      }
      let accepted = !dropped && verdict.is_some() && rewrite.accept(&session.shared);
      if !accepted && rewrite.undo().is_err() && !dropped {
         return rewrite.finish(false);
      }
   }
   if dropped && deleted.is_none_or(|message| KEEPERS.still_kept(message)) {
      Rewritten::Dropped
   } else {
      rewrite.finish(true)
   }
}
