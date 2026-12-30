pub use crate::raw::velacord::api::looks::*;

impl From<LookTrouble> for String {
   fn from(trouble: LookTrouble) -> Self {
      match trouble {
         LookTrouble::OtherSystem => crate::Trouble::OtherSystem.into(),
         LookTrouble::Failed(why) => why,
      }
   }
}
