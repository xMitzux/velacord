use std::collections::HashMap;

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
   velacord::plugin::ui::{
      Align,
      ButtonStyle,
      Dialog,
      DialogSize,
      InputStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      UiError,
      open_dialog,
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
   _mounted:   Mounted,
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
   fn of(library: &Library, search: &str, first_tag: u32) -> Result<Self, UiError> {
      let mut rows = Self {
         list:     column(PLAIN, Space::Md, Align::Stretch)?,
         buttons:  HashMap::new(),
         next_tag: first_tag,
      };
      let found = library.matching(search);
      let line = if library.all().is_empty() {
         Some("No GIF has a name yet. Open the menu of a message with a GIF and click \u{201c}Name this GIF\u{201d}".to_owned())
      } else if found.is_empty() {
         Some("No name matches your search".to_owned())
      } else if found.len() > MOST_ROWS {
         Some(format!("The first {MOST_ROWS} of {} GIFs. Search to see the others", found.len()))
      } else {
         None
      };
      if let Some(line) = line {
         rows.list.insert(&text(&line, TextStyle::Muted)?, None);
      }
      for gif in found.into_iter().take(MOST_ROWS) {
         rows.add(&gif)?;
      }
      Ok(rows)
   }

   fn add(&mut self, gif: &NamedGif) -> Result<(), UiError> {
      let entry = row(Space::Md)?;
      if let Some(preview) = picture(gif, PICTURE_WIDTH, PICTURE_HEIGHT)? {
         entry.insert(&preview, None);
      }
      let details = column(PLAIN, Space::Xs, Align::Start)?;
      details.insert(&text(&format!(":{}:", gif.name), TextStyle::Body)?, None);
      let actions = row(Space::Xs)?;
      for (task, label) in TASKS {
         let style = ButtonStyle::Ghost;
         actions.insert(&Node::create(self.next_tag, &button(label, style, false))?, None);
         self.buttons.insert(self.next_tag, (task, gif.clone()));
         self.next_tag += 1;
      }
      details.insert(&actions, None);
      entry.insert(&details, None);
      self.list.insert(&entry, None);
      Ok(())
   }
}

impl Browser {
   pub fn open(library: &Library, search: String) -> Result<Self, UiError> {
      let root = column(WINDOW, Space::Md, Align::Stretch)?;
      root.insert(&field(SEARCH, &search, "Search your names", InputStyle::Search)?, None);
      let scroll = scroll(LIST_HEIGHT)?;
      let rows = Rows::of(library, &search, FIRST_ROW_BUTTON)?;
      scroll.insert(&rows.list, None);
      root.insert(&scroll, None);
      let mounted = open_dialog(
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

   pub fn refresh(&mut self, library: &Library) -> Result<(), UiError> {
      let rows = Rows::of(library, &self.search, self.next_tag)?;
      self.scroll.insert(&rows.list, Some(&self.list));
      self.scroll.remove(&self.list);
      self.list = rows.list;
      self.buttons = rows.buttons;
      self.next_tag = rows.next_tag;
      Ok(())
   }

   pub fn pressed(&self, tag: u32) -> Option<(Task, NamedGif)> {
      self.buttons.get(&tag).cloned()
   }
}
