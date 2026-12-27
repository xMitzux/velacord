use std::{
   ops::{
      Deref,
      DerefMut,
   },
   sync::{
      Condvar,
      Mutex,
      PoisonError,
   },
   time::Duration,
};

use crate::wasm::lock;

enum Place<T> {
   Empty,
   Free(T),
   Taken,
}

impl<T> Place<T> {
   const fn is_taken(&self) -> bool {
      matches!(self, Self::Taken)
   }

   fn take(&mut self) -> Option<T> {
      match std::mem::replace(self, Self::Taken) {
         Self::Free(thing) => Some(thing),
         Self::Empty | Self::Taken => {
            *self = Self::Empty;
            None
         },
      }
   }
}

pub(super) struct Seat<T> {
   place: Mutex<Place<T>>,
   freed: Condvar,
}

impl<T> Default for Seat<T> {
   fn default() -> Self {
      Self {
         place: Mutex::new(Place::Empty),
         freed: Condvar::new(),
      }
   }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Busy;

impl<T> Seat<T> {
   pub(super) fn put(&self, thing: T) {
      *lock(&self.place) = Place::Free(thing);
      self.freed.notify_all();
   }

   pub(super) fn turn(&self) -> Option<Turn<'_, T>> {
      let place = self
         .freed
         .wait_while(lock(&self.place), |place| place.is_taken());
      let thing = place.unwrap_or_else(PoisonError::into_inner).take()?;
      Some(Turn {
         seat:  self,
         thing: Some(thing),
      })
   }

   pub(super) fn turn_within(&self, wait: Duration) -> Result<Option<Turn<'_, T>>, Busy> {
      let place = self
         .freed
         .wait_timeout_while(lock(&self.place), wait, |place| place.is_taken());
      let (mut place, _) = place.unwrap_or_else(PoisonError::into_inner);
      if place.is_taken() {
         return Err(Busy);
      }
      Ok(place.take().map(|thing| {
         Turn {
            seat:  self,
            thing: Some(thing),
         }
      }))
   }
}

pub(super) struct Turn<'seat, T> {
   seat:  &'seat Seat<T>,
   thing: Option<T>,
}

impl<T> Turn<'_, T> {
   pub(super) fn end(mut self) -> Option<T> {
      self.thing.take()
   }
}

impl<T> Deref for Turn<'_, T> {
   type Target = T;

   fn deref(&self) -> &T {
      self
         .thing
         .as_ref()
         .expect("a turn keeps its thing until it ends")
   }
}

impl<T> DerefMut for Turn<'_, T> {
   fn deref_mut(&mut self) -> &mut T {
      self
         .thing
         .as_mut()
         .expect("a turn keeps its thing until it ends")
   }
}

impl<T> Drop for Turn<'_, T> {
   fn drop(&mut self) {
      let left = self.thing.take().map_or(Place::Empty, Place::Free);
      *lock(&self.seat.place) = left;
      self.seat.freed.notify_all();
   }
}

#[cfg(test)]
mod tests {
   use std::{
      sync::Arc,
      thread,
   };

   use super::*;

   const SOON: Duration = Duration::from_millis(5);

   #[test]
   fn only_one_turn_at_a_time() {
      let seat = Seat::default();
      assert!(seat.turn().is_none());
      seat.put(1);
      let mut turn = seat.turn().unwrap();
      *turn += 1;
      assert!(matches!(seat.turn_within(SOON), Err(Busy)));
      drop(turn);
      assert_eq!(seat.turn_within(SOON).unwrap().map(|turn| *turn), Some(2));
      assert_eq!(seat.turn().and_then(Turn::end), Some(2));
      assert!(seat.turn_within(SOON).unwrap().is_none());
   }

   #[test]
   fn everyone_waiting_gets_a_turn_or_learns_it_is_over() {
      let seat = Arc::new(Seat::default());
      seat.put(0);
      let turn = seat.turn().unwrap();
      let waiting = (0..8).map(|number| {
         let seat = Arc::clone(&seat);
         thread::spawn(move || {
            let mut turn = seat.turn()?;
            *turn += 1;
            if number == 3 { turn.end() } else { None }
         })
      });
      let waiting = waiting.collect::<Vec<_>>();
      thread::sleep(SOON);
      drop(turn);
      let ended = waiting
         .into_iter()
         .filter_map(|thread| thread.join().unwrap())
         .collect::<Vec<_>>();
      assert_eq!(ended.len(), 1);
      assert!((1..=8).contains(&ended[0]));
      assert!(seat.turn().is_none());
   }
}
