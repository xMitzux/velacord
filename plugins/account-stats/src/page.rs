#![allow(dead_code)]

use crate::{
   kit,
   velacord::plugin::ui::{
      ButtonStyle,
      Choice,
      Mounted,
      Node,
      Space,
      TextStyle,
      choose,
      open_page,
   },
};

pub struct Page {
   _mounted: Mounted,
   body:     Node,
   content:  Option<Node>,
}

impl Page {
   pub fn open(title: &str, root_tag: u32) -> Option<Self> {
      let root = kit::column(root_tag, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_page(title, &root).ok()?;
      Some(Self {
         _mounted: mounted,
         body,
         content: None,
      })
   }

   pub fn fill(&mut self, fresh: Node) {
      if let Some(old) = self.content.take() {
         self.body.remove(&old);
      }
      self.body.insert(&fresh, None);
      self.content = Some(fresh);
   }
}

pub fn heading(parent: &Node, title: &str) {
   kit::add(parent, kit::divider());
   kit::add(parent, kit::text(title, TextStyle::Heading));
}

pub fn muted(parent: &Node, value: &str) {
   kit::add(parent, kit::text(value, TextStyle::Muted));
}

pub fn body(parent: &Node, value: &str) {
   kit::add(parent, kit::text(value, TextStyle::Body));
}

pub fn entry(parent: &Node, label: &str, detail: &str) {
   let Some(line) = kit::column(0, Space::Xs) else {
      return;
   };
   kit::add(&line, kit::text(label, TextStyle::Label));
   kit::add(&line, kit::text(detail, TextStyle::Muted));
   parent.insert(&line, None);
}

pub fn buttons(parent: &Node, list: &[(u32, &str, ButtonStyle)]) {
   let Some(line) = kit::row(0, Space::Sm) else {
      return;
   };
   for &(tag, label, style) in list {
      kit::add(&line, kit::button(tag, label, style));
   }
   kit::add(parent, kit::divider());
   parent.insert(&line, None);
}

pub async fn confirm(title: &str, message: &str, yes: &str) -> bool {
   let picked = choose(
      Some(title.to_owned()),
      Some(message.to_owned()),
      vec![
         Choice {
            label:  yes.to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   picked == Some(0)
}

pub fn times(count: u64) -> String {
   if count == 1 {
      "1 time".to_owned()
   } else {
      format!("{count} times")
   }
}

pub fn plural(count: u64, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}
