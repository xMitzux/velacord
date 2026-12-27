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
   DEVTOOLS_SHORTCUT,
   Error,
   tray::{
      self,
      MENU,
   },
};

const SCRIPT: &str = include_str!("tray.py");
const ICON: &str = "com.discord.libdiscord";

pub fn start() {
   if let Err(err) = run() {
      log::info!("tray: {err}, press {DEVTOOLS_SHORTCUT} in Discord for Velacord DevTools");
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
      .map_err(|err| Error::new(format!("python3 for the tray: {err}")))?;
   let keep_open = child.stdin.take();
   let clicks = child
      .stdout
      .take()
      .ok_or_else(|| Error::new("tray pipes missing"))?;
   crate::spawn("velacord-tray", move || {
      for line in BufReader::new(clicks).lines().map_while(Result::ok) {
         if let Ok(at) = line.trim().parse() {
            tray::choose(at);
         }
      }
      drop(keep_open);
      if child.wait().is_ok_and(|status| !status.success()) {
         log::info!(
            "tray: needs python3 with GTK 3 and AppIndicator bindings; press {DEVTOOLS_SHORTCUT} \
             in Discord for Velacord DevTools"
         );
      }
   })
}
