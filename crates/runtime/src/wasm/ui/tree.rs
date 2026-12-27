use std::{
   collections::BTreeMap,
   iter::successors,
   mem::discriminant,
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

use super::icons::picture;
use crate::{
   ButtonSpec,
   MenuEntry,
   PageControl,
   Person,
   wasm::{
      bindings::velacord::plugin::ui::{
         Badge,
         Card,
         Checkbox,
         Component,
         Lead,
         ListItem,
         Progress,
         Select,
         Slider,
         Split,
         Stat,
      },
      lock,
   },
};

pub(super) const DEEPEST: usize = 64;

pub(super) enum Made {
   Component(Component),
   Select(Select),
   Segmented(Select),
   Radio(Select),
   Checkbox(Checkbox),
   Slider(Slider),
   Progress(Progress),
   Badge(Badge),
   Card(Card),
   Stat(Stat),
   Split(Split),
   ListItem(ListItem),
}

impl Made {
   pub(super) const fn control(&self) -> Option<PageControl> {
      Some(match self {
         Self::Component(_) | Self::Select(_) => return None,
         Self::Segmented(_) => PageControl::Segmented,
         Self::Radio(_) => PageControl::Radio,
         Self::Checkbox(_) => PageControl::Checkbox,
         Self::Slider(_) => PageControl::Slider,
         Self::Progress(_) => PageControl::Progress,
         Self::Badge(_) => PageControl::Badge,
         Self::Card(_) => PageControl::Card,
         Self::Stat(_) => PageControl::Stat,
         Self::Split(_) => PageControl::Split,
         Self::ListItem(_) => PageControl::ListItem,
      })
   }

   pub(super) fn like(&self, other: &Self) -> bool {
      match (self, other) {
         (Self::Component(one), Self::Component(other)) => discriminant(one) == discriminant(other),
         _ => discriminant(self) == discriminant(other),
      }
   }

   pub(super) const fn is_a_choice(&self) -> bool {
      matches!(self, Self::Select(_) | Self::Segmented(_) | Self::Radio(_))
   }

   pub(super) fn pictures(&self) -> Vec<&str> {
      match self {
         Self::Component(Component::Image(image)) => vec![&image.url],
         Self::Component(Component::Icon(icon)) => picture(icon).into_iter().collect(),
         Self::Component(Component::Button(button)) => {
            button.icon.iter().filter_map(picture).collect()
         },
         Self::ListItem(item) => {
            let lead = item.lead.as_ref().and_then(|lead| {
               match lead {
                  Lead::Dot(_) => None,
                  Lead::Picture(url) => Some(url.as_str()),
                  Lead::Glyph(glyph) => picture(&glyph.icon),
               }
            });
            let menu = item.menu.iter().filter_map(|row| row.icon.as_ref());
            lead.into_iter().chain(menu.filter_map(picture)).collect()
         },
         _ => Vec::new(),
      }
   }

   pub(super) fn makes_sense(&self) -> bool {
      let Self::Slider(slider) = self else {
         return true;
      };
      let mut numbers = vec![slider.min, slider.max, slider.step, slider.value];
      numbers.extend(slider.marks.iter().map(|mark| mark.value));
      numbers.iter().all(|number| number.is_finite())
         && slider.min < slider.max
         && slider.step > 0.0
   }
}

pub(super) struct Data {
   pub(super) key:       u32,
   pub(super) tag:       u32,
   pub(super) made:      Made,
   pub(super) typed:     Option<String>,
   pub(super) highlight: bool,
   pub(super) profile:   Option<Person>,
   pub(super) mounted:   Option<u64>,
   pub(super) page:      Option<u64>,
   children:             Vec<Tree>,
   parent:               Weak<Mutex<Self>>,
}

#[derive(Clone)]
pub(super) struct Tree(Arc<Mutex<Data>>);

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
   pub(super) fn new(tag: u32, made: Made) -> Self {
      static KEYS: AtomicU32 = AtomicU32::new(0);
      Self(Arc::new(Mutex::new(Data {
         key: KEYS.fetch_add(1, Ordering::Relaxed),
         tag,
         made,
         typed: None,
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

   fn menu_entry(&self) -> Option<MenuEntry> {
      let data = self.data();
      let Made::Component(Component::Toggle(toggle)) = &data.made else {
         return None;
      };
      Some(MenuEntry {
         label: toggle.label.clone(),
         on:    toggle.on,
         tag:   data.tag,
      })
   }

   pub(super) fn button(&self) -> Option<ButtonSpec> {
      let menu = self
         .children()
         .iter()
         .filter_map(Self::menu_entry)
         .collect();
      let data = self.data();
      let Made::Component(Component::Button(button)) = &data.made else {
         return None;
      };
      Some(ButtonSpec {
         label: button.label.clone(),
         icon: button.icon.clone().map(Into::into),
         style: button.style.into(),
         active: button.active,
         disabled: button.disabled,
         menu,
      })
   }

   pub(super) fn update_button(&self) {
      let mounted = self.upwards().find_map(|tree| {
         let id = tree.data().mounted?;
         Some((id, tree))
      });
      if let Some((id, tree)) = mounted
         && let Some(button) = tree.button()
         && let Some(platform) = crate::platform()
      {
         platform.update_button(id, &button);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::plugin::ui::{
      Button,
      ButtonStyle,
      SliderMark,
      Toggle,
   };

   fn line(tag: u32) -> Tree {
      Tree::new(tag, Made::Component(Component::Divider))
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
         Made::Component(Component::Button(Button {
            label:    "Go".to_owned(),
            icon:     None,
            style:    ButtonStyle::Ghost,
            active:   true,
            disabled: false,
         })),
      );
      let toggle = Toggle {
         label: "Loud".to_owned(),
         on:    true,
      };
      button
         .put_in(
            &Tree::new(7, Made::Component(Component::Toggle(toggle))),
            None,
         )
         .unwrap();
      button.put_in(&line(8), None).unwrap();
      let spec = button.button().unwrap();
      assert!(spec.active && spec.label == "Go" && spec.menu.len() == 1);
      assert!(spec.menu[0].on && spec.menu[0].tag == 7);
      assert!(line(1).button().is_none());
   }

   #[test]
   fn a_slider_needs_real_numbers_in_order() {
      let slider = |min: f32, max: f32, step: f32, mark: f32| {
         let marks = vec![SliderMark {
            value: mark,
            label: None,
         }];
         Made::Slider(Slider {
            min,
            max,
            step,
            value: 0.0,
            marks,
         })
         .makes_sense()
      };
      assert!(slider(0.0, 1.0, 0.1, 0.5));
      assert!(!slider(1.0, 1.0, 0.1, 0.5) && !slider(0.0, 1.0, 0.0, 0.5));
      assert!(!slider(0.0, f32::INFINITY, 0.1, 0.5) && !slider(0.0, 1.0, 0.1, f32::NAN));
   }
}
