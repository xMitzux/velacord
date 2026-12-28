use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::menu::icon_names;

use crate::located;

const OWN: &str = "PuzzlePiecePlus";

const SIMILAR: [(&[&str], &str); 4] = [
   (&["delete", "trash"], "Trash"),
   (&["copy_id"], "Id"),
   (&["link"], "Link"),
   (&["copy", "code"], "Copy"),
];

const BUILT_IN: [(&[&str], u16); 4] = [
   (&["delete", "trash"], 0x280),
   (&["id"], 0x15B),
   (&["link"], 0x177),
   (&["copy", "angle_brackets", "code"], 0x99),
];

static NAMES: OnceLock<Vec<String>> = OnceLock::new();

pub(super) fn install(image: &Image<'static>) {
   match located::get("menu::icon_names", || icon_names(image)) {
      Ok(names) => {
         NAMES.get_or_init(|| names);
      },
      Err(err) => log::warn!("desktop context menu: {err}, menu icons from the built-in list"),
   }
}

pub fn mana_name(icon: &str) -> Option<&'static str> {
   let number = map_icon(Some(icon))?;
   let name = NAMES.get()?.get(usize::from(number))?;
   Some(name)
}

pub fn map_icon(icon: Option<&str>) -> Option<u16> {
   match NAMES.get() {
      Some(names) => {
         icon
            .and_then(|icon| known(names, icon))
            .or_else(|| number(names, OWN))
      },
      None => first_like(&BUILT_IN, icon?),
   }
}

fn known(names: &[String], icon: &str) -> Option<u16> {
   let file = icon.rsplit('/').next()?;
   let plain = file.strip_prefix("ic_mana_").unwrap_or(file);
   number(names, &joined(plain)).or_else(|| number(names, first_like(&SIMILAR, plain)?))
}

fn number(names: &[String], name: &str) -> Option<u16> {
   let at = names
      .binary_search_by(|known| known.as_str().cmp(name))
      .ok()?;
   at.try_into().ok()
}

fn first_like<T: Copy>(table: &[(&[&str], T)], icon: &str) -> Option<T> {
   let is_like = |words: &[&str]| words.iter().any(|word| icon.contains(word));
   table
      .iter()
      .find_map(|&(words, value)| is_like(words).then_some(value))
}

fn joined(name: &str) -> String {
   let mut joined = String::with_capacity(name.len());
   for word in name.split('_') {
      let mut letters = word.chars();
      joined.extend(letters.next().map(|first| first.to_ascii_uppercase()));
      joined.push_str(letters.as_str());
   }
   joined
}

#[cfg(test)]
mod tests {
   use super::*;

   fn names() -> Vec<String> {
      ["Copy", "FolderPlus", "Id", "Link", OWN, "Trash"]
         .map(str::to_owned)
         .into()
   }

   #[test]
   fn an_icon_is_found_by_the_name_of_its_file() {
      let names = names();
      let found = |icon| known(&names, icon);
      assert_eq!(found("FolderPlus"), Some(1));
      assert_eq!(found("mana/ic_mana_folder_plus"), Some(1));
      assert_eq!(found("ic_mana_delete_message"), Some(5));
      assert_eq!(found("copy_id_large"), Some(2));
      assert_eq!(found("angle_brackets_code"), Some(0));
      assert_eq!(found("unlink"), Some(3));
      assert_eq!(found("something"), None);
   }

   #[test]
   fn the_built_in_list_knows_a_few_icons() {
      let found = |icon| first_like(&BUILT_IN, icon);
      assert_eq!(found("trash"), Some(0x280));
      assert_eq!(found("copy_id"), Some(0x15B));
      assert_eq!(found("link"), Some(0x177));
      assert_eq!(found("angle_brackets"), Some(0x99));
      assert_eq!(found("star"), None);
   }
}
