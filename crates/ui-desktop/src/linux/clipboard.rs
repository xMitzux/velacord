use std::{
   env,
   io::{
      self,
      ErrorKind,
      Read as _,
      Write as _,
   },
   process::{
      Command,
      ExitStatus,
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
   let written = usable().any(|Tool { writes, .. }| {
      write_with(tools::command(writes.0, writes.1), text).is_ok_and(|ended| ended.success())
   });
   if written {
      Ok(())
   } else {
      Err(Error::new(
         "copying needs wl-copy, xclip or xsel, and none of them worked",
      ))
   }
}

fn write_with(mut tool: Command, text: &str) -> io::Result<ExitStatus> {
   let mut child = tool.stdin(Stdio::piped()).spawn()?;
   let sent = match child.stdin.take() {
      Some(mut into) => into.write_all(text.as_bytes()),
      None => Err(ErrorKind::BrokenPipe.into()),
   };
   let ended = child.wait()?;
   sent.map(|()| ended)
}

pub fn read() -> Option<String> {
   let mut child = reader()?.stdout(Stdio::piped()).spawn().ok()?;
   let mut from = child.stdout.take()?;
   let (answer, answered) = mpsc::channel();
   crate::run_beside("velacord-clipboard", move || {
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
