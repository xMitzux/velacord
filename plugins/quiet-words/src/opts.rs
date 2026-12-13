#![allow(dead_code)]

use crate::velacord::plugin::settings::{
   Choice as SettingChoice,
   IdKind,
   IdList,
   Kind,
   Select as SettingSelect,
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

pub fn picker(key: &str, title: &str, description: &str, choices: &[(&str, &str)], default: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Select(SettingSelect {
         options: choices
            .iter()
            .map(|&(value, label)| {
               SettingChoice {
                  value: value.to_owned(),
                  label: label.to_owned(),
               }
            })
            .collect(),
         default: default.to_owned(),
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

pub fn lines(key: &str, title: &str, description: &str, default: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Multiline(default.to_owned()),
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

pub fn id_lists(lists: &[(&str, IdKind)]) {
   define_id_lists(
      &lists
         .iter()
         .map(|(key, kind)| {
            IdList {
               key:  (*key).to_owned(),
               kind: *kind,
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

pub fn count(key: &str, default: u64) -> u64 {
   match get(key) {
      SettingValue::Text(text) => text.trim().parse().unwrap_or(default),
      SettingValue::Number(number) if number.is_finite() && number >= 0.0 => number as u64,
      _ => default,
   }
}
