pub use crate::raw::velacord::api::looks::*;

impl From<LookTrouble> for String {
   fn from(trouble: LookTrouble) -> Self {
      match trouble {
         LookTrouble::OtherSystem => "other-system".to_owned(),
         LookTrouble::Failed(why) => why,
      }
   }
}
