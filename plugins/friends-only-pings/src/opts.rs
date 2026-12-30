use velacord_sdk::{
   options,
   options::{
      IdKind,
      IdRow,
   },
};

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
