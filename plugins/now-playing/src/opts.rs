use crate::velacord::plugin::settings::{
   Kind,
   Spec,
};

pub fn button(key: &str, title: &str, description: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Button(None),
   }
}
