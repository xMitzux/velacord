use std::sync::Mutex;

use super::{
   catalog::Support,
   plugins::PluginFilter,
};
use crate::{
   looks,
   switches::locked,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
   Plugins,
   Themes,
   Catalog,
   General,
   Updater,
}

impl Tab {
   pub(crate) const ALL: [Self; 5] = {
      use Tab::{
         Catalog,
         General,
         Plugins,
         Themes,
         Updater,
      };
      [General, Plugins, Themes, Catalog, Updater]
   };

   const fn names(self) -> (&'static str, &'static str) {
      match self {
         Self::General => ("velacord-settings", "Velacord"),
         Self::Plugins => ("velacord-plugins", "Plugins"),
         Self::Themes => ("velacord-themes", "Themes"),
         Self::Catalog => ("velacord-catalog", "Plugin Catalog"),
         Self::Updater => ("velacord-updater", "Updater"),
      }
   }

   pub(crate) const fn id(self) -> &'static str {
      self.names().0
   }

   pub(crate) const fn title(self) -> &'static str {
      self.names().1
   }

   pub(crate) fn shown(self) -> bool {
      match self {
         Self::Themes => looks::themes_shown(),
         _ => true,
      }
   }
}

#[derive(Clone, Copy)]
pub(super) struct View {
   pub(super) tab:    Tab,
   pub(super) filter: PluginFilter,
   pub(super) group:  Option<Support>,
   open:              Option<&'static str>,
}

static VIEW: Mutex<View> = Mutex::new(View {
   tab:    Tab::General,
   filter: PluginFilter::All,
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

pub fn selected_tab() -> Tab {
   now().tab
}

pub fn select_tab(tab: Tab) {
   locked(&VIEW).tab = tab;
}

pub(super) fn select_filter(filter: PluginFilter) {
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
      let ids: std::collections::BTreeSet<_> = Tab::ALL.iter().map(|tab| tab.id()).collect();
      assert_eq!(ids.len(), Tab::ALL.len());
      assert_eq!(
         (Tab::Catalog.id(), Tab::Catalog.title()),
         ("velacord-catalog", "Plugin Catalog")
      );
   }
}
