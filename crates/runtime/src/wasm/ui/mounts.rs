use wasmtime::component::Resource;

use super::{
   Node,
   UiError,
   UiEvent,
   pages,
   platform,
   refusal,
   taps,
   ui,
};
use crate::{
   MountSlot,
   ShortcutSpec,
   permissions::web_url,
   wasm::{
      Guest,
      calls::{
         Registry,
         Target,
         tell_ui,
      },
      next_id,
   },
};

struct Spot {
   plugin: String,
   slot:   MountSlot,
}

static MOUNTS: Registry<Option<Spot>> = Registry::new();

#[derive(Clone, Copy)]
pub(super) enum Kind {
   Button,
   Shortcut,
   FolderIcon,
   Tap,
   VoiceJoin,
   Page,
}

pub struct Mounted {
   kind: Kind,
   id:   u64,
}

impl Mounted {
   pub(super) const fn new(kind: Kind, id: u64) -> Self {
      Self { kind, id }
   }
}

impl Drop for Mounted {
   fn drop(&mut self) {
      let id = self.id;
      match self.kind {
         Kind::Page => pages::close(id),
         Kind::Tap => taps::remove(id),
         Kind::VoiceJoin => taps::remove_voice(id),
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

impl ui::HostMounted for Guest {
   fn drop(&mut self, mounted: Resource<Mounted>) -> wasmtime::Result<()> {
      self.table.delete(mounted)?;
      Ok(())
   }
}

pub(crate) fn hold(id: u64, target: Target) {
   MOUNTS.add(id, target, None);
}

pub(crate) fn let_go(id: u64) {
   MOUNTS.remove(id);
}

fn slot_named(name: &str) -> Result<MountSlot, UiError> {
   Ok(match name {
      "composer-actions" => MountSlot::ComposerActions,
      "account-actions" => MountSlot::AccountActions,
      "header-actions" => MountSlot::HeaderActions,
      "gif-picker" => MountSlot::GifPicker,
      "server-list" => MountSlot::ServerList,
      "settings-page" => return Err(UiError::NotOnThisPlatform),
      _ => return Err(UiError::NotFoundInThisBuild),
   })
}

impl Guest {
   pub(super) fn mounted(&mut self, kind: Kind, id: u64) -> Result<Resource<Mounted>, UiError> {
      self
         .table
         .push(Mounted::new(kind, id))
         .map_err(|_| UiError::Failed)
   }

   pub(super) fn mount_button(
      &mut self,
      slot: &str,
      root: &Resource<Node>,
   ) -> Result<Resource<Mounted>, UiError> {
      let slot = slot_named(slot)?;
      let platform = platform()?;
      let tree = self.tree(root)?;
      let button = tree.button().ok_or(UiError::NotOnThisPlatform)?;
      let id = next_id();
      let plugin = self.plugin.name.clone();
      platform
         .mount_button(&plugin, slot, id, &button)
         .map_err(refusal)?;
      let tag = {
         let mut data = tree.data();
         data.mounted = Some(id);
         data.tag
      };
      MOUNTS.add(id, self.target(tag), Some(Spot { plugin, slot }));
      self.mounted(Kind::Button, id)
   }

   pub(super) fn mount_shortcut(
      &mut self,
      tag: u32,
      shortcut: ui::Shortcut,
   ) -> Result<Resource<Mounted>, UiError> {
      let platform = platform()?;
      let held = shortcut.ctrl || shortcut.alt;
      if shortcut.key.is_empty() || !(held || ShortcutSpec::is_function_key(&shortcut.key)) {
         return Err(UiError::Invalid);
      }
      let spec = ShortcutSpec {
         ctrl:  shortcut.ctrl,
         shift: shortcut.shift,
         alt:   shortcut.alt,
         key:   shortcut.key.into(),
      };
      let id = next_id();
      platform.add_shortcut(id, spec).map_err(refusal)?;
      hold(id, self.target(tag));
      self.mounted(Kind::Shortcut, id)
   }

   pub(super) fn mount_folder_icon(
      &mut self,
      folder: u64,
      url: &str,
   ) -> Result<Resource<Mounted>, UiError> {
      if !web_url(url) {
         return Err(UiError::Invalid);
      }
      self.may_show([url])?;
      let id = next_id();
      platform()?
         .set_folder_icon(id, folder, url)
         .map_err(refusal)?;
      self.mounted(Kind::FolderIcon, id)
   }
}

fn tell(id: u64, row: Option<u32>, event: UiEvent) {
   if let Some((session, tag)) = MOUNTS.reach(id) {
      tell_ui(&session, row.unwrap_or(tag), event);
   }
}

pub fn pressed(id: u64) {
   tell(id, None, UiEvent::Press);
}

pub fn submitted(id: u64, text: String) {
   tell(id, None, UiEvent::Submit(text));
}

pub fn menu_toggled(id: u64, row: u32, on: bool) {
   tell(id, Some(row), UiEvent::Toggled(on));
}

#[must_use]
pub fn slots(plugin: &str) -> Vec<MountSlot> {
   let mounts = MOUNTS.entries();
   let spots = mounts.iter().filter_map(|mount| mount.what.as_ref());
   spots
      .filter(|spot| spot.plugin == plugin)
      .map(|spot| spot.slot)
      .collect()
}

#[must_use]
pub fn press_slot(plugin: &str, slot: MountSlot) -> bool {
   let id = {
      let mounts = MOUNTS.entries();
      let here = |spot: &Spot| spot.plugin == plugin && spot.slot == slot;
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
         MOUNTS.add(id, Target::new(Weak::new(), 0), Some(Spot { plugin, slot }));
      };
      place(1, "mounts-one", MountSlot::ComposerActions);
      place(2, "mounts-two", MountSlot::GifPicker);
      place(3, "mounts-one", MountSlot::ServerList);
      hold(4, Target::new(Weak::new(), 0));
      assert!(slots("mounts-one") == [MountSlot::ComposerActions, MountSlot::ServerList]);
      assert!(press_slot("mounts-two", MountSlot::GifPicker));
      assert!(!press_slot("mounts-one", MountSlot::GifPicker));
      (1..=4).for_each(let_go);
      assert!(slots("mounts-one").is_empty());
   }

   #[test]
   fn unknown_places_are_told_apart_from_missing_ones() {
      assert!(matches!(
         slot_named("header-actions"),
         Ok(MountSlot::HeaderActions)
      ));
      assert!(matches!(
         slot_named("settings-page"),
         Err(UiError::NotOnThisPlatform)
      ));
      assert!(matches!(
         slot_named("moon"),
         Err(UiError::NotFoundInThisBuild)
      ));
   }
}
