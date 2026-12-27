use std::{
   borrow::Cow,
   sync::{
      Arc,
      Mutex,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use serde_json::Value as Json;

use crate::wasm::{
   bindings::velacord::plugin::entities::EditError,
   lock,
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
               .unwrap_or_else(std::sync::PoisonError::into_inner)
               .edited = false
         },
         None => *shared = Self::new(shared.read(Json::clone)),
      }
      Arc::clone(shared)
   }
}

#[derive(Clone)]
pub(crate) struct Lease {
   doc:    Arc<Document>,
   writes: bool,
   open:   Arc<AtomicBool>,
}

impl Lease {
   fn new(doc: &Arc<Document>, writes: bool) -> Self {
      Self {
         doc: Arc::clone(doc),
         writes,
         open: Arc::new(AtomicBool::new(true)),
      }
   }

   pub(crate) fn reading(doc: &Arc<Document>) -> Self {
      Self::new(doc, false)
   }

   pub(crate) fn writing(doc: &Arc<Document>) -> Self {
      Self::new(doc, true)
   }

   pub(crate) fn document(&self) -> &Document {
      &self.doc
   }

   pub(crate) fn end(&self) {
      self.open.store(false, Ordering::Release);
   }

   pub(crate) fn root(&self) -> Entity {
      Entity {
         lease: self.clone(),
         path:  Vec::new(),
      }
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Hop {
   Field(Cow<'static, str>),
   Item(usize),
}

impl Hop {
   pub(crate) const fn field(name: &'static str) -> Self {
      Self::Field(Cow::Borrowed(name))
   }

   fn from<'json>(&self, json: &'json Json) -> Option<&'json Json> {
      match self {
         Self::Field(name) => json.as_object()?.get(name.as_ref()),
         Self::Item(at) => json.as_array()?.get(*at),
      }
   }

   fn from_mut<'json>(&self, json: &'json mut Json) -> Option<&'json mut Json> {
      match self {
         Self::Field(name) => json.as_object_mut()?.get_mut(name.as_ref()),
         Self::Item(at) => json.as_array_mut()?.get_mut(*at),
      }
   }
}

#[derive(Clone)]
pub struct Entity {
   lease: Lease,
   path:  Vec<Hop>,
}

impl Entity {
   pub(crate) fn owned(json: Json) -> Self {
      Lease::writing(&Document::new(json)).root()
   }

   pub(crate) fn seen(json: Json) -> Self {
      Lease::reading(&Document::new(json)).root()
   }

   pub(crate) fn below(&self, way: impl IntoIterator<Item = Hop>) -> Self {
      let mut deeper = self.clone();
      deeper.path.extend(way);
      deeper
   }

   pub(crate) fn field(&self, name: String) -> Option<Self> {
      let field = self.below([Hop::Field(Cow::Owned(name))]);
      field.read(|_| Some(())).map(|()| field)
   }

   pub(crate) fn read<R>(&self, read: impl FnOnce(&Json) -> Option<R>) -> Option<R> {
      self.lease.doc.read(|json| {
         let found = self
            .path
            .iter()
            .try_fold(json, |json, hop| hop.from(json))?;
         read(found)
      })
   }

   pub(crate) fn edit<R>(&self, edit: impl FnOnce(&mut Json) -> Option<R>) -> Result<R, EditError> {
      if !self.lease.writes {
         return Err(EditError::ReadOnly);
      }
      let mut contents = lock(&self.lease.doc.0);
      if !self.lease.open.load(Ordering::Acquire) {
         return Err(EditError::TooLate);
      }
      let found = self
         .path
         .iter()
         .try_fold(&mut contents.json, |json, hop| hop.from_mut(json));
      let answer = found.and_then(edit).ok_or(EditError::TooLate)?;
      contents.edited = true;
      Ok(answer)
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

   fn rename(entity: &Entity, name: &str) -> Result<(), EditError> {
      entity.edit(|json| {
         *json.get_mut("name")? = Json::from(name);
         Some(())
      })
   }

   #[test]
   fn a_path_only_follows_what_is_there() {
      let root = Entity::seen(json!({ "list": [{ "name": "a" }, 5], "0": "zero" }));
      let first = root.below([Hop::field("list"), Hop::Item(0)]);
      assert_eq!(first.text().as_deref(), Some(r#"{"name":"a"}"#));
      assert!(
         root
            .below([Hop::field("list"), Hop::Item(2)])
            .text()
            .is_none()
      );
      let list = root.field("list".to_owned()).unwrap();
      assert!(list.field("0".to_owned()).is_none(), "a list has no fields");
      assert!(root.field("0".to_owned()).is_some());
   }

   #[test]
   fn reading_never_changes_and_a_finished_loan_stays_closed() {
      let doc = Document::new(json!({ "name": "old" }));
      assert!(matches!(
         rename(&Lease::reading(&doc).root(), "x"),
         Err(EditError::ReadOnly)
      ));
      let lease = Lease::writing(&doc);
      let late = lease.root();
      assert!(rename(&late, "new").is_ok() && doc.edited());
      lease.end();
      assert!(matches!(rename(&late, "later"), Err(EditError::TooLate)));
      assert_eq!(late.text().as_deref(), Some(r#"{"name":"new"}"#));
   }

   #[test]
   fn an_edit_that_finds_nothing_leaves_no_mark() {
      let doc = Document::new(json!({ "other": 1 }));
      assert!(matches!(
         rename(&Lease::writing(&doc).root(), "x"),
         Err(EditError::TooLate)
      ));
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
