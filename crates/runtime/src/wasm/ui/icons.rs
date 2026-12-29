use crate::{
   IconChoice,
   RowLook,
   wasm::{
      Guest,
      bindings::velacord::api::{
         base::Icon,
         view::Choice,
      },
      trouble::Trouble,
   },
};

impl From<Icon> for IconChoice {
   fn from(icon: Icon) -> Self {
      match icon {
         Icon::Drawn(svg) => Self::Svg(svg),
         Icon::Linked(url) => Self::Url(url),
         Icon::Named(name) => Self::Mana(name),
      }
   }
}

impl From<Choice> for RowLook {
   fn from(choice: Choice) -> Self {
      Self {
         icon:   choice.icon.map(IconChoice::from),
         label:  choice.label,
         danger: choice.danger,
      }
   }
}

pub(crate) const fn picture(icon: &Icon) -> Option<&str> {
   if let Icon::Linked(url) = icon {
      Some(url.as_str())
   } else {
      None
   }
}

impl Guest {
   pub(crate) fn may_show<'icon>(
      &self,
      pictures: impl IntoIterator<Item = &'icon str>,
   ) -> Result<(), Trouble> {
      let allowed = pictures
         .into_iter()
         .all(|url| self.plugin.permissions.image(url));
      if allowed {
         Ok(())
      } else {
         Err(Trouble::NotAllowed)
      }
   }

   pub(super) fn choice(&self, choice: Choice) -> Result<RowLook, Trouble> {
      self.may_show(choice.icon.as_ref().and_then(picture))?;
      Ok(choice.into())
   }

   pub(super) fn choices(&self, choices: Vec<Choice>) -> Result<Vec<RowLook>, Trouble> {
      choices
         .into_iter()
         .map(|choice| self.choice(choice))
         .collect()
   }
}
