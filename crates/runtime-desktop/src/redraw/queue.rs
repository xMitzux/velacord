use std::{
   collections::{
      HashMap,
      HashSet,
   },
   mem::{
      self,
      Discriminant,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct EntityNumber {
   generation: u32,
   idx:        u32,
}

impl EntityNumber {
   pub const fn new(generation: u32, idx: u32) -> Self {
      Self { generation, idx }
   }

   #[expect(
      clippy::cast_possible_truncation,
      reason = "the halves of the number are taken apart"
   )]
   pub const fn from_id(id: u64) -> Self {
      Self::new(id as u32, (id >> u32::BITS) as u32)
   }

   pub const fn to_id(self) -> u64 {
      (self.idx as u64) << u32::BITS | self.generation as u64
   }

   pub const fn generation(self) -> u32 {
      self.generation
   }

   pub const fn idx(self) -> u32 {
      self.idx
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
   Composer {
      client:  usize,
      channel: u64,
   },
   Messages,
   Members,
   #[cfg(x86_desktop)]
   MemberGroups,
   Dms,
   #[cfg(x86_desktop)]
   DmList,
   Channels,
   Panel,
   #[cfg(x86_desktop)]
   Voice,
   ServerRail,
   #[cfg(all(windows, x86_desktop))]
   WindowRow,
   ServerTooltip(u64),
   View(usize),
   Settings,
   Overlays,
}

impl Target {
   const fn can_be_missed(self) -> bool {
      match self {
         Self::Panel | Self::ServerRail | Self::View(_) | Self::Overlays => true,
         #[cfg(all(windows, x86_desktop))]
         Self::WindowRow => true,
         _ => false,
      }
   }

   const fn most(self) -> Option<usize> {
      match self {
         Self::Members => Some(128),
         Self::Channels => Some(96),
         #[cfg(x86_desktop)]
         Self::Voice => Some(64),
         _ => None,
      }
   }

   fn takes_over(self, before: Self) -> bool {
      let composers = matches!(
         (self, before),
         (Self::Composer { .. }, Self::Composer { .. })
      );
      composers || self == before
   }

   const fn kind(&self) -> Discriminant<Self> {
      mem::discriminant(self)
   }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
   Impossible,
   NothingShown,
   AlreadyWoken,
   Wake,
}

#[derive(Default)]
pub struct Queue {
   shown: Vec<(Target, EntityNumber)>,
   stale: HashSet<EntityNumber>,
   woken: bool,
   known: HashMap<Discriminant<Target>, bool>,
}

impl Queue {
   const MOST_SHOWN: usize = 256;
   const MOST_STALE: usize = 256;

   pub fn watch(&mut self, target: Target) {
      self.known.entry(target.kind()).or_insert(true);
   }

   pub fn lose(&mut self, target: Target) {
      self.known.insert(target.kind(), false);
   }

   fn knows(&self, target: Target) -> bool {
      !target.can_be_missed() && self.known.get(&target.kind()) == Some(&true)
   }

   pub fn register(&mut self, target: Target, entity: EntityNumber) {
      self.known.insert(target.kind(), true);
      let same = |&(before, id): &(Target, EntityNumber)| id == entity && target.takes_over(before);
      if let Some(at) = self.shown.iter().position(same) {
         self.shown[at].0 = target;
         return;
      }
      self.free_a_slot(target);
      self.shown.push((target, entity));
   }

   fn free_a_slot(&mut self, target: Target) {
      let most = target.most();
      let mut places = (0..self.shown.len()).filter(|&at| self.shown[at].0 == target);
      let oldest = places.next();
      let enough = most.is_some_and(|most| usize::from(oldest.is_some()) + places.count() >= most);
      if !enough && self.shown.len() < Self::MOST_SHOWN {
         return;
      }
      let (gone, _) = self
         .shown
         .remove(oldest.filter(|_| most.is_some()).unwrap_or(0));
      if !enough {
         self.lose(gone);
      }
   }

   pub fn ask(&mut self, targets: &[Target]) -> Asked {
      match self.ask_where(|target| targets.contains(&target)) {
         Asked::NothingShown if !targets.iter().all(|&target| self.knows(target)) => {
            Asked::Impossible
         },
         asked => asked,
      }
   }

   pub fn ask_composers(&mut self) -> Asked {
      const ANY: Target = Target::Composer {
         client:  0,
         channel: 0,
      };

      match self.ask_where(|target| target.kind() == ANY.kind()) {
         Asked::NothingShown if !self.knows(ANY) => Asked::Impossible,
         asked => asked,
      }
   }

   #[cfg(target_os = "linux")]
   pub fn ask_all(&mut self) -> Asked {
      self.ask_where(|_| true)
   }

   fn ask_where(&mut self, wanted: impl Fn(Target) -> bool) -> Asked {
      let asked = self.shown.iter().filter(|(target, _)| wanted(*target));
      let mut stale = asked.map(|&(_, id)| id).collect::<HashSet<_>>();
      if stale.is_empty() {
         return Asked::NothingShown;
      }
      stale.extend(&self.stale);
      if stale.len() > Self::MOST_STALE {
         return Asked::Impossible;
      }
      self.stale = stale;
      if self.wake() {
         Asked::Wake
      } else {
         Asked::AlreadyWoken
      }
   }

   pub const fn wake(&mut self) -> bool {
      !mem::replace(&mut self.woken, true)
   }

   #[cfg(x86_desktop)]
   pub fn add(&mut self, entities: impl IntoIterator<Item = EntityNumber>) {
      self.stale.extend(entities);
   }

   pub fn is_waiting(&mut self) -> bool {
      self.woken = !self.stale.is_empty();
      self.woken
   }

   pub fn take(&mut self) -> HashSet<EntityNumber> {
      mem::take(&mut self.stale)
   }

   pub fn stop_trying(&mut self) {
      self.stale.clear();
      self.woken = false;
   }

   pub fn forget(&mut self, dead: &HashSet<EntityNumber>) {
      self.shown.retain(|(_, id)| !dead.contains(id));
      self.stale.retain(|id| !dead.contains(id));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const HERE: Target = composer(2);
   const THERE: Target = composer(3);

   const fn composer(channel: u64) -> Target {
      Target::Composer { client: 1, channel }
   }

   const fn entity(idx: u32) -> EntityNumber {
      EntityNumber::new(1, idx)
   }

   fn entities<const N: usize>(ids: [u32; N]) -> HashSet<EntityNumber> {
      ids.map(entity).into()
   }

   #[test]
   fn an_entity_is_one_number_for_the_plugins() {
      let entity = EntityNumber::new(7, 9);
      assert_eq!(entity.to_id(), 0x9_0000_0007);
      assert_eq!(EntityNumber::from_id(entity.to_id()), entity);
      let largest = EntityNumber::new(u32::MAX, u32::MAX - 1);
      assert_eq!(EntityNumber::from_id(largest.to_id()), largest);
   }

   #[test]
   fn one_wake_is_enough_until_everything_is_drawn() {
      let mut queue = Queue::default();
      assert_eq!(queue.ask(&[HERE]), Asked::Impossible);
      queue.register(HERE, entity(1));
      queue.register(HERE, entity(2));
      queue.register(THERE, entity(3));
      assert_eq!(queue.ask(&[HERE]), Asked::Wake);
      assert_eq!(queue.ask(&[HERE]), Asked::AlreadyWoken);
      assert_eq!(queue.take(), entities([1, 2]));
      assert_eq!(queue.ask(&[THERE]), Asked::AlreadyWoken);
      assert!(queue.is_waiting());
      assert_eq!(queue.take(), entities([3]));
      assert!(!queue.is_waiting());
      assert_eq!(queue.ask(&[HERE]), Asked::Wake);
   }

   #[test]
   fn what_is_not_on_screen_needs_no_drawing() {
      let mut queue = Queue::default();
      let both = [Target::Messages, Target::Voice];
      assert_eq!(queue.ask(&[Target::Messages]), Asked::Impossible);
      queue.watch(Target::Messages);
      assert_eq!(queue.ask(&[Target::Messages]), Asked::NothingShown);
      assert_eq!(queue.ask(&both), Asked::Impossible);
      queue.register(Target::Voice, entity(1));
      assert_eq!(queue.ask(&both), Asked::Wake);
      queue.forget(&entities([1]));
      assert_eq!(queue.ask(&both), Asked::NothingShown);
      assert!(queue.take().is_empty());
   }

   #[test]
   fn a_place_seen_without_its_entity_stays_unsure() {
      let mut queue = Queue::default();
      queue.register(Target::Channels, entity(1));
      queue.forget(&entities([1]));
      queue.lose(Target::Channels);
      queue.watch(Target::Channels);
      assert_eq!(queue.ask(&[Target::Channels]), Asked::Impossible);
      queue.register(Target::Channels, entity(2));
      assert_eq!(queue.ask(&[Target::Channels]), Asked::Wake);
   }

   #[test]
   fn some_places_can_always_be_missed() {
      for target in [
         Target::Overlays,
         Target::Panel,
         Target::ServerRail,
         Target::View(4),
      ] {
         let mut queue = Queue::default();
         queue.register(target, entity(3));
         queue.forget(&entities([3]));
         assert_eq!(queue.ask(&[target]), Asked::Impossible, "{target:?}");
      }
      for target in [
         Target::Settings,
         Target::ServerTooltip(4),
         Target::Dms,
         HERE,
      ] {
         let mut queue = Queue::default();
         queue.register(target, entity(3));
         queue.forget(&entities([3]));
         assert_eq!(queue.ask(&[target]), Asked::NothingShown, "{target:?}");
      }
   }

   #[test]
   fn a_place_pushed_out_by_others_is_unsure_again() {
      let mut queue = Queue::default();
      queue.register(Target::Messages, entity(0));
      for server in 1..=u32::try_from(Queue::MOST_SHOWN).unwrap() {
         queue.register(Target::ServerTooltip(server.into()), entity(server));
      }
      assert_eq!(queue.shown.len(), Queue::MOST_SHOWN);
      assert_eq!(queue.ask(&[Target::Messages]), Asked::Impossible);
   }

   #[test]
   fn all_message_boxes_are_asked_without_the_rest() {
      let mut queue = Queue::default();
      assert_eq!(queue.ask_composers(), Asked::Impossible);
      queue.watch(HERE);
      assert_eq!(queue.ask_composers(), Asked::NothingShown);
      queue.register(HERE, entity(1));
      queue.register(THERE, entity(2));
      queue.register(Target::Settings, entity(3));
      assert_eq!(queue.ask_composers(), Asked::Wake);
      assert_eq!(queue.ask_composers(), Asked::AlreadyWoken);
      assert_eq!(queue.take(), entities([1, 2]));
   }

   #[test]
   fn a_message_box_that_changes_its_channel_is_one_box() {
      let mut queue = Queue::default();
      queue.register(HERE, entity(1));
      queue.register(THERE, entity(1));
      assert_eq!(queue.shown, [(THERE, entity(1))]);
      queue.register(Target::Dms, entity(1));
      assert_eq!(queue.shown.len(), 2);
   }

   #[test]
   fn each_server_has_its_own_tooltip() {
      let mut queue = Queue::default();
      queue.register(Target::ServerTooltip(1), entity(1));
      queue.register(Target::ServerTooltip(2), entity(2));
      assert_eq!(queue.ask(&[Target::ServerTooltip(2)]), Asked::Wake);
      assert_eq!(queue.take(), entities([2]));
   }

   #[test]
   fn too_much_at_once_is_drawn_as_a_whole() {
      let mut queue = Queue::default();
      let most = u32::try_from(Queue::MOST_SHOWN).unwrap();
      for idx in 0..most {
         queue.register(HERE, entity(idx));
      }
      assert_eq!(queue.ask(&[HERE]), Asked::Wake);
      queue.register(THERE, entity(most));
      assert_eq!(queue.shown.len(), Queue::MOST_SHOWN);
      assert_eq!(queue.ask(&[THERE]), Asked::Impossible);
      assert_eq!(queue.stale.len(), Queue::MOST_STALE);
      queue.forget(&entities([0, 1]));
      assert_eq!(queue.ask(&[THERE]), Asked::AlreadyWoken);
   }

   #[test]
   fn rows_of_one_list_push_out_their_own_first() {
      let limits = [
         (Target::Members, 128),
         (Target::Channels, 96),
         (Target::Voice, 64),
      ];
      for (target, most) in limits {
         let mut queue = Queue::default();
         queue.register(HERE, entity(u32::MAX));
         for idx in 0..most + 10 {
            queue.register(target, entity(idx));
         }
         let rows = queue.shown.iter().filter(|(shown, _)| *shown == target);
         let rows = rows.map(|(_, id)| id.idx()).collect::<Vec<_>>();
         assert_eq!(rows, (10..most + 10).collect::<Vec<_>>());
         assert_eq!(queue.shown[0], (HERE, entity(u32::MAX)));
         assert!(queue.knows(target));
      }
   }

   #[test]
   fn giving_up_allows_a_new_wake() {
      let mut queue = Queue::default();
      queue.register(HERE, entity(1));
      assert_eq!(queue.ask(&[HERE]), Asked::Wake);
      queue.stop_trying();
      assert!(queue.take().is_empty());
      assert_eq!(queue.ask(&[HERE]), Asked::Wake);
      assert!(!queue.wake());
      queue.add([entity(8)]);
      assert_eq!(queue.take(), entities([1, 8]));
   }
}
