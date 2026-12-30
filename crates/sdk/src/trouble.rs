use crate::Trouble;

impl From<Trouble> for String {
   fn from(trouble: Trouble) -> Self {
      match trouble {
         Trouble::OtherSystem => "Velacord can't do this on your system yet",
         Trouble::OtherBuild => "Velacord can't do this in your version of Discord",
         other => other.name(),
      }
      .to_owned()
   }
}
