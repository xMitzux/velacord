use std::{
   collections::HashMap,
   env,
   io::{
      BufRead as _,
      BufReader,
      Read as _,
      Write as _,
   },
   path::PathBuf,
   process::{
      Child,
      Command,
      Stdio,
   },
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      Once,
      OnceLock,
      PoisonError,
      mpsc,
   },
   thread,
   time::Duration,
};

use crate::{
   Ask,
   Autostart,
   DesktopHost,
   Error,
   NotifyCaps,
   Pick,
   Progress,
   TrayAction,
};

const PROGRESS_SERVERS: [&str; 3] = ["Plasma", "dunst", "swaync"];

const CLIPBOARD_WAIT: Duration = Duration::from_millis(400);

struct Shown {
   id:      u32,
   waiting: Option<Arc<Mutex<Option<Child>>>>,
}

static SHOWN: Mutex<Option<HashMap<String, Shown>>> = Mutex::new(None);

fn shown() -> MutexGuard<'static, Option<HashMap<String, Shown>>> {
   SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn replace(tag: &str) -> Option<u32> {
   let shown = shown().as_mut()?.remove(tag)?;
   if let Some(waiting) = shown.waiting
      && let Some(mut child) = waiting
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .take()
   {
      let _ = child.kill();
      let _ = child.wait();
   }
   Some(shown.id)
}

fn remember(tag: &str, id: u32, waiting: Option<Arc<Mutex<Option<Child>>>>) {
   shown()
      .get_or_insert_with(HashMap::new)
      .insert(tag.to_owned(), Shown { id, waiting });
}

fn notify_caps() -> NotifyCaps {
   static CAPS: OnceLock<NotifyCaps> = OnceLock::new();
   *CAPS.get_or_init(|| {
      let output = |command: &mut Command| {
         command
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
      };
      let help = output(Command::new("notify-send").arg("--help")).unwrap_or_default();
      if !["--action", "--print-id", "--replace-id"]
         .iter()
         .all(|flag| help.contains(flag))
      {
         log::info!("notifications: notify-send has no buttons or ids, Velacord's pages show them");
         return NotifyCaps::default();
      }
      let call = |method: &str| {
         output(Command::new("gdbus").args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            &format!("org.freedesktop.Notifications.{method}"),
         ]))
         .unwrap_or_default()
      };
      let listed = call("GetCapabilities");
      let server = call("GetServerInformation");
      let name = server
         .trim_start_matches(['(', '\''])
         .split('\'')
         .next()
         .unwrap_or_default();
      let caps = NotifyCaps {
         actions:  listed.contains("'actions'"),
         progress: PROGRESS_SERVERS.contains(&name),
      };
      log::info!("notifications: {name:?} server, {caps:?}");
      caps
   })
}

fn notify_send(tag: &str, flags: Vec<String>, title: &str, body: &str) -> Command {
   let mut send = Command::new("notify-send");
   send.args(["--app-name=Velacord", "--print-id"]).args(flags);
   if let Some(id) = replace(tag) {
      send.arg(format!("--replace-id={id}"));
   }
   send.args(["--", title, body]);
   send
}

fn ask(ask: &Ask<'_>) -> bool {
   let mut flags = vec!["--expire-time=0".to_owned()];
   flags.extend(
      ask.buttons
         .iter()
         .map(|(id, label)| format!("--action={id}={label}")),
   );
   let Ok(mut child) = notify_send(ask.tag, flags, ask.title, ask.body)
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
   else {
      return false;
   };
   let Some(stdout) = child.stdout.take() else {
      let _ = child.kill();
      let _ = child.wait();
      return false;
   };
   let waiting = Arc::new(Mutex::new(Some(child)));
   let tag = ask.tag.to_owned();
   let held = Arc::clone(&waiting);
   thread::Builder::new()
      .name("velacord-ask".to_owned())
      .spawn(move || {
         let mut lines = BufReader::new(stdout).lines().map_while(Result::ok);
         if let Some(id) = lines.next().and_then(|line| line.trim().parse().ok()) {
            remember(&tag, id, Some(Arc::clone(&held)));
         }
         for line in lines {
            let button = line.trim();
            if !button.is_empty() {
               crate::pressed(&tag, button);
            }
         }
         let child = held.lock().unwrap_or_else(PoisonError::into_inner).take();
         if let Some(mut child) = child {
            let _ = child.wait();
         }
      })
      .is_ok()
}

