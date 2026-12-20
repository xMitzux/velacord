use std::sync::{
   Arc,
   LazyLock,
   PoisonError,
   RwLock,
};

use crate::cache::BoundedCache;

const MAX_MESSAGES: usize = 512;

type Seen = (usize, Option<Arc<str>>);

static LIVE: LazyLock<RwLock<BoundedCache<Seen>>> =
   LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_MESSAGES)));

pub unsafe fn rendering(message: *const u8, id: u64) {
   if !crate::accessories::active() && !crate::members::HEADERS.active() && !reply_lists() {
      return;
   }
   let at = message.addr();
   if LIVE
      .read()
      .is_ok_and(|live| live.get(id).is_some_and(|(seen, _)| *seen == at))
   {
      return;
   }
   let json: Option<Arc<str>> = unsafe { crate::message::json(message, id) }.map(Into::into);
   LIVE.write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(id, (at, json.clone()));
   crate::headers::rendered(id, json.as_deref());
}

#[cfg(x86_desktop)]
fn reply_lists() -> bool {
   crate::reply_ping::wants_rows()
}

#[cfg(not(x86_desktop))]
const fn reply_lists() -> bool {
   false
}

pub fn json(id: u64) -> Option<Arc<str>> {
   LIVE.read().ok()?.get(id)?.1.clone()
}
