use std::collections::HashMap;

use velacord_sdk::{
   Trouble,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Align,
      ButtonLook,
      Gap,
      InputLook,
      Lettering,
      Node,
   },
};

use crate::{
   library::{
      Library,
      NamedGif,
   },
   parts::{
      PLAIN,
      button,
      column,
      field,
      picture,
      row,
      scroll,
      text,
   },
};

pub const WINDOW: u32 = 10;
pub const SEARCH: u32 = 11;
const FIRST_ROW_BUTTON: u32 = 100;
const MOST_ROWS: usize = 100;
const LIST_HEIGHT: u32 = 420;
const PICTURE_WIDTH: u32 = 96;
const PICTURE_HEIGHT: u32 = 64;

#[derive(Clone, Copy)]
pub enum Task {
   Insert,
   CopyLink,
   Rename,
   Delete,
}

const TASKS: [(Task, &str); 4] = [
   (Task::Insert, "Put in message box"),
   (Task::CopyLink, "Copy link"),
   (Task::Rename, "Rename"),
   (Task::Delete, "Delete"),
];

pub struct Browser {
   _mounted:   Shown,
   _root:      Node,
   scroll:     Node,
   list:       Node,
   buttons:    HashMap<u32, (Task, NamedGif)>,
   next_tag:   u32,
   pub search: String,
}

struct Rows {
   list:     Node,
   buttons:  HashMap<u32, (Task, NamedGif)>,
   next_tag: u32,
}

impl Rows {
   fn of(library: &Library, search: &str, first_tag: u32) -> Result<Self, Trouble> {
      let mut rows = Self {
         list:     column(PLAIN, Gap::Medium, Align::Stretch)?,
         buttons:  HashMap::new(),
         next_tag: first_tag,
      };
      let found = library.matching(search);
      let line = if library.all().is_empty() {
         Some("No GIF has a name yet. Open the menu of a message with a GIF and click \u{201c}Name this GIF\u{201d}".to_owned())
      } else if found.is_empty() {
         Some("No name matches your search".to_owned())
      } else if found.len() > MOST_ROWS {
         Some(format!(
            "The first {MOST_ROWS} of {} GIFs. Search to see the others",
            found.len()
         ))
      } else {
         None
      };
      if let Some(line) = line {
         rows.list.put(&text(&line, Lettering::Quiet)?, None);
      }
      for gif in found.into_iter().take(MOST_ROWS) {
         rows.add(&gif)?;
      }
      Ok(rows)
   }

   fn add(&mut self, gif: &NamedGif) -> Result<(), Trouble> {
      let entry = row(Gap::Medium)?;
      if let Some(preview) = picture(gif, PICTURE_WIDTH, PICTURE_HEIGHT)? {
         entry.put(&preview, None);
      }
      let details = column(PLAIN, Gap::Tiny, Align::Start)?;
      details.put(&text(&format!(":{}:", gif.name), Lettering::Normal)?, None);
      let actions = row(Gap::Tiny)?;
      for (task, label) in TASKS {
         let style = ButtonLook::Bare;
         actions.put(
            &Node::new(self.next_tag, &button(label, style, false))?,
            None,
         );
         self.buttons.insert(self.next_tag, (task, gif.clone()));
         self.next_tag += 1;
      }
      details.put(&actions, None);
      entry.put(&details, None);
      self.list.put(&entry, None);
      Ok(())
   }
}

impl Browser {
   pub fn open(library: &Library, search: String) -> Result<Self, Trouble> {
      let root = column(WINDOW, Gap::Medium, Align::Stretch)?;
      root.put(
         &field(SEARCH, &search, "Search your names", InputLook::Search)?,
         None,
      );
      let scroll = scroll(LIST_HEIGHT)?;
      let rows = Rows::of(library, &search, FIRST_ROW_BUTTON)?;
      scroll.put(&rows.list, None);
      root.put(&scroll, None);
      let mounted = screen::open_dialog(
         &Dialog {
            title:    "GIF library".to_owned(),
            subtitle: Some("Write a name in a message to send its GIF".to_owned()),
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )?;
      Ok(Self {
         _mounted: mounted,
         _root: root,
         scroll,
         list: rows.list,
         buttons: rows.buttons,
         next_tag: rows.next_tag,
         search,
      })
   }

   pub fn refresh(&mut self, library: &Library) -> Result<(), Trouble> {
      let rows = Rows::of(library, &self.search, self.next_tag)?;
      self.scroll.put(&rows.list, Some(&self.list));
      self.scroll.take(&self.list);
      self.list = rows.list;
      self.buttons = rows.buttons;
      self.next_tag = rows.next_tag;
      Ok(())
   }

   pub fn pressed(&self, tag: u32) -> Option<(Task, NamedGif)> {
      self.buttons.get(&tag).cloned()
   }
}
