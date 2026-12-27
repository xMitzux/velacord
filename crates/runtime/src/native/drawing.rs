use std::{
   collections::BTreeSet,
   sync::{
      Mutex,
      PoisonError,
      RwLock,
      RwLockWriteGuard,
   },
   thread,
};

use super::{
   abi::DrawCallback,
   libraries::{
      Library,
      is_live,
      with_live,
      with_live_list,
   },
};
use crate::shared::held;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) enum Behind {
   #[default]
   Unsaid,
   Waiting,
   Drawing,
   Stopped(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backdrop {
   Drawn,
   Waiting,
   Stopped(String),
}

type Draws = Vec<(usize, DrawCallback)>;

static DRAWS: RwLock<Draws> = RwLock::new(Vec::new());
static ANIMATING: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

fn draws() -> Draws {
   DRAWS.read().unwrap_or_else(PoisonError::into_inner).clone()
}

fn changing_draws() -> RwLockWriteGuard<'static, Draws> {
   DRAWS.write().unwrap_or_else(PoisonError::into_inner)
}

pub fn draw(renderer: usize, entering: bool) {
   for (_, callback) in draws() {
      unsafe { callback(renderer, entering.into()) };
   }
}

fn state_of<'a>(live: impl Iterator<Item = (usize, &'a Library)>, draws: &Draws) -> Backdrop {
   let draws = |id: usize| draws.iter().any(|(library, _)| *library == id);
   let mut problem = None;
   for (id, library) in live {
      match &library.behind {
         Behind::Drawing => return Backdrop::Drawn,
         Behind::Unsaid if draws(id) => return Backdrop::Drawn,
         Behind::Stopped(Some(reason)) if problem.is_none() => problem = Some(reason),
         Behind::Unsaid | Behind::Waiting | Behind::Stopped(_) => {},
      }
   }
   let stopped = |reason: &String| Backdrop::Stopped(reason.clone());
   problem.map_or(Backdrop::Waiting, stopped)
}

#[must_use]
pub fn backdrop() -> Backdrop {
   let draws = draws();
   with_live_list(|live| state_of(live, &draws))
}

pub(super) fn backdrop_changed() {
   let tell = || {
      if let Some(platform) = crate::platform() {
         platform.backdrop_changed();
      }
   };
   let thread = thread::Builder::new().name("velacord-backdrop".to_owned());
   if let Err(error) = thread.spawn(tell) {
      log::warn!("native: telling the platform about the backdrop: {error}");
   }
}

fn change(id: usize, change: impl FnOnce(&mut Behind)) -> bool {
   let changed = with_live(id, |library| {
      let before = library.behind.clone();
      change(&mut library.behind);
      library.behind != before
   });
   if changed == Some(true) {
      backdrop_changed();
   }
   changed.is_some()
}

pub(super) fn say(id: usize, new: Behind) -> bool {
   change(id, |behind| *behind = new)
}

pub(super) fn will_say(id: usize) -> bool {
   change(id, |behind| {
      if *behind == Behind::Unsaid {
         *behind = Behind::Waiting;
      }
   })
}

pub(super) fn observe(id: usize, callback: Option<DrawCallback>) -> bool {
   let mut draws = changing_draws();
   if !is_live(id) {
      return false;
   }
   draws.retain(|(library, _)| *library != id);
   draws.extend(callback.map(|callback| (id, callback)));
   drop(draws);
   backdrop_changed();
   true
}

fn rest(animating: &mut BTreeSet<usize>, id: usize) {
   if animating.remove(&id)
      && animating.is_empty()
      && let Some(platform) = crate::platform()
   {
      platform.animate_frames(false);
   }
}

pub(super) fn animate(id: usize, on: bool) -> bool {
   let mut animating = held(&ANIMATING);
   if !is_live(id) {
      return false;
   }
   if !on {
      rest(&mut animating, id);
      return true;
   }
   let starts = || crate::platform().is_some_and(|platform| platform.animate_frames(true));
   let runs = !animating.is_empty() || starts();
   if runs {
      animating.insert(id);
   }
   runs
}

pub(super) fn stop(id: usize) {
   changing_draws().retain(|(library, _)| *library != id);
   rest(&mut held(&ANIMATING), id);
}

#[cfg(test)]
mod tests {
   use super::*;

   unsafe extern "C" fn nothing(_: usize, _: i32) {}

   #[test]
   fn the_backdrop_counts_as_drawn_when_one_library_draws_it() {
      let because = |reason: &str| Behind::Stopped(Some(reason.to_owned()));
      let state = |all: &[Behind], draws: &[usize]| {
         let libraries = all.iter().map(|behind| Library::stand_in(behind.clone()));
         let libraries = libraries.collect::<Vec<_>>();
         let draws = draws
            .iter()
            .map(|id| (*id, nothing as DrawCallback))
            .collect();
         state_of(libraries.iter().enumerate(), &draws)
      };
      assert_eq!(state(&[], &[]), Backdrop::Waiting);
      assert_eq!(state(&[Behind::Unsaid], &[]), Backdrop::Waiting);
      assert_eq!(state(&[Behind::Unsaid], &[0]), Backdrop::Drawn);
      assert_eq!(
         state(&[Behind::Waiting, Behind::Stopped(None)], &[0, 1]),
         Backdrop::Waiting
      );
      assert_eq!(
         state(&[because("a"), Behind::Drawing], &[]),
         Backdrop::Drawn
      );
      let stopped = Backdrop::Stopped("a".to_owned());
      assert_eq!(
         state(&[Behind::Waiting, because("a"), because("b")], &[]),
         stopped
      );
   }
}
