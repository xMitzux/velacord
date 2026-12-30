use std::sync::Mutex;

use super::{
   catalog::Support,
   plugins::ShownPlugins,
};
use crate::{
   looks,
   switches::locked,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
   General,
   Plugins,
   Themes,
   Catalog,
   Updater,
}

impl Tab {
   const IN_ORDER: [(Self, &'static str, &'static str); 5] = [
      (Self::General, "velacord-settings", "Velacord"),
      (Self::Plugins, "velacord-plugins", "Plugins"),
      (Self::Themes, "velacord-themes", "Themes"),
      (Self::Catalog, "velacord-catalog", "Plugin Catalog"),
      (Self::Updater, "velacord-updater", "Updater"),
   ];

   pub(crate) const COUNT: usize = Self::IN_ORDER.len();

   pub(crate) fn all() -> impl Iterator<Item = Self> {
      Self::IN_ORDER.into_iter().map(|(tab, ..)| tab)
   }

   pub(crate) const fn nth(at: usize) -> Self {
      Self::IN_ORDER[at].0
   }

   pub(crate) const fn id(self) -> &'static str {
      Self::IN_ORDER[self as usize].1
   }

   pub(crate) const fn title(self) -> &'static str {
      Self::IN_ORDER[self as usize].2
   }

   pub(crate) fn shown(self) -> bool {
      match self {
         Self::Themes => looks::lists_themes(),
         _ => true,
      }
   }
}

#[derive(Clone, Copy)]
pub(super) struct View {
   pub(super) tab:    Tab,
   pub(super) filter: ShownPlugins,
   pub(super) group:  Option<Support>,
   open:              Option<&'static str>,
}

static VIEW: Mutex<View> = Mutex::new(View {
   tab:    Tab::General,
   filter: ShownPlugins::All,
   group:  None,
   open:   None,
});

pub(super) fn now() -> View {
   let mut view = *locked(&VIEW);
   if !view.tab.shown() {
      view.tab = Tab::General;
   }
   view
}

pub fn chosen_tab() -> Tab {
   now().tab
}

pub fn choose_tab(tab: Tab) {
   locked(&VIEW).tab = tab;
}

pub(super) fn select_filter(filter: ShownPlugins) {
   locked(&VIEW).filter = filter;
}

pub(super) fn select_group(group: Option<Support>) {
   locked(&VIEW).group = group;
}

pub(super) fn is_open(menu: &'static str) -> bool {
   locked(&VIEW).open == Some(menu)
}

pub(super) fn turn(menu: &'static str) {
   let mut view = locked(&VIEW);
   view.open = (view.open != Some(menu)).then_some(menu);
}

pub(super) fn close(menu: &'static str) {
   let mut view = locked(&VIEW);
   view.open = view.open.filter(|open| *open != menu);
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn one_menu_is_open_at_a_time() {
      turn("one");
      assert!(is_open("one"));
      turn("two");
      assert!(is_open("two") && !is_open("one"));
      close("one");
      assert!(is_open("two"));
      turn("two");
      assert!(!is_open("two"));
      turn("one");
      close("one");
      assert!(!is_open("one"));
   }

   #[test]
   fn every_tab_has_its_own_id() {
      let ids: std::collections::BTreeSet<_> = Tab::all().map(Tab::id).collect();
      assert_eq!(ids.len(), Tab::COUNT);
      assert!(Tab::all().enumerate().all(|(at, tab)| tab as usize == at));
      assert_eq!(
         (Tab::Catalog.id(), Tab::Catalog.title()),
         ("velacord-catalog", "Plugin Catalog")
      );
   }
}
