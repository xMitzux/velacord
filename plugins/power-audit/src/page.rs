use crate::{
   kit,
   velacord::plugin::ui::{
      Mounted,
      Node,
      Space,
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

pub fn plural(count: u64, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}