fn progress(progress: &Progress<'_>) -> bool {
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "a percentage, clamped to 0..=100"
   )]
   let percent = (progress.fraction.clamp(0.0, 1.0) * 100.0).round() as u8;
   let flags = vec![
      format!("--hint=int:value:{percent}"),
      "--hint=boolean:transient:true".to_owned(),
   ];
   let Ok(output) = notify_send(progress.tag, flags, progress.title, progress.status)
      .stdin(Stdio::null())
      .stderr(Stdio::null())
      .output()
   else {
      return false;
   };
   let id = String::from_utf8_lossy(&output.stdout).trim().parse().ok();
   if let Some(id) = id {
      remember(progress.tag, id, None);
   }
   output.status.success() && id.is_some()
}

const TRAY_PY: &str = r#"
import sys, gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib
try:
    gi.require_version("AyatanaAppIndicator3", "0.1")
    from gi.repository import AyatanaAppIndicator3 as AI
except (ValueError, ImportError):
    gi.require_version("AppIndicator3", "0.1")
    from gi.repository import AppIndicator3 as AI
tray = AI.Indicator.new("velacord", sys.argv[1], AI.IndicatorCategory.APPLICATION_STATUS)
tray.set_title("Velacord")
menu = Gtk.Menu()
for at, label in enumerate(sys.argv[2:]):
    item = Gtk.MenuItem(label=label) if label else Gtk.SeparatorMenuItem()
    if label:
        item.connect("activate", lambda _, at=at: print(at, flush=True))
    menu.append(item)
menu.show_all()
tray.set_menu(menu)
tray.set_status(AI.IndicatorStatus.ACTIVE)
GLib.io_add_watch(0, GLib.IO_IN | GLib.IO_HUP | GLib.IO_ERR, lambda *_: Gtk.main_quit())
Gtk.main()
"#;

fn pipe_to(mut command: Command, text: &str) -> bool {
   let Ok(mut child) = command
      .stdin(Stdio::piped())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn()
   else {
      return false;
   };
   let written = child
      .stdin
      .take()
      .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
   child.wait().is_ok_and(|status| status.success()) && written
}

