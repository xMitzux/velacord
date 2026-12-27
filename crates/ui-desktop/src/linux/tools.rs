use std::{
   env,
   ffi::OsStr,
   process::{
      Command,
      Stdio,
   },
};

use crate::Error;

pub fn command(program: &str, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Command {
   let mut command = Command::new(program);
   command
      .args(args)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null());
   command
}

pub fn succeeds(program: &str, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Option<bool> {
   command(program, args)
      .status()
      .ok()
      .map(|status| status.success())
}

#[expect(
   clippy::option_option,
   reason = "not started, or started without an answer"
)]
pub fn answer(command: &mut Command) -> Option<Option<String>> {
   let output = command.stdout(Stdio::piped()).output().ok()?;
   Some(
      String::from_utf8(output.stdout)
         .ok()
         .filter(|_| output.status.success()),
   )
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

pub fn installed(program: &str) -> bool {
   env::var_os("PATH")
      .is_some_and(|folders| env::split_paths(&folders).any(|at| at.join(program).is_file()))
}
