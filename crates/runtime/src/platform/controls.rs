use std::sync::Arc;

use serde::{
   Deserialize,
   Serialize,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconChoice {
   Mana(String),
   Svg(String),
   Url(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
   Danger,
   Ghost,
   Icon,
   Pill,
   Primary,
   Secondary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ButtonSpot {
   AccountActions,
   ComposerActions,
   GifPicker,
   HeaderActions,
   ServerList,
}

#[derive(Clone, Debug)]
pub struct ButtonParts {
   pub icon:     Option<IconChoice>,
   pub label:    String,
   pub style:    ButtonStyle,
   pub menu:     Vec<MenuEntry>,
   pub active:   bool,
   pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
   pub tag:   u32,
   pub label: String,
   pub on:    bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowLook {
   pub icon:   Option<IconChoice>,
   pub label:  String,
   pub danger: bool,
}

impl RowLook {
   #[must_use]
   pub fn new(label: &str, danger: bool) -> Self {
      let label = label.to_owned();
      Self {
         icon: None,
         label,
         danger,
      }
   }
}

#[derive(Clone, Debug)]
pub struct PanelSpec {
   pub title:    String,
   pub subtitle: String,
   pub image:    Option<String>,
   pub buttons:  Vec<PanelButtonSpec>,
   pub progress: Option<ProgressSpec>,
}

#[derive(Clone, Debug)]
pub struct PanelButtonSpec {
   pub id:     u64,
   pub icon:   Option<IconChoice>,
   pub label:  String,
   pub active: bool,
}

#[derive(Clone, Debug)]
pub struct ProgressSpec {
   pub start: String,
   pub end:   String,
   pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutSpec {
   pub alt:   bool,
   pub ctrl:  bool,
   pub shift: bool,
   pub key:   Arc<str>,
}

impl ShortcutSpec {
   #[must_use]
   pub fn is_function_key(key: &str) -> bool {
      let number = key
         .strip_prefix(['F', 'f'])
         .filter(|number| !number.starts_with(['0', '+']));
      let number = number.and_then(|number| number.parse::<u8>().ok());
      matches!(number, Some(1..=24))
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoverLook {
   Loading { title: String, detail: String },
   Text(String),
}

#[cfg(test)]
mod tests {
   use super::ShortcutSpec;

   #[test]
   fn function_keys_run_from_one_to_twenty_four() {
      for key in ["F1", "f9", "F10", "f24"] {
         assert!(ShortcutSpec::is_function_key(key), "{key}");
      }
      for key in [
         "", "F", "1", "F0", "F01", "F25", "F+1", "F-1", "F1 ", "FF1", "F300",
      ] {
         assert!(!ShortcutSpec::is_function_key(key), "{key}");
      }
   }
}
