use std::{
   io::Write as _,
   process::{
      Command,
      Stdio,
   },
};

use crate::Error;

pub fn command(program: &str, args: &[&str]) -> Command {
   let mut command = Command::new(program);
   command
      .args(args)
      .env_remove("DYLD_INSERT_LIBRARIES")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null());
   command
}

pub fn leave_running(mut command: Command) -> Result<(), Error> {
   let program = command.get_program().to_string_lossy().into_owned();
   let mut child = command
      .spawn()
      .map_err(|err| Error::new(format!("{program}: {err}")))?;
   crate::in_background("velacord-reap", move || {
      match child.wait() {
         Ok(status) if !status.success() => log::info!("desktop ui: {program} ended with {status}"),
         Ok(_) => {},
         Err(err) => log::info!("desktop ui: {program}: {err}"),
      }
   });
   Ok(())
}

pub fn script_command(line: &str, title: &str, body: &str) -> Command {
   command("/usr/bin/osascript", &[
      "-e",
      "on run argv",
      "-e",
      line,
      "-e",
      "end run",
      "--",
      title,
      body,
   ])
}

pub fn script(line: &str, title: &str, body: &str) -> Option<String> {
   let output = script_command(line, title, body)
      .stdout(Stdio::piped())
      .output()
      .ok()?;
   let answer = String::from_utf8_lossy(&output.stdout);
   output.status.success().then(|| answer.trim().to_owned())
}

pub fn pbcopy(text: &str) -> Result<(), Error> {
   let mut child = command("/usr/bin/pbcopy", &[])
      .stdin(Stdio::piped())
      .spawn()
      .map_err(|err| Error::new(format!("pbcopy: {err}")))?;
   let sent = child
      .stdin
      .take()
      .is_some_and(|mut into| into.write_all(text.as_bytes()).is_ok());
   match child.wait() {
      Ok(status) if status.success() && sent => Ok(()),
      _ => Err(Error::new("pbcopy failed")),
   }
}
