use serde::{
   Deserialize,
   Serialize,
};

use crate::{
   PluginSystems,
   permissions::Permission,
};

#[derive(Clone, Debug)]
pub struct PluginFacts {
   pub name:        String,
   pub header:      Header,
   pub state:       PluginStatus,
   pub permissions: Vec<Permission>,
   pub settings:    Vec<Setting>,
   pub installed:   bool,
}

#[derive(Clone, Debug)]
pub enum PluginStatus {
   Off,
   On,
   Failed(String),
   Unsupported { requested: bool },
}

impl PluginStatus {
   #[must_use]
   pub const fn is_on(&self) -> bool {
      match self {
         Self::On | Self::Failed(_) => true,
         Self::Off | Self::Unsupported { .. } => false,
      }
   }

   #[must_use]
   pub const fn supported(&self) -> bool {
      !matches!(self, Self::Unsupported { .. })
   }

   #[must_use]
   pub fn error(&self) -> Option<&str> {
      match self {
         Self::Failed(why) => Some(why),
         _ => None,
      }
   }
}

#[derive(Clone, Debug, Default)]
pub struct Header {
   pub version:      Option<String>,
   pub author:       Option<String>,
   pub description:  Option<String>,
   pub risk:         Option<String>,
   pub min_velacord: Option<String>,
   pub platform:     PluginSystems,
   pub default_off:  bool,
   pub restart:      bool,
}

#[derive(Clone, Debug)]
pub struct Setting {
   pub key:         String,
   pub control:     Control,
   pub title:       String,
   pub description: Option<String>,
   pub ids:         Option<IdKind>,
   pub multiline:   bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
   pub label: String,
   pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
   Button,
   Multi {
      chosen:  Vec<String>,
      options: Vec<Choice>,
   },
   Notice {
      danger: bool,
   },
   Number(f64),
   Secret(String),
   Select {
      chosen:  String,
      options: Vec<Choice>,
   },
   Switch(bool),
   Text(String),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Chosen {
   List(Vec<String>),
   Text(String),
   Number(f64),
   Switch(bool),
}

impl Control {
   #[must_use]
   pub fn pick(&self, option: usize) -> Option<Chosen> {
      match self {
         Self::Select { options, .. } => {
            let picked = options.get(option)?;
            Some(Chosen::Text(picked.value.clone()))
         },
         Self::Multi { options, chosen } => {
            let flipped = &options.get(option)?.value;
            let values = options.iter().map(|choice| &choice.value);
            let on = values.filter(|value| chosen.contains(value) ^ (*value == flipped));
            Some(Chosen::List(on.cloned().collect()))
         },
         _ => None,
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdKind {
   Any,
   Channels,
   Servers,
   Users,
}

impl IdKind {
   #[must_use]
   pub const fn noun(self) -> &'static str {
      match self {
         Self::Any => "",
         Self::Channels => "channel",
         Self::Servers => "server",
         Self::Users => "user",
      }
   }
}

#[must_use]
pub fn split_ids(text: &str) -> Vec<String> {
   let mut ids = Vec::<String>::new();
   let parts = text.split(|ch: char| ch.is_whitespace() || ch == ',');
   for id in parts.filter(|part| !part.is_empty()) {
      if ids.iter().all(|known| known != id) {
         ids.push(id.to_owned());
      }
   }
   ids
}

#[must_use]
pub fn join_ids(ids: &[String]) -> String {
   ids.join(",")
}

#[must_use]
pub fn valid_id(id: &str) -> bool {
   matches!(id.len(), 15..=21) && !id.contains(|ch: char| !ch.is_ascii_digit())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn picking_in_a_list_flips_one_choice() {
      let options = ["a", "b", "c"].map(|value| {
         Choice {
            label: value.to_uppercase(),
            value: value.to_owned(),
         }
      });
      let list = |values: &[&str]| {
         let values = values.iter().map(|value| (*value).to_owned());
         values.collect::<Vec<_>>()
      };
      let multi = Control::Multi {
         chosen:  list(&["c", "a", "gone"]),
         options: options.to_vec(),
      };
      assert_eq!(multi.pick(1), Some(Chosen::List(list(&["a", "b", "c"]))));
      assert_eq!(multi.pick(0), Some(Chosen::List(list(&["c"]))));
      assert_eq!(multi.pick(3), None);
      let select = Control::Select {
         chosen:  String::new(),
         options: options.to_vec(),
      };
      assert_eq!(select.pick(2), Some(Chosen::Text("c".to_owned())));
      assert_eq!(Control::Switch(true).pick(0), None);
   }

   #[test]
   fn ids_are_split_once_and_checked() {
      let ids = split_ids(" 123456789012345678,\n5  123456789012345678 ,,6");
      assert_eq!(ids, ["123456789012345678", "5", "6"]);
      assert_eq!(join_ids(&ids), "123456789012345678,5,6");
      assert!(valid_id("123456789012345") && valid_id("123456789012345678901"));
      for id in [
         "",
         "12345678901234",
         "1234567890123456789012",
         "12345678901234567x",
      ] {
         assert!(!valid_id(id), "{id}");
      }
   }

   #[test]
   fn chosen_values_keep_their_kind_in_json() {
      for (chosen, json) in [
         (Chosen::Switch(true), "true"),
         (Chosen::Number(2.5), "2.5"),
         (Chosen::Text("5".to_owned()), "\"5\""),
         (Chosen::List(vec!["a".to_owned()]), "[\"a\"]"),
      ] {
         assert_eq!(serde_json::to_string(&chosen).unwrap(), json);
         assert_eq!(serde_json::from_str::<Chosen>(json).unwrap(), chosen);
      }
   }
}
