#![allow(dead_code)]

use std::cell::RefCell;

use crate::{
   kit,
   velacord::plugin::ui::{
      Mounted,
      Node,
      Space,
      open_page,
      toast,
   },
};

struct Page {
   _mounted: Mounted,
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
      let root = kit::column(root_tag, Space::Md)?;
      if let Some(top) = top {
         root.insert(&top, None);
      }
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_page(title, &root).ok()?;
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
         toast("Couldn't open this page");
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
         page.body.remove(&old);
      }
      page.body.insert(&fresh, None);
      page.content = Some(fresh);
   });
}

pub fn is_open() -> bool {
   PAGE.with_borrow(Option::is_some)
}

pub fn close() {
   PAGE.set(None);
}
