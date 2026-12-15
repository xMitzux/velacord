use crate::velacord::plugin::settings::{
   Choice as SettingChoice,
   Kind,
   Select as SettingSelect,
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

pub fn count(key: &str, default: u64) -> u64 {
   match get(key) {
      SettingValue::Text(text) => text.trim().parse().unwrap_or(default),
      SettingValue::Number(number) if number.is_finite() && number >= 0.0 => number as u64,
      _ => default,
   }
}
