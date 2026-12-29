use std::collections::BTreeMap;

use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      options::{
         Control as Wish,
         WhileOn,
      },
      tweaks::{
         Host,
         HostKept,
      },
   },
   lock,
   options::setting_of,
   trouble::{
      Trouble,
      platform,
   },
};
use crate::{
   Control,
   Holding,
   Tweak,
};

pub struct Kept(Holding);

impl Drop for Kept {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.let_go(self.0);
      }
   }
}

impl Guest {
   fn hold(&self, what: &WhileOn) -> Result<Kept, Trouble> {
      let platform = platform()?;
      let plugin = &self.plugin.name;
      let held = match what {
         WhileOn::Hide(id) => platform.hide(plugin, id),
         WhileOn::Tweak(name) => {
            let tweak: Tweak = name.parse().map_err(|()| Trouble::OtherBuild)?;
            platform.take(plugin, tweak)
         },
      };
      Ok(Kept(held?))
   }

   fn switched_holds(&self) -> BTreeMap<String, WhileOn> {
      let specs = lock(&self.plugin.specs);
      let chosen = lock(&self.plugin.chosen);
      let switches = specs.iter().filter_map(|spec| {
         let Wish::Switch(switch) = &spec.control else {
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
            Err(Trouble::OtherSystem) => {},
            Err(err) => log::warn!("[{}] {key} holds nothing: {err:?}", self.plugin.name),
         }
      }
   }
}

impl Host for Guest {
   fn hide(&mut self, id: String) -> Result<Resource<Kept>, Trouble> {
      let kept = self.hold(&WhileOn::Hide(id))?;
      self.keep(kept)
   }

   fn take(&mut self, tweak: String) -> Result<Resource<Kept>, Trouble> {
      let kept = self.hold(&WhileOn::Tweak(tweak))?;
      self.keep(kept)
   }
}

impl HostKept for Guest {
   fn drop(&mut self, kept: Resource<Kept>) -> wasmtime::Result<()> {
      self.table.delete(kept)?;
      Ok(())
   }
}
