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
   bindings::velacord::plugin::{
      host::{
         self,
         Delay,
         Held,
      },
      log::{
         self as written,
         Level,
      },
      types::{
         self,
         Platform,
      },
   },
   session::exec,
   ui::wait,
};
use crate::delays::{
   self,
   Step,
};

impl types::Host for Guest {}

const RUNNING_ON: Platform = if cfg!(target_os = "macos") {
   Platform::Macos
} else if cfg!(target_os = "windows") {
   Platform::Windows
} else {
   Platform::Linux
};

impl host::Host for Guest {
   fn running_on(&mut self) -> Platform {
      RUNNING_ON
   }

   fn velacord_version(&mut self) -> String {
      crate::update::VERSION.to_owned()
   }

   fn current_user(&mut self) -> Option<u64> {
      crate::account::current_user()
   }

   fn now(&mut self) -> u64 {
      let since = SystemTime::now()
         .duration_since(UNIX_EPOCH)
         .unwrap_or_default();
      since.as_millis().try_into().unwrap_or(u64::MAX)
   }

   fn local_offset(&mut self, at: u64) -> Option<i32> {
      crate::markup::utc_offset(at)
   }

   fn delays(&mut self) -> Vec<Delay> {
      let recent = delays::recent().into_iter().map(|delay| {
         Delay {
            plugin: crate::display::display_name(&delay.plugin),
            held:   match delay.step {
               Step::Sending => Held::Sending,
               Step::Loading => Held::Loading,
            },
            at:     delay.at,
            ms:     delay.ms,
         }
      });
      recent.collect()
   }

   fn defer(&mut self, tag: u32, id: u64) {
      if let Some(session) = self.session.upgrade() {
         session.run(Box::new(move |accessor, exports| {
            Box::pin(async move { exports.lifecycle.call_deferred(accessor, tag, id).await })
         }));
      }
   }
}

impl<T: Send> host::HostWithStore<T> for HasSelf<Guest> {
   async fn sleep(_: &Accessor<T, Self>, ms: u32) {
      if let Some(exec) = exec()
         && exec.sleep(wait(ms)).await.is_err()
      {
         log::debug!("wasm: a sleep ended early");
      }
   }
}

impl written::Host for Guest {
   fn write(&mut self, level: Level, text: String) {
      let level = match level {
         Level::Error => log::Level::Error,
         Level::Warn => log::Level::Warn,
         Level::Info => log::Level::Info,
         Level::Debug => log::Level::Debug,
      };
      log::log!(level, "[{}] {text}", self.plugin.name);
   }
}
