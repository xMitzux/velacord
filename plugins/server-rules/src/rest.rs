use velacord_sdk::{
   Tree,
   Trouble,
};

pub fn explain(err: &Trouble, subject: &str) -> String {
   match err {
      Trouble::NotReady => "Discord is still starting. Try again in a moment.".to_owned(),
      Trouble::Offline => "Discord could not be reached. Try again later.".to_owned(),
      _ => format!("Couldn't load {subject}"),
   }
}

pub fn word(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)?
      .as_text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}
