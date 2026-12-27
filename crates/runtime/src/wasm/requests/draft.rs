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
      bindings::velacord::plugin::discord::Request,
      calls::lend,
      entities::{
         Body,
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
   pub(super) doc: Arc<Document>,
   json:           bool,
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

   pub(super) fn view(&self, lease: &Lease, bytes: &Arc<Vec<u8>>) -> Body {
      Body {
         root:  lease.root(),
         bytes: Arc::clone(bytes),
         json:  self.json,
      }
   }
}

pub(super) fn links_in(bytes: &[u8]) -> Links {
   Links::scan(&String::from_utf8_lossy(bytes))
}

pub(super) struct Draft {
   status:  i32,
   bytes:   Arc<Vec<u8>>,
   page:    Option<Page>,
   vouched: Vouched,
}

impl Draft {
   pub(super) fn new(status: i32, body: Vec<u8>) -> Self {
      Self {
         status,
         bytes: Arc::new(body),
         page: None,
         vouched: Vouched::default(),
      }
   }

   pub(super) fn finish(self) -> (i32, Vec<u8>) {
      (self.status, Arc::unwrap_or_clone(self.bytes))
   }

   fn page(&mut self) -> &mut Page {
      self.page.get_or_insert_with(|| Page::of(&self.bytes))
   }

   fn lend(&mut self, writes: bool) -> (Lease, Body) {
      let bytes = Arc::clone(&self.bytes);
      let page = self.page();
      let lease = if writes {
         Lease::writing(&Document::for_a_writer(&mut page.doc))
      } else {
         Lease::reading(&page.doc)
      };
      let view = page.view(&lease, &bytes);
      (lease, view)
   }

   fn code(&self) -> u16 {
      u16::try_from(self.status).unwrap_or_default()
   }

   pub(super) fn show(&mut self, session: &Arc<Session>, tag: u32, request: Request) {
      let code = self.code();
      let (lease, view) = self.lend(false);
      session.run_first(Box::new(move |accessor, exports| {
         Box::pin(async move {
            if let Some(handler) = &exports.discord {
               let call = |view| handler.call_on_response(accessor, tag, request, code, view);
               lend(accessor, view, call).await?;
            }
            lease.end();
            Ok(())
         })
      }));
   }

   pub(super) fn let_rewrite(&mut self, session: &Arc<Session>, tag: u32, request: Request) {
      let code = self.code();
      let (lease, view) = self.lend(true);
      let inside = lease.clone();
      let (answer, answered) = mpsc::channel();
      let started = Instant::now();
      session.run_first(Box::new(move |accessor, exports| {
         Box::pin(async move {
            let replaced = match &exports.discord_write {
               Some(handler) => {
                  let call = |view| handler.call_on_response(accessor, tag, request, code, view);
                  lend(accessor, view, call).await?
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
         Some(new) => (i32::from(new.status), new.body),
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
      self.bytes = Arc::new(text.into_bytes());
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn set(lease: &Lease, text: &str) {
      let done = lease.root().edit(|json| {
         json
            .as_object_mut()?
            .insert("content".to_owned(), Json::from(text));
         Some(())
      });
      assert!(done.is_ok());
   }

   #[test]
   fn readers_share_a_page_and_a_writer_gets_a_copy() {
      let mut draft = Draft::new(200, br#"{"content":"hi"}"#.to_vec());
      let (_, first) = draft.lend(false);
      let shared = Arc::as_ptr(&draft.page().doc);
      let (_, second) = draft.lend(false);
      assert_eq!(shared, Arc::as_ptr(&draft.page().doc));
      let (lease, _) = draft.lend(true);
      set(&lease, "changed");
      for reader in [first, second] {
         assert!(reader.json);
         assert_eq!(reader.root.text().as_deref(), Some(r#"{"content":"hi"}"#));
      }
      assert_ne!(shared, Arc::as_ptr(&draft.page().doc));
   }

   #[test]
   fn what_a_writer_kept_does_not_move_with_the_next_one() {
      let mut draft = Draft::new(200, br#"{"content":"a"}"#.to_vec());
      let (first, _) = draft.lend(true);
      set(&first, "b");
      let kept = first.root();
      first.end();
      let (next, _) = draft.lend(true);
      set(&next, "c");
      assert_eq!(kept.text().as_deref(), Some(r#"{"content":"b"}"#));
      assert_eq!(next.root().text().as_deref(), Some(r#"{"content":"c"}"#));
   }

   #[test]
   fn an_answer_that_is_not_json_stays_as_it_came() {
      let mut draft = Draft::new(-1, b"\xffplain".to_vec());
      assert!(!draft.lend(true).1.json);
      assert_eq!(draft.code(), 0);
      assert_eq!(draft.finish(), (-1, b"\xffplain".to_vec()));
   }
}
