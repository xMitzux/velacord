use wasmtime::component::Resource;

use super::{
   Node,
   pages,
};
use crate::{
   ButtonSpot,
   ShortcutSpec,
   permissions::web_url,
   wasm::{
      Guest,
      bindings::velacord::api::{
         screen::{
            HostShown,
            Keys,
         },
         view::Touch,
      },
      calls::{
         Registry,
         Target,
         touched,
      },
      next_id,
      trouble::{
         Trouble,
         platform,
      },
   },
};

struct Place {
   plugin: String,
   slot:   ButtonSpot,
}

static MOUNTS: Registry<Option<Place>> = Registry::new();

#[derive(Clone, Copy)]
pub(super) enum Kind {
   Button,
   Shortcut,
   FolderIcon,
   Page,
}

pub struct Shown {
   kind: Kind,
   id:   u64,
}

impl Shown {
   pub(super) const fn new(kind: Kind, id: u64) -> Self {
      Self { kind, id }
   }
}

impl Drop for Shown {
   fn drop(&mut self) {
      let id = self.id;
      match self.kind {
         Kind::Page => pages::close(id),
         Kind::Button | Kind::Shortcut | Kind::FolderIcon => {
            MOUNTS.remove(id);
            match crate::platform() {
               Some(platform) if matches!(self.kind, Kind::Shortcut) => {
                  platform.remove_shortcut(id)
               },
               Some(platform) => platform.unmount(id),
               None => {},
            }
         },
      }
   }
}

impl HostShown for Guest {
   fn drop(&mut self, shown: Resource<Shown>) -> wasmtime::Result<()> {
      self.table.delete(shown)?;
      Ok(())
   }
}

pub(crate) fn hold(id: u64, target: Target) {
   MOUNTS.add(id, target, None);
}

pub(crate) fn let_go(id: u64) {
   MOUNTS.remove(id);
}

fn slot_named(name: &str) -> Result<ButtonSpot, Trouble> {
   Ok(match name {
      "composer-actions" => ButtonSpot::ComposerActions,
      "account-actions" => ButtonSpot::AccountActions,
      "header-actions" => ButtonSpot::HeaderActions,
      "gif-picker" => ButtonSpot::GifPicker,
      "server-list" => ButtonSpot::ServerList,
      "settings-page" => return Err(Trouble::OtherSystem),
      _ => return Err(Trouble::OtherBuild),
   })
}

impl Guest {
   pub(super) fn put_button(
      &mut self,
      slot: &str,
      root: &Resource<Node>,
   ) -> Result<Resource<Shown>, Trouble> {
      let slot = slot_named(slot)?;
      let platform = platform()?;
      let tree = self.tree(root)?;
      let button = tree.button().ok_or(Trouble::OtherSystem)?;
      let id = next_id();
      let plugin = self.plugin.name.clone();
      platform.put_button(&plugin, slot, id, &button)?;
      let tag = {
         let mut data = tree.data();
         data.mounted = Some(id);
         data.tag
      };
      MOUNTS.add(id, self.target(tag), Some(Place { plugin, slot }));
      self.keep(Shown::new(Kind::Button, id))
   }

   pub(super) fn mount_shortcut(
      &mut self,
      tag: u32,
      keys: Keys,
   ) -> Result<Resource<Shown>, Trouble> {
      let platform = platform()?;
      let held = keys.ctrl || keys.alt;
      if keys.key.is_empty() || !(held || ShortcutSpec::is_function_key(&keys.key)) {
         return Err(Trouble::Invalid);
      }
      let spec = ShortcutSpec {
         ctrl:  keys.ctrl,
         shift: keys.shift,
         alt:   keys.alt,
         key:   keys.key.into(),
      };
      let id = next_id();
      platform.add_shortcut(id, spec)?;
      hold(id, self.target(tag));
      self.keep(Shown::new(Kind::Shortcut, id))
   }

   pub(super) fn mount_folder_icon(
      &mut self,
      folder: u64,
      url: &str,
   ) -> Result<Resource<Shown>, Trouble> {
      if !web_url(url) {
         return Err(Trouble::Invalid);
      }
      self.may_show([url])?;
      let id = next_id();
      platform()?.set_folder_icon(id, folder, url)?;
      self.keep(Shown::new(Kind::FolderIcon, id))
   }
}

fn tell(id: u64, row: Option<u32>, touch: Touch) {
   if let Some((session, tag)) = MOUNTS.reach(id) {
      touched(&session, row.unwrap_or(tag), touch);
   }
}

pub fn pressed(id: u64) {
   tell(id, None, Touch::Pressed);
}

pub fn submitted(id: u64, text: String) {
   tell(id, None, Touch::Entered(text));
}

pub fn menu_toggled(id: u64, row: u32, on: bool) {
   tell(id, Some(row), Touch::Switched(on));
}

#[must_use]
pub fn slots(plugin: &str) -> Vec<ButtonSpot> {
   let mounts = MOUNTS.entries();
   let places = mounts.iter().filter_map(|mount| mount.what.as_ref());
   places
      .filter(|place| place.plugin == plugin)
      .map(|place| place.slot)
      .collect()
}

#[must_use]
pub fn press_slot(plugin: &str, slot: ButtonSpot) -> bool {
   let id = {
      let mounts = MOUNTS.entries();
      let here = |place: &Place| place.plugin == plugin && place.slot == slot;
      mounts
         .iter()
         .find(|mount| mount.what.as_ref().is_some_and(here))
         .map(|mount| mount.id)
   };
   id.map(pressed).is_some()
}

#[cfg(test)]
mod tests {
   use std::sync::Weak;

   use super::*;

   #[test]
   fn a_plugin_only_finds_its_own_buttons() {
      let place = |id, plugin: &str, slot| {
         let plugin = plugin.to_owned();
         MOUNTS.add(
            id,
            Target::new(Weak::new(), 0),
            Some(Place { plugin, slot }),
         );
      };
      place(1, "mounts-one", ButtonSpot::ComposerActions);
      place(2, "mounts-two", ButtonSpot::GifPicker);
      place(3, "mounts-one", ButtonSpot::ServerList);
      hold(4, Target::new(Weak::new(), 0));
      assert!(slots("mounts-one") == [ButtonSpot::ComposerActions, ButtonSpot::ServerList]);
      assert!(press_slot("mounts-two", ButtonSpot::GifPicker));
      assert!(!press_slot("mounts-one", ButtonSpot::GifPicker));
      (1..=4).for_each(let_go);
      assert!(slots("mounts-one").is_empty());
   }

   #[test]
   fn unknown_places_are_told_apart_from_missing_ones() {
      assert!(matches!(
         slot_named("header-actions"),
         Ok(ButtonSpot::HeaderActions)
      ));
      assert!(matches!(
         slot_named("settings-page"),
         Err(Trouble::OtherSystem)
      ));
      assert!(matches!(slot_named("moon"), Err(Trouble::OtherBuild)));
   }
}
