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
   UiError,
   UiEvent,
   mounts::{
      Kind,
      Mounted,
   },
   refusal,
   tree::{
      Keys,
      Made,
      Tree,
   },
   ui,
};
use crate::{
   DialogSize,
   DialogSpec,
   PageEvent,
   PageSpec,
   WasmTab,
   wasm::{
      Guest,
      lock,
      next_id,
      places,
      session::Session,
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
   fn free_tree(&self, node: &Resource<Node>) -> Result<Tree, UiError> {
      let tree = self.tree(node)?;
      let taken = tree.data().page.is_some() || tree.parent().is_some();
      if taken {
         Err(UiError::WrongKind)
      } else {
         Ok(tree)
      }
   }

   fn show(
      &mut self,
      sheet: Sheet,
      tab: Option<(&WasmTab, u64)>,
   ) -> Result<Resource<Mounted>, UiError> {
      let platform = crate::platform().ok_or(UiError::NotOnThisPlatform)?;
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
         Some((tab, user)) => platform.show_tab(tab, user, id, &spec),
         None => platform.open_page(id, &spec),
      };
      if let Err(refused) = shown {
         forget(id);
         return Err(refusal(refused));
      }
      let mounted = self.table.push(Mounted::new(Kind::Page, id));
      mounted.map_err(|_| UiError::NotOnThisPlatform)
   }

   pub(crate) fn show_page(
      &mut self,
      title: String,
      root: &Resource<Node>,
      tab: Option<(&WasmTab, u64)>,
   ) -> Result<Resource<Mounted>, UiError> {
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
      dialog: ui::Dialog,
      root: &Resource<Node>,
      footer: Option<&Resource<Node>>,
   ) -> Result<Resource<Mounted>, UiError> {
      let footer = footer.map(|footer| self.free_tree(footer)).transpose()?;
      let root = self.free_tree(root)?;
      if footer.as_ref().is_some_and(|footer| footer.is(&root)) {
         return Err(UiError::WrongKind);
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

fn note(tree: &Tree, event: PageEvent) -> (u32, UiEvent, bool) {
   let mut data = tree.data();
   let mut looks_different = false;
   let told = match event {
      PageEvent::Pressed(_) => UiEvent::Press,
      PageEvent::Dismissed => UiEvent::Dismissed,
      PageEvent::Typed(_, text) => {
         looks_different = data.made.is_a_choice();
         data.typed = Some(text.clone());
         UiEvent::Input(text)
      },
      PageEvent::Toggled(_, on) => {
         looks_different = data.made.is_a_choice();
         if let Made::Checkbox(checkbox) = &mut data.made {
            checkbox.checked = on;
            looks_different = true;
         }
         UiEvent::Toggled(on)
      },
   };
   (data.tag, told, looks_different)
}

pub fn event(id: u64, event: PageEvent) {
   let (session, tree) = {
      let pages = lock(&PAGES);
      let Some(page) = pages.get(&id) else {
         return;
      };
      let tree = match &event {
         PageEvent::Dismissed => Some(page.sheet.root.clone()),
         PageEvent::Pressed(key) | PageEvent::Toggled(key, _) | PageEvent::Typed(key, _) => {
            page.keys.get(key).and_then(super::tree::WeakTree::reach)
         },
      };
      (page.session.upgrade(), tree)
   };
   if matches!(event, PageEvent::Dismissed) {
      forget(id);
   }
   let (Some(session), Some(tree)) = (session, tree) else {
      return;
   };
   let (tag, told, looks_different) = note(&tree, event);
   let place = places::here();
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         if looks_different {
            redraw(&tree);
         }
         match &exports.ui {
            Some(handler) => handler.call_on_event(accessor, tag, told, place).await,
            None => Ok(()),
         }
      })
   }));
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_checkbox_changes_right_away_and_a_button_does_not() {
      let checkbox = ui::Checkbox {
         label:   String::new(),
         checked: false,
      };
      let tree = Tree::new(4, Made::Checkbox(checkbox));
      let (tag, told, looks_different) = note(&tree, PageEvent::Toggled(0, true));
      assert!(tag == 4 && looks_different && matches!(told, UiEvent::Toggled(true)));
      assert!(matches!(&tree.data().made, Made::Checkbox(checkbox) if checkbox.checked));
      assert!(!note(&tree, PageEvent::Pressed(0)).2);
   }

   #[test]
   fn typed_text_is_remembered_and_only_a_choice_is_drawn_again() {
      let line = Tree::new(1, Made::Component(ui::Component::Divider));
      assert!(!note(&line, PageEvent::Typed(0, "a".to_owned())).2);
      assert_eq!(line.data().typed.as_deref(), Some("a"));
      let select = ui::Select {
         entries:  Vec::new(),
         selected: None,
      };
      assert!(
         note(
            &Tree::new(1, Made::Select(select)),
            PageEvent::Typed(0, "b".to_owned())
         )
         .2
      );
   }

   #[test]
   fn a_sheet_marks_all_its_parts() {
      let line = || Tree::new(0, Made::Component(ui::Component::Divider));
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
