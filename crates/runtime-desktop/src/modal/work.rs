use std::{
   sync::{
      OnceLock,
      mpsc::{
         Sender,
         channel,
      },
   },
   thread,
};

use crate::detour::guarded;

type Job = Box<dyn FnOnce() + Send>;

pub fn do_for_page(job: impl FnOnce() + Send + 'static) {
   static WORKER: OnceLock<Sender<Job>> = OnceLock::new();
   let worker = WORKER.get_or_init(|| {
      let (sender, jobs) = channel::<Job>();
      let work = move || {
         for job in jobs {
            if guarded(job).is_none() {
               log::error!("windows: something on a page crashed");
            }
         }
      };
      let started = thread::Builder::new()
         .name("velacord-page-work".to_owned())
         .spawn(work);
      if let Err(err) = started {
         log::warn!("windows: the page's thread: {err}");
      }
      sender
   });
   if worker.send(Box::new(job)).is_err() {
      log::warn!("desktop modal: nothing runs what pages ask for");
   }
}
