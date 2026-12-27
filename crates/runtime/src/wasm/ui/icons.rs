use super::{
   Choice,
   Icon,
   UiError,
};
use crate::{
   ChoiceSpec,
   IconSpec,
   wasm::Guest,
};

impl From<Icon> for IconSpec {
   fn from(icon: Icon) -> Self {
      match icon {
         Icon::Svg(svg) => Self::Svg(svg),
         Icon::Url(url) => Self::Url(url),
         Icon::Mana(name) => Self::Mana(name),
      }
   }
}

impl From<Choice> for ChoiceSpec {
   fn from(choice: Choice) -> Self {
      Self {
         icon:   choice.icon.map(IconSpec::from),
         label:  choice.label,
         danger: choice.danger,
      }
   }
}

pub(crate) const fn picture(icon: &Icon) -> Option<&str> {
   if let Icon::Url(url) = icon {
      Some(url.as_str())
   } else {
      None
   }
}

impl Guest {
   pub(crate) fn may_show<'icon>(
      &self,
      pictures: impl IntoIterator<Item = &'icon str>,
   ) -> Result<(), UiError> {
      let allowed = pictures
         .into_iter()
         .all(|url| self.plugin.permissions.image(url));
      if allowed {
         Ok(())
      } else {
         Err(UiError::Refused)
      }
   }

   pub(super) fn choice(&self, choice: Choice) -> Result<ChoiceSpec, UiError> {
      self.may_show(choice.icon.as_ref().and_then(picture))?;
      Ok(choice.into())
   }

   pub(super) fn choices(&self, choices: Vec<Choice>) -> Result<Vec<ChoiceSpec>, UiError> {
      choices
         .into_iter()
         .map(|choice| self.choice(choice))
         .collect()
   }
}
