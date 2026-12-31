use std::sync::Arc;

use phoenix_sigs::registry::EventNumber;

use super::{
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
      calls::pass_along,
      data::{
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
   Exchanged(String, Option<Parsed>),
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
         log::warn!(
            "[{}] a change with too many layers is left out",
            plugin.name
         );
         return false;
      };
      let before = self.accepted.as_deref().unwrap_or(self.original);
      let stranger =
         self
            .vouched
            .stranger(&plugin.permissions, || Links::inside_payload(before), &text);
      if let Some(host) = stranger {
         log::warn!("[{}] a change that adds {host:?} is left out", plugin.name);
         return false;
      }
      self.accepted = Some(text);
      true
   }

   fn finish(self, readable: bool) -> Rewritten {
      let parsed = readable.then_some(Parsed(self.doc));
      match self.accepted {
         Some(text) => Rewritten::Exchanged(text, parsed),
         None => Rewritten::Kept(parsed),
      }
   }
}

#[must_use]
pub fn before(event: EventNumber, name: &str, json: &str) -> Rewritten {
   if !super::hooked(event, true) {
      return Rewritten::Kept(None);
   }
   let Ok(parsed) = serde_json::from_str(json) else {
      return Rewritten::Kept(None);
   };
   let everyone_sees_it = matches!(name, "MESSAGE_DELETE" | "MESSAGE_DELETE_BULK");
   let targets = listeners(event, true, &parsed);
   if !targets.is_empty() {
      super::remember_links(name, &parsed);
   }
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
      let passes = session.blocking(async |accessor, exports| {
         let Some(handler) = &exports.event_first else {
            return Ok(true);
         };
         let tree = pass_along(accessor, lease.root())?;
         handler
            .call_passes(accessor, tag, name.to_owned(), tree)
            .await
      });
      lease.end();
      if passes == Some(false) {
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
      let accepted = !dropped && passes.is_some() && rewrite.accept(&session.shared);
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
