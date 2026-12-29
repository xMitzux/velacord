use std::{
   sync::{
      Arc,
      mpsc,
   },
   time::Instant,
};

use serde_json::Value as Json;

use crate::{
   delays::{
      self,
      Step,
   },
   permissions::Links,
   wasm::{
      bindings::velacord::api::rest::Request,
      calls::hand_over,
      data::{
         Document,
         Lease,
      },
      links::{
         Vouched,
         text_discord_can_read,
      },
      session::Session,
   },
};

pub(super) struct Page {
   doc:  Arc<Document>,
   json: bool,
}

impl Page {
   pub(super) fn of(bytes: &[u8]) -> Self {
      let parsed = str::from_utf8(bytes)
         .ok()
         .and_then(|text| serde_json::from_str(text).ok());
      Self {
         json: parsed.is_some(),
         doc:  Document::new(parsed.unwrap_or(Json::Null)),
      }
   }

   pub(super) fn lend(&mut self, writes: bool) -> Lease {
      if writes && self.json {
         Lease::writing(&Document::for_a_writer(&mut self.doc))
      } else {
         Lease::reading(&self.doc)
      }
   }
}

pub(super) fn links_in(bytes: &[u8]) -> Links {
   Links::scan(&String::from_utf8_lossy(bytes))
}

pub(super) struct Draft {
   status:  i32,
   bytes:   Vec<u8>,
   page:    Option<Page>,
   vouched: Vouched,
}

impl Draft {
   pub(super) fn new(status: i32, body: Vec<u8>) -> Self {
      Self {
         status,
         bytes: body,
         page: None,
         vouched: Vouched::default(),
      }
   }

   pub(super) fn finish(self) -> (i32, Vec<u8>) {
      (self.status, self.bytes)
   }

   fn lend(&mut self, writes: bool) -> Lease {
      let page = self.page.get_or_insert_with(|| Page::of(&self.bytes));
      page.lend(writes)
   }

   fn code(&self) -> u16 {
      u16::try_from(self.status).unwrap_or_default()
   }

   pub(super) fn show(&mut self, session: &Arc<Session>, tag: u32, request: Request) {
      let code = self.code();
      let lease = self.lend(false);
      session.run_first(Box::new(move |accessor, exports| {
         Box::pin(async move {
            if let Some(handler) = &exports.answer {
               let tree = hand_over(accessor, lease.root())?;
               handler
                  .call_answered(accessor, tag, request, code, tree)
                  .await?;
            }
            lease.end();
            Ok(())
         })
      }));
   }

   pub(super) fn let_rewrite(&mut self, session: &Arc<Session>, tag: u32, request: Request) {
      let code = self.code();
      let lease = self.lend(true);
      let inside = lease.clone();
      let (answer, answered) = mpsc::channel();
      let started = Instant::now();
      session.run_first(Box::new(move |accessor, exports| {
         Box::pin(async move {
            let replaced = match &exports.held_answer {
               Some(handler) => {
                  let tree = hand_over(accessor, inside.root())?;
                  handler
                     .call_held(accessor, tag, request, code, tree)
                     .await?
               },
               None => None,
            };
            inside.end();
            if answer.send(replaced).is_err() {
               log::debug!("a rewritten response came too late");
            }
            Ok(())
         })
      }));
      let answered = answered.recv_timeout(crate::discord::TIMEOUT);
      let plugin = &session.shared;
      delays::note(Step::Loading, &plugin.name, started.elapsed());
      lease.end();
      let Ok(replaced) = answered else {
         self.page = None;
         return;
      };
      let edited = lease.document().edited();
      let whole = replaced.is_some();
      let (status, text) = match replaced {
         Some((status, body)) => (i32::from(status), body),
         None if !edited => return,
         None => {
            let Some(text) = lease.document().read(text_discord_can_read) else {
               log::warn!(
                  "[{}] dropped a response rewrite nested too deep",
                  plugin.name
               );
               self.page = None;
               return;
            };
            (self.status, text)
         },
      };
      let before = || links_in(&self.bytes);
      if self
         .vouched
         .stranger(&plugin.permissions, before, &text)
         .is_some()
      {
         log::warn!(
            "[{}] dropped a response rewrite adding a foreign host",
            plugin.name
         );
         if edited {
            self.page = None;
         }
         return;
      }
      if whole {
         self.page = None;
      }
      self.status = status;
      self.bytes = text.into_bytes();
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::trouble::Trouble;

   fn set(lease: &Lease, text: &str) {
      assert_eq!(lease.root().put("content", Json::from(text)), Ok(()));
   }

   #[test]
   fn readers_share_a_page_and_a_writer_gets_a_copy() {
      let mut draft = Draft::new(200, br#"{"content":"hi"}"#.to_vec());
      let first = draft.lend(false);
      let second = draft.lend(false);
      assert!(std::ptr::eq(first.document(), second.document()));
      let writer = draft.lend(true);
      set(&writer, "changed");
      for reader in [&first, &second] {
         assert_eq!(reader.root().text().as_deref(), Some(r#"{"content":"hi"}"#));
      }
      assert!(!std::ptr::eq(first.document(), writer.document()));
   }

   #[test]
   fn what_a_writer_kept_does_not_move_with_the_next_one() {
      let mut draft = Draft::new(200, br#"{"content":"a"}"#.to_vec());
      let first = draft.lend(true);
      set(&first, "b");
      let kept = first.root();
      first.end();
      let next = draft.lend(true);
      set(&next, "c");
      assert_eq!(kept.text().as_deref(), Some(r#"{"content":"b"}"#));
      assert_eq!(next.root().text().as_deref(), Some(r#"{"content":"c"}"#));
   }

   #[test]
   fn an_answer_that_is_not_json_stays_as_it_came() {
      let mut draft = Draft::new(-1, b"\xffplain".to_vec());
      let root = draft.lend(true).root();
      assert_eq!(root.text().as_deref(), Some("null"));
      assert_eq!(root.put("", Json::from("new")), Err(Trouble::NotAllowed));
      assert_eq!(draft.code(), 0);
      assert_eq!(draft.finish(), (-1, b"\xffplain".to_vec()));
   }
}
