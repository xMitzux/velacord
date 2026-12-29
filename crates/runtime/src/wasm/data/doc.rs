use std::sync::{
   Arc,
   Mutex,
   PoisonError,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use serde_json::Value as Json;

use super::way::Way;
use crate::wasm::{
   lock,
   trouble::Trouble,
};

struct Contents {
   json:   Json,
   edited: bool,
}

pub(crate) struct Document(Mutex<Contents>);

impl Document {
   pub(crate) fn new(json: Json) -> Arc<Self> {
      let contents = Contents {
         json,
         edited: false,
      };
      Arc::new(Self(Mutex::new(contents)))
   }

   pub(crate) fn read<R>(&self, read: impl FnOnce(&Json) -> R) -> R {
      read(&lock(&self.0).json)
   }

   pub(crate) fn edited(&self) -> bool {
      lock(&self.0).edited
   }

   pub(crate) fn put_back(&self, json: Json) {
      lock(&self.0).json = json;
   }

   pub(crate) fn for_a_writer(shared: &mut Arc<Self>) -> Arc<Self> {
      match Arc::get_mut(shared) {
         Some(own) => {
            own.0
               .get_mut()
               .unwrap_or_else(PoisonError::into_inner)
               .edited = false;
         },
         None => *shared = Self::new(shared.read(Json::clone)),
      }
      Arc::clone(shared)
   }
}

struct Loan {
   doc:    Arc<Document>,
   writes: bool,
   open:   AtomicBool,
}

#[derive(Clone)]
pub(crate) struct Lease(Arc<Loan>);

impl Lease {
   fn new(doc: &Arc<Document>, writes: bool) -> Self {
      Self(Arc::new(Loan {
         doc: Arc::clone(doc),
         writes,
         open: AtomicBool::new(true),
      }))
   }

   pub(crate) fn reading(doc: &Arc<Document>) -> Self {
      Self::new(doc, false)
   }

   pub(crate) fn writing(doc: &Arc<Document>) -> Self {
      Self::new(doc, true)
   }

   pub(crate) fn document(&self) -> &Document {
      &self.0.doc
   }

   pub(crate) fn end(&self) {
      self.0.open.store(false, Ordering::Release);
   }

   pub(crate) fn root(&self) -> Entity {
      Entity {
         lease: self.clone(),
         way:   None,
      }
   }
}

#[derive(Clone)]
pub struct Entity {
   lease: Lease,
   way:   Option<Arc<Way>>,
}

impl Entity {
   pub(crate) fn owned(json: Json) -> Self {
      Lease::writing(&Document::new(json)).root()
   }

   pub(super) fn with(&self, way: Option<Arc<Way>>) -> Self {
      Self {
         lease: self.lease.clone(),
         way,
      }
   }

   pub(super) const fn way(&self) -> Option<&Arc<Way>> {
      self.way.as_ref()
   }

   pub(crate) fn read<R>(&self, read: impl FnOnce(&Json) -> Option<R>) -> Option<R> {
      self.lease.document().read(|json| {
         read(match &self.way {
            Some(way) => way.follow(json)?,
            None => json,
         })
      })
   }

   pub(crate) fn edit(
      &self,
      edit: impl FnOnce(&mut Json) -> Result<bool, Trouble>,
   ) -> Result<bool, Trouble> {
      if !self.lease.0.writes {
         return Err(Trouble::NotAllowed);
      }
      let mut contents = lock(&self.lease.0.doc.0);
      if !self.lease.0.open.load(Ordering::Acquire) {
         return Err(Trouble::TooLate);
      }
      let found = match &self.way {
         Some(way) => way.follow_mut(&mut contents.json),
         None => Some(&mut contents.json),
      };
      let changed = edit(found.ok_or(Trouble::TooLate)?)?;
      contents.edited |= changed;
      Ok(changed)
   }

   pub(crate) fn text(&self) -> Option<String> {
      self.read(|json| Some(json.to_string()))
   }

   pub(crate) fn copy(&self) -> Option<Self> {
      self.read(|json| Some(json.clone())).map(Self::owned)
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn rename(entity: &Entity, name: &str) -> Result<bool, Trouble> {
      entity.put("name", Json::from(name)).map(|()| true)
   }

   #[test]
   fn a_path_only_follows_what_is_there() {
      let root = Entity::owned(json!({ "list": [{ "name": "a" }, 5], "0": "zero" }));
      let first = root.at("list/0").unwrap();
      assert_eq!(first.text().as_deref(), Some(r#"{"name":"a"}"#));
      assert!(root.at("list/2").is_none());
      let list = root.at("list").unwrap();
      assert!(list.field("0").is_none(), "a list has no fields");
      assert!(root.field("0").is_some());
   }

   #[test]
   fn reading_never_changes_and_a_finished_loan_stays_closed() {
      let doc = Document::new(json!({ "name": "old" }));
      assert_eq!(
         rename(&Lease::reading(&doc).root(), "x"),
         Err(Trouble::NotAllowed)
      );
      let lease = Lease::writing(&doc);
      let late = lease.root();
      assert!(rename(&late, "new").is_ok() && doc.edited());
      lease.end();
      assert_eq!(rename(&late, "later"), Err(Trouble::TooLate));
      assert_eq!(late.text().as_deref(), Some(r#"{"name":"new"}"#));
   }

   #[test]
   fn an_edit_that_finds_nothing_leaves_no_mark() {
      let doc = Document::new(json!({ "other": 1 }));
      let root = Lease::writing(&doc).root();
      assert_eq!(
         root.put("other/name", Json::from("x")),
         Err(Trouble::Invalid)
      );
      assert_eq!(root.cut("name"), Ok(false));
      assert!(!doc.edited());
   }

   #[test]
   fn a_writer_gets_its_own_copy_while_somebody_reads() {
      let mut doc = Document::new(json!({ "name": "old" }));
      let reader = Lease::reading(&doc).root();
      let copy = Document::for_a_writer(&mut doc);
      rename(&Lease::writing(&copy).root(), "new").unwrap();
      assert_eq!(reader.text().as_deref(), Some(r#"{"name":"old"}"#));

      drop(copy);
      let before = Arc::as_ptr(&doc);
      let again = Document::for_a_writer(&mut doc);
      assert_eq!(
         before,
         Arc::as_ptr(&again),
         "nobody else holds it, so no second copy"
      );
      assert!(!again.edited());
   }
}
