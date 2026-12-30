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
   Hold,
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

pub struct Slash {
   name:  String,
   about: String,
   icon:  Option<Icon>,
   form:  Form,
}

impl Slash {
   #[must_use]
   pub fn new(name: impl Into<String>, about: impl Into<String>) -> Self {
      Self {
         name:  name.into(),
         about: about.into(),
         icon:  None,
         form:  Form::Words,
      }
   }

   #[must_use]
   pub fn icon(mut self, name: &str) -> Self {
      self.icon = Some(Icon::Named(name.to_owned()));
      self
   }

   #[must_use]
   pub fn asks(mut self, fields: impl Into<Vec<Field>>) -> Self {
      self.form = Form::Fields(fields.into());
      self
   }

   #[must_use]
   pub fn splits(mut self, branches: impl Into<Vec<Branch>>) -> Self {
      self.form = Form::Branches(branches.into());
      self
   }

   pub fn add(&self, tag: impl Into<u32>) -> Result<Command, Trouble> {
      add(tag, &self.name, &self.about, self.icon.as_ref(), &self.form)
   }

   pub fn needed(&self, tag: impl Into<u32>) -> Result<(), String> {
      self.add(tag).needed(&self.missing())
   }

   pub fn offer(&self, tag: impl Into<u32>) -> bool {
      self.add(tag).offer(&self.missing())
   }

   fn missing(&self) -> String {
      format!("/{} is missing", self.name)
   }
}

impl Field {
   #[must_use]
   pub fn new(takes: Takes, name: impl Into<String>, about: impl Into<String>) -> Self {
      Self {
         name: name.into(),
         about: about.into(),
         takes,
         needed: false,
         hints: false,
         offers: Vec::new(),
         channel_kinds: Vec::new(),
         least: None,
         most: None,
         shortest: None,
         longest: None,
      }
   }

   #[must_use]
   pub fn text(name: impl Into<String>, about: impl Into<String>) -> Self {
      Self::new(Takes::Text, name, about)
   }

   #[must_use]
   pub const fn needed(self) -> Self {
      self.needed_if(true)
   }

   #[must_use]
   pub const fn needed_if(mut self, needed: bool) -> Self {
      self.needed = needed;
      self
   }

   #[must_use]
   pub const fn hinted(self) -> Self {
      self.hinted_if(true)
   }

   #[must_use]
   pub const fn hinted_if(mut self, hints: bool) -> Self {
      self.hints = hints;
      self
   }

   #[must_use]
   pub const fn up_to(mut self, letters: u32) -> Self {
      self.longest = Some(letters);
      self
   }

   #[must_use]
   pub const fn within(mut self, least: f64, most: f64) -> Self {
      self.least = Some(least);
      self.most = Some(most);
      self
   }

   #[must_use]
   pub fn one_of<L, V>(mut self, offers: impl IntoIterator<Item = (L, V)>) -> Self
   where
      L: Into<String>,
      V: Into<String>,
   {
      self.offers = offers
         .into_iter()
         .map(|(label, value)| {
            Offered {
               name:  label.into(),
               value: Literal::Text(value.into()),
            }
         })
         .collect();
      self
   }
}

#[must_use]
pub fn step(name: &str, about: &str, fields: impl Into<Vec<Field>>) -> Branch {
   Branch::Step(Step {
      name:   name.to_owned(),
      about:  about.to_owned(),
      fields: fields.into(),
   })
}

impl Call {
   #[must_use]
   pub fn step(&self) -> &str {
      self.path.last().map_or("", String::as_str)
   }

   #[must_use]
   pub fn given(&self, name: &str) -> Option<&Given> {
      let (_, value) = self.given.iter().find(|(given, _)| given == name)?;
      Some(value)
   }

   #[must_use]
   pub fn typed(&self, name: &str) -> &str {
      match self.given(name) {
         Some(Given::Text(text)) => text.trim(),
         _ => "",
      }
   }

   #[must_use]
   pub fn ticked(&self, name: &str) -> bool {
      matches!(self.given(name), Some(Given::Truth(true)))
   }

   #[must_use]
   pub fn whole(&self, name: &str) -> Option<i64> {
      match self.given(name)? {
         Given::Whole(number) => Some(*number),
         _ => None,
      }
   }
}
