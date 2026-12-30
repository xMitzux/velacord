use std::collections::{
   HashMap,
   HashSet,
};

const LEAVE_GRACE_MS: u64 = 5_000;
const JOIN_GAP_MS: u64 = 5_000;
const HOP_WINDOW_MS: u64 = 60_000;
const HOPS_AT_MOST: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
   pub guild:   Option<u64>,
   pub channel: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
   pub before: Option<Spot>,
   pub after:  Option<Spot>,
}

#[derive(Default)]
pub struct Voices(HashMap<u64, Spot>);

impl Voices {
   pub fn place(&mut self, user: u64, guild: Option<u64>, channel: Option<u64>) -> Option<Moved> {
      let before = self.of(user);
      let Some(channel) = channel else {
         before.filter(|spot| spot.guild == guild)?;
         self.0.remove(&user);
         return Some(Moved {
            before,
            after: None,
         });
      };
      if before.is_some_and(|spot| spot.channel == channel) {
         return None;
      }
      let after = Spot { guild, channel };
      self.0.insert(user, after);
      Some(Moved {
         before,
         after: Some(after),
      })
   }

   pub fn of(&self, user: u64) -> Option<Spot> {
      self.0.get(&user).copied()
   }

   pub fn others_in(&self, channel: u64, me: u64) -> usize {
      self
         .0
         .iter()
         .filter(|(user, spot)| **user != me && spot.channel == channel)
         .count()
   }

   pub fn forget_guild(&mut self, guild: u64) {
      self.0.retain(|_, spot| spot.guild != Some(guild));
   }

   pub fn clear(&mut self) {
      self.0.clear();
   }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
   Go(Spot),
   Busy(Spot),
   Nothing,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Pace {
   Ready,
   Wait(u64),
   TooMany,
}

pub struct Chase {
   pub who:   u64,
   pub name:  String,
   pub round: u64,
   shared:    HashSet<u64>,
   left_at:   Option<u64>,
   paused:    bool,
   going:     Option<u64>,
   joins:     Vec<u64>,
}

impl Chase {
   pub fn new(who: u64, name: String, round: u64) -> Self {
      Self {
         who,
         name,
         round,
         shared: HashSet::new(),
         left_at: None,
         paused: false,
         going: None,
         joins: Vec::new(),
      }
   }

   pub const fn paused(&self) -> bool {
      self.paused
   }

   pub fn meet(&mut self, me: u64, voices: &Voices) {
      let (Some(own), Some(theirs)) = (voices.of(me), voices.of(self.who)) else {
         return;
      };
      if own.channel == theirs.channel {
         self.shared.insert(own.channel);
         self.paused = false;
      }
   }

   pub fn they_moved(&mut self, moved: Moved, at: u64) -> bool {
      if moved.after.is_none() {
         self.left_at = Some(at);
         return false;
      }
      let gone_for = self
         .left_at
         .take()
         .map_or(0, |left| at.saturating_sub(left));
      if gone_for >= LEAVE_GRACE_MS {
         self.shared.clear();
         self.paused = false;
      }
      true
   }

   pub fn i_moved(&mut self, moved: Moved, theirs: Option<Spot>) {
      let Some(own) = moved.after else {
         let was_shared = moved
            .before
            .is_some_and(|spot| self.shared.contains(&spot.channel));
         if self.going.is_none() && was_shared && theirs.is_some() {
            self.paused = true;
         }
         return;
      };
      let asked = self.going.take() == Some(own.channel);
      if asked {
         self.shared.insert(own.channel);
      } else if theirs.is_none_or(|spot| spot.channel != own.channel) {
         self.shared.clear();
      }
   }

   pub fn next(&self, me: u64, voices: &Voices) -> Next {
      let Some(theirs) = voices.of(self.who) else {
         return Next::Nothing;
      };
      if theirs.guild.is_none() || self.paused {
         return Next::Nothing;
      }
      let Some(own) = voices.of(me) else {
         return Next::Go(theirs);
      };
      if own.channel == theirs.channel {
         return Next::Nothing;
      }
      let alone = own.guild.is_some() && voices.others_in(own.channel, me) == 0;
      if alone || self.shared.contains(&own.channel) {
         Next::Go(theirs)
      } else {
         Next::Busy(theirs)
      }
   }

   pub fn pace(&mut self, at: u64) -> Pace {
      self
         .joins
         .retain(|join| at.saturating_sub(*join) < HOP_WINDOW_MS);
      if self.joins.len() >= HOPS_AT_MOST {
         return Pace::TooMany;
      }
      let since = self
         .joins
         .last()
         .map_or(JOIN_GAP_MS, |last| at.saturating_sub(*last));
      if since < JOIN_GAP_MS {
         Pace::Wait(JOIN_GAP_MS - since)
      } else {
         Pace::Ready
      }
   }

   pub fn joining(&mut self, channel: u64, at: u64) {
      self.going = Some(channel);
      self.joins.push(at);
   }

