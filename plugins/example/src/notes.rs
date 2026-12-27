use crate::{
   FromJson as _,
   ToJson as _,
   redraw,
   velacord::plugin::{
      host::current_user,
      storage,
   },
};

const MOST_NOTES: usize = 200;
const LONGEST_NOTE: usize = 150;
const LISTED: usize = 10;

fn my_keys() -> Option<String> {
   Some(format!("note:{}:", current_user()?))
}

fn all_mine() -> Vec<String> {
   let mut keys = storage::keys();
   keys.retain(|key| my_keys().is_some_and(|mine| key.starts_with(&mine)));
   keys.sort_by(|older, newer| newer.cmp(older));
   keys
}

pub fn on(message: u64) -> Option<String> {
   String::parse(&storage::get(&format!("{}{message}", my_keys()?))?)
}

pub fn write(message: u64, text: &str) -> Result<(), String> {
   let mine = my_keys().ok_or("Discord is still starting. Try again in a moment")?;
   let key = format!("{mine}{message}");
   let text = text.trim().chars().take(LONGEST_NOTE).collect::<String>();
   if text.is_empty() {
      storage::delete(&key);
   } else if on(message).is_none() && all_mine().len() >= MOST_NOTES {
      return Err(format!("You already have {MOST_NOTES} notes. Remove one first"));
   } else {
      storage::set(&key, &text.to_json()).map_err(|err| format!("Not saved: {}", err.name()))?;
   }
   redraw(Some(message));
   Ok(())
}

pub fn list(word: &str) -> String {
   let word = word.trim().to_lowercase();
   let mut found = all_mine()
      .iter()
      .filter_map(|key| String::parse(&storage::get(key)?))
      .filter(|note| note.to_lowercase().contains(&word))
      .collect::<Vec<_>>();
   let count = found.len();
   found.truncate(LISTED);
   format!("Notes found: {count}\n{}", found.join("\n"))
}
