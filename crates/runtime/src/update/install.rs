use super::{
   Update,
   catalog,
   search,
   site::Asset,
};
use crate::{
   LookOfRow,
   display::display_name,
   installer,
   installs::{
      file_lock,
      put_wasm,
   },
   parallel,
   permissions::Permission,
   repos,
   seal,
   wasm,
};

pub(super) const AT_ONCE: usize = 8;

#[derive(Default)]
pub(super) struct Report {
   pub(super) updated:  Vec<String>,
   pub(super) failed:   Vec<String>,
   pub(super) declined: Vec<String>,
}

enum Taken {
   Installed,
   Declined,
}

pub(super) fn install_all<'a>(
   update: &Update,
   names: impl IntoIterator<Item = &'a String>,
   allow: impl Fn(&str, &[Permission]) -> bool,
) -> Report {
   let mut report = Report::default();
   let names = names.into_iter().collect::<Vec<_>>();
   let codes = parallel::map(&names, AT_ONCE, |name| download(update, name));
   compile_ahead(&names, &codes);
   for (name, code) in names.into_iter().zip(codes) {
      match code.and_then(|code| install(name, code, |added| allow(name, added))) {
         Ok(Taken::Installed) => {
            log::info!("updates: {name} is new now");
            report.updated.push(name.clone());
         },
         Ok(Taken::Declined) => report.declined.push(name.clone()),
         Err(error) => {
            log::error!("updates: {name} stays as it is: {error}");
            report.failed.push(display_name(name));
         },
      }
   }
   search::done_with(&report.updated);
   report
}

fn compile_ahead(names: &[&String], codes: &[Result<Vec<u8>, String>]) {
   let Some((state, host)) = crate::state().zip(wasm::host()) else {
      return;
   };
   let new = names
      .iter()
      .zip(codes)
      .filter_map(|(name, code)| Some((name.as_str(), seal::open(code.clone().ok()?))))
      .collect::<Vec<_>>();
   host.compile_new(&new, &state.file_of_choices());
}

pub(super) fn download(update: &Update, name: &str) -> Result<Vec<u8>, String> {
   let Some(origin) = update.origins.get(name) else {
      return Asset::of(update, name).download();
   };
   let code =
      repos::fetch_checked(origin).and_then(|code| installer::check(name, &code).map(|()| code));
   code.map_err(|error| error.to_string())
}

fn install(
   name: &str,
   code: Vec<u8>,
   allow: impl FnOnce(&[Permission]) -> bool,
) -> Result<Taken, String> {
   let added = added_reach(name, &code)?;
   if !added.is_empty() && !allow(&added) {
      return Ok(Taken::Declined);
   }
   let files = file_lock();
   check_installed(name)?;
   put_wasm(&files, name, code).map_err(|error| error.to_string())?;
   drop(files);
   if crate::plugin(name).is_some_and(|plugin| plugin.state.is_on()) {
      crate::needs_restart(name);
   }
   Ok(Taken::Installed)
}

pub(super) fn check_installed(name: &str) -> Result<(), String> {
   let here = crate::is_installed(name) || crate::is_outdated(name);
   here
      .then_some(())
      .ok_or_else(|| format!("{name} is no longer installed"))
}

pub(super) fn added_reach(name: &str, code: &[u8]) -> Result<Vec<Permission>, String> {
   let newer = crate::reach_of_component(name, code).map_err(|error| error.to_string())?;
   Ok(match crate::reach(name) {
      Some(current) => current.widened(&newer),
      None if repos::sources().contains_key(name) => newer.declared(),
      None => Vec::new(),
   })
}

pub(super) fn ask(name: &str, added: &[Permission]) -> bool {
   let Some(platform) = crate::platform() else {
      return false;
   };
   let plugin = display_name(name);
   let [title, message] = question(&plugin, added, catalog::note_on(name));
   let options = [
      LookOfRow::new("Yes, Allow It", true),
      LookOfRow::new("Not Now", false),
   ];
   let picked = platform.choose(Some(&title), Some(&message), &options);
   log::info!("updates: {plugin} wants {added:?} too, answer {picked:?}");
   matches!(picked, Ok(Some(0)))
}

fn question(plugin: &str, added: &[Permission], note: Option<String>) -> [String; 2] {
   let line =
      |permission: &Permission| format!("\n- {}: {}", permission.label(), permission.summary());
   let added = added.iter().map(line).collect::<String>();
   let note = note.map_or_else(String::new, |note| format!("\n\nWhat it does: {note}"));
   let message = format!(
      "{plugin} wants to do more after this update:{added}{note}\n\nOnly say yes if you trust \
       {plugin}. With Not Now you keep the version you have."
   );
   [format!("Let {plugin} do more?"), message]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_question_names_every_new_permission() {
      let added = [Permission::Http, Permission::Voice];
      let note = Some("Looks things up.".to_owned());
      let [title, message] = question("Finder", &added, note);
      assert_eq!(title, "Let Finder do more?");
      assert!(message.starts_with("Finder wants to do more after this update:\n- "));
      for permission in added {
         assert!(message.contains(permission.summary()));
      }
      assert!(message.contains("\n\nWhat it does: Looks things up.\n\nOnly say yes if"));
      let [_, message] = question("Finder", &added[..1], None);
      assert!(!message.contains("What it does"));
   }
}
