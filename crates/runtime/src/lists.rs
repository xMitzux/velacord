use std::{
   collections::{
      HashMap,
      HashSet,
   },
   sync::{
      Arc,
      LazyLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

pub const MOST_HIDDEN: usize = 2000;
pub const MOST_PINNED: usize = 200;
pub const MOST_MARKS: usize = 5000;
pub const MOST_MARK_CHARS: usize = 64;
pub const MOST_FADED: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SideList {
   Servers,
   DirectMessages,
   Channels,
   Members,
}

impl SideList {
   pub const ALL: [Self; 4] = [
      Self::Servers,
      Self::DirectMessages,
      Self::Channels,
      Self::Members,
   ];

   const fn slot(self) -> usize {
      match self {
         Self::Servers => 0,
         Self::DirectMessages => 1,
         Self::Channels => 2,
         Self::Members => 3,
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Abilities {
   pub hide: bool,
   pub pin:  bool,
   pub mark: bool,
   pub fade: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListMark {
   pub text:  String,
   pub color: Option<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RuleError {
   TooMany,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmHeading {
   pub id:        u64,
   pub at:        usize,
   pub title:     String,
   pub color:     Option<u32>,
   pub collapsed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DmLayout {
   pub hidden:   Vec<u64>,
   pub order:    Vec<u64>,
   pub headings: Vec<DmHeading>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadingAction {
   Rename,
   ChangeColor,
   MoveUp,
   MoveDown,
   Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmEvent {
   Toggled { id: u64, collapsed: bool },
   Chosen { id: u64, action: HeadingAction },
}

#[derive(Default)]
struct Rules {
   owner:  u64,
   list:   Option<SideList>,
   hidden: Vec<u64>,
   pinned: Vec<u64>,
   marks:  Vec<(u64, ListMark)>,
   faded:  Vec<u64>,
   plain:  Vec<u64>,
}

#[derive(Default)]
struct View {
   hidden: HashSet<u64>,
   pinned: Arc<[u64]>,
   marks:  HashMap<u64, Arc<[ListMark]>>,
   faded:  HashSet<u64>,
   plain:  HashSet<u64>,
}

struct Flags {
   hides:   AtomicBool,
   pins:    AtomicBool,
   marking: AtomicBool,
   fades:   AtomicBool,
   plains:  AtomicBool,
}

static RULES: RwLock<Vec<Rules>> = RwLock::new(Vec::new());
static VIEWS: LazyLock<[RwLock<View>; 4]> = LazyLock::new(Default::default);
static FLAGS: [Flags; 4] = [const {
   Flags {
      hides:   AtomicBool::new(false),
      pins:    AtomicBool::new(false),
      marking: AtomicBool::new(false),
      fades:   AtomicBool::new(false),
      plains:  AtomicBool::new(false),
   }
}; 4];

fn clean_mark(mark: ListMark) -> ListMark {
   let text = mark
      .text
      .chars()
      .filter(|c| !c.is_control())
      .take(MOST_MARK_CHARS)
      .collect::<String>();
   ListMark {
      text:  text.trim().to_owned(),
      color: mark.color,
   }
}

fn rebuild(list: SideList) {
   let rules = RULES.read().unwrap_or_else(PoisonError::into_inner);
   let mut view = View::default();
   let mut pinned = Vec::new();
   let mut marks = HashMap::<u64, Vec<ListMark>>::new();
   for rule in rules.iter().filter(|rule| rule.list == Some(list)) {
      view.hidden.extend(rule.hidden.iter().copied());
      view.faded.extend(rule.faded.iter().copied());
      view.plain.extend(rule.plain.iter().copied());
      for &id in &rule.pinned {
         if !pinned.contains(&id) {
            pinned.push(id);
         }
      }
      for (id, mark) in &rule.marks {
         marks.entry(*id).or_default().push(mark.clone());
      }
   }
   drop(rules);
   pinned.retain(|id| !view.hidden.contains(id));
   view.pinned = pinned.into();
   view.marks = marks
      .into_iter()
      .map(|(id, marks)| (id, marks.into()))
      .collect();
   let flags = &FLAGS[list.slot()];
   flags
      .hides
      .store(!view.hidden.is_empty(), Ordering::Release);
   flags.pins.store(!view.pinned.is_empty(), Ordering::Release);
   flags
      .marking
      .store(!view.marks.is_empty(), Ordering::Release);
   flags.fades.store(!view.faded.is_empty(), Ordering::Release);
   flags
      .plains
      .store(!view.plain.is_empty(), Ordering::Release);
   *VIEWS[list.slot()]
      .write()
      .unwrap_or_else(PoisonError::into_inner) = view;
   if let Some(platform) = crate::platform() {
      platform.list_changed(list);
   }
}

fn edit(owner: u64, list: SideList, change: impl FnOnce(&mut Rules)) {
   {
      let mut rules = RULES.write().unwrap_or_else(PoisonError::into_inner);
      let at = match rules.iter().position(|rule| rule.owner == owner) {
         Some(at) => at,
         None => {
            rules.push(Rules {
               owner,
               list: Some(list),
               ..Rules::default()
            });
            rules.len() - 1
         },
      };
      change(&mut rules[at]);
   }
   rebuild(list);
}

pub fn hide(owner: u64, list: SideList, ids: &[u64]) -> Result<(), RuleError> {
   if ids.len() > MOST_HIDDEN {
      return Err(RuleError::TooMany);
   }
   let mut ids = ids.to_vec();
   ids.sort_unstable();
   ids.dedup();
   edit(owner, list, |rule| rule.hidden = ids);
   Ok(())
}

pub fn pin(owner: u64, list: SideList, ids: &[u64]) -> Result<(), RuleError> {
   if ids.len() > MOST_PINNED {
      return Err(RuleError::TooMany);
   }
   let mut seen = HashSet::new();
   let ids = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
   edit(owner, list, |rule| rule.pinned = ids);
   Ok(())
}

pub fn mark(owner: u64, list: SideList, marks: Vec<(u64, ListMark)>) -> Result<(), RuleError> {
   if marks.len() > MOST_MARKS {
      return Err(RuleError::TooMany);
   }
   let marks = marks
      .into_iter()
      .map(|(id, mark)| (id, clean_mark(mark)))
      .filter(|(_, mark)| !mark.text.is_empty())
      .collect();
   edit(owner, list, |rule| rule.marks = marks);
   Ok(())
}

pub fn fade(owner: u64, list: SideList, ids: &[u64]) -> Result<(), RuleError> {
   if ids.len() > MOST_FADED {
      return Err(RuleError::TooMany);
   }
   let ids = ids.to_vec();
   edit(owner, list, |rule| rule.faded = ids);
   Ok(())
}

pub fn hide_buttons(owner: u64, list: SideList, ids: &[u64]) -> Result<(), RuleError> {
   if ids.len() > MOST_FADED {
      return Err(RuleError::TooMany);
   }
   let ids = ids.to_vec();
   edit(owner, list, |rule| rule.plain = ids);
   Ok(())
}

pub fn clear(owner: u64, list: SideList) {
   edit(owner, list, |rule| {
      rule.hidden.clear();
      rule.pinned.clear();
      rule.marks.clear();
      rule.faded.clear();
      rule.plain.clear();
   });
}

pub fn drop_owner(owner: u64) {
   let list = {
      let mut rules = RULES.write().unwrap_or_else(PoisonError::into_inner);
      let Some(at) = rules.iter().position(|rule| rule.owner == owner) else {
         return;
      };
      rules.remove(at).list
   };
   if let Some(list) = list {
      rebuild(list);
   }
}

#[must_use]
pub fn hides(list: SideList) -> bool {
   FLAGS[list.slot()].hides.load(Ordering::Acquire)
}

#[must_use]
pub fn pins(list: SideList) -> bool {
   FLAGS[list.slot()].pins.load(Ordering::Acquire)
}

#[must_use]
pub fn marking(list: SideList) -> bool {
   FLAGS[list.slot()].marking.load(Ordering::Acquire)
}

#[must_use]
pub fn hidden(list: SideList, id: u64) -> bool {
   hides(list)
      && VIEWS[list.slot()]
         .read()
         .is_ok_and(|view| view.hidden.contains(&id))
}

#[must_use]
pub fn pinned(list: SideList) -> Arc<[u64]> {
   VIEWS[list.slot()]
      .read()
      .map_or_else(|_| Arc::from([]), |view| Arc::clone(&view.pinned))
}

#[must_use]
pub fn fades(list: SideList) -> bool {
   FLAGS[list.slot()].fades.load(Ordering::Acquire)
}

#[must_use]
pub fn faded(list: SideList, id: u64) -> bool {
   fades(list)
      && VIEWS[list.slot()]
         .read()
         .is_ok_and(|view| view.faded.contains(&id))
}

#[must_use]
pub fn plain(list: SideList, id: u64) -> bool {
   FLAGS[list.slot()].plains.load(Ordering::Acquire)
      && VIEWS[list.slot()]
         .read()
         .is_ok_and(|view| view.plain.contains(&id))
}

#[must_use]
pub fn marks(list: SideList, id: u64) -> Option<Arc<[ListMark]>> {
   if !marking(list) {
      return None;
   }
   VIEWS[list.slot()].read().ok()?.marks.get(&id).cloned()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn mark_of(text: &str) -> ListMark {
      ListMark {
         text:  text.to_owned(),
         color: None,
      }
   }

   #[test]
   fn rules_merge_and_go_away_with_their_owner() {
      let (first, second) = (9_001, 9_002);
      hide(first, SideList::Servers, &[5, 6, 6]).unwrap();
      hide(second, SideList::Servers, &[7]).unwrap();
      assert!(hidden(SideList::Servers, 5) && hidden(SideList::Servers, 7));
      assert!(!hidden(SideList::Channels, 5));
      drop_owner(first);
      assert!(!hidden(SideList::Servers, 5) && hidden(SideList::Servers, 7));
      drop_owner(second);
      assert!(!hides(SideList::Servers));
   }

   #[test]
   fn pins_keep_order_and_skip_hidden_ids() {
      let owner = 9_101;
      pin(owner, SideList::DirectMessages, &[3, 1, 3, 2]).unwrap();
      assert_eq!(&*pinned(SideList::DirectMessages), &[3, 1, 2]);
      let other = 9_102;
      hide(other, SideList::DirectMessages, &[1]).unwrap();
      assert_eq!(&*pinned(SideList::DirectMessages), &[3, 2]);
      drop_owner(owner);
      drop_owner(other);
      assert!(!pins(SideList::DirectMessages));
   }

   #[test]
   fn faded_rows_come_back_with_their_owner() {
      let (first, second) = (9_301, 9_302);
      fade(first, SideList::Servers, &[41, 42]).unwrap();
      fade(second, SideList::Servers, &[42]).unwrap();
      assert!(faded(SideList::Servers, 41) && faded(SideList::Servers, 42));
      clear(first, SideList::Servers);
      assert!(!faded(SideList::Servers, 41) && faded(SideList::Servers, 42));
      drop_owner(second);
      assert!(!fades(SideList::Servers));
      assert_eq!(
         fade(first, SideList::Servers, &vec![1; MOST_FADED + 1]),
         Err(RuleError::TooMany)
      );
      drop_owner(first);
   }

   #[test]
   fn only_the_named_rows_lose_their_buttons() {
      let owner = 9_401;
      hide_buttons(owner, SideList::Members, &[51]).unwrap();
      assert!(plain(SideList::Members, 51) && !plain(SideList::Members, 52));
      assert!(!faded(SideList::Members, 51));
      hide_buttons(owner, SideList::Members, &[]).unwrap();
      assert!(!plain(SideList::Members, 51));
      assert_eq!(
         hide_buttons(owner, SideList::Members, &vec![1; MOST_FADED + 1]),
         Err(RuleError::TooMany)
      );
      drop_owner(owner);
   }

   #[test]
   fn marks_are_trimmed_and_capped() {
      let owner = 9_201;
      let long = "x".repeat(MOST_MARK_CHARS + 20);
      mark(owner, SideList::Members, vec![
         (1, mark_of("  new\n ")),
         (2, mark_of("   ")),
         (3, mark_of(&long)),
      ])
      .unwrap();
      assert_eq!(marks(SideList::Members, 1).unwrap()[0].text, "new");
      assert!(marks(SideList::Members, 2).is_none());
      assert_eq!(
         marks(SideList::Members, 3).unwrap()[0].text.chars().count(),
         MOST_MARK_CHARS
      );
      let too_many = (0..=MOST_MARKS as u64)
         .map(|id| (id, mark_of("a")))
         .collect();
      assert_eq!(
         mark(owner, SideList::Members, too_many),
         Err(RuleError::TooMany)
      );
      drop_owner(owner);
      assert!(!marking(SideList::Members));
   }
}
