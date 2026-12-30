use std::{
   collections::{
      BTreeSet,
      HashMap,
   },
   mem,
};

pub const LIMIT: usize = 8192;
const ROOM: usize = LIMIT / 8;
const CHANGES_AT_MOST: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Hash, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Change {
   pub text:    String,
   pub removed: bool,
   pub at:      u64,
   pub since:   Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct File {
   pub id:       u64,
   pub filename: String,
   #[json(leave_out)]
   pub gone:     Option<bool>,
}

impl File {
   pub fn is_gone(&self) -> bool {
      self.gone == Some(true)
   }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Entry {
   pub content:    String,
   pub files:      Vec<File>,
   pub changes:    Vec<Change>,
   pub deleted_at: Option<u64>,
   pub channel:    Option<u64>,
   pub guild:      Option<u64>,
   pub author:     Option<u64>,
   pub bot:        Option<bool>,
   pub message:    Option<String>,
}

pub fn keeps_history(entry: &Entry) -> bool {
   entry.deleted_at.is_some() || !entry.changes.is_empty()
}

pub fn when_last(entry: &Entry) -> u64 {
   let edited = entry.changes.iter().map(|change| change.at).max();
   edited.max(entry.deleted_at).unwrap_or(0)
}

impl Entry {
   pub const fn is_known(&self) -> bool {
      self.message.is_some() || self.author.is_some()
   }

   pub fn note(&mut self, change: Change) {
      self.changes.push(change);
      let too_many = self.changes.len().saturating_sub(CHANGES_AT_MOST);
      self.changes.drain(..too_many);
   }

   fn on_saved(self, saved: Self) -> Self {
      let (newest, history) = if self.is_known() {
         (self, saved)
      } else {
         (saved, self)
      };
      let mut changes = history.changes;
      changes.extend(newest.changes);
      changes.sort_by_key(|change| change.at);
      Self {
         changes,
         deleted_at: newest.deleted_at.or(history.deleted_at),
         channel: newest.channel.or(history.channel),
         guild: newest.guild.or(history.guild),
         author: newest.author.or(history.author),
         bot: newest.bot.or(history.bot),
         message: newest.message.or(history.message),
         content: newest.content,
         files: newest.files,
      }
   }
}

pub type Entries = HashMap<u64, Entry>;

pub trait Disk {
   fn load(&self, account: u64) -> Entries;
   fn save(&self, account: u64, entries: &Entries) -> bool;
}

#[derive(Default)]
struct Parked {
   seen:    Entries,
   unsaved: bool,
   unread:  bool,
}

#[derive(Default)]
pub struct State {
   pub account: Option<u64>,
   pub seen:    Entries,
   parked:      HashMap<u64, Parked>,
   unread:      bool,
}

fn join(saved: Entries, early: Entries) -> Entries {
   let mut all = saved;
   for (id, entry) in early {
      let entry = match all.remove(&id) {
         Some(saved) => entry.on_saved(saved),
         None => entry,
      };
      all.insert(id, entry);
   }
   all
}

impl State {
   pub fn show(&mut self, account: u64, disk: &impl Disk) -> bool {
      if self.account == Some(account) {
         return false;
      }
      let before = mem::take(&mut self.seen);
      let early = match self.account.replace(account) {
         Some(old) => {
            let unread = self.unread;
            let unsaved = unread || !disk.save(old, &before);
            self.parked.insert(old, Parked {
               seen: before,
               unsaved,
               unread,
            });
            Entries::new()
         },
         None => before,
      };
      let parked = self.parked.remove(&account).unwrap_or(Parked {
         seen:    early,
         unsaved: false,
         unread:  true,
      });
      self.seen = parked.seen;
      self.unread = parked.unread;
      self.save_parked(disk);
      if parked.unsaved && !self.unread {
         disk.save(account, &self.seen);
      }
      true
   }

   pub fn read_saved(&mut self, disk: &impl Disk) -> bool {
      for (account, parked) in &mut self.parked {
         if mem::take(&mut parked.unread) {
            parked.seen = join(disk.load(*account), mem::take(&mut parked.seen));
         }
      }
      self.save_parked(disk);
      let Some(account) = self.account.filter(|_| self.unread) else {
         return false;
      };
      self.unread = false;
      self.seen = join(disk.load(account), mem::take(&mut self.seen));
      if self.seen.values().any(keeps_history) {
         disk.save(account, &self.seen);
      }
      true
   }

   pub fn save(&mut self, disk: &impl Disk) {
      if let Some(account) = self.account.filter(|_| !self.unread) {
         disk.save(account, &self.seen);
      }
      self.save_parked(disk);
   }

   pub fn save_everyone(&mut self, disk: &impl Disk) {
      for parked in self.parked.values_mut() {
         parked.unsaved = true;
      }
      self.save(disk);
   }

   fn save_parked(&mut self, disk: &impl Disk) {
      for (account, parked) in &mut self.parked {
         if parked.unsaved && !parked.unread {
            parked.unsaved = !disk.save(*account, &parked.seen);
         }
      }
   }

   pub fn drop_oldest(&mut self, id: u64) {
      if self.seen.contains_key(&id) {
         return;
      }
      let everything = self.seen.len()
         + self
            .parked
            .values()
            .map(|parked| parked.seen.len())
            .sum::<usize>();
      if everything < LIMIT {
         return;
      }
      let mut plain = self
         .parked
         .iter()
         .flat_map(|(account, parked)| {
            parked
               .seen
               .iter()
               .filter(|(_, entry)| !keeps_history(entry))
               .map(|(id, _)| (*id, *account))
         })
         .collect::<Vec<_>>();
      if !plain.is_empty() {
         plain.sort_unstable();
         for (id, account) in plain.into_iter().take(ROOM) {
            if let Some(parked) = self.parked.get_mut(&account) {
               parked.seen.remove(&id);
            }
         }
         return;
      }
      if self.seen.len() < LIMIT {
         return;
      }
      let known = self.seen.iter();
      let mut order: Vec<_> = known
         .map(|(id, entry)| (keeps_history(entry), *id))
         .collect();
      let (oldest, ..) = order.select_nth_unstable(ROOM);
      for (_, id) in oldest {
         self.seen.remove(id);
      }
   }

   pub fn forget_parked(&mut self, channels: Option<&BTreeSet<u64>>) {
      for parked in self.parked.values_mut() {
         parked.seen.retain(|_, entry| {
            let there = channels.is_none_or(|channels| {
               entry
                  .channel
                  .is_some_and(|channel| channels.contains(&channel))
            });
            !(there && keeps_history(entry))
         });
         if channels.is_none() {
            parked.unsaved = false;
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use std::cell::{
      Cell,
      RefCell,
   };

   use super::*;

   #[derive(Default)]
   struct FakeDisk {
      saved:  RefCell<HashMap<u64, Entries>>,
      broken: Cell<bool>,
   }

   impl Disk for FakeDisk {
      fn load(&self, account: u64) -> Entries {
         self
            .saved
            .borrow()
            .get(&account)
            .cloned()
            .unwrap_or_default()
      }

      fn save(&self, account: u64, entries: &Entries) -> bool {
         if self.broken.get() {
            return false;
         }
         let kept = entries
            .iter()
            .filter(|(_, entry)| keeps_history(entry))
            .map(|(id, entry)| (*id, entry.clone()))
            .collect();
         self.saved.borrow_mut().insert(account, kept);
         true
      }
   }

   impl FakeDisk {
      fn holds(&self, account: u64) -> Vec<u64> {
         let mut ids = self.load(account).into_keys().collect::<Vec<_>>();
         ids.sort_unstable();
         ids
      }
   }

   fn plain(text: &str) -> Entry {
      Entry {
         content: text.to_owned(),
         author: Some(7),
         message: Some("{}".to_owned()),
         ..Entry::default()
      }
   }

   fn deleted(text: &str, at: u64) -> Entry {
      Entry {
         deleted_at: Some(at),
         ..plain(text)
      }
   }

   fn edited(text: &str, before: &str, at: u64) -> Entry {
      let mut entry = plain(text);
      entry.note(Change {
         text: before.to_owned(),
         removed: false,
         at,
         since: None,
      });
      entry
   }

   fn show(state: &mut State, account: u64, disk: &FakeDisk) -> bool {
      let shown = state.show(account, disk);
      state.read_saved(disk);
      shown
   }

   fn ids(state: &State) -> Vec<u64> {
      let mut ids = state.seen.keys().copied().collect::<Vec<_>>();
      ids.sort_unstable();
      ids
   }

   #[test]
   fn every_account_gets_its_own_messages_back() {
      let disk = FakeDisk::default();
      let mut state = State::default();
      assert!(show(&mut state, 1, &disk));
      state.seen.insert(10, deleted("a", 5));
      state.seen.insert(11, plain("b"));
      assert!(!show(&mut state, 1, &disk));

      assert!(show(&mut state, 2, &disk));
      assert!(state.seen.is_empty());
      assert_eq!(disk.holds(1), [10]);
      state.seen.insert(10, deleted("the same message", 9));
      state.save(&disk);
      assert_eq!(disk.load(2)[&10].content, "the same message");

      assert!(show(&mut state, 1, &disk));
      assert_eq!(ids(&state), [10, 11]);
      assert_eq!(state.seen[&10], deleted("a", 5));
      assert_eq!((disk.holds(1), disk.holds(2)), (vec![10], vec![10]));
   }

   #[test]
   fn a_switch_that_could_not_save_loses_nothing() {
      let disk = FakeDisk::default();
      let mut state = State::default();
      show(&mut state, 1, &disk);
      state.seen.insert(10, deleted("a", 5));
      disk.broken.set(true);
      show(&mut state, 2, &disk);
      state.seen.insert(20, deleted("b", 6));
      state.save(&disk);
      assert!(disk.holds(1).is_empty());

      disk.broken.set(false);
      state.save(&disk);
      assert_eq!((disk.holds(1), disk.holds(2)), (vec![10], vec![20]));

      disk.broken.set(true);
      show(&mut state, 1, &disk);
      disk.broken.set(false);
      assert_eq!(ids(&state), [10]);
      show(&mut state, 2, &disk);
      assert_eq!(ids(&state), [20]);
      assert_eq!((disk.holds(1), disk.holds(2)), (vec![10], vec![20]));
   }

   #[test]
   fn messages_seen_before_the_account_was_known_join_the_saved_ones() {
      let disk = FakeDisk::default();
      disk.saved.borrow_mut().insert(
         1,
         Entries::from([
            (10, edited("new", "old", 5)),
            (11, deleted("gone", 6)),
            (12, deleted("kept", 7)),
         ]),
      );
      let mut state = State::default();
      state.save(&disk);
      assert_eq!(disk.holds(1), [10, 11, 12]);

      state.seen.insert(10, edited("newest", "new", 8));
      state.seen.insert(11, Entry {
         deleted_at: Some(9),
         ..Entry::default()
      });
      state.seen.insert(13, plain("early"));
      show(&mut state, 1, &disk);
      assert_eq!(ids(&state), [10, 11, 12, 13]);
      let texts = state.seen[&10]
         .changes
         .iter()
         .map(|change| change.text.as_str())
         .collect::<Vec<_>>();
      assert_eq!(
         (state.seen[&10].content.as_str(), texts),
         ("newest", vec!["old", "new"])
      );
      assert_eq!(state.seen[&11].content, "gone");
      assert_eq!(state.seen[&12], deleted("kept", 7));

      show(&mut state, 2, &disk);
      assert!(state.seen.is_empty());
      assert_eq!(disk.holds(1), [10, 11, 12]);
   }

   #[test]
   fn nothing_is_lost_before_the_saved_ones_are_read() {
      let disk = FakeDisk::default();
      disk.saved.borrow_mut().extend([
         (1, Entries::from([(10, deleted("a", 5))])),
         (2, Entries::from([(20, deleted("b", 6))])),
      ]);
      let mut state = State::default();
      assert!(state.show(1, &disk));
      state.seen.insert(11, deleted("early", 7));
      state.save(&disk);
      assert_eq!((ids(&state), disk.holds(1)), (vec![11], vec![10]));

      assert!(state.show(2, &disk));
      state.seen.insert(21, deleted("early too", 8));
      state.save(&disk);
      assert_eq!((disk.holds(1), disk.holds(2)), (vec![10], vec![20]));

      assert!(state.read_saved(&disk));
      assert!(!state.read_saved(&disk));
      assert_eq!(ids(&state), [20, 21]);
      assert_eq!((disk.holds(1), disk.holds(2)), (vec![10, 11], vec![20, 21]));

      state.show(1, &disk);
      assert_eq!(ids(&state), [10, 11]);
   }

   #[test]
   fn turning_saving_on_later_writes_every_account() {
      let disk = FakeDisk::default();
      let mut state = State::default();
      for account in [1, 2, 3] {
         show(&mut state, account, &disk);
         state.seen.insert(account * 10, deleted("a", 5));
      }
      disk.saved.borrow_mut().clear();
      state.save_everyone(&disk);
      assert_eq!([1, 2, 3].map(|account| disk.holds(account)), [
         vec![10],
         vec![20],
         vec![30]
      ]);
   }

   #[test]
   fn full_memory_lets_the_right_ones_go() {
      let disk = FakeDisk::default();
      let mut state = State::default();
      show(&mut state, 1, &disk);
      state.seen.insert(1, deleted("other account", 5));
      for id in 2..=2000 {
         state.seen.insert(id, plain("other account"));
      }
      show(&mut state, 2, &disk);
      let mut next = 10_000;
      while state.seen.len() < LIMIT - 2000 {
         state.drop_oldest(next);
         state.seen.insert(next, plain("mine"));
         next += 1;
      }
      state.seen.insert(5_000, deleted("mine", 6));
      state.drop_oldest(next);
      assert_eq!(state.parked[&1].seen.len(), 2000 - ROOM);
      while state.seen.len() < LIMIT {
         state.drop_oldest(next);
         state.seen.insert(next, plain("mine"));
         next += 1;
      }
      state.drop_oldest(next);
      assert_eq!(state.parked[&1].seen.keys().copied().collect::<Vec<_>>(), [
         1
      ]);
      state.drop_oldest(next);
      assert_eq!(state.seen.len(), LIMIT - ROOM);
      assert!(state.seen.contains_key(&5_000));
      assert!(!state.seen.contains_key(&10_000));
      assert!(state.seen.contains_key(&(next - 1)));
      let full = state.seen.len();
      state.drop_oldest(next - 1);
      assert_eq!(state.seen.len(), full);
   }

   #[test]
   fn clearing_reaches_parked_accounts() {
      let disk = FakeDisk::default();
      let mut state = State::default();
      show(&mut state, 1, &disk);
      for (id, channel) in [(10, 100), (11, 200)] {
         state.seen.insert(id, Entry {
            channel: Some(channel),
            ..deleted("a", 5)
         });
      }
      state.seen.insert(12, plain("plain"));
      show(&mut state, 2, &disk);
      state.forget_parked(Some(&BTreeSet::from([100])));
      assert_eq!(state.parked[&1].seen.len(), 2);
      state.forget_parked(None);
      show(&mut state, 1, &disk);
      assert_eq!(ids(&state), [12]);
   }

   #[test]
   fn only_the_newest_changes_stay() {
      let mut entry = plain("now");
      for at in 0..60 {
         entry.note(Change {
            text: at.to_string(),
            removed: false,
            at,
            since: None,
         });
      }
      assert_eq!(
         (entry.changes.len(), entry.changes[0].at),
         (CHANGES_AT_MOST, 10)
      );
      assert_eq!(when_last(&entry), 59);
   }
}
