use std::{
   collections::{
      BTreeMap,
      HashSet,
   },
   sync::{
      LazyLock,
      Mutex,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   Decoration,
   wasm_decorate_tried,
   wasm_decorates,
};

#[cfg(x86_desktop)] use super::rows_cache;
use crate::{
   accessories::{
      self,
      RenderedAccessory,
      Side,
   },
   answers::Answers,
   cache::Drawn,
   channels,
   switches::{
      Flag,
      locked,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
   Members,
   Headers,
   Channels,
}

impl Place {
   pub fn of(decoration: Decoration) -> Option<Self> {
      let places = [Self::Members, Self::Headers, Self::Channels];
      let shows = |place: &Self| place.shows().iter().any(|&(shown, _)| shown == decoration);
      places.into_iter().find(shows)
   }

   const fn shows(self) -> &'static [(Decoration, Side)] {
      match self {
         Self::Members => &[(Decoration::MemberName, Side::Start)],
         Self::Headers => {
            &[
               (Decoration::AuthorName, Side::Start),
               (Decoration::AuthorRole, Side::End),
            ]
         },
         Self::Channels => {
            &[
               (Decoration::ChannelStart, Side::Start),
               (Decoration::ChannelEnd, Side::End),
            ]
         },
      }
   }

   pub const fn decorations(self) -> &'static Decorations {
      match self {
         Self::Members => &MEMBERS,
         Self::Headers => &HEADERS,
         Self::Channels => &CHANNELS,
      }
   }

   pub fn redraw(self) {
      match self {
         Self::Members => super::redraw(),
         Self::Headers => accessories::redraw(),
         Self::Channels => channels::redraw_soon(),
      }
   }

   fn rendered(self, id: u64) -> (Vec<RenderedAccessory>, bool) {
      let mut items = Vec::new();
      let mut was_busy = false;
      for &(decoration, side) in self.shows() {
         let (rendered, is_busy) = wasm_decorate_tried(decoration, id);
         was_busy |= is_busy;
         let rendered = rendered.iter();
         items.extend(rendered.map(|item| RenderedAccessory::from_wasm(item, side)));
      }
      items.sort_by_key(|item| item.priority);
      (items, was_busy)
   }
}

pub static MEMBERS: Decorations =
   Decorations::new(Place::Members, "velacord-members", |ids| MEMBERS.find(ids));
pub static HEADERS: Decorations =
   Decorations::new(Place::Headers, "velacord-headers", |ids| HEADERS.find(ids));
pub static CHANNELS: Decorations = Decorations::new(Place::Channels, "velacord-channels", |ids| {
   CHANNELS.find(ids);
});

pub struct Decorations {
   place:   Place,
   thread:  &'static str,
   answers: Answers<Vec<RenderedAccessory>>,
   drawn:   LazyLock<Mutex<Drawn>>,
   tries:   Tries,
   redraw:  Flag,
}

impl Decorations {
   const fn new(place: Place, thread: &'static str, find: fn(Vec<u64>)) -> Self {
      Self {
         place,
         thread,
         answers: Answers::new(thread, find),
         drawn: LazyLock::new(Mutex::default),
         tries: Tries::none(),
         redraw: Flag::off(),
      }
   }

   pub fn active(&self) -> bool {
      let mut shows = self.place.shows().iter();
      shows.any(|&(decoration, _)| wasm_decorates(decoration))
   }

   pub fn lookup(&self, id: u64) -> Option<Vec<RenderedAccessory>> {
      locked(&self.drawn).note(id, Instant::now());
      let items = self.answers.get(id, Vec::clone);
      items.filter(|items| !items.is_empty())
   }

   pub fn redecorate(&self, id: Option<u64>) {
      match id {
         Some(id) if self.active() => {
            self.answers.ask_again(id);
         },
         _ => self.redecorate_all(id),
      }
   }

   fn redecorate_all(&self, changed: Option<u64>) {
      #[cfg(x86_desktop)]
      if self.place == Place::Members {
         rows_cache::mark(changed);
      }
      #[cfg(not(x86_desktop))]
      let _ = changed;
      let on_screen = if self.active() {
         self.on_screen()
      } else {
         HashSet::new()
      };
      self.redraw.turn(true);
      if !self.answers.outdate(&on_screen) {
         self.redraw.turn(false);
         self.place.redraw();
      }
   }

