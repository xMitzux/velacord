use crate::Trouble;

impl From<Trouble> for String {
   fn from(trouble: Trouble) -> Self {
      trouble.name().to_owned()
   }
}
