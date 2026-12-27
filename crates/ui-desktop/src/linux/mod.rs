mod clipboard;
mod notices;
mod tools;
mod tray;

use std::{
   env,
   ffi::OsStr,
   fs,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
};

pub use clipboard::{
   copy,
   read as clipboard_text,
   readable as reads_clipboard,
};
pub use notices::{
   ask,
   caps as notify_caps,
   notify,
   progress,
};
pub use tray::start as start_tray;

use crate::{
   Autostart,
   Error,
   Pick,
};

fn folder(variable: &str, in_home: &str) -> Option<PathBuf> {
   let set = env::var_os(variable).filter(|path| !path.is_empty());
   match set {
      Some(path) => Some(path.into()),
      None => Some(Path::new(&env::var_os("HOME")?).join(in_home)),
   }
}

fn failed(path: &Path) -> impl FnOnce(std::io::Error) -> Error {
   move |err| Error::new(format!("{}: {err}", path.display()))
}

pub fn launcher() -> Option<PathBuf> {
   let named = env::var_os("VELACORD").map(PathBuf::from);
   let installed = || Some(folder("XDG_DATA_HOME", ".local/share")?.join("velacord/velacord"));
   named
      .filter(|path| path.is_file())
      .or_else(|| installed().filter(|path| path.is_file()))
}

pub fn set_autostart(mode: Autostart) -> Result<(), Error> {
   let entry = folder("XDG_CONFIG_HOME", ".config")
      .ok_or_else(|| Error::new("HOME is unset"))?
      .join("autostart/velacord.desktop");
   if mode == Autostart::Disabled {
      return match fs::remove_file(&entry) {
         Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
         removed => removed.map_err(failed(&entry)),
      };
   }
   let launcher = launcher().ok_or_else(|| Error::new("the Velacord launcher is not installed"))?;
   if let Some(folder) = entry.parent() {
      fs::create_dir_all(folder).map_err(failed(folder))?;
   }
   fs::write(&entry, desktop_entry(&launcher)).map_err(failed(&entry))
}

fn desktop_entry(launcher: &Path) -> String {
   let fields = [
      ("Type", "Application".to_owned()),
      ("Name", "Velacord".to_owned()),
      ("Comment", "Discord with Velacord".to_owned()),
      ("Exec", format!("\"{}\"", launcher.display())),
      ("Icon", "discord".to_owned()),
      ("Terminal", "false".to_owned()),
      ("X-GNOME-Autostart-enabled", "true".to_owned()),
   ];
   let mut entry = "[Desktop Entry]\n".to_owned();
   for (name, value) in fields {
      entry.extend([name, "=", &value, "\n"]);
   }
   entry
}

pub const fn claim_links() -> Result<(), Error> {
   Err(Error::Unsupported)
}

pub const fn claim_startup() -> Result<(), Error> {
   Err(Error::Unsupported)
}

pub fn open(target: &str) -> Result<(), Error> {
   tools::leave_running(tools::command("xdg-open", [target]))
}

pub fn alert(title: &str, body: &str) {
   let warned = tools::succeeds("zenity", [
      "--warning",
      "--no-markup",
      "--title",
      title,
      "--text",
      body,
   ])
   .or_else(|| tools::succeeds("kdialog", ["--title", title, "--sorry", body]))
   .or_else(|| {
      tools::succeeds("notify-send", [
         "--app-name=Velacord",
         "--urgency=critical",
         "--",
         title,
         body,
      ])
   });
   if warned.is_none() {
      log::info!("desktop ui: no program here can show the warning");
   }
}

pub fn confirm(title: &str, body: &str) -> bool {
   tools::succeeds("zenity", [
      "--question",
      "--no-markup",
      "--title",
      title,
      "--text",
      body,
   ])
   .or_else(|| tools::succeeds("kdialog", ["--title", title, "--yesno", body]))
   .unwrap_or(false)
}

pub fn pick(pick: &Pick, save_as: Option<&str>) -> Option<PathBuf> {
   let patterns = pick.patterns(" ");
   let mut zenity = vec![
      "--file-selection".to_owned(),
      format!("--title={}", pick.title),
   ];
   let mut kdialog = vec!["--title".to_owned(), pick.title.to_owned()];
   if let Some(name) = save_as {
      zenity.extend(["--save".to_owned(), "--confirm-overwrite".to_owned()]);
      zenity.push(format!("--filename={name}"));
      kdialog.extend(["--getsavefilename".to_owned(), format!("./{name}")]);
   } else {
      kdialog.extend(["--getopenfilename".to_owned(), ".".to_owned()]);
   }
   if !pick.extensions.is_empty() {
      zenity.push(format!("--file-filter={} | {patterns}", pick.label));
   }
   if save_as.is_none() {
      zenity.push("--file-filter=All Files | *".to_owned());
   }
   kdialog.push(format!("{patterns}|{}", pick.label));

   let answer = tools::answer(&mut tools::command("zenity", zenity))
      .or_else(|| tools::answer(&mut tools::command("kdialog", kdialog)))?;
   let path = answer?;
   let path = path.trim_end_matches('\n');
   (!path.is_empty()).then(|| Path::new(OsStr::new(path)).to_owned())
}
