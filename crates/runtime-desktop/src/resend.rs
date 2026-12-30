use std::sync::{
   Mutex,
   OnceLock,
};

use phoenix_sigs::locate::resend::{
   self,
   Resend,
};

use crate::{
   detour::function_at,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::locked,
};

type ResendCall = unsafe extern "C" fn(*const usize, *const usize);
type SyncCall = unsafe extern "C" fn(*mut u8, *const usize, bool, bool) -> *mut u8;
type DropCall = unsafe extern "C" fn(*mut u8);

const TAG_FOR_CHANNEL: usize = 0x10;
const CHANNEL_ID: usize = 0x18;
const STATE_SPAN: usize = 0x20;
const SOME: u64 = 1;
const SENT: u32 = u32::MAX;
const FORCED: bool = true;
const DEFERRED: bool = false;
const HANDLE_ARGS: usize = 2;

#[repr(C, align(16))]
struct Answer([u8; 0x100]);

static FOUND: OnceLock<Resend> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

pub fn install(ix: &LazyMap<'_>) {
   let found = located::get("resend::resend", || resend::resend(ix));
   let without = "plugins wait for Discord's next voice and status update";
   let Some(found) = found.or_warn("resend", without) else {
      return;
   };
   if found.voice_handle >= HANDLE_ARGS {
      return log::warn!(
         "resend: the voice state resend takes its client as argument {}",
         found.voice_handle
      );
   }
   FOUND.get_or_init(|| found);
   log::info!(
      "resend: voice state @ {:#x} (state +{:#x}, client in argument {}), presence @ {:#x} (drop \
       @ {:#x})",
      found.voice,
      found.state_in_voice,
      found.voice_handle,
      found.presence,
      found.presence_drop
   );
}

fn word(bytes: &[u8], at: usize) -> u64 {
   bytes
      .get(at..at + 8)
      .and_then(|word| word.try_into().ok())
      .map_or(0, u64::from_le_bytes)
}

fn voice_channel(arc: usize, state: usize) -> Option<u64> {
   let bytes = phoenix_hook::x86::copy_from_process(arc.checked_add(state)?, STATE_SPAN)
      .filter(|bytes| bytes.len() == STATE_SPAN)?;
   let channel = word(&bytes, CHANNEL_ID);
   (word(&bytes, TAG_FOR_CHANNEL) == SOME && channel != 0).then_some(channel)
}

fn account(arc: usize, index: usize) -> String {
   crate::client_commands::user_in(arc)
      .map_or_else(|| format!("account {}", index + 1), |user| user.to_string())
}

pub fn state_in_voice() -> bool {
   let Some(found) = FOUND.get() else {
      log::warn!("resend: the voice state resend is not located");
      return false;
   };
   let resend = function_at::<ResendCall>(found.voice);
   let mut sent = false;
   for (index, arc) in crate::client_commands::live_clients()
      .into_iter()
      .enumerate()
   {
      let Some(channel) = voice_channel(arc, found.state_in_voice) else {
         continue;
      };
      let handle = arc;
      let turn = locked(&TURN);
      unsafe { resend(&raw const handle, &raw const handle) };
      drop(turn);
      log::info!(
         "resend: asked Discord to send {}'s voice state in channel {channel} again",
         account(arc, index)
      );
      sent = true;
   }
   if !sent {
      log::info!("resend: no account is in a voice channel, no voice state sent");
   }
   sent
}

pub fn presence() -> bool {
   let Some(found) = FOUND.get() else {
      log::warn!("resend: the presence resend is not located");
      return false;
   };
   let clients = crate::client_commands::live_clients();
   if clients.is_empty() {
      log::warn!("resend: no account client yet, no presence sent");
      return false;
   }
   let sync = function_at::<SyncCall>(found.presence);
   let forget = function_at::<DropCall>(found.presence_drop);
   let mut sent = false;
   for (index, arc) in clients.into_iter().enumerate() {
      let handle = arc;
      let mut answer = Answer([0; 0x100]);
      let turn = locked(&TURN);
      unsafe { sync(answer.0.as_mut_ptr(), &raw const handle, FORCED, DEFERRED) };
      let tag = answer.0[..4].try_into().map_or(0, u32::from_le_bytes);
      if tag != SENT {
         unsafe { forget(answer.0.as_mut_ptr()) };
      }
      drop(turn);
      if tag == SENT {
         log::info!(
            "resend: Discord sends {}'s presence again, now or after its rate limit",
            account(arc, index)
         );
         sent = true;
      } else {
         log::warn!(
            "resend: {}'s presence wasn't sent ({tag})",
            account(arc, index)
         );
      }
   }
   sent
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_a_joined_channel_counts() {
      let mut client = vec![0_u64; 8];
      let arc = client.as_ptr() as usize;
      assert_eq!(voice_channel(arc, 0x10), None);
      client[4] = SOME;
      assert_eq!(voice_channel(arc, 0x10), None);
      client[5] = 42;
      assert_eq!(voice_channel(arc, 0x10), Some(42));
      client[4] = 0;
      assert_eq!(voice_channel(arc, 0x10), None);
   }
}