fn installed(program: &str) -> bool {
   env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

fn clipboard_readers() -> Vec<Command> {
   let mut readers = Vec::with_capacity(3);
   if env::var_os("WAYLAND_DISPLAY").is_some() {
      readers.push(("wl-paste", ["--no-newline", "--type", "text"].as_slice()));
   }
   readers.push(("xclip", &["-selection", "clipboard", "-t", "UTF8_STRING", "-o"]));
   readers.push(("xsel", &["--clipboard", "--output"]));
   readers
      .into_iter()
      .filter(|(program, _)| installed(program))
      .map(|(program, args)| {
         let mut reader = Command::new(program);
         reader.args(args);
         reader
      })
      .collect()
}

fn read_from(mut command: Command) -> Option<String> {
   let mut child = command
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
      .ok()?;
   let mut out = child.stdout.take()?;
   let (sender, receiver) = mpsc::channel();
   thread::Builder::new()
      .name("velacord-clipboard".to_owned())
      .spawn(move || {
         let mut text = Vec::new();
         let read = out.read_to_end(&mut text).is_ok();
         if sender.send(read.then_some(text)).is_err() {
            log::info!("desktop ui: the clipboard answered too late");
         }
      })
      .ok()?;
   let text = receiver.recv_timeout(CLIPBOARD_WAIT).ok().flatten();
   if text.is_none()
      && let Err(err) = child.kill()
   {
      log::info!("desktop ui: clipboard reader: {err}");
   }
   let done = child.wait().is_ok_and(|status| status.success());
   String::from_utf8(text?).ok().filter(|text| done && !text.is_empty())
}

fn spawn_reaped(command: &mut Command) -> Result<(), Error> {
   let mut child = command.spawn().map_err(|err| {
      Error::Platform {
         message: format!("{}: {err}", command.get_program().display()),
      }
   })?;
   let _ = thread::Builder::new()
      .name("velacord-reap".to_owned())
      .spawn(move || child.wait());
   Ok(())
}

fn dialog(program: &str, args: &[&str]) -> Option<bool> {
   Command::new(program)
      .args(args)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .ok()
      .map(|status| status.success())
}

fn data_home() -> Option<PathBuf> {
   env::var_os("XDG_DATA_HOME")
      .filter(|dir| !dir.is_empty())
      .map(PathBuf::from)
      .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
}

fn autostart_entry() -> Option<PathBuf> {
   env::var_os("XDG_CONFIG_HOME")
      .filter(|dir| !dir.is_empty())
      .map(PathBuf::from)
      .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
      .map(|config| config.join("autostart/velacord.desktop"))
}

const fn platform(message: String) -> Error {
   Error::Platform { message }
}

pub struct Host;

fn answered(dialogs: [Command; 2]) -> Option<PathBuf> {
   let output = dialogs
      .into_iter()
      .find_map(|mut dialog| dialog.stderr(Stdio::null()).output().ok())?;
   let path = String::from_utf8(output.stdout).ok()?;
   let path = path.trim_end_matches('\n');
   (output.status.success() && !path.is_empty()).then(|| PathBuf::from(path))
}

impl DesktopHost for Host {
   fn alert(title: &str, body: &str) {
      let shown = dialog("zenity", &[
         "--warning",
         "--no-markup",
         "--title",
         title,
         "--text",
         body,
      ])
      .or_else(|| dialog("kdialog", &["--title", title, "--sorry", body]));
      if shown.is_none() {
         let _ = dialog("notify-send", &[
            "--app-name=Velacord",
            "--urgency=critical",
            "--",
            title,
            body,
         ]);
      }
   }

   fn confirm(title: &str, body: &str) -> bool {
      dialog("zenity", &[
         "--question",
         "--no-markup",
         "--title",
         title,
         "--text",
         body,
      ])
      .or_else(|| dialog("kdialog", &["--title", title, "--yesno", body]))
      .unwrap_or(false)
   }

   fn launcher() -> Option<PathBuf> {
      env::var_os("VELACORD")
         .map(PathBuf::from)
         .into_iter()
         .chain(data_home().map(|home| home.join("velacord/velacord")))
         .find(|launcher| launcher.is_file())
   }

   fn set_autostart(mode: Autostart) -> Result<(), Error> {
      let entry = autostart_entry().ok_or_else(|| platform("HOME is unset".to_owned()))?;
      if mode == Autostart::Disabled {
         return match std::fs::remove_file(&entry) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
               Err(platform(format!("{}: {err}", entry.display())))
            },
            _ => Ok(()),
         };
      }
      let launcher = Self::launcher()
         .ok_or_else(|| platform("the Velacord launcher is not installed".to_owned()))?;
      let text = format!(
         "[Desktop Entry]\nType=Application\nName=Velacord\nComment=Discord with \
          Velacord\nExec=\"{}\"\nIcon=discord\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
         launcher.display()
      );
      if let Some(dir) = entry.parent() {
         std::fs::create_dir_all(dir)
            .map_err(|err| platform(format!("{}: {err}", dir.display())))?;
      }
      std::fs::write(&entry, text).map_err(|err| platform(format!("{}: {err}", entry.display())))
   }

   fn copy(text: &str) -> Result<(), Error> {
      let wayland = env::var_os("WAYLAND_DISPLAY").is_some();
      let mut tools = Vec::with_capacity(3);
      if wayland {
         tools.push(Command::new("wl-copy"));
      }
      let mut xclip = Command::new("xclip");
      xclip.args(["-selection", "clipboard"]);
      let mut xsel = Command::new("xsel");
      xsel.args(["--clipboard", "--input"]);
      tools.extend([xclip, xsel]);
      if tools.into_iter().any(|tool| pipe_to(tool, text)) {
         return Ok(());
      }
      Err(Error::Platform {
         message: "no clipboard tool worked (wl-copy, xclip, xsel)".to_owned(),
      })
   }

   fn clipboard_text() -> Option<String> {
      clipboard_readers().into_iter().next().and_then(read_from)
   }

   fn reads_clipboard() -> bool {
      !clipboard_readers().is_empty()
   }

   fn open(target: &str) -> Result<(), Error> {
      spawn_reaped(Command::new("xdg-open").arg(target))
   }

   fn pick_path(pick: &Pick) -> Option<PathBuf> {
      let patterns = pick.patterns().join(" ");
      let mut zenity = Command::new("zenity");
      zenity.args([
         "--file-selection".to_owned(),
         format!("--title={}", pick.title),
      ]);
      if !pick.extensions.is_empty() {
         zenity.arg(format!("--file-filter={} | {patterns}", pick.label));
      }
      zenity.arg("--file-filter=All Files | *");
      let mut kdialog = Command::new("kdialog");
      kdialog.args([
         "--title",
         pick.title,
         "--getopenfilename",
         ".",
         &format!("{patterns}|{}", pick.label),
      ]);
      answered([zenity, kdialog])
   }

   fn save_path(pick: &Pick, name: &str) -> Option<PathBuf> {
      let patterns = pick.patterns().join(" ");
      let mut zenity = Command::new("zenity");
      zenity.args([
         "--file-selection".to_owned(),
         "--save".to_owned(),
         "--confirm-overwrite".to_owned(),
         format!("--title={}", pick.title),
         format!("--filename={name}"),
         format!("--file-filter={} | {patterns}", pick.label),
      ]);
      let mut kdialog = Command::new("kdialog");
      kdialog.args([
         "--title",
         pick.title,
         "--getsavefilename",
         &format!("./{name}"),
         &format!("{patterns}|{}", pick.label),
      ]);
      answered([zenity, kdialog])
   }

   fn notify(title: &str, body: &str) {
      let mut send = Command::new("notify-send");
      send.args(["--app-name=Velacord", "--", title, body]);
      if let Err(err) = spawn_reaped(&mut send) {
         log::debug!("notify: {err}");
      }
   }

   fn notify_caps() -> NotifyCaps {
      notify_caps()
   }

   fn ask(ask: &Ask<'_>) -> bool {
      self::ask(ask)
   }

   fn progress(progress: &Progress<'_>) -> bool {
      self::progress(progress)
   }

   fn start_tray() {
      static STARTED: Once = Once::new();
      STARTED.call_once(|| {
         if let Err(err) = start_indicator() {
            log::info!("tray: {err}, press Ctrl+Shift+X in Discord for Velacord DevTools");
         }
      });
   }
}

