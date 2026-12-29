use velacord_sdk::{
   build,
   menus::Choice,
   screen::{
      self,
      Shown,
   },
   view::{
      Gap,
      Node,
   },
};

pub struct Page {
   _mounted: Shown,
   body:     Node,
   content:  Option<Node>,
}

impl Page {
   pub fn open(title: &str, root_tag: u32) -> Option<Self> {
      let root = build::column(root_tag, Gap::Medium)?;
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_page(title, &root).ok()?;
      Some(Self {
         _mounted: mounted,
         body,
         content: None,
      })
   }

   pub fn fill(&mut self, fresh: Node) {
      if let Some(old) = self.content.take() {
         self.body.take(&old);
      }
      self.body.put(&fresh, None);
      self.content = Some(fresh);
   }
}

pub async fn confirm(title: &str, message: &str, yes: &str) -> bool {
   let picked = screen::ask(Some(title.to_owned()), Some(message.to_owned()), vec![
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
   ])
   .await;
   picked == Some(0)
}

pub fn plural(count: u64, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}
