use std::{
   collections::BTreeMap,
   sync::{
      Mutex,
      Weak,
   },
};

use wasmtime::component::Resource;

use super::{
   Node,
   mounts::{
      Kind,
      Shown,
   },
   tree::{
      Keys,
      Tree,
      WeakTree,
   },
};
use crate::{
   DialogSize,
   DialogSpec,
   PageSpec,
   PageTouch,
   PluginTab,
   wasm::{
      Guest,
      bindings::velacord::api::{
         screen,
         view::{
            Part,
            Touch,
         },
      },
      lock,
      next_id,
      places,
      session::Session,
      trouble::{
         Trouble,
         platform,
      },
   },
};

struct Dialog {
   subtitle: Option<String>,
   size:     DialogSize,
   footer:   Option<Tree>,
}

struct Sheet {
   title:  String,
   root:   Tree,
   dialog: Option<Dialog>,
}

impl Sheet {
   fn trees(&self) -> impl Iterator<Item = &Tree> {
      let footer = self
         .dialog
         .as_ref()
         .and_then(|dialog| dialog.footer.as_ref());
      std::iter::once(&self.root).chain(footer)
   }

   fn belongs_to(&self, page: Option<u64>) {
      self.trees().for_each(|tree| tree.data().page = page);
   }

   fn draw(&self) -> (PageSpec, Keys) {
      let mut keys = Keys::new();
      let spec = PageSpec {
         title:  self.title.clone(),
         root:   self.root.draw(&mut keys),
         dialog: self.dialog.as_ref().map(|dialog| {
            DialogSpec {
               subtitle: dialog.subtitle.clone(),
               size:     dialog.size,
               footer:   dialog.footer.as_ref().map(|footer| footer.draw(&mut keys)),
            }
         }),
      };
      (spec, keys)
   }
}

struct Page {
   session: Weak<Session>,
   sheet:   Sheet,
   keys:    Keys,
}

static PAGES: Mutex<BTreeMap<u64, Page>> = Mutex::new(BTreeMap::new());

fn forget(id: u64) -> bool {
   let page = lock(&PAGES).remove(&id);
   if let Some(page) = &page {
      page.sheet.belongs_to(None);
   }
   page.is_some()
}

pub(super) fn close(id: u64) {
   if forget(id)
      && let Some(platform) = crate::platform()
   {
      platform.close_page(id);
   }
}

pub(super) fn redraw(tree: &Tree) {
   let Some(id) = tree.upwards().last().and_then(|root| root.data().page) else {
      return;
   };
   let spec = {
      let mut pages = lock(&PAGES);
      let Some(page) = pages.get_mut(&id) else {
         return;
      };
      let (spec, keys) = page.sheet.draw();
      page.keys = keys;
      spec
   };
   if let Some(platform) = crate::platform() {
      platform.update_page(id, &spec);
   }
}

impl Guest {
   fn free_tree(&self, node: &Resource<Node>) -> Result<Tree, Trouble> {
      let tree = self.tree(node)?;
      let taken = tree.data().page.is_some() || tree.parent().is_some();
      if taken {
         Err(Trouble::Invalid)
      } else {
         Ok(tree)
      }
   }

   fn show(
      &mut self,
      sheet: Sheet,
      tab: Option<(&PluginTab, u64)>,
   ) -> Result<Resource<Shown>, Trouble> {
      let platform = platform()?;
      let id = next_id();
      let (spec, keys) = sheet.draw();
      sheet.belongs_to(Some(id));
      let session = self.session.clone();
      lock(&PAGES).insert(id, Page {
         session,
         sheet,
         keys,
      });
      let shown = match tab {
         Some((tab, user)) => platform.fill_tab(tab, user, id, &spec),
         None => platform.open_page(id, &spec),
      };
      if let Err(refused) = shown {
         forget(id);
         return Err(refused.into());
      }
      self.keep(Shown::new(Kind::Page, id))
   }

   pub(crate) fn put_page(
      &mut self,
      title: String,
      root: &Resource<Node>,
      tab: Option<(&PluginTab, u64)>,
   ) -> Result<Resource<Shown>, Trouble> {
      let root = self.free_tree(root)?;
      self.show(
         Sheet {
            title,
            root,
            dialog: None,
         },
         tab,
      )
   }

