use std::fmt::Arguments;

use log::{
   Level,
   LevelFilter,
   Log,
   Metadata,
   Record,
};
use phoenix_runtime::console::Twofold;

const SHOWN: LevelFilter = LevelFilter::Info;

struct Journal;

impl Log for Journal {
   fn enabled(&self, about: &Metadata<'_>) -> bool {
      about.level() <= SHOWN
   }

   fn log(&self, entry: &Record<'_>) {
      if self.enabled(entry.metadata()) {
         put(entry.level(), *entry.args());
      }
   }

   fn flush(&self) {}
}

pub fn open() {
   if log::set_logger(&Twofold(Journal)).is_ok() {
      log::set_max_level(SHOWN);
   }
   #[cfg(target_vendor = "apple")]
   std::panic::set_hook(Box::new(|panic| log::error!("{panic}")));
}

#[cfg(not(target_vendor = "apple"))]
fn put(level: Level, text: Arguments<'_>) {
   use std::io::Write as _;

   let line = format!("[phoenix {level}] {text}\n");
   let _ = std::io::stderr().write_all(line.as_bytes());
}

#[cfg(target_vendor = "apple")]
fn put(level: Level, text: Arguments<'_>) {
   let urgency = match level {
      Level::Error => libc::LOG_ERR,
      Level::Warn => libc::LOG_WARNING,
      Level::Info | Level::Debug | Level::Trace => libc::LOG_NOTICE,
   };
   let mut line = format!("phoenix: {text}").into_bytes();
   line.retain(|byte| *byte != 0);
   line.push(0);
   unsafe { libc::syslog(urgency, c"%s".as_ptr(), line.as_ptr()) };
}
