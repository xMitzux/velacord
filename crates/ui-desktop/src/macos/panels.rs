use std::path::PathBuf;

use super::objc::{
   self,
   Id,
   class,
   string,
   tell,
   text_behind,
};
use crate::Pick;

const CHOSEN: isize = 1;

pub fn pick(pick: &Pick, save_as: Option<&str>) -> Option<PathBuf> {
   let (title, endings) = (pick.title, pick.suffixes);
   let name = save_as.map(str::to_owned);
   objc::from_main(move || unsafe { ask(title, endings, name.as_deref()) })?
}

unsafe fn ask(title: &str, endings: &[&str], save_as: Option<&str>) -> Option<PathBuf> {
   unsafe {
      let panel = match save_as {
         Some(_) => tell!(class(c"NSSavePanel"), c"savePanel"; Id),
         None => tell!(class(c"NSOpenPanel"), c"openPanel"; Id),
      };
      if panel.is_null() {
         return None;
      }
      tell!(panel, c"setTitle:", string(title) => Id; ());
      if let Some(name) = save_as {
         tell!(panel, c"setNameFieldStringValue:", string(name) => Id; ());
      } else {
         tell!(panel, c"setCanChooseFiles:", true => bool; ());
         tell!(panel, c"setCanChooseDirectories:", false => bool; ());
         tell!(panel, c"setAllowsMultipleSelection:", false => bool; ());
      }
      let kinds = tell!(class(c"NSMutableArray"), c"array"; Id);
      if !endings.is_empty() && !kinds.is_null() {
         for ending in endings {
            tell!(kinds, c"addObject:", string(ending) => Id; ());
         }
         tell!(panel, c"setAllowedFileTypes:", kinds => Id; ());
      }
      let app = objc::app();
      if !app.is_null() {
         tell!(app, c"activateIgnoringOtherApps:", true => bool; ());
      }
      if tell!(panel, c"runModal"; isize) != CHOSEN {
         return None;
      }
      let address = tell!(panel, c"URL"; Id);
      if address.is_null() {
         return None;
      }
      text_behind(tell!(address, c"path"; Id))
         .filter(|path| !path.is_empty())
         .map(PathBuf::from)
   }
}
