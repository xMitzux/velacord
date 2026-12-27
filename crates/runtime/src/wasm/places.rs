use std::sync::Mutex;

use crate::wasm::{
   bindings::velacord::plugin::types::Place,
   lock,
};

#[derive(Clone, Copy)]
struct Seen {
   channel: u64,
   guild:   u64,
}

static LAST: Mutex<Option<Seen>> = Mutex::new(None);

pub(crate) fn here() -> Place {
   let shown = crate::platform()
      .map(crate::Platform::here)
      .unwrap_or_default();
   let id = |text: Option<String>| text?.parse().ok();
   Place {
      channel: id(shown.channel),
      guild:   id(shown.guild),
   }
}

pub(crate) fn of(channel: Option<u64>) -> Place {
   Place {
      channel,
      guild: channel.and_then(guild_of),
   }
}

fn guild_of(channel: u64) -> Option<u64> {
   let last = *lock(&LAST);
   match last {
      Some(seen) if seen.channel == channel => Some(seen.guild),
      _ => {
         let files = crate::state()?.files_dir();
         let guild = crate::store::channel_guild(&files, channel)?;
         *lock(&LAST) = Some(Seen { channel, guild });
         Some(guild)
      },
   }
}
