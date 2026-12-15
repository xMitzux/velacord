use crate::velacord::plugin::settings::{
   IdKind,
   IdList,
   Kind,
   Spec,
   SwitchSpec,
   Value as SettingValue,
   define_id_lists,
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

pub fn text(key: &str, title: &str, description: &str, default: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Text(default.to_owned()),
   }
}

pub fn people(keys: &[&str]) {
   define_id_lists(
      &keys
         .iter()
         .map(|key| {
            IdList {
               key:  (*key).to_owned(),
               kind: IdKind::Users,
            }
         })
         .collect::<Vec<_>>(),
   );
}

pub fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      SettingValue::Switch(on) => on,
      _ => default,
   }
}

pub fn words(key: &str, default: &str) -> String {
   match get(key) {
      SettingValue::Text(text) => text,
      _ => default.to_owned(),
   }
}
