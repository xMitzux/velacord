use std::{
   ffi::OsStr,
   process::{
      Command,
      Stdio,
   },
};

pub fn quiet(program: impl AsRef<OsStr>) -> Command {
   const LOADED_INTO_DISCORD: [&str; 2] = ["LD_PRELOAD", "DYLD_INSERT_LIBRARIES"];

   let mut command = Command::new(program);
   for variable in LOADED_INTO_DISCORD {
      command.env_remove(variable);
   }
   command.stdin(Stdio::null());
   command.stdout(Stdio::null()).stderr(Stdio::null());
   command
}
