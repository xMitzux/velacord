#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)] mod args;
#[cfg(windows)] mod card;
#[cfg(windows)] mod channel;
#[cfg(windows)] mod com;
#[cfg(windows)] mod dialogs;
#[cfg(windows)] mod discord;
#[cfg(windows)] mod home;
#[cfg(windows)] mod http;
#[cfg(windows)] mod install;
#[cfg(windows)] mod json;
#[cfg(windows)] mod list;
#[cfg(windows)] mod process;
#[cfg(windows)] mod registry;
#[cfg(all(test, windows))] mod scratch;
#[cfg(windows)] mod settings;
#[cfg(windows)] mod setup;
#[cfg(windows)] mod shortcuts;
#[cfg(windows)] mod signing;
#[cfg(windows)] mod staged;
#[cfg(windows)] mod start;
#[cfg(windows)] mod trouble;
#[cfg(windows)] mod uninstall;
#[cfg(any(windows, test))] mod version_info;

#[cfg(windows)]
fn main() {
   let given = std::env::args().collect::<Vec<_>>();
   if let [_, card, text] = given.as_slice()
      && card == "--stream-card"
   {
      card::run(text);
   }
   if let Err(trouble) = start::run() {
      dialogs::alert(&trouble.for_people());
      std::process::exit(1);
   }
}

#[cfg(not(windows))]
fn main() {
   eprintln!("The Velacord launcher only runs on Windows");
}
