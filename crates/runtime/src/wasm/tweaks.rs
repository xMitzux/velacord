use std::collections::BTreeMap;

use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::plugin::{
      settings::{
         Hold,
         Kind,
      },
      tweaks::{
         self,
         HostHeld,
      },
      ui::UiError,
   },
   lock,
   settings::setting_of,
   ui::refusal,
};
use crate::{
   Control,
   Holding,
   Tweak,
};

pub struct Held(Holding);

impl Drop for Held {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.let_go(self.0);
      }
   }
}

impl Guest {
   fn hold(&self, what: &Hold) -> Result<Held, UiError> {
      let platform = crate::platform().ok_or(UiError::NotOnThisPlatform)?;
      let plugin = &self.plugin.name;
      let held = match what {
         Hold::Hide(id) => platform.hide(plugin, id),
         Hold::Tweak(name) => {
            let tweak: Tweak = name.parse().map_err(|()| UiError::NotFoundInThisBuild)?;
            platform.take(plugin, tweak)
         },
      };
      held.map(Held).map_err(refusal)
   }

   fn hold_for_guest(&mut self, what: &Hold) -> Result<Resource<Held>, UiError> {
      let held = self.hold(what)?;
      self.table.push(held).map_err(|_| UiError::Failed)
   }

   fn switched_holds(&self) -> BTreeMap<String, Hold> {
      let specs = lock(&self.plugin.specs);
      let chosen = lock(&self.plugin.chosen);
      let switches = specs.iter().filter_map(|spec| {
         let Kind::Switch(switch) = &spec.kind else {
            return None;
         };
         let hold = switch.holds.as_ref()?;
         let on = matches!(
            setting_of(spec, chosen.get(&spec.key)).control,
            Control::Switch(true)
         );
         on.then(|| (spec.key.clone(), hold.clone()))
      });
      switches.collect()
   }

   pub(crate) fn sync_holds(&mut self) {
      let wanted = self.switched_holds();
      self.holds.retain(|key, _| wanted.contains_key(key));
      for (key, what) in wanted {
         if self.holds.contains_key(&key) {
            continue;
         }
         match self.hold(&what) {
            Ok(held) => drop(self.holds.insert(key, held)),
            Err(UiError::NotOnThisPlatform) => {},
            Err(err) => log::warn!("[{}] {key} holds nothing: {err:?}", self.plugin.name),
         }
      }
   }
}

impl tweaks::Host for Guest {
   fn take(&mut self, tweak: String) -> Result<Resource<Held>, UiError> {
      self.hold_for_guest(&Hold::Tweak(tweak))
   }

   fn hide(&mut self, id: String) -> Result<Resource<Held>, UiError> {
      self.hold_for_guest(&Hold::Hide(id))
   }
}

impl HostHeld for Guest {
   fn drop(&mut self, held: Resource<Held>) -> wasmtime::Result<()> {
      self.table.delete(held)?;
      Ok(())
   }
}
