pub use crate::raw::velacord::api::data::{
   Kind,
   Packed,
   Sweep,
   Tree,
   pull,
};
use crate::{
   Id,
   Trouble,
   json::{
      FromJson,
      ToJson,
   },
   names::Person,
   wording::filled,
};

pub type Message = Tree;

pub const MEDIA_HIDDEN: &str = "velacord_media_hidden";

pub mod mark {
   pub const EMBEDS_HIDDEN: u64 = 1 << 2;
   pub const HAS_THREAD: u64 = 1 << 5;
   pub const ONLY_YOU: u64 = 1 << 6;
   pub const LOADING: u64 = 1 << 7;
   pub const SILENT: u64 = 1 << 12;
   pub const VOICE_MESSAGE: u64 = 1 << 13;
   pub const FORWARD: u64 = 1 << 14;
   pub const COMPONENTS: u64 = 1 << 15;
}

pub mod file_mark {
   pub const CLIP: u64 = 1;
   pub const REMIX: u64 = 1 << 2;
   pub const SPOILER: u64 = 1 << 3;
   pub const EXPLICIT: u64 = 1 << 4;
   pub const ANIMATED: u64 = 1 << 5;
}

impl Tree {
   #[must_use]
   pub fn as_text(&self) -> Option<String> {
      self.text("")
   }

   #[must_use]
   pub fn as_id(&self) -> Option<Id> {
      self.id("")
   }

   #[must_use]
   pub fn as_whole(&self) -> Option<i64> {
      self.whole("")
   }

   #[must_use]
   pub fn as_number(&self) -> Option<f64> {
      self.number("")
   }

   #[must_use]
   pub fn as_truth(&self) -> Option<bool> {
      self.truth("")
   }

   #[must_use]
   pub fn word(&self, path: &str) -> Option<String> {
      self.text(path).and_then(filled)
   }

   #[must_use]
   pub fn yes(&self, path: &str) -> bool {
      self.truth(path) == Some(true)
   }

   #[must_use]
   pub fn items(&self) -> Vec<Self> {
      self.list("")
   }

   #[must_use]
   pub fn entries(&self) -> Vec<(String, Self)> {
      self.fields("")
   }

   #[must_use]
   pub fn sort(&self) -> Kind {
      self.kind("").unwrap_or(Kind::Nothing)
   }

   #[must_use]
   pub fn read<T: FromJson>(&self) -> Option<T> {
      T::from_tree(self)
   }

   pub fn save(&self, path: &str, value: &(impl ToJson + ?Sized)) -> Result<(), Trouble> {
      self.put(path, &value.to_json())
   }

   pub fn change(&self, name: &str, json: &str) -> bool {
      self.put(name, json).is_ok()
   }

   pub fn leave_out(&self, name: &str) -> bool {
      self.cut(name).unwrap_or(false)
   }

   #[must_use]
   pub fn people(&self, path: &str) -> Vec<Id> {
      let people = self.at(path).and_then(|list| list.read::<Vec<Person>>());
      let people = people.into_iter().flatten();
      people.filter_map(|person| person.id).collect()
   }

   #[must_use]
   pub fn content(&self) -> Option<String> {
      self.text("content")
   }

   #[must_use]
   pub fn channel(&self) -> Option<Id> {
      self.id("channel_id")
   }

   #[must_use]
   pub fn guild(&self) -> Option<Id> {
      self.id("guild_id")
   }

   #[must_use]
   pub fn author(&self) -> Option<Id> {
      self.id("author/id")
   }

   #[must_use]
   pub fn by_bot(&self) -> bool {
      self.yes("author/bot")
   }

   #[must_use]
   pub fn replies_to(&self) -> Option<Id> {
      self.id("message_reference/message_id")
   }

   #[must_use]
   pub fn pings_on_reply(&self) -> bool {
      self.truth("allowed_mentions/replied_user") != Some(false)
   }

   pub fn ping_on_reply(&self, ping: bool) -> Result<(), Trouble> {
      self.put(
         "allowed_mentions/replied_user",
         if ping { "true" } else { "false" },
      )
   }

   #[must_use]
   pub fn marks(&self) -> u64 {
      self.id("flags").unwrap_or(0)
   }

   #[must_use]
   pub fn marked(&self, mark: u64) -> bool {
      self.marks() & mark != 0
   }

   pub fn set_marks(&self, marks: u64) -> Result<(), Trouble> {
      self.put("flags", &marks.to_json())
   }
}