   pub fn never_arrived(&mut self, channel: u64) -> bool {
      self.going.take_if(|going| *going == channel).is_some()
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const ME: u64 = 1;
   const FRIEND: u64 = 2;
   const OTHER: u64 = 3;
   const SERVER: Option<u64> = Some(100);

   fn chase() -> Chase {
      Chase::new(FRIEND, "Friend".to_owned(), 0)
   }

   fn they(chase: &mut Chase, voices: &mut Voices, channel: Option<u64>, at: u64) -> Next {
      if let Some(moved) = voices.place(FRIEND, SERVER, channel) {
         chase.they_moved(moved, at);
      }
      chase.meet(ME, voices);
      chase.next(ME, voices)
   }

   fn i(chase: &mut Chase, voices: &mut Voices, channel: Option<u64>) -> Next {
      if let Some(moved) = voices.place(ME, SERVER, channel) {
         chase.i_moved(moved, voices.of(FRIEND));
      }
      chase.meet(ME, voices);
      chase.next(ME, voices)
   }

   fn go(channel: u64) -> Next {
      Next::Go(Spot {
         guild: SERVER,
         channel,
      })
   }

   fn busy(channel: u64) -> Next {
      Next::Busy(Spot {
         guild: SERVER,
         channel,
      })
   }

   #[test]
   fn a_leave_in_the_old_server_does_not_undo_the_move() {
      let mut voices = Voices::default();
      assert!(voices.place(FRIEND, Some(100), Some(10)).is_some());
      assert!(voices.place(FRIEND, Some(200), Some(20)).is_some());
      assert_eq!(voices.place(FRIEND, Some(100), None), None);
      assert_eq!(voices.of(FRIEND).map(|spot| spot.channel), Some(20));
      assert_eq!(voices.place(FRIEND, Some(200), Some(20)), None);
      assert!(voices.place(FRIEND, Some(200), None).is_some());
      assert_eq!(voices.of(FRIEND), None);
   }

   #[test]
   fn follows_when_you_are_free_and_stays_in_step() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      assert_eq!(they(&mut chase, &mut voices, Some(10), 0), go(10));
      chase.joining(10, 0);
      assert_eq!(i(&mut chase, &mut voices, Some(10)), Next::Nothing);
      voices.place(OTHER, SERVER, Some(10));
      assert_eq!(they(&mut chase, &mut voices, Some(20), 10_000), go(20));
      assert_eq!(they(&mut chase, &mut voices, Some(30), 11_000), go(30));
   }

   #[test]
   fn stays_in_a_call_with_someone_else() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      voices.place(OTHER, SERVER, Some(50));
      i(&mut chase, &mut voices, Some(50));
      assert_eq!(they(&mut chase, &mut voices, Some(10), 0), busy(10));
      voices.place(OTHER, SERVER, None);
      assert_eq!(chase.next(ME, &voices), go(10));
   }

   #[test]
   fn a_ringing_direct_call_is_not_left() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      voices.place(ME, None, Some(70));
      assert_eq!(they(&mut chase, &mut voices, Some(10), 0), busy(10));
   }

   #[test]
   fn a_direct_call_of_theirs_is_not_followed() {
      let (chase, mut voices) = (chase(), Voices::default());
      voices.place(FRIEND, None, Some(70));
      assert_eq!(chase.next(ME, &voices), Next::Nothing);
   }

   #[test]
   fn hanging_up_pauses_until_they_come_back() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      they(&mut chase, &mut voices, Some(10), 0);
      chase.joining(10, 0);
      i(&mut chase, &mut voices, Some(10));
      assert_eq!(i(&mut chase, &mut voices, None), Next::Nothing);
      assert!(chase.paused());
      assert_eq!(
         they(&mut chase, &mut voices, Some(20), 5_000),
         Next::Nothing
      );
      they(&mut chase, &mut voices, None, 10_000);
      assert_eq!(
         they(&mut chase, &mut voices, Some(20), 11_000),
         Next::Nothing
      );
      they(&mut chase, &mut voices, None, 20_000);
      assert_eq!(they(&mut chase, &mut voices, Some(20), 30_000), go(20));
      assert!(!chase.paused());
   }

   #[test]
   fn leaving_one_server_for_the_next_is_not_hanging_up() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      they(&mut chase, &mut voices, Some(10), 0);
      i(&mut chase, &mut voices, Some(10));
      they(&mut chase, &mut voices, Some(20), 1_000);
      chase.joining(20, 3_000);
      assert_eq!(i(&mut chase, &mut voices, None), go(20));
      assert!(!chase.paused());
      assert_eq!(i(&mut chase, &mut voices, Some(20)), Next::Nothing);
   }

   #[test]
   fn going_elsewhere_yourself_ends_the_bond() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      voices.place(OTHER, SERVER, Some(50));
      they(&mut chase, &mut voices, Some(10), 0);
      i(&mut chase, &mut voices, Some(10));
      i(&mut chase, &mut voices, Some(50));
      assert_eq!(they(&mut chase, &mut voices, Some(20), 1_000), busy(20));
   }

   #[test]
   fn a_long_break_ends_the_bond() {
      let (mut chase, mut voices) = (chase(), Voices::default());
      voices.place(OTHER, SERVER, Some(10));
      they(&mut chase, &mut voices, Some(10), 0);
      i(&mut chase, &mut voices, Some(10));
      they(&mut chase, &mut voices, None, 1_000);
      assert_eq!(they(&mut chase, &mut voices, Some(20), 2_000), go(20));
      they(&mut chase, &mut voices, None, 3_000);
      assert_eq!(they(&mut chase, &mut voices, Some(30), 60_000), busy(30));
   }

   #[test]
   fn joins_keep_their_distance_and_end_after_too_many() {
      let mut chase = chase();
      assert_eq!(chase.pace(0), Pace::Ready);
      chase.joining(10, 0);
      assert_eq!(chase.pace(2_000), Pace::Wait(3_000));
      for join in 1..6 {
         assert_eq!(chase.pace(join * 6_000), Pace::Ready);
         chase.joining(10, join * 6_000);
      }
      assert_eq!(chase.pace(36_000), Pace::TooMany);
      assert_eq!(chase.pace(90_000), Pace::Ready);
   }

   #[test]
   fn a_join_that_never_happened_is_noticed_once() {
      let mut chase = chase();
      chase.joining(10, 0);
      assert!(!chase.never_arrived(20));
      assert!(chase.never_arrived(10));
      assert!(!chase.never_arrived(10));
   }
}
