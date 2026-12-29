use std::{
   cell::OnceCell,
   sync::Arc,
};

use serde_json::Value as Json;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Hop {
   Field(Box<str>),
   Item(usize),
}

pub(crate) struct Way {
   above: Option<Arc<Self>>,
   hop:   Hop,
}

impl Way {
   pub(super) fn follow<'json>(&self, json: &'json Json) -> Option<&'json Json> {
      let json = match &self.above {
         Some(above) => above.follow(json)?,
         None => json,
      };
      match &self.hop {
         Hop::Field(name) => json.as_object()?.get(&**name),
         Hop::Item(at) => json.as_array()?.get(*at),
      }
   }

   pub(super) fn follow_mut<'json>(&self, json: &'json mut Json) -> Option<&'json mut Json> {
      let json = match &self.above {
         Some(above) => above.follow_mut(json)?,
         None => json,
      };
      match &self.hop {
         Hop::Field(name) => json.as_object_mut()?.get_mut(&**name),
         Hop::Item(at) => json.as_array_mut()?.get_mut(*at),
      }
   }

   pub(super) fn length(&self) -> usize {
      1 + self.above.as_ref().map_or(0, |above| above.length())
   }
}

#[derive(Clone, Copy)]
enum Place<'a> {
   Start,
   Field(&'a str),
   Item(usize),
}

pub(super) struct Spot<'a> {
   above: Option<&'a Spot<'a>>,
   place: Place<'a>,
   way:   OnceCell<Option<Arc<Way>>>,
}

impl<'a> Spot<'a> {
   pub(super) fn start(way: Option<Arc<Way>>) -> Self {
      Self {
         above: None,
         place: Place::Start,
         way:   OnceCell::from(way),
      }
   }

   pub(super) const fn field(&'a self, name: &'a str) -> Self {
      Self {
         above: Some(self),
         place: Place::Field(name),
         way:   OnceCell::new(),
      }
   }

   pub(super) const fn item(&'a self, at: usize) -> Self {
      Self {
         above: Some(self),
         place: Place::Item(at),
         way:   OnceCell::new(),
      }
   }

   pub(super) fn way(&self) -> Option<Arc<Way>> {
      let made = self.way.get_or_init(|| {
         let hop = match self.place {
            Place::Start => return None,
            Place::Field(name) => Hop::Field(name.into()),
            Place::Item(at) => Hop::Item(at),
         };
         let above = self.above.and_then(Spot::way);
         Some(Arc::new(Way { above, hop }))
      });
      made.clone()
   }
}
