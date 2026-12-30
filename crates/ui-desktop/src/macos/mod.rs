mod keys;
mod menu;
mod objc;
mod panels;
mod tools;

use std::{
   env,
   fs,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
   sync::Once,
};

use objc::{
   Id,
   NOTHING,
   Sel,
   class,
   selector,
   string,
   tell,
};
pub use panels::pick;

use crate::{
   Ask,
   Autostart,
   Error,
   NoticePowers,
   Progress,
};

pub const SHORTCUT_FOR_DEVTOOLS: &str = "Cmd+Shift+X";

const APP: &str = "Applications/Velacord.app";
const AGENT: &str = "tools.velacord.launcher";
const PLAIN_TEXT: &str = "public.utf8-plain-text";

fn home() -> Option<PathBuf> {
   env::var_os("HOME").map(PathBuf::from)
}

fn failed(path: &Path) -> impl FnOnce(std::io::Error) -> Error {
   move |err| Error::new(format!("{}: {err}", path.display()))
}

pub fn launcher() -> Option<PathBuf> {
   [
      env::var_os("VELACORD").map(PathBuf::from),
      Some(Path::new("/").join(APP)),
      home().map(|home| home.join(APP)),
   ]
   .into_iter()
   .flatten()
   .find(|app| app.join("Contents/MacOS/velacord").is_file())
}

pub fn open_with_system(mode: Autostart) -> Result<(), Error> {
   let agent = home()
      .ok_or_else(|| Error::new("HOME is empty"))?
      .join(format!("Library/LaunchAgents/{AGENT}.plist"));
   if mode == Autostart::Disabled {
      return match fs::remove_file(&agent) {
         Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
         removed => removed.map_err(failed(&agent)),
      };
   }
   let app = launcher().ok_or_else(|| Error::new("there's no Velacord.app"))?;
   if let Some(folder) = agent.parent() {
      fs::create_dir_all(folder).map_err(failed(folder))?;
   }
   fs::write(&agent, agent_file(&app)).map_err(failed(&agent))
}

fn agent_file(app: &Path) -> String {
   let app = app
      .to_string_lossy()
      .replace('&', "&amp;")
      .replace('<', "&lt;")
      .replace('>', "&gt;");
   format!(
      r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
   <key>Label</key>
   <string>{AGENT}</string>
   <key>RunAtLoad</key>
   <true/>
   <key>ProgramArguments</key>
   <array>
      <string>/usr/bin/open</string>
      <string>-a</string>
      <string>{app}</string>
   </array>
</dict>
</plist>
"#
   )
}

pub const fn own_links() -> Result<(), Error> {
   Err(Error::Unsupported)
}

pub const fn own_startup() -> Result<(), Error> {
   Err(Error::Unsupported)
}

pub fn copy(text: &str) -> Result<(), Error> {
   let pasted = {
      let text = text.to_owned();
      objc::from_main(move || to_pasteboard(&text))
   };
   if pasted == Some(true) {
      Ok(())
   } else {
      tools::pbcopy(text)
   }
}

fn to_pasteboard(text: &str) -> bool {
   unsafe {
      let pasteboard = tell!(class(c"NSPasteboard"), c"generalPasteboard"; Id);
      if pasteboard.is_null() {
         return false;
      }
      tell!(pasteboard, c"clearContents"; isize);
      let (text, kind) = (string(text), string(PLAIN_TEXT));
      !text.is_null() && tell!(pasteboard, c"setString:forType:", text => Id, kind => Id; bool)
   }
}

pub const fn clipboard_text() -> Option<String> {
   None
}

pub const fn reads_clipboard() -> bool {
   false
}

pub fn open(target: &str) -> Result<(), Error> {
   tools::leave_running(tools::command("/usr/bin/open", &["--", target]))
}

pub fn alert(title: &str, body: &str) {
   let line = "display alert (item 1 of argv) message (item 2 of argv) as warning";
   if tools::script(line, title, body).is_none() {
      log::info!("desktop ui: the warning could not be shown");
   }
}

pub fn confirm(title: &str, body: &str) -> bool {
   let line = "return button returned of (display alert (item 1 of argv) message (item 2 of argv) \
               as warning buttons {\"No\", \"Yes\"} default button \"Yes\")";
   tools::script(line, title, body).as_deref() == Some("Yes")
}

pub fn notify(title: &str, body: &str) {
   let line = "display notification (item 2 of argv) with title (item 1 of argv)";
   if let Err(err) = tools::leave_running(tools::script_command(line, title, body)) {
      log::debug!("notify: {err}");
   }
}

pub const fn notify_caps() -> NoticePowers {
   NoticePowers {
      actions:  false,
      progress: false,
   }
}

pub const fn ask(_ask: &Ask<'_>) -> bool {
   false
}

pub const fn progress(_progress: &Progress<'_>) -> bool {
   false
}

pub fn put_in_tray() {
   static STARTED: Once = Once::new();
   STARTED.call_once(|| {
      objc::on_first_thread(menu::start);
      objc::on_first_thread(keys::start);
   });
}

pub fn repaint_windows() {
   objc::on_first_thread(|| {
      let became_key = c"windowDidBecomeKey:";
      unsafe {
         let windows = tell!(objc::app(), c"windows"; Id);
         if windows.is_null() {
            return;
         }
         for at in 0..tell!(windows, c"count"; usize) {
            let window = tell!(windows, c"objectAtIndex:", at => usize; Id);
            if window.is_null() || !tell!(window, c"isVisible"; bool) {
               continue;
            }
            let delegate = tell!(window, c"delegate"; Id);
            let listens = !delegate.is_null()
               && tell!(delegate, c"respondsToSelector:", selector(became_key) => Sel; bool);
            if listens {
               tell!(delegate, became_key, NOTHING => Id; ());
            }
         }
      }
   });
}
