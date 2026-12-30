use std::collections::BTreeMap;

use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      options::{
         Control as Wish,
         OptionRow,
         Switch,
         WhileOn,
      },
      tweaks::{
         Host,
         HostKept,
      },
   },
   lock,
   options::control,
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
         platform.release_hold(self.0);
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
      let mut wanted = BTreeMap::new();
      for OptionRow {
         key, control: wish, ..
      } in specs.iter()
      {
         if let Wish::Switch(Switch {
            holds: Some(what), ..
         }) = wish
            && matches!(control(wish, chosen.get(key)), Control::Switch(true))
         {
            wanted.insert(key.clone(), what.clone());
         }
      }
      wanted
   }

   pub(crate) fn match_holds(&mut self) {
      let wanted = self.switched_holds();
      self.holds.retain(|key, _| wanted.contains_key(key));
      for (key, what) in wanted {
         if !self.holds.contains_key(&key) {
            let held = self.hold(&what);
            if let Err(err) = &held
               && !matches!(err, Trouble::OtherSystem)
            {
               log::warn!("[{}] no tweak in {key}: {err:?}", self.plugin.name);
            }
            self.holds.extend(held.ok().map(|held| (key, held)));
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
      self.release(kept)
   }
}
