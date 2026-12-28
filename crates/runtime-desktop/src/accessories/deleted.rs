use std::{
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway;
use phoenix_sigs::locate::settings::{
   self,
   DeleteIds,
};

use crate::{
   detour::{
      Original,
      X86_CODE,
      guarded,
   },
   located::{
      self,
      LazyIndex,
   },
};

const MOST_DELETES: usize = 2;
const ARGUMENTS: usize = 9;

type Arguments = [u64; ARGUMENTS];
type Delete = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u64;

static DELETES: [Original<Delete>; MOST_DELETES] = [const { Original::new() }; MOST_DELETES];
static IDS: OnceLock<DeleteIds> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let Some(handler) = gateway::original_handler("MESSAGE_DELETE") else {
      log::warn!(
         "desktop accessories: MESSAGE_DELETE handler not found, skipping optimistic delete hook"
      );
      return;
   };
   let found = located::get("settings::optimistic_delete", || {
      let handler = ix.func(handler)?;
      settings::optimistic_delete(ix, handler)
   });
   let (deletes, ids) = match found.map(|found| found.hooked(X86_CODE)) {
      Ok(Some(hooked)) => hooked,
      Ok(None) => {
         log::info!(
            "desktop accessories: no same-client optimistic delete outside ephemeral dismissals"
         );
         return;
      },
      Err(err) => {
         log::warn!("desktop accessories: {err}, skipping optimistic delete hook");
         return;
      },
   };
   if !fits(ids) {
      log::warn!(
         "desktop accessories: delete ids past argument {ARGUMENTS}, skipping optimistic delete"
      );
      return;
   }
   let ids = *IDS.get_or_init(|| ids);
   let detours: [Delete; MOST_DELETES] = [delete::<0>, delete::<1>];
   for ((original, detour), at) in DELETES.iter().zip(detours).zip(deletes) {
      if unsafe { hook(image, original, at, detour, ids) } {
         log::info!("desktop accessories: hooked same-client optimistic delete @ {at:#x}");
      }
   }
}

#[cfg_attr(
   not(arm64_desktop),
   expect(
      unused_variables,
      reason = "only arm64 returns through a pointer of its own"
   )
)]
unsafe fn hook(
   image: &Image<'static>,
   original: &Original<Delete>,
   at: usize,
   detour: Delete,
   ids: DeleteIds,
) -> bool {
   const WHAT: &str = "desktop accessories: optimistic delete hook failed";

   #[cfg(arm64_desktop)]
   if matches!(ids, DeleteIds::Args { sret: true, .. }) {
      return unsafe { original.at_full_builder(image, at, detour, WHAT) };
   }
   unsafe { original.at_entry(image, at, detour, WHAT) }
}

fn fits(ids: DeleteIds) -> bool {
   match ids {
      DeleteIds::Args {
         channel, message, ..
      } => usize::from(channel.max(message)) < ARGUMENTS,
      DeleteIds::Array | DeleteIds::NoMessage => true,
   }
}

unsafe fn ids_in(ids: DeleteIds, arguments: &Arguments) -> Option<[u64; 2]> {
   let id_at = |address: u64| {
      let id = address as *const u64;
      let id = (!id.is_null()).then(|| unsafe { id.read_unaligned() });
      id.filter(|&id| id != 0)
   };
   let [channel, message] = match ids {
      DeleteIds::Array => {
         let both = arguments[1] as *const [u64; 2];
         (!both.is_null()).then(|| unsafe { both.read_unaligned() })?
      },
      DeleteIds::Args {
         channel, message, ..
      } => [channel, message].map(|at| arguments[usize::from(at)]),
      DeleteIds::NoMessage => return None,
   };
   Some([id_at(channel)?, id_at(message)?])
}

fn without_message(ids: DeleteIds, mut arguments: Arguments) -> Option<Arguments> {
   static NO_MESSAGE: u64 = u64::MAX;

   let DeleteIds::Args {
      message,
      sret: true,
      ..
   } = ids
   else {
      return None;
   };
   arguments[usize::from(message)] = ptr::from_ref(&NO_MESSAGE).expose_provenance() as u64;
   Some(arguments)
}

unsafe extern "C" fn delete<const N: usize>(
   a0: u64,
   a1: u64,
   a2: u64,
   a3: u64,
   a4: u64,
   a5: u64,
   a6: u64,
   a7: u64,
   a8: u64,
) -> u64 {
   let ids = *IDS.wait();
   let mut arguments = [a0, a1, a2, a3, a4, a5, a6, a7, a8];
   let stays = |[channel, message]: [u64; 2]| {
      guarded(|| gateway::check_optimistic_delete(channel, message)).unwrap_or(false)
   };
   if unsafe { ids_in(ids, &arguments) }.is_some_and(stays) {
      match without_message(ids, arguments) {
         Some(changed) => arguments = changed,
         None => return 0,
      }
   }
   let [a0, a1, a2, a3, a4, a5, a6, a7, a8] = arguments;
   unsafe { DELETES[N].function()(a0, a1, a2, a3, a4, a5, a6, a7, a8) }
}

#[cfg(test)]
mod tests {
   use super::*;

   const fn arguments(channel: u8, message: u8, sret: bool) -> DeleteIds {
      DeleteIds::Args {
         channel,
         message,
         sret,
      }
   }

   fn address<T>(value: &T) -> u64 {
      ptr::from_ref(value).expose_provenance() as u64
   }

   #[test]
   fn both_ids_are_read_where_discord_keeps_them() {
      let (channel, message, none) = (7_u64, 8_u64, 0_u64);
      let mut given = [0; ARGUMENTS];
      given[2] = address(&channel);
      given[8] = address(&message);
      let read = |ids, given: &Arguments| unsafe { ids_in(ids, given) };
      assert_eq!(read(arguments(2, 8, false), &given), Some([7, 8]));
      assert_eq!(read(arguments(8, 2, true), &given), Some([8, 7]));
      assert_eq!(read(arguments(2, 3, false), &given), None);
      assert_eq!(read(DeleteIds::Array, &given), None);
      assert_eq!(read(DeleteIds::NoMessage, &given), None);
      given[3] = address(&none);
      assert_eq!(read(arguments(2, 3, false), &given), None);
      let both = [address(&channel), address(&message)];
      given[1] = address(&both);
      assert_eq!(read(DeleteIds::Array, &given), Some([7, 8]));
   }

   #[test]
   fn a_kept_message_is_taken_out_of_the_call() {
      let given = [1, 2, 3, 4, 5, 6, 7, 8, 9];
      let changed = without_message(arguments(2, 4, true), given).unwrap();
      assert_eq!(unsafe { (changed[4] as *const u64).read() }, u64::MAX);
      assert_eq!(changed[..4], given[..4]);
      assert_eq!(changed[5..], given[5..]);
      assert_eq!(without_message(arguments(2, 4, false), given), None);
      assert_eq!(without_message(DeleteIds::Array, given), None);
   }

   #[test]
   fn ids_behind_the_last_argument_are_refused() {
      assert!(fits(arguments(8, 0, false)));
      assert!(!fits(arguments(0, 9, false)));
      assert!(fits(DeleteIds::Array));
   }
}
