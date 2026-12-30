use serde::Deserialize;

use super::{
   channel::channel,
   site::{
      check,
      get,
   },
};

const FILE: &str = "changes.json";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Changes {
   pub name:  String,
   #[serde(default)]
   pub about: String,
   pub parts: Vec<ChangedPart>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ChangedPart {
   pub title: String,
   pub lines: Vec<String>,
}

fn parse(list: &[u8]) -> Result<Vec<Changes>, String> {
   serde_json::from_slice(list).map_err(|error| format!("{FILE}: {error}"))
}

pub fn changes() -> Result<Vec<Changes>, String> {
   let list = get(FILE, &format!("{}{FILE}", channel().assets()))?;
   check(FILE, None, &list)?;
   parse(&list)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_list_is_read_with_and_without_an_introduction() {
      let list = br#"[
         {"name": "Update 2", "about": "Big one.", "parts": [{"title": "Fixed", "lines": ["a", "b"]}]},
         {"name": "Update 1", "parts": [], "later": true}
      ]"#;
      let all = parse(list).unwrap();
      assert_eq!(all.len(), 2);
      assert_eq!(
         (all[0].name.as_str(), all[0].about.as_str()),
         ("Update 2", "Big one.")
      );
      assert_eq!(all[0].parts[0].lines, ["a", "b"]);
      assert!(all[1].about.is_empty() && all[1].parts.is_empty());
      assert!(parse(b"<html>").is_err());
   }
}
