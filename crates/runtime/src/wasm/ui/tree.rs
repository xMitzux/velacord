use std::{
   collections::BTreeMap,
   iter::successors,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      Weak,
      atomic::{
         AtomicU32,
         Ordering,
      },
   },
};

use crate::{
   ButtonParts,
   EntryInMenu,
   Person,
   wasm::{
      bindings::velacord::api::view::Part,
      lock,
      trouble::Trouble,
   },
};

pub(super) const DEEPEST: usize = 64;

pub(super) struct Data {
   pub(super) key:       u32,
   pub(super) tag:       u32,
   pub(super) part:      Part,
   pub(super) typed:     Option<String>,
   pub(super) filled:    u32,
   pub(super) highlight: bool,
   pub(super) profile:   Option<Person>,
   pub(super) mounted:   Option<u64>,
   pub(super) page:      Option<u64>,
   children:             Vec<Tree>,
   parent:               Weak<Mutex<Self>>,
}

impl Data {
   pub(super) fn change(&mut self, part: Part) -> Result<bool, Trouble> {
      let part = if self.part.like(&part) {
         part
      } else {
         let simpler = part.simpler().filter(|simpler| self.part.like(simpler));
         simpler.ok_or(Trouble::Invalid)?
      };
      if !matches!(part, Part::Input(_)) {
         self.typed = None;
      }
      self.part = part;
      Ok(matches!(self.part, Part::Button(_) | Part::Toggle(_)))
   }
}

#[derive(Clone)]
pub struct Tree(Arc<Mutex<Data>>);

pub(super) type Keys = BTreeMap<u32, WeakTree>;

pub(super) struct WeakTree(Weak<Mutex<Data>>);

impl WeakTree {
   pub(super) fn reach(&self) -> Option<Tree> {
      self.0.upgrade().map(Tree)
   }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Misfit {
   IsAPage,
   IsAbove,
   TooDeep,
}

impl Tree {
   pub(super) fn new(tag: u32, part: Part) -> Self {
      static KEYS: AtomicU32 = AtomicU32::new(0);
      Self(Arc::new(Mutex::new(Data {
         key: KEYS.fetch_add(1, Ordering::Relaxed),
         tag,
         part,
         typed: None,
         filled: 0,
         highlight: false,
         profile: None,
         mounted: None,
         page: None,
         children: Vec::new(),
         parent: Weak::new(),
      })))
   }

   pub(super) fn data(&self) -> MutexGuard<'_, Data> {
      lock(&self.0)
   }

   pub(super) fn weak(&self) -> WeakTree {
      WeakTree(Arc::downgrade(&self.0))
   }

   pub(super) fn is(&self, other: &Self) -> bool {
      Arc::ptr_eq(&self.0, &other.0)
   }

   pub(super) fn parent(&self) -> Option<Self> {
      self.data().parent.upgrade().map(Self)
   }

   pub(super) fn children(&self) -> Vec<Self> {
      self.data().children.clone()
   }

   pub(super) fn upwards(&self) -> impl Iterator<Item = Self> {
      successors(Some(self.clone()), Self::parent)
   }

   fn levels(&self) -> usize {
      1 + self
         .children()
         .iter()
         .map(Self::levels)
         .max()
         .unwrap_or_default()
   }

   pub(super) fn take_out(&self, child: &Self) -> bool {
      let mut data = self.data();
      let at = data.children.iter().position(|known| known.is(child));
      if let Some(at) = at {
         data.children.remove(at);
      }
      drop(data);
      if at.is_some() {
         child.data().parent = Weak::new();
      }
      at.is_some()
   }

   pub(super) fn put_in(
      &self,
      child: &Self,
      before: Option<&Self>,
   ) -> Result<Option<Self>, Misfit> {
      if child.data().page.is_some() {
         return Err(Misfit::IsAPage);
      }
      if self.upwards().any(|above| above.is(child)) {
         return Err(Misfit::IsAbove);
      }
      if self.upwards().count() + child.levels() > DEEPEST {
         return Err(Misfit::TooDeep);
      }
      let old = child.parent();
      if let Some(old) = &old {
         old.take_out(child);
      }
      child.data().parent = Arc::downgrade(&self.0);
      let mut data = self.data();
      let at = before.and_then(|before| data.children.iter().position(|known| known.is(before)));
      let at = at.unwrap_or(data.children.len());
      data.children.insert(at, child.clone());
      drop(data);
      Ok(old)
   }

   fn entry_in_menu(&self) -> Option<EntryInMenu> {
      let data = self.data();
      let Part::Toggle(toggle) = &data.part else {
         return None;
      };
      Some(EntryInMenu {
         label: toggle.label.clone(),
         on:    toggle.on,
         tag:   data.tag,
      })
   }

   pub(super) fn button(&self) -> Option<ButtonParts> {
      let menu = self
         .children()
         .iter()
         .filter_map(Self::entry_in_menu)
         .collect();
      let data = self.data();
      let Part::Button(button) = &data.part else {
         return None;
      };
      Some(ButtonParts {
         label: button.label.clone(),
         icon: button.icon.clone().map(Into::into),
         style: button.look.into(),
         active: button.active,
         disabled: button.disabled,
         menu,
      })
   }

