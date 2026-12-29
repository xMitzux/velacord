use std::{
   collections::HashMap,
   io::{
      BufRead as _,
      BufReader,
   },
   process::{
      Child,
      Command,
      Stdio,
   },
   sync::{
      Arc,
      LazyLock,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
   },
};

use super::tools;
use crate::{
   Ask,
   NoticePowers,
   Progress,
   notices,
};

const NEEDED: [&str; 3] = ["--action", "--print-id", "--replace-id"];
const SHOW_PROGRESS: [&str; 3] = ["Plasma", "dunst", "swaync"];

#[derive(Clone, Default)]
struct Waiting(Arc<Mutex<Option<Child>>>);

struct Shown {
   number:  u32,
   waiting: Waiting,
}

static SHOWN: LazyLock<Mutex<HashMap<String, Shown>>> = LazyLock::new(Mutex::default);

fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
   lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Waiting {
   fn end(&self, stop: bool) {
      let Some(mut child) = locked(&self.0).take() else {
         return;
      };
      if stop && let Err(err) = child.kill() {
         log::debug!("notifications: {err}");
      }
      if let Err(err) = child.wait() {
         log::debug!("notifications: {err}");
      }
   }
}

fn sender(args: impl IntoIterator<Item = String>, title: &str, body: &str) -> Command {
   let mut send = tools::command("notify-send", ["--app-name=Velacord"]);
   send.args(args).args(["--", title, body]);
   send
}

fn numbered(tag: &str, mut args: Vec<String>, title: &str, body: &str) -> Command {
   args.push("--print-id".to_owned());
   let before = locked(&SHOWN).remove(tag);
   if let Some(before) = before {
      before.waiting.end(true);
      args.push(format!("--replace-id={}", before.number));
   }
   sender(args, title, body)
}

fn remember(tag: &str, number: u32, waiting: Waiting) {
   locked(&SHOWN).insert(tag.to_owned(), Shown { number, waiting });
}

pub fn notify(title: &str, body: &str) {
   if let Err(err) = tools::leave_running(sender([], title, body)) {
      log::debug!("notify: {err}");
   }
}

pub fn caps() -> NoticePowers {
   static CAPS: OnceLock<NoticePowers> = OnceLock::new();
   *CAPS.get_or_init(find_caps)
}

fn find_caps() -> NoticePowers {
   let text = |mut command: Command| tools::answer(&mut command).flatten().unwrap_or_default();
   let help = text(tools::command("notify-send", ["--help"]));
   if !NEEDED.iter().all(|flag| help.contains(flag)) {
      log::info!("notifications: notify-send has no buttons or ids, Velacord's pages show them");
      return NoticePowers::default();
   }
   let ask_server = |question: &str| {
      let method = format!("org.freedesktop.Notifications.{question}");
      text(tools::command("gdbus", [
         "call",
         "--session",
         "--dest=org.freedesktop.Notifications",
         "--object-path=/org/freedesktop/Notifications",
         "--method",
         &method,
      ]))
   };
   let server = ask_server("GetServerInformation");
   let name = server.split('\'').nth(1).unwrap_or_default();
   let caps = NoticePowers {
      actions:  ask_server("GetCapabilities").contains("'actions'"),
      progress: SHOW_PROGRESS.contains(&name),
   };
   log::info!("notifications: {name:?} server, {caps:?}");
   caps
}

pub fn ask(ask: &Ask<'_>) -> bool {
   let buttons = ask
      .buttons
      .iter()
      .map(|(id, label)| format!("--action={id}={label}"));
   let args = buttons.chain(["--expire-time=0".to_owned()]).collect();
   let started = numbered(ask.tag, args, ask.title, ask.body)
      .stdout(Stdio::piped())
      .spawn();
   let Ok(mut child) = started else {
      return false;
   };
   let answers = child.stdout.take();
   let waiting = Waiting(Arc::new(Mutex::new(Some(child))));
   let Some(answers) = answers else {
      waiting.end(true);
      return false;
   };
   let tag = ask.tag.to_owned();
   crate::spawn("velacord-ask", move || {
      let mut lines = BufReader::new(answers).lines().map_while(Result::ok);
      if let Some(number) = lines.next().and_then(|line| line.trim().parse().ok()) {
         remember(&tag, number, waiting.clone());
      }
      for line in lines {
         let button = line.trim();
         if !button.is_empty() {
            notices::pressed(&tag, button);
         }
      }
      waiting.end(false);
   })
   .is_ok()
}

pub fn progress(progress: &Progress<'_>) -> bool {
   let percent = (progress.share_done.clamp(0.0, 1.0) * 100.0).round() as u8;
   let args = vec![
      format!("--hint=int:value:{percent}"),
      "--hint=boolean:transient:true".to_owned(),
   ];
   let mut send = numbered(progress.tag, args, progress.title, progress.status);
   let number = tools::answer(&mut send)
      .flatten()
      .and_then(|text| text.trim().parse().ok());
   if let Some(number) = number {
      remember(progress.tag, number, Waiting::default());
   }
   number.is_some()
}