fn icon() -> String {
   env::current_exe()
      .ok()
      .and_then(|exe| {
         Some(
            exe.parent()?
               .parent()?
               .join("share/icons/hicolor/64x64/apps"),
         )
      })
      .map(|dir| dir.join("com.discord.libdiscord.png"))
      .filter(|png| png.is_file())
      .map_or_else(
         || "com.discord.libdiscord".to_owned(),
         |png| png.to_string_lossy().into_owned(),
      )
}

fn start_indicator() -> Result<(), Error> {
   let mut python = Command::new("python3");
   python
      .args(["-I", "-c", TRAY_PY])
      .arg(icon())
      .args(TrayAction::MENU.map(|entry| entry.map_or("", TrayAction::label)))
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::null());
   let mut child = python.spawn().map_err(|err| {
      Error::Platform {
         message: format!("python3 for the tray: {err}"),
      }
   })?;
   let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
      return Err(Error::Platform {
         message: "tray pipes missing".to_owned(),
      });
   };
   thread::Builder::new()
      .name("velacord-tray".to_owned())
      .spawn(move || {
         for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(action) = line
               .trim()
               .parse::<usize>()
               .ok()
               .and_then(|at| TrayAction::MENU.get(at).copied().flatten())
            {
               action.run();
            }
         }
         drop(stdin);
         if child.wait().is_ok_and(|status| !status.success()) {
            log::info!(
               "tray: needs python3 with GTK 3 and AppIndicator bindings; press Ctrl+Shift+X in \
                Discord for Velacord DevTools"
            );
         }
      })
      .map(drop)
      .map_err(|err| {
         Error::Platform {
            message: format!("tray thread: {err}"),
         }
      })
}