   pub(super) fn refresh_button(&self) {
      let mounted = self.upwards().find_map(|tree| {
         let id = tree.data().mounted?;
         Some((id, tree))
      });
      if let Some((id, tree)) = mounted
         && let Some(button) = tree.button()
         && let Some(platform) = crate::platform()
      {
         platform.refresh_button(id, &button);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::view::{
      Button,
      ButtonLook,
      Check,
      Input,
      InputLook,
      Pick,
   };

   fn line(tag: u32) -> Tree {
      Tree::new(tag, Part::Line)
   }

   fn tags(tree: &Tree) -> Vec<u32> {
      tree
         .children()
         .iter()
         .map(|child| child.data().tag)
         .collect()
   }

   #[test]
   fn children_go_where_they_are_put() {
      let (root, one, two, three) = (line(0), line(1), line(2), line(3));
      root.put_in(&one, None).unwrap();
      root.put_in(&three, None).unwrap();
      root.put_in(&two, Some(&three)).unwrap();
      assert_eq!(tags(&root), [1, 2, 3]);
      root.put_in(&three, Some(&one)).unwrap();
      assert_eq!(tags(&root), [3, 1, 2]);
      root.put_in(&one, Some(&line(9))).unwrap();
      assert_eq!(tags(&root), [3, 2, 1], "an unknown neighbour means the end");
      assert!(root.take_out(&two) && !root.take_out(&two));
      assert!(two.parent().is_none());
   }

   #[test]
   fn a_child_leaves_its_old_parent() {
      let (old, new, child) = (line(1), line(2), line(3));
      assert!(old.put_in(&child, None).unwrap().is_none());
      assert!(
         new.put_in(&child, None)
            .unwrap()
            .is_some_and(|left| left.is(&old))
      );
      assert!(tags(&old).is_empty());
      assert!(child.parent().unwrap().is(&new));
   }

   #[test]
   fn nothing_can_sit_inside_itself_or_hold_a_page() {
      let (root, child) = (line(1), line(2));
      root.put_in(&child, None).unwrap();
      assert_eq!(child.put_in(&root, None).err(), Some(Misfit::IsAbove));
      assert_eq!(root.put_in(&root, None).err(), Some(Misfit::IsAbove));
      root.data().page = Some(1);
      assert_eq!(line(3).put_in(&root, None).err(), Some(Misfit::IsAPage));
   }

   #[test]
   fn a_tree_does_not_get_deeper_than_allowed() {
      let chain = |levels: u32| {
         let root = line(0);
         let mut at = root.clone();
         for level in 1..levels {
            let next = line(level);
            at.put_in(&next, None).unwrap();
            at = next;
         }
         (root, at)
      };
      let (_root, lowest) = chain(40);
      assert_eq!(
         lowest.put_in(&chain(25).0, None).err(),
         Some(Misfit::TooDeep)
      );
      assert!(lowest.put_in(&chain(24).0, None).is_ok());
   }

   #[test]
   fn a_button_offers_its_switches_as_a_menu() {
      let button = Tree::new(
         1,
         Part::Button(Button {
            label:    "Go".to_owned(),
            icon:     None,
            look:     ButtonLook::Bare,
            active:   true,
            disabled: false,
         }),
      );
      let toggle = Check {
         label: "Loud".to_owned(),
         on:    true,
      };
      button
         .put_in(&Tree::new(7, Part::Toggle(toggle)), None)
         .unwrap();
      button.put_in(&line(8), None).unwrap();
      let spec = button.button().unwrap();
      assert!(spec.active && spec.label == "Go" && spec.menu.len() == 1);
      assert!(spec.menu[0].on && spec.menu[0].tag == 7);
      assert!(line(1).button().is_none());
   }

   #[test]
   fn a_part_only_changes_into_one_of_its_kind() {
      let pick = |chosen: &str| {
         Pick {
            chosen: Some(chosen.to_owned()),
            offers: Vec::new(),
         }
      };
      let tree = Tree::new(1, Part::Segments(pick("a")));
      tree.data().typed = Some("b".to_owned());
      assert_eq!(tree.data().change(Part::Line), Err(Trouble::Invalid));
      assert_eq!(tree.data().typed.as_deref(), Some("b"));
      assert_eq!(tree.data().change(Part::Radio(pick("c"))), Ok(false));
      let data = tree.data();
      assert!(matches!(&data.part, Part::Segments(pick) if pick.chosen.as_deref() == Some("c")));
      assert!(data.typed.is_none(), "a new choice wins over an old one");
   }

   #[test]
   fn a_changed_input_keeps_what_was_typed() {
      let input = |hint: &str| {
         Part::Input(Input {
            look:       InputLook::Normal,
            hint:       hint.to_owned(),
            text:       String::new(),
            many_lines: false,
         })
      };
      let tree = Tree::new(1, input("old"));
      tree.data().typed = Some("mine".to_owned());
      assert_eq!(tree.data().change(input("new")), Ok(false));
      assert_eq!(tree.data().typed.as_deref(), Some("mine"));
   }
}
