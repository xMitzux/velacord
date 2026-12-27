use std::{
   env,
   io::{
      Read as _,
      Write as _,
   },
   process::{
      Command,
      Stdio,
   },
   sync::mpsc,
   time::Duration,
};

use super::tools;
use crate::Error;

const PATIENCE: Duration = Duration::from_millis(400);

struct Tool {
   writes:       (&'static str, &'static [&'static str]),
   reads:        (&'static str, &'static [&'static str]),
   only_wayland: bool,
}

const TOOLS: [Tool; 3] = [
   Tool {
      writes:       ("wl-copy", &[]),
      reads:        ("wl-paste", &["--no-newline", "--type", "text"]),
      only_wayland: true,
   },
   Tool {
      writes:       ("xclip", &["-selection", "clipboard"]),
      reads:        ("xclip", &[
         "-selection",
         "clipboard",
         "-t",
         "UTF8_STRING",
         "-o",
      ]),
      only_wayland: false,
   },
   Tool {
      writes:       ("xsel", &["--clipboard", "--input"]),
      reads:        ("xsel", &["--clipboard", "--output"]),
      only_wayland: false,
   },
];

fn usable() -> impl Iterator<Item = &'static Tool> {
   let wayland = env::var_os("WAYLAND_DISPLAY").is_some();
   TOOLS
      .iter()
      .filter(move |tool| wayland || !tool.only_wayland)
}

fn reader() -> Option<Command> {
   usable()
      .map(|tool| tool.reads)
      .find(|(program, _)| tools::installed(program))
      .map(|(program, args)| tools::command(program, args))
}

pub fn readable() -> bool {
   reader().is_some()
}

pub fn copy(text: &str) -> Result<(), Error> {
   if usable().any(|Tool { writes, .. }| write_with(tools::command(writes.0, writes.1), text)) {
      Ok(())
   } else {
      Err(Error::new(
         "no clipboard tool worked (wl-copy, xclip, xsel)",
      ))
   }
}

fn write_with(mut tool: Command, text: &str) -> bool {
   let Ok(mut child) = tool.stdin(Stdio::piped()).spawn() else {
      return false;
   };
   let sent = child
      .stdin
      .take()
      .is_some_and(|mut into| into.write_all(text.as_bytes()).is_ok());
   child.wait().is_ok_and(|status| status.success()) && sent
}

pub fn read() -> Option<String> {
   let mut child = reader()?.stdout(Stdio::piped()).spawn().ok()?;
   let mut from = child.stdout.take()?;
   let (answer, answered) = mpsc::channel();
   crate::in_background("velacord-clipboard", move || {
      let mut text = String::new();
      let read = from.read_to_string(&mut text).map(|_| text);
      if answer.send(read).is_err() {
         log::info!("desktop ui: the clipboard answered too late");
      }
   });
   let answer = answered.recv_timeout(PATIENCE);
   if answer.is_err()
      && let Err(err) = child.kill()
   {
      log::info!("desktop ui: clipboard reader: {err}");
   }
   let worked = child.wait().is_ok_and(|status| status.success());
   answer.ok()?.ok().filter(|text| worked && !text.is_empty())
}
