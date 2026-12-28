use super::{
   app::{
      App,
      Borrowed,
      Places,
      Turn,
   },
   queue::EntityId,
   wake::Wake,
};
#[cfg(target_os = "linux")] use crate::clipboard;
#[cfg(windows)] use crate::voice_request;
use crate::{
   members::rows_cache,
   picture_cache,
};

struct Errand {
   is_waiting: fn() -> bool,
   run:        fn(&Borrowed),
   give_up:    fn(),
}

const ERRANDS: &[Errand] = &[
   #[cfg(target_os = "linux")]
   Errand {
      is_waiting: clipboard::waiting,
      run:        |discord| unsafe { clipboard::flush(discord.app()) },
      give_up:    clipboard::give_up,
   },
   Errand {
      is_waiting: picture_cache::waiting,
      run:        |discord| {
         discord.update(picture_cache::free);
      },
      give_up:    || {},
   },
   #[cfg(windows)]
   Errand {
      is_waiting: voice_request::waiting,
      run:        |discord| {
         discord.update(|app| unsafe { voice_request::run(app) });
      },
      give_up:    voice_request::give_up,
   },
];

pub fn run(places: &'static Places, app: &App, wake: &Wake) {
   for errand in ERRANDS.iter().filter(|errand| (errand.is_waiting)()) {
      match app.borrow(places) {
         Turn::Ours(discord) => (errand.run)(&discord),
         Turn::Busy if wake.later() => {},
         Turn::Busy | Turn::Closed => (errand.give_up)(),
      }
   }
}

pub fn changed_rows() -> impl Iterator<Item = EntityId> {
   let rows = rows_cache::flush().into_iter();
   rows.map(|(generation, idx)| EntityId::new(generation, idx))
}
