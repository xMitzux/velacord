use std::{
   collections::BTreeMap,
   fs,
   sync::Arc,
};

use crate::{
   Chosen,
   Control,
   Error,
   PluginFacts,
   badge_exit,
   choices,
   console,
   installs,
   needs_restart,
   permissions::Permissions,
   platform,
   seal,
   state,
   wasm::{
      self,
      Host,
   },
};

const SHORTEST_SECRET: usize = 6;

fn component(name: &str) -> Option<&'static Host> {
   wasm::host().filter(|host| host.owns(name))
}

#[must_use]
pub fn is_installed(name: &str) -> bool {
   component(name).is_some()
}

#[must_use]
pub fn outdated() -> BTreeMap<String, bool> {
   wasm::host().map(Host::outdated).unwrap_or_default()
}

#[must_use]
pub fn is_outdated(name: &str) -> bool {
   wasm::host().is_some_and(|host| host.is_outdated(name))
}

#[must_use]
pub fn plugin(name: &str) -> Option<PluginFacts> {
   wasm::host()?.info(name)
}

#[must_use]
pub fn plugins() -> Vec<PluginFacts> {
   let mut all = wasm::host().map(Host::plugins).unwrap_or_default();
   all.sort_by(|one, other| one.name.cmp(&other.name));
   all
}

#[must_use]
pub fn bundled(name: &str) -> Option<Vec<u8>> {
   let shipped = wasm::host()?.bundled(name)?;
   Some(shipped.to_vec())
}

#[must_use]
pub fn ships(name: &str) -> bool {
   wasm::host().is_some_and(|host| host.bundled(name).is_some())
}

#[must_use]
pub fn crc_of_code(name: &str) -> Option<u32> {
   component(name)?.crc_of_code(name)
}

#[must_use]
pub fn sha256_of_code(name: &str) -> Option<String> {
   component(name)?.sha256_of_code(name)
}

#[must_use]
pub fn installed_crc(name: &str) -> Option<u32> {
   let here = is_installed(name) || is_outdated(name);
   let folder = state().filter(|_| here)?.folder_for_plugins();
   match fs::read(folder.join(format!("{name}.wasm"))) {
      Ok(file) => Some(crc32fast::hash(&file)),
      Err(_) => crc_of_code(name),
   }
}

#[must_use]
pub fn memory_peak(name: &str) -> Option<usize> {
   wasm::host()?.memory_peak(name)
}

#[must_use]
pub fn reach(name: &str) -> Option<Arc<Permissions>> {
   component(name)?.permissions(name)
}

pub fn reach_of_component(name: &str, bytes: &[u8]) -> Result<Permissions, Error> {
   let grants = if seal::is_sealed(bytes) {
      wasm::rights_in(name, &seal::open(bytes.to_vec()))
   } else {
      wasm::rights_in(name, bytes)
   };
   grants.map_err(Error::Wasm)
}

pub(crate) fn hide_secrets() {
   let settings = plugins().into_iter().flat_map(|plugin| plugin.settings);
   console::redact(settings.filter_map(|setting| {
      match setting.control {
         Control::Secret(secret) if secret.len() >= SHORTEST_SECRET => Some(secret),
         _ => None,
      }
   }));
}

pub(crate) fn plugin_list_changed() {
   hide_secrets();
   badge_exit::check();
   if let Some(platform) = platform() {
      platform.plugin_list_changed();
   }
}

#[derive(Debug, flub::Error)]
pub enum SwitchTrouble {
   #[error("there's no plugin like that")]
   Missing,
   #[error("This doesn't work on your system")]
   Unsupported,
}

pub(crate) fn try_to_switch(name: &str, on: bool) -> Result<(), SwitchTrouble> {
   let host = component(name).ok_or(SwitchTrouble::Missing)?;
   host.set_enabled(name, on)?;
   if !on {
      wasm::lock_screen::forget(name);
   }
   choices::save();
   needs_restart(name);
   plugin_list_changed();
   Ok(())
}

pub fn set_enabled(name: &str, on: bool) {
   if let Err(error) = try_to_switch(name, on) {
      log::warn!(
         "{name} was not turned {}: {error}",
         if on { "on" } else { "off" }
      );
   }
}

pub fn set_setting(name: &str, key: &str, value: Chosen) {
   needs_restart(name);
   if let Some(host) = component(name) {
      host.set_setting(name, key, value);
      hide_secrets();
      choices::save();
   }
}

pub fn press(name: &str, key: &str) {
   if let Some(host) = component(name) {
      host.press(name, key);
   }
}

pub fn reload(name: &str) {
   if let Some(host) = component(name) {
      host.reload(name);
   }
}

pub fn load_all_again() {
   for plugin in plugins() {
      if plugin.state.is_on() && !newer_on_disk(&plugin.name) {
         reload(&plugin.name);
      }
   }
}

fn newer_on_disk(name: &str) -> bool {
   let Some((state, host)) = state().zip(component(name)) else {
      return false;
   };
   let Ok(file) = fs::read(state.folder_for_plugins().join(format!("{name}.wasm"))) else {
      return false;
   };
   let code = seal::open(file);
   if host.runs(name, &code) != Some(false) {
      return false;
   }

   let _busy = installs::file_lock();
   let checked = wasm::choices(&state.file_of_choices(), name).and_then(|choices| {
      let checked = host.check(name, &code, &choices)?;
      Ok((choices, checked))
   });
   let (choices, checked) = match checked {
      Ok(ready) => ready,
      Err(error) => {
         log::error!("reload {name}: the file on disk does not load: {error}");
         return false;
      },
   };
   host.load_after_check(name, choices, checked, state.file_in_storage(name));
   plugin_list_changed();
   log::info!("reload {name}: loaded the changed file from disk");
   true
}
