use velacord_sdk::options::{
   self,
   Control,
   IdKind,
   IdRow,
   OptionRow,
   Switch,
};

pub fn switch(key: &str, title: &str, description: &str, default: bool) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Switch(Switch {
         on:    default,
         holds: None,
      }),
   }
}

pub fn text(key: &str, title: &str, description: &str, default: &str) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Line(default.to_owned()),
   }
}

pub fn id_lists(lists: &[(&str, IdKind)]) {
   options::show_ids(
      &lists
         .iter()
         .map(|(key, kind)| {
            IdRow {
               key:  (*key).to_owned(),
               kind: *kind,
            }
         })
         .collect::<Vec<_>>(),
   );
}

pub fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

pub fn words(key: &str, default: &str) -> String {
   match options::read(key) {
      options::Value::Text(text) => text,
      _ => default.to_owned(),
   }
}
