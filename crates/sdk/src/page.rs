use std::cell::RefCell;

use crate::{
   Color,
   Trouble,
   build,
   screen::{
      self,
      Dialog,
      Shown,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
   },
};

pub struct Page {
   _shown:  Shown,
   body:    Node,
   content: Option<Node>,
}

impl Page {
   #[must_use]
   pub fn open(title: &str, tag: u32, top: Option<&Node>) -> Option<Self> {
      Self::show(tag, top, None, |root| screen::open_page(title, root))
   }

   #[must_use]
   pub fn dialog(about: &Dialog, tag: u32, content: Node) -> Option<Self> {
      Self::show(tag, None, Some(content), |root| {
         screen::open_dialog(about, root, None)
      })
   }

   fn show(
      tag: u32,
      top: Option<&Node>,
      content: Option<Node>,
      open: impl FnOnce(&Node) -> Result<Shown, Trouble>,
   ) -> Option<Self> {
      let root = build::column(tag, Gap::Medium)?;
      let body = build::scroll()?;
      for part in top.into_iter().chain([&body]) {
         root.put(part, None);
      }
      if let Some(content) = &content {
         body.put(content, None);
      }
      let shown = open(&root).ok()?;
      Some(Self {
         _shown: shown,
         body,
         content,
      })
   }

   pub fn fill(&mut self, content: Node) {
      let old = self.content.replace(content);
      if let Some(old) = old {
         self.body.take(&old);
      }
      if let Some(content) = &self.content {
         self.body.put(content, None);
      }
   }
}

thread_local! {
   static OPEN: RefCell<Option<Page>> = const { RefCell::new(None) };
}

pub fn open(title: &str, tag: u32) -> bool {
   open_with(title, tag, None)
}

pub fn open_with(title: &str, tag: u32, top: Option<Node>) -> bool {
   close();
   let page = Page::open(title, tag, top.as_ref());
   if page.is_none() {
      screen::toast("This page didn't open");
   }
   OPEN.set(page);
   is_open()
}

pub fn fill(content: Option<Node>) {
   OPEN.with_borrow_mut(|page| {
      if let (Some(page), Some(content)) = (page, content) {
         page.fill(content);
      }
   });
}

pub fn refresh(content: impl FnOnce() -> Option<Node>) {
   if is_open() {
      fill(content());
   }
}

#[must_use]
pub fn is_open() -> bool {
   OPEN.with_borrow(Option::is_some)
}

pub fn close() {
   OPEN.set(None);
}

pub async fn confirm(title: &str, message: &str, yes: &str) -> bool {
   let choices = screen::risky_or_cancel(yes);
   screen::ask(Some(title.to_owned()), Some(message.to_owned()), choices).await == Some(0)
}

pub fn quiet(parent: &Node, text: &str) {
   build::add(parent, build::text(text, Lettering::Quiet));
}

pub fn plain(parent: &Node, text: &str) {
   build::add(parent, build::text(text, Lettering::Normal));
}

pub fn entry(parent: &Node, label: &str, detail: &str) {
   let entry = build::column(0, Gap::Tiny);
   if let Some(entry) = &entry {
      build::add(entry, build::text(label, Lettering::Label));
      quiet(entry, detail);
   }
   build::add(parent, entry);
}

pub fn tiles(parent: &Node, tiles: &[(&str, String, Option<String>, Option<Color>)]) {
   let row = build::row(0, Gap::Small);
   if let Some(row) = &row {
      for (label, value, hint, color) in tiles {
         build::add(row, build::stat(label, value, hint.as_deref(), *color));
      }
   }
   build::add(parent, row);
}

pub fn listing(
   parent: &Node,
   title: &str,
   edge: Option<Color>,
   empty: &str,
   entries: &[(String, String)],
) {
   let card = build::card(Some(title), edge);
   if let Some(card) = &card {
      if entries.is_empty() {
         quiet(card, empty);
      }
      let mut line = None;
      for (label, detail) in entries {
         build::add(card, line.take());
         entry(card, label, detail);
         line = build::line();
      }
   }
   build::add(parent, card);
}

pub fn actions(parent: &Node, buttons: &[(u32, &str, ButtonLook)]) {
   let row = build::row(0, Gap::Small);
   if let Some(row) = &row {
      for &(tag, label, look) in buttons {
         build::add(row, build::button(tag, label, look));
      }
   }
   build::add(parent, row);
}
