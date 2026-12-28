use std::sync::{
   Arc,
   LazyLock,
   PoisonError,
   RwLock,
};

use crate::{
   accessories,
   cache::BoundedCache,
   headers,
   members,
   message,
};

struct Row {
   address: usize,
   json:    Option<Arc<str>>,
}

static ROWS: LazyLock<RwLock<BoundedCache<Row>>> =
   LazyLock::new(|| RwLock::new(BoundedCache::new(512)));

fn wanted() -> bool {
   #[cfg(x86_desktop)]
   let by_replies = crate::reply_ping::wants_rows();
   #[cfg(not(x86_desktop))]
   let by_replies = false;
   by_replies || accessories::active() || members::HEADERS.active()
}

fn is_known(id: u64, address: usize) -> bool {
   let rows = ROWS.read().unwrap_or_else(PoisonError::into_inner);
   rows.get(id).is_some_and(|row| row.address == address)
}

pub unsafe fn rendering(message: *const u8, id: u64) {
   let address = message.addr();
   if !wanted() || is_known(id, address) {
      return;
   }
   let json = unsafe { message::json(message, id) }.map(Arc::<str>::from);
   let row = Row {
      address,
      json: json.clone(),
   };
   ROWS
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(id, row);
   headers::rendered(id, json.as_deref());
}

pub fn json(id: u64) -> Option<Arc<str>> {
   let rows = ROWS.read().unwrap_or_else(PoisonError::into_inner);
   rows.get(id).and_then(|row| row.json.clone())
}
