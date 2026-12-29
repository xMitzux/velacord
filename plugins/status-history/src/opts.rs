use velacord_sdk::options::{
   Control,
   OptionRow,
};

pub fn button(key: &str, title: &str, description: &str) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Button(None),
   }
}
