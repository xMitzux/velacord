use std::cell::RefCell;

use velacord_sdk::{
   build,
   screen::{
      self,
      Shown,
   },
   view::{
      Gap,
      Node,
   },
};

struct Page {
   _mounted: Shown,
   body:     Node,
   content:  Option<Node>,
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

pub fn open(title: &str, root_tag: u32) -> bool {
   open_with(title, root_tag, None)
}

pub fn open_with(title: &str, root_tag: u32, top: Option<Node>) -> bool {
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(root_tag, Gap::Medium)?;
      if let Some(top) = top {
         root.put(&top, None);
      }
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_page(title, &root).ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         true
      },
      None => {
         screen::toast("Couldn't open this page");
         false
      },
   }
}

pub fn fill(fresh: Option<Node>) {
   let Some(fresh) = fresh else {
      return;
   };
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.take(&old);
      }
      page.body.put(&fresh, None);
      page.content = Some(fresh);
   });
}

pub fn is_open() -> bool {
   PAGE.with_borrow(Option::is_some)
}

pub fn close() {
   PAGE.set(None);
}
