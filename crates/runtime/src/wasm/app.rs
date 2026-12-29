use std::time::{
   SystemTime,
   UNIX_EPOCH,
};

use wasmtime::component::{
   Accessor,
   HasSelf,
};

use super::{
   Guest,
   bindings::velacord::api::app::{
      Host,
      HostWithStore,
      Level,
      Os,
      SlowMoment,
      SlowPart,
   },
   session::exec,
   ui::wait,
};
use crate::delays::{
   self,
   Step,
};

const SYSTEM: Os = if cfg!(target_os = "macos") {
   Os::Macos
} else if cfg!(target_os = "windows") {
   Os::Windows
} else {
   Os::Linux
};

impl Host for Guest {
   fn me(&mut self) -> Option<u64> {
      crate::account::current_user()
   }

   fn clock(&mut self) -> u64 {
      let since = SystemTime::now()
         .duration_since(UNIX_EPOCH)
         .unwrap_or_default();
      since.as_millis().try_into().unwrap_or(u64::MAX)
   }

   fn utc_offset(&mut self, at: u64) -> Option<i32> {
      crate::markup::utc_offset(at)
   }

   fn log(&mut self, level: Level, line: String) {
      let level = match level {
         Level::Error => log::Level::Error,
         Level::Warn => log::Level::Warn,
         Level::Info => log::Level::Info,
         Level::Debug => log::Level::Debug,
      };
      log::log!(level, "[{}] {line}", self.plugin.name);
   }

   fn later(&mut self, tag: u32, about: u64) {
      if let Some(session) = self.session.upgrade() {
         session.run(Box::new(move |accessor, exports| {
            Box::pin(async move { exports.plugin.call_later(accessor, tag, about).await })
         }));
      }
   }

   fn system(&mut self) -> Os {
      SYSTEM
   }

   fn version(&mut self) -> String {
      crate::update::VERSION.to_owned()
   }

   fn slow_moments(&mut self) -> Vec<SlowMoment> {
      let recent = delays::recent().into_iter().map(|delay| {
         SlowMoment {
            plugin:  crate::display::display_name(&delay.plugin),
            part:    match delay.step {
               Step::Sending => SlowPart::Sending,
               Step::Loading => SlowPart::Starting,
            },
            took_ms: delay.ms,
            at:      delay.at,
         }
      });
      recent.collect()
   }
}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn sleep(_: &Accessor<T, Self>, ms: u32) {
      if let Some(exec) = exec()
         && exec.sleep(wait(ms)).await.is_err()
      {
         log::debug!("wasm: a sleep ended early");
      }
   }
}