   fn on_screen(&self) -> HashSet<u64> {
      let lately = locked(&self.drawn).lately(Instant::now());
      #[cfg(x86_desktop)]
      let lately = match self.place {
         Place::Members => &lately | &rows_cache::shown(rows_cache::List::Members),
         Place::Headers => lately,
         Place::Channels => &lately | &rows_cache::shown(rows_cache::List::Channels),
      };
      lately
   }

   fn find(&'static self, ids: Vec<u64>) {
      const REDRAW_EVERY: Duration = Duration::from_millis(30);

      let mut is_changed = self.redraw.turn(false);
      let mut redrawn = Instant::now();
      let mut again = Vec::new();
      for id in self.shown_first(ids) {
         if is_changed && redrawn.elapsed() >= REDRAW_EVERY {
            self.place.redraw();
            is_changed = false;
            redrawn = Instant::now();
         }
         if !self.active() {
            break;
         }
         let Some(turn) = self.answers.turn(id) else {
            continue;
         };
         let (items, was_busy) = self.place.rendered(id);
         let wait = self.tries.next(id, was_busy);
         again.extend(wait.map(|wait| (id, wait)));
         let is_new = if wait.is_some() {
            self.answers.show_for_now(id, turn, items)
         } else {
            self.answers.settle(id, turn, items)
         };
         is_changed |= is_new;
         #[cfg(x86_desktop)]
         if is_new && self.place == Place::Members {
            rows_cache::mark(Some(id));
         }
      }
      if is_changed {
         self.place.redraw();
      }
      self.ask_later(again);
   }

   fn shown_first(&self, ids: Vec<u64>) -> Vec<u64> {
      #[cfg(x86_desktop)]
      if self.place == Place::Members && ids.len() > 1 {
         let shown = rows_cache::shown(rows_cache::List::Members);
         let (mut first, later) = ids
            .into_iter()
            .partition::<Vec<_>, _>(|id| shown.contains(id));
         first.extend(later);
         return first;
      }
      ids
   }

   fn ask_later(&'static self, ids: Vec<(u64, Duration)>) {
      let Some(wait) = ids.iter().map(|&(_, wait)| wait).max() else {
         return;
      };
      let ask = move || {
         thread::sleep(wait);
         for (id, _) in ids {
            self.answers.send(id);
         }
      };
      let name = format!("{}-retry", self.thread);
      if let Err(err) = thread::Builder::new().name(name).spawn(ask) {
         log::warn!("{}-retry: {err}", self.thread);
      }
   }
}

struct Tries(Mutex<BTreeMap<u64, u8>>);

impl Tries {
   const MOST: u8 = 120;
   const QUICK: u8 = 20;

   const fn none() -> Self {
      Self(Mutex::new(BTreeMap::new()))
   }

   fn next(&self, id: u64, was_busy: bool) -> Option<Duration> {
      let mut tries = locked(&self.0);
      let before = tries.remove(&id).unwrap_or(0);
      if !was_busy || before >= Self::MOST {
         return None;
      }
      tries.insert(id, before + 1);
      drop(tries);
      let wait = if before < Self::QUICK { 50 } else { 250 };
      Some(Duration::from_millis(wait))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_list_knows_its_decorations() {
      assert_eq!(Place::of(Decoration::MemberName), Some(Place::Members));
      assert_eq!(Place::of(Decoration::AuthorRole), Some(Place::Headers));
      assert_eq!(Place::of(Decoration::ChannelStart), Some(Place::Channels));
      assert_eq!(Place::of(Decoration::ChannelEnd), Some(Place::Channels));
      assert_eq!(Place::of(Decoration::MessageContent), None);
   }

   #[test]
   fn a_busy_plugin_is_asked_again_for_a_while() {
      let tries = Tries::none();
      let waits = (0..=Tries::MOST).map(|_| tries.next(7, true));
      let waits = waits.collect::<Vec<_>>();
      let [quick, slow] = [50, 250].map(|wait| Some(Duration::from_millis(wait)));
      assert!(waits[..20].iter().all(|&wait| wait == quick));
      assert!(waits[20..120].iter().all(|&wait| wait == slow));
      assert_eq!(waits[120], None);
      assert_eq!(tries.next(7, true), quick);
      assert_eq!(tries.next(7, false), None);
      assert!(locked(&tries.0).is_empty());
   }
}
