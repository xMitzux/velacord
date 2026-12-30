use std::{
   env,
   io::{
      BufRead as _,
      BufReader,
   },
   path::PathBuf,
   process::Stdio,
};

use super::tools;
use crate::{
   Error,
   SHORTCUT_FOR_DEVTOOLS,
   tray::{
      self,
      MENU,
   },
};

const SCRIPT: &str = include_str!("tray.py");
const ICON: &str = "com.discord.libdiscord";

pub fn start() {
   if let Err(err) = run() {
      log::info!("tray: {err}. {SHORTCUT_FOR_DEVTOOLS} inside Discord opens the DevTools too");
   }
}

fn icon() -> String {
   let beside_discord = || -> Option<PathBuf> {
      let program = env::current_exe().ok()?;
      let png = format!("share/icons/hicolor/64x64/apps/{ICON}.png");
      Some(program.parent()?.parent()?.join(png)).filter(|path| path.is_file())
   };
   beside_discord().map_or_else(|| ICON.to_owned(), |png| png.to_string_lossy().into_owned())
}

fn run() -> Result<(), Error> {
   let labels = MENU.map(|entry| entry.map_or("", |(_, label)| label));
   let mut python = tools::command("python3", ["-I", "-c", SCRIPT, &icon()]);
   let mut child = python
      .args(labels)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .spawn()
      .map_err(|err| Error::new(format!("the tray needs python3: {err}")))?;
   let keep_open = child.stdin.take();
   let clicks = child
      .stdout
      .take()
      .ok_or_else(|| Error::new("the tray came without its pipes"))?;
   crate::spawn("velacord-tray", move || {
      for line in BufReader::new(clicks).lines().map_while(Result::ok) {
         if let Ok(at) = line.trim().parse() {
            tray::choose(at);
         }
      }
      drop(keep_open);
      if child.wait().is_ok_and(|status| !status.success()) {
         log::info!(
            "tray: python3 is missing GTK 3 or AppIndicator. {SHORTCUT_FOR_DEVTOOLS} inside \
             Discord opens the DevTools too"
         );
      }
   })
}
