use std::{
   fs,
   io,
   path::Path,
   sync::{
      Mutex,
      MutexGuard,
   },
};

use crate::{
   BadLink,
   ChoiceSpec,
   Error,
   NotAPlugin,
   State,
   atomic_file,
   component_reach,
   fetch,
   installer::{
      self,
      Installed,
      Link,
      Replaced,
   },
   io_error,
   manage::plugins_changed,
   native,
   needs_restart,
   permissions::Permissions,
   platform,
   plugin,
   repos,
   seal,
   shared::held,
   state,
   update,
   wasm::{
      self,
      Host,
      WasmError,
   },
};

pub fn install(link: &str) -> Result<Installed, Error> {
   let Link { name, url } = installer::parse(link)?;
   let code = fetch::get(&url)?;
   add(name, code, &url, None)
}

pub fn install_file(file: &str, code: Vec<u8>) -> Result<Installed, Error> {
   let name = installer::name_of(file, &[file], None).map_err(|error| {
      match error {
         Error::Link {
            url,
            problem: BadLink::Unusable,
         } => {
            Error::NotAPlugin {
               name:    url,
               problem: NotAPlugin::OtherFile,
            }
         },
         other => other,
      }
   })?;
   add(name, code, file, None)
}

pub(crate) fn add(
   name: String,
   code: Vec<u8>,
   origin: &str,
   repo: Option<&str>,
) -> Result<Installed, Error> {
   installer::check(&name, &code)?;
   let from = repo.map_or_else(|| origin.to_owned(), repos::label);
   agreed(&name, &from, &component_reach(&name, &code)?)?;
   add_verified(name, code, repo)
}

fn agreed(name: &str, from: &str, asked: &Permissions) -> Result<(), Error> {
   let asked = asked.declared();
   let mut access = asked
      .iter()
      .map(|permission| format!("- {}: {}", permission.label(), permission.summary()))
      .collect::<Vec<_>>()
      .join("\n");
   if asked.is_empty() {
      access.push_str(
         "Nothing beyond the basics. It can still add buttons, menus and settings to Discord.",
      );
   }
   let message = [
      &format!(
         "{name} is not from the official Velacord catalog, so nobody at Velacord has checked its \
          code."
      ),
      &format!("From: {from}"),
      &format!("What it can do:\n{access}"),
      "Install it only if you trust where it comes from.",
   ]
   .join("\n\n");
   let answers = [
      ChoiceSpec::new("Install", true),
      ChoiceSpec::new("Cancel", false),
   ];
   let title = format!("Install {name}?");
   let picked = platform().map(|platform| platform.choose(Some(&title), Some(&message), &answers));
   log::info!(
      "install {name} from {}: asks for {asked:?}, picked {picked:?}",
      site_of(from)
   );
   match picked {
      Some(Ok(Some(0))) => Ok(()),
      _ => {
         let name = name.to_owned();
         Err(Error::Declined { name })
      },
   }
}

fn site_of(address: &str) -> &str {
   let Some((_, rest)) = address.split_once("://") else {
      return address;
   };
   &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())]
}

pub(crate) fn add_verified(
   name: String,
   code: Vec<u8>,
   repo: Option<&str>,
) -> Result<Installed, Error> {
   native::forget(&name);
   let before = plugin(&name);
   let version = wasm::version_of(&seal::open(code.clone()));
   save_wasm(&name, code)?;
   repos::record(&name, repo);
   needs_restart(&name);
   let replaced = Replaced::of(before.as_ref(), version);
   Ok(Installed { name, replaced })
}

pub(crate) type FileLock = MutexGuard<'static, ()>;

pub(crate) fn file_lock() -> FileLock {
   static BUSY: Mutex<()> = Mutex::new(());
   held(&BUSY)
}

fn running() -> Result<&'static State, Error> {
   state().ok_or(Error::NotStarted)
}

fn components() -> Result<&'static Host, Error> {
   wasm::host().ok_or(Error::Wasm(WasmError::NotStarted))
}

pub fn save_wasm(name: &str, code: Vec<u8>) -> Result<(), Error> {
   put_wasm(&file_lock(), name, code)
}

pub(crate) fn put_wasm(_: &FileLock, name: &str, code: Vec<u8>) -> Result<(), Error> {
   let (state, host) = (running()?, components()?);
   let folder = state.plugins_dir();
   let checked = host
      .check(name, &seal::open(code.clone()))
      .map_err(Error::Wasm)?;
   let choices = wasm::choices(&state.choices_path(), name).map_err(Error::Wasm)?;

   let file = folder.join(format!("{name}.wasm"));
   atomic_file::replace(&file, &code).map_err(io_error(&file))?;
   host.load_checked(name, choices, checked, state.storage_path(name));
   plugins_changed();
   update::discard_staged(&state.home, name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uninstalled {
   Removed,
   RestoredBundled,
}

pub fn uninstall(name: &str) -> Result<Uninstalled, Error> {
   needs_restart(name);
   let done = remove(name);
   plugins_changed();
   done
}

fn remove(name: &str) -> Result<Uninstalled, Error> {
   let _busy = file_lock();
   let state = running()?;
   update::discard_staged(&state.home, name)?;
   native::forget(name);

   let folder = state.plugins_dir();
   let gone = |file: &Path| -> Result<(), Error> {
      let removed: io::Result<()> = fs::remove_file(file);
      removed.map_err(io_error(file))?;
      repos::record(name, None);
      Ok(())
   };
   let host = components()?;
   host.let_tidy_up(name);
   gone(&folder.join(format!("{name}.wasm")))?;
   host.unload(name);
   let Some(shipped) = host.bundled(name) else {
      return Ok(Uninstalled::Removed);
   };
   let restored = wasm::choices(&state.choices_path(), name)
      .and_then(|choices| host.load(name, shipped.to_vec(), choices));
   restored.map_err(Error::Wasm)?;
   Ok(Uninstalled::RestoredBundled)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_a_component_gets_as_far_as_the_question() {
      let added = add("probe".to_owned(), b"let a;".to_vec(), "probe.js", None);
      assert!(matches!(added, Err(Error::NotAPlugin { name, .. }) if name == "probe"));
      let nothing = Permissions::default();
      let answer = agreed("probe", "https://a.b/probe.wasm", &nothing);
      assert!(matches!(answer, Err(Error::Declined { name }) if name == "probe"));
   }

   #[test]
   fn only_the_site_of_a_link_is_logged() {
      for (address, site) in [
         ("https://example.com/a/b.js?token=1", "example.com"),
         ("https://example.com?token=1", "example.com"),
         ("https://example.com#x", "example.com"),
         ("https://example.com", "example.com"),
         ("probe.js", "probe.js"),
      ] {
         assert_eq!(site_of(address), site);
      }
   }
}
