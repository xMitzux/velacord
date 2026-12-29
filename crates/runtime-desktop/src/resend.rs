use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_sigs::locate::resend;

type ResendFn = unsafe extern "C" fn(*const usize, *const usize);
type SyncFn = unsafe extern "C" fn(*mut u8, *const usize, bool, bool) -> *mut u8;
type DropFn = unsafe extern "C" fn(*mut u8);

const CHANNEL_TAG: usize = 0x10;
const CHANNEL_ID: usize = 0x18;
const STATE_SPAN: usize = 0x20;
const SOME: u64 = 1;
const SENT: u32 = u32::MAX;
const FORCED: bool = true;
const DEFERRED: bool = false;
const HANDLE_ARGS: usize = 2;

#[repr(C, align(16))]
struct Answer([u8; 0x100]);

struct Calls {
   voice:         ResendFn,
   voice_state:   usize,
   presence:      SyncFn,
   presence_drop: DropFn,
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

pub fn install(ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("resend::resend", || resend::resend(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("resend: {err}, plugins wait for Discord's next voice and status update");
         return;
      },
   };
   if found.voice_handle >= HANDLE_ARGS {
      log::warn!(
         "resend: the voice state resend takes its client as argument {}",
         found.voice_handle
      );
      return;
   }
   let calls = unsafe {
      Calls {
         voice:         std::mem::transmute::<usize, ResendFn>(found.voice),
         voice_state:   found.voice_state,
         presence:      std::mem::transmute::<usize, SyncFn>(found.presence),
         presence_drop: std::mem::transmute::<usize, DropFn>(found.presence_drop),
      }
   };
   if CALLS.set(calls).is_ok() {
      log::info!(
         "resend: voice state @ {:#x} (state +{:#x}, client in argument {}), presence @ {:#x} \
          (drop @ {:#x})",
         found.voice,
         found.voice_state,
         found.voice_handle,
         found.presence,
         found.presence_drop
      );
   }
}

fn word(bytes: &[u8], at: usize) -> u64 {
   bytes
      .get(at..at + 8)
      .and_then(|word| word.try_into().ok())
      .map_or(0, u64::from_le_bytes)
}

fn voice_channel(arc: usize, state: usize) -> Option<u64> {
   let bytes = phoenix_hook::x86::read_memory(arc.checked_add(state)?, STATE_SPAN)
      .filter(|bytes| bytes.len() == STATE_SPAN)?;
   let channel = word(&bytes, CHANNEL_ID);
   (word(&bytes, CHANNEL_TAG) == SOME && channel != 0).then_some(channel)
}

fn account(arc: usize, index: usize) -> String {
   crate::client_commands::user_in(arc)
      .map_or_else(|| format!("account {}", index + 1), |user| user.to_string())
}

pub fn voice_state() -> bool {
   let Some(calls) = CALLS.get() else {
      log::warn!("resend: the voice state resend is not located");
      return false;
   };
   let mut sent = false;
   for (index, arc) in crate::client_commands::live_clients()
      .into_iter()
      .enumerate()
   {
      let Some(channel) = voice_channel(arc, calls.voice_state) else {
         continue;
      };
      let handle = arc;
      let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
      unsafe { (calls.voice)(&raw const handle, &raw const handle) };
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
   let Some(calls) = CALLS.get() else {
      log::warn!("resend: the presence resend is not located");
      return false;
   };
   let clients = crate::client_commands::live_clients();
   if clients.is_empty() {
      log::warn!("resend: no account client yet, no presence sent");
      return false;
   }
   let mut sent = false;
   for (index, arc) in clients.into_iter().enumerate() {
      let handle = arc;
      let mut answer = Answer([0; 0x100]);
      let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
      unsafe { (calls.presence)(answer.0.as_mut_ptr(), &raw const handle, FORCED, DEFERRED) };
      let tag = answer.0[..4].try_into().map_or(0, u32::from_le_bytes);
      if tag != SENT {
         unsafe { (calls.presence_drop)(answer.0.as_mut_ptr()) };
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
            "resend: Discord did not send {}'s presence ({tag})",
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
