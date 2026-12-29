pub use crate::raw::velacord::api::commands::{
   Answer,
   Branch,
   Call,
   Chapter,
   Command,
   Field,
   Form,
   Given,
   Hint,
   Literal,
   Offered,
   PickedFile,
   Step,
   Takes,
};
use crate::{
   Icon,
   Trouble,
   raw::velacord::api::commands,
};

pub fn add(
   tag: impl Into<u32>,
   name: &str,
   about: &str,
   icon: Option<&Icon>,
   form: &Form,
) -> Result<Command, Trouble> {
   commands::add(tag.into(), name, about, icon, form)
}

impl Default for Field {
   fn default() -> Self {
      Self {
         name:          String::new(),
         about:         String::new(),
         takes:         Takes::Text,
         needed:        false,
         hints:         false,
         offers:        Vec::new(),
         channel_kinds: Vec::new(),
         least:         None,
         most:          None,
         shortest:      None,
         longest:       None,
      }
   }
}

impl Call {
   #[must_use]
   pub fn given(&self, name: &str) -> Option<&Given> {
      self
         .given
         .iter()
         .find(|(given, _)| given == name)
         .map(|(_, value)| value)
   }

   #[must_use]
   pub fn text(&self, name: &str) -> Option<&str> {
      match self.given(name)? {
         Given::Text(text) => Some(text),
         _ => None,
      }
   }
}
