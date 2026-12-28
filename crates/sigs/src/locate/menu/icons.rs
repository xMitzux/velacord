use phoenix_hook::image::Image;

use crate::{
   Found,
   pick::Pick,
};

pub fn icon_names(image: &Image<'_>) -> Found<Vec<String>> {
   const FOLDER: &[u8] = b"icons/";
   const LONGEST: usize = 128;
   const FEWEST: usize = 100;
   const KNOWN: [&str; 4] = ["Copy", "Id", "Link", "Trash"];
   let names = image.find_bytes_iter(FOLDER).filter_map(|at| {
      let text = image.read(at + FOLDER.len(), LONGEST)?;
      let name = text.split(|byte| !byte.is_ascii_alphanumeric()).next()?;
      let is_icon = !name.is_empty() && text[name.len()..].starts_with(b".svg");
      String::from_utf8(name.to_vec()).ok().filter(|_| is_icon)
   });
   let names = names.settled();
   let known = |name: &&str| names.iter().any(|other| other == name);
   if names.len() < FEWEST || !KNOWN.iter().all(known) {
      return Err(format!(
         "only {} icon names, or not the known ones",
         names.len()
      ));
   }
   Ok(names)
}
