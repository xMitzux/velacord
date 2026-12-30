use std::sync::Mutex;

use crate::wasm::{
   bindings::velacord::api::base::Spot,
   lock,
};

#[derive(Clone, Copy)]
struct Seen {
   channel: u64,
   guild:   u64,
}

static LAST: Mutex<Option<Seen>> = Mutex::new(None);

pub(crate) fn here() -> Spot {
   let shown = crate::platform()
      .map(crate::Platform::here)
      .unwrap_or_default();
   let id = |text: Option<String>| text?.parse().ok();
   Spot {
      channel: id(shown.channel),
      guild:   id(shown.guild),
   }
}

pub(crate) fn of(channel: Option<u64>) -> Spot {
   Spot {
      channel,
      guild: channel.and_then(server_behind),
   }
}

fn server_behind(channel: u64) -> Option<u64> {
   let last = *lock(&LAST);
   match last {
      Some(seen) if seen.channel == channel => Some(seen.guild),
      _ => {
         let files = crate::state()?.folder_for_files();
         let guild = crate::store::server_of_channel(&files, channel)?;
         *lock(&LAST) = Some(Seen { channel, guild });
         Some(guild)
      },
   }
}
