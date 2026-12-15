use crate::velacord::plugin::settings::{
   Kind,
   Spec,
   SwitchSpec,
   Value as SettingValue,
   get,
};

pub fn switch(key: &str, title: &str, description: &str, default: bool) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Switch(SwitchSpec {
         default,
         holds: None,
      }),
   }
}

pub fn button(key: &str, title: &str, description: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Button(None),
   }
}

pub fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      SettingValue::Switch(on) => on,
      _ => default,
   }
}