   pub(super) fn show_dialog(
      &mut self,
      dialog: screen::Dialog,
      root: &Resource<Node>,
      footer: Option<&Resource<Node>>,
   ) -> Result<Resource<Shown>, Trouble> {
      let footer = footer.map(|footer| self.free_tree(footer)).transpose()?;
      let root = self.free_tree(root)?;
      if footer.as_ref().is_some_and(|footer| footer.is(&root)) {
         return Err(Trouble::Invalid);
      }
      let sheet = Sheet {
         title: dialog.title,
         root,
         dialog: Some(Dialog {
            subtitle: dialog.subtitle,
            size: dialog.size.into(),
            footer,
         }),
      };
      self.show(sheet, None)
   }
}

fn note(tree: &Tree, event: PageTouch) -> (u32, Touch, bool) {
   let mut data = tree.data();
   let mut looks_different = false;
   let told = match event {
      PageTouch::Pressed(_) => Touch::Pressed,
      PageTouch::Dismissed => Touch::Closed,
      PageTouch::Typed(_, text) => {
         looks_different = data.part.is_a_choice();
         data.typed = Some(text.clone());
         Touch::Typed(text)
      },
      PageTouch::Toggled(_, on) => {
         looks_different = data.part.is_a_choice();
         if let Part::Checkbox(check) = &mut data.part {
            check.on = on;
            looks_different = true;
         }
         Touch::Switched(on)
      },
   };
   (data.tag, told, looks_different)
}

pub fn event(id: u64, event: PageTouch) {
   let (session, tree) = {
      let pages = lock(&PAGES);
      let Some(page) = pages.get(&id) else {
         return;
      };
      let tree = match &event {
         PageTouch::Dismissed => Some(page.sheet.root.clone()),
         PageTouch::Pressed(key) | PageTouch::Toggled(key, _) | PageTouch::Typed(key, _) => {
            page.keys.get(key).and_then(WeakTree::reach)
         },
      };
      (page.session.upgrade(), tree)
   };
   if matches!(event, PageTouch::Dismissed) {
      forget(id);
   }
   let (Some(session), Some(tree)) = (session, tree) else {
      return;
   };
   let (tag, touch, looks_different) = note(&tree, event);
   let spot = places::here();
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         if looks_different {
            redraw(&tree);
         }
         match &exports.touch {
            Some(handler) => handler.call_touched(accessor, tag, touch, spot).await,
            None => Ok(()),
         }
      })
   }));
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::view::{
      Check,
      Pick,
   };

   #[test]
   fn a_checkbox_changes_right_away_and_a_button_does_not() {
      let check = Check {
         on:    false,
         label: String::new(),
      };
      let tree = Tree::new(4, Part::Checkbox(check));
      let (tag, told, looks_different) = note(&tree, PageTouch::Toggled(0, true));
      assert!(tag == 4 && looks_different && matches!(told, Touch::Switched(true)));
      assert!(matches!(&tree.data().part, Part::Checkbox(check) if check.on));
      assert!(!note(&tree, PageTouch::Pressed(0)).2);
   }

   #[test]
   fn typed_text_is_remembered_and_only_a_choice_is_drawn_again() {
      let line = Tree::new(1, Part::Line);
      assert!(!note(&line, PageTouch::Typed(0, "a".to_owned())).2);
      assert_eq!(line.data().typed.as_deref(), Some("a"));
      let pick = Pick {
         chosen: None,
         offers: Vec::new(),
      };
      assert!(
         note(
            &Tree::new(1, Part::Dropdown(pick)),
            PageTouch::Typed(0, "b".to_owned())
         )
         .2
      );
   }

   #[test]
   fn a_sheet_marks_all_its_parts() {
      let line = || Tree::new(0, Part::Line);
      let footer = line();
      let sheet = Sheet {
         title:  "T".to_owned(),
         root:   line(),
         dialog: Some(Dialog {
            subtitle: None,
            size:     DialogSize::Small,
            footer:   Some(footer.clone()),
         }),
      };
      sheet.belongs_to(Some(5));
      assert_eq!(footer.data().page, Some(5));
      sheet.belongs_to(None);
      assert!(sheet.trees().all(|tree| tree.data().page.is_none()));
   }
}
