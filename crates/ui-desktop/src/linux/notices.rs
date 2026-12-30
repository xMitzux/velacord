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
const PROGRESS_SHOWN: [&str; 3] = ["Plasma", "dunst", "swaync"];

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

fn numbered(tag: &str) -> Command {
   let mut send = tools::command("notify-send", ["--app-name=Velacord", "--print-id"]);
   let before = locked(&SHOWN).remove(tag);
   if let Some(before) = before {
      before.waiting.end(true);
      send.arg(format!("--replace-id={}", before.number));
   }
   send
}

fn remember(tag: &str, printed: &str, waiting: Waiting) -> bool {
   let number = printed.trim().parse();
   if let Ok(number) = number {
      locked(&SHOWN).insert(tag.to_owned(), Shown { number, waiting });
   }
   number.is_ok()
}

pub fn notify(title: &str, body: &str) {
   let send = tools::command("notify-send", ["--app-name=Velacord", "--", title, body]);
   if let Err(err) = tools::leave_running(send) {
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
      log::info!(
         "notices: notify-send knows no buttons and no ids, so Velacord shows those itself"
      );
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
      progress: PROGRESS_SHOWN.contains(&name),
   };
   log::info!("notifications: {name:?} shows them, it can {caps:?}");
   caps
}

pub fn ask(ask: &Ask<'_>) -> bool {
   let mut send = numbered(ask.tag);
   for (id, label) in ask.buttons {
      send.arg(format!("--action={id}={label}"));
   }
   send.args(["--expire-time=0", "--", ask.title, ask.body]);
   let Ok(mut child) = send.stdout(Stdio::piped()).spawn() else {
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
      if let Some(number) = lines.next() {
         remember(&tag, &number, waiting.clone());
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
   let mut send = numbered(progress.tag);
   send.args([
      &format!("--hint=int:value:{percent}"),
      "--hint=boolean:transient:true",
      "--",
      progress.title,
      progress.status,
   ]);
   tools::answer(&mut send)
      .flatten()
      .is_some_and(|number| remember(progress.tag, &number, Waiting::default()))
}
