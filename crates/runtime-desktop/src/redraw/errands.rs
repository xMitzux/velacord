use super::{
   app::{
      App,
      Borrowed,
      Places,
      Turn,
   },
   queue::EntityNumber,
   wake::Wake,
};
#[cfg(target_os = "linux")] use crate::clipboard;
#[cfg(windows)] use crate::voice_request;
use crate::{
   members::rows_cache,
   picture_cache,
};

struct Errand {
   is_waiting:  fn() -> bool,
   run:         fn(&Borrowed),
   stop_trying: fn(),
}

const ERRANDS: &[Errand] = &[
   #[cfg(target_os = "linux")]
   Errand {
      is_waiting:  clipboard::waiting,
      run:         |discord| unsafe { clipboard::flush(discord.app()) },
      stop_trying: clipboard::stop_trying,
   },
   Errand {
      is_waiting:  picture_cache::waiting,
      run:         |discord| {
         discord.update(picture_cache::free);
      },
      stop_trying: || {},
   },
   #[cfg(windows)]
   Errand {
      is_waiting:  voice_request::waiting,
      run:         |discord| {
         discord.update(|app| unsafe { voice_request::run(app) });
      },
      stop_trying: voice_request::stop_trying,
   },
];

pub fn run(places: &'static Places, app: &App, wake: &Wake) {
   for errand in ERRANDS.iter().filter(|errand| (errand.is_waiting)()) {
      match app.borrow(places) {
         Turn::Ours(discord) => (errand.run)(&discord),
         Turn::Busy if wake.later() => {},
         Turn::Busy | Turn::Closed => (errand.stop_trying)(),
      }
   }
}

pub fn changed_rows() -> impl Iterator<Item = EntityNumber> {
   let rows = rows_cache::flush().into_iter();
   rows.map(|(generation, idx)| EntityNumber::new(generation, idx))
}
