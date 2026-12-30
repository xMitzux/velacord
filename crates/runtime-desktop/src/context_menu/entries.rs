use std::{
   collections::VecDeque,
   iter,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicU64,
         Ordering,
      },
      mpsc::{
         Sender,
         channel,
      },
   },
};

use phoenix_runtime::{
   IconChoice,
   LookOfRow,
   PluginAction,
   PluginTab,
   WhereInMenu,
};

use super::{
   answers,
   message,
};
use crate::{
   switches::{
      Flag,
      locked,
   },
   threads,
};

const MENUS: [WhereInMenu; 9] = [
   WhereInMenu::Message,
   WhereInMenu::User,
   WhereInMenu::Channel,
   WhereInMenu::Guild,
   WhereInMenu::Role,
   WhereInMenu::StreamQuality,
   WhereInMenu::WatchedStream,
   WhereInMenu::Camera,
   WhereInMenu::Folder,
];

fn number(menu: WhereInMenu) -> usize {
   let at = MENUS.iter().position(|known| *known == menu);
   at.unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
   pub(super) menu: WhereInMenu,
   pub(super) id:   u64,
   channel:         u64,
}

impl Target {
   pub(super) const fn new(menu: WhereInMenu, id: u64) -> Self {
      Self {
         menu,
         id,
         channel: 0,
      }
   }

   pub(super) const fn message(id: u64, channel: u64) -> Self {
      Self {
         menu: WhereInMenu::Message,
         id,
         channel,
      }
   }

   pub(super) fn place(menu: WhereInMenu) -> Self {
      Self::new(menu, number(menu) as u64)
   }

   pub(super) fn json_of_message(self) -> Option<String> {
      let is_message = self.menu == WhereInMenu::Message;
      is_message.then(|| message::json(self.id, self.channel))
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
   Plugin { action: u64, child: Option<u32> },
   Tab(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Look {
   pub(super) label:  String,
   pub(super) icon:   Option<String>,
   pub(super) danger: bool,
}

impl Look {
   fn new(label: &str, icon: Option<&IconChoice>, danger: bool) -> Self {
      let icon = match icon {
         Some(IconChoice::Mana(name)) => Some(name.clone()),
         Some(IconChoice::Svg(_) | IconChoice::Url(_)) | None => None,
      };
      Self {
         label: label.to_owned(),
         icon,
         danger,
      }
   }

   pub(super) fn of(row: &LookOfRow) -> Self {
      Self::new(&row.label, row.icon.as_ref(), row.danger)
   }
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
   pub(super) id:     u64,
   pub(super) look:   Look,
   pub(super) parent: Option<u64>,
   pub(super) owner:  Owner,
   priority:          i32,
   asks:              bool,
   menu:              WhereInMenu,
}

const PLUGIN_IDS: u64 = 1 << 48;
const TAB_IDS: u64 = 1 << 56;
const GROWN_IDS: u64 = 1 << 63;
const MOST_GROWN: usize = 128;

static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static USED: [Flag; MENUS.len()] = [const { Flag::off() }; MENUS.len()];

pub(super) fn is_used(menu: WhereInMenu) -> bool {
   USED[number(menu)].is_on()
}

fn change(edit: impl FnOnce(&mut Vec<Entry>)) {
   {
      let mut entries = locked(&ENTRIES);
      edit(&mut entries);
      entries.sort_by_key(|entry| (entry.priority, entry.id));
      for (menu, used) in MENUS.iter().zip(&USED) {
         used.turn(entries.iter().any(|entry| entry.menu == *menu));
      }
      if !entries.is_empty() {
         worker();
      }
   }
   answers::forget_all();
}

pub fn plugin_row_came(action: &PluginAction) {
   static NEXT: AtomicU64 = AtomicU64::new(PLUGIN_IDS);
   let rows = iter::once(&action.row).chain(&action.children);
   let first = NEXT.fetch_add(1 + action.children.len() as u64, Ordering::Relaxed);
   let places = iter::once(None).chain((0..).map(Some));
   let new = rows.zip(places).zip(first..).map(|((row, child), id)| {
      Entry {
         id,
         look: Look::of(row),
         parent: child.map(|_| first),
         owner: Owner::Plugin {
            action: action.id,
            child,
         },
         priority: action.priority,
         asks: action.conditional && child.is_none(),
         menu: action.target,
      }
   });
   change(|entries| entries.extend(new));
}

pub fn plugin_row_left(action: u64) {
   change(|entries| {
      entries.retain(
         |entry| !matches!(entry.owner, Owner::Plugin { action: owner, .. } if owner == action),
      );
   });
}

pub fn plugin_tab_came(tab: &PluginTab) {
   static NEXT: AtomicU64 = AtomicU64::new(TAB_IDS);
   let entry = Entry {
      id:       NEXT.fetch_add(1, Ordering::Relaxed),
      look:     Look::new(&tab.title, tab.icon.as_ref(), false),
      parent:   None,
      owner:    Owner::Tab(tab.id),
      priority: tab.priority,
      asks:     false,
      menu:     WhereInMenu::Message,
   };
   change(|entries| entries.push(entry));
}

pub fn plugin_tab_left(tab: u64) {
   change(|entries| entries.retain(|entry| entry.owner != Owner::Tab(tab)));
}

impl Entry {
   const fn is_grown(&self) -> bool {
      self.id & GROWN_IDS != 0
   }

   fn is_shown(&self, target: Target) -> bool {
      let Owner::Plugin { action, .. } = self.owner else {
         return true;
      };
      let ask = || {
         target.json_of_message().map_or_else(
            || phoenix_runtime::wasm_menu_asked(action, target.menu, target.id),
            |message| phoenix_runtime::wasm_action_asked(action, &message),
         )
      };
      !self.asks || answers::shown((self.id, target.id), ask)
   }
}

pub(super) struct Shown {
   pub(super) entry:    Entry,
   pub(super) children: Vec<Entry>,
}

pub(super) fn entries_for(target: Target) -> Vec<Shown> {
   answers::menu_built(target.id);
   let mut entries = locked(&ENTRIES).clone();
   entries.retain(|entry| entry.menu == target.menu);
   let (rows, children): (Vec<_>, Vec<_>) = entries
      .into_iter()
      .partition(|entry| entry.parent.is_none());
   let shown = rows.into_iter().filter(|entry| entry.is_shown(target));
   shown
      .map(|entry| {
         let own = children
            .iter()
            .filter(|child| child.parent == Some(entry.id));
         Shown {
            children: own.cloned().collect(),
            entry,
         }
      })
      .collect()
}

fn asked_rows(children: &[Entry], parent: u64, target: Target) -> Option<Vec<LookOfRow>> {
   if target.menu == WhereInMenu::Message {
      return None;
   }
   let owner = children.first()?.owner;
   answers::rows((parent, target.id), || {
      match owner {
         Owner::Plugin { action, .. } => {
            phoenix_runtime::wasm_menu_children(action, target.menu, target.id)
         },
         Owner::Tab(_) => None,
      }
   })
}

fn relabel(children: &mut [Entry], rows: &[LookOfRow]) {
   if rows.len() == children.len() {
      for (child, row) in children.iter_mut().zip(rows) {
         child.look = Look::of(row);
      }
   }
}

pub(super) fn inline_rows(mut shown: Shown, target: Target) -> Vec<Entry> {
   if let Some(rows) = asked_rows(&shown.children, shown.entry.id, target) {
      relabel(&mut shown.children, &rows);
   }
   shown.children
}

fn grows(children: &[Entry], rows: &[LookOfRow]) -> bool {
   let is_from_plugin = |entry: &Entry| matches!(entry.owner, Owner::Plugin { .. });
   !rows.is_empty() && rows.len() != children.len() && children.first().is_some_and(is_from_plugin)
}

fn grown(children: &[Entry], rows: &[LookOfRow]) -> Option<Vec<Entry>> {
   let first = children.first()?;
   let parent = first.parent?;
   let Owner::Plugin { action, .. } = first.owner else {
      return None;
   };
   let registered = u32::try_from(children.len()).unwrap_or(u32::MAX);
   let rows = rows.iter().take(MOST_GROWN).zip(0_u32..);
   let entries = rows.map(|(row, at)| {
      Entry {
         id: GROWN_IDS | (parent << 8) | u64::from(at),
         look: Look::of(row),
         owner: Owner::Plugin {
            action,
            child: Some(registered.saturating_add(at)),
         },
         asks: false,
         ..*first
      }
   });
   Some(entries.collect())
}

fn filled(mut children: Vec<Entry>, rows: Option<&[LookOfRow]>) -> Vec<Entry> {
   let Some(rows) = rows else {
      return children;
   };
   if grows(&children, rows) {
      return grown(&children, rows).unwrap_or(children);
   }
   relabel(&mut children, rows);
   children
}

pub(super) fn rows_below(parent: u64, target: Target) -> Vec<Entry> {
   let mut children = locked(&ENTRIES).clone();
   children.retain(|entry| entry.parent == Some(parent));
   let key = (parent, target.id);
   let rows = answers::kept_rows(key).or_else(|| {
      let rows = asked_rows(&children, parent, target)?;
      if grows(&children, &rows) {
         answers::keep_rows(key, rows.clone());
      }
      Some(rows)
   });
   filled(children, rows.as_deref())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Click {
   entry:  u64,
   target: Target,
   owner:  Option<Owner>,
}

impl Click {
   pub(super) fn on(entry: &Entry, target: Target) -> Self {
      Self {
         entry: entry.id,
         target,
         owner: entry.is_grown().then_some(entry.owner),
      }
   }

   pub(super) fn send(self) {
      if worker().send(self).is_err() {
         log::warn!("desktop context menu: nothing runs clicks any more");
      }
   }

   fn run(self) {
      let registered = || {
         let is_ours = |entry: &&Entry| entry.id == self.entry;
         locked(&ENTRIES)
            .iter()
            .find(is_ours)
            .map(|entry| entry.owner)
      };
      if let Some(owner) = self.owner.or_else(registered) {
         press(owner, self.target);
      }
      answers::forget(self.target.id);
   }
}

fn press(owner: Owner, target: Target) {
   match (owner, target.json_of_message()) {
      (Owner::Plugin { action, child }, Some(message)) => {
         phoenix_runtime::wasm_action_press(action, child, &message);
      },
      (Owner::Plugin { action, child }, None) => {
         phoenix_runtime::wasm_menu_press(action, child, target.menu, target.id);
      },
      (Owner::Tab(tab), Some(message)) => {
         match message::author(&message) {
            Some(author) => phoenix_runtime::wasm_tab_opened(tab, author),
            None => phoenix_ui_desktop::toast("This message doesn't say who wrote it"),
         }
      },
      (Owner::Tab(_), None) => {},
   }
}

fn worker() -> &'static Sender<Click> {
   static WORKER: OnceLock<Sender<Click>> = OnceLock::new();
   WORKER.get_or_init(|| {
      threads::queue("velacord-msg-act", Click::run).unwrap_or_else(|err| {
         log::error!("desktop context menu: {err}, clicks do nothing");
         channel().0
      })
   })
}

pub(super) struct Tokens<T>(Mutex<VecDeque<(u64, T)>>);

impl<T: Copy + PartialEq> Tokens<T> {
   const MOST: usize = 512;

   pub(super) const fn new() -> Self {
      Self(Mutex::new(VecDeque::new()))
   }

   fn push(list: &mut VecDeque<(u64, T)>, value: T) -> u64 {
      static NEXT: AtomicU64 = AtomicU64::new(1);
      let token = NEXT.fetch_add(1, Ordering::Relaxed);
      while list.len() >= Self::MOST {
         list.pop_front();
      }
      list.push_back((token, value));
      token
   }

   pub(super) fn add(&self, value: T) -> u64 {
      Self::push(&mut locked(&self.0), value)
   }

   fn push_once(list: &mut VecDeque<(u64, T)>, value: T) -> u64 {
      let known = list.iter().rposition(|(_, known)| *known == value);
      match known.and_then(|at| list.remove(at)) {
         Some(known) => {
            list.push_back(known);
            known.0
         },
         None => Self::push(list, value),
      }
   }

   pub(super) fn add_once(&self, value: T) -> u64 {
      Self::push_once(&mut locked(&self.0), value)
   }

   pub(super) fn get(&self, token: u64) -> Option<T> {
      let is_meant = |held: &&(u64, T)| held.0 == token;
      locked(&self.0).iter().rfind(is_meant).map(|held| held.1)
   }
}

#[cfg(test)]
mod tests {
   use std::collections::HashSet;

   use super::*;

   const PARENT: u64 = PLUGIN_IDS + 7;

   fn child(at: u32, label: &str) -> Entry {
      Entry {
         id:       PARENT + 1 + u64::from(at),
         look:     Look::new(label, None, false),
         parent:   Some(PARENT),
         owner:    Owner::Plugin {
            action: 42,
            child:  Some(at),
         },
         priority: 3,
         asks:     false,
         menu:     WhereInMenu::Channel,
      }
   }

   fn row(label: &str, icon: Option<&str>) -> LookOfRow {
      LookOfRow {
         label:  label.to_owned(),
         icon:   icon.map(|name| IconChoice::Mana(name.to_owned())),
         danger: false,
      }
   }

   fn labels(entries: &[Entry]) -> Vec<&str> {
      entries
         .iter()
         .map(|entry| entry.look.label.as_str())
         .collect()
   }

   #[test]
   fn a_menu_that_is_built_again_keeps_its_tokens() {
      let tokens = Tokens::new();
      let first = tokens.add_once(1);
      let second = tokens.add_once(2);
      assert_ne!(first, second);
      assert_eq!(tokens.add_once(1), first);
      assert_eq!(tokens.add_once(2), second);
      assert_eq!(locked(&tokens.0).len(), 2);
      for value in 10..10 + Tokens::<usize>::MOST - 1 {
         tokens.add_once(value);
      }
      assert_eq!(tokens.get(second), Some(2));
      assert_eq!(tokens.get(first), None);
      assert_eq!(tokens.add_once(2), second);
      assert_ne!(tokens.add_once(1), first);
      assert_eq!(locked(&tokens.0).len(), Tokens::<usize>::MOST);
   }

   #[test]
   fn every_click_can_have_its_own_token() {
      let tokens = Tokens::new();
      let (first, second) = (tokens.add(5), tokens.add(5));
      assert_ne!(first, second);
      assert_eq!([first, second].map(|token| tokens.get(token)), [Some(5); 2]);
   }

   #[test]
   fn as_many_rows_only_change_the_look() {
      let children = vec![child(0, "Hide"), child(1, "Show")];
      let rows = [row("Hide them", None), row("Show them", Some("Eye"))];
      let filled = filled(children, Some(&rows));
      assert_eq!(labels(&filled), ["Hide them", "Show them"]);
      assert_eq!(filled[1].look.icon.as_deref(), Some("Eye"));
      assert_eq!(filled[1].id, PARENT + 2);
      assert!(!filled.iter().any(Entry::is_grown));
   }

   #[test]
   fn without_rows_the_registered_children_stay() {
      for rows in [None, Some(&[][..])] {
         let filled = filled(vec![child(0, "Pick")], rows);
         assert_eq!(labels(&filled), ["Pick"]);
         assert_eq!(filled[0].id, PARENT + 1);
      }
   }

   #[test]
   fn more_rows_are_numbered_after_the_registered_ones() {
      let rows = [
         row("Later (4)", None),
         row("Work (1)", Some("CheckmarkLarge")),
         row("New category", Some("FolderPlus")),
      ];
      let filled = filled(vec![child(0, "Pick")], Some(&rows));
      assert_eq!(labels(&filled), ["Later (4)", "Work (1)", "New category"]);
      assert_eq!(filled[1].look.icon.as_deref(), Some("CheckmarkLarge"));
      for (entry, at) in filled.iter().zip(1..) {
         assert!(entry.is_grown());
         assert_eq!(
            (entry.parent, entry.menu),
            (Some(PARENT), WhereInMenu::Channel)
         );
         assert_eq!(entry.owner, Owner::Plugin {
            action: 42,
            child:  Some(at),
         });
      }
      let ids: HashSet<u64> = filled.iter().map(|entry| entry.id).collect();
      assert_eq!(ids.len(), 3);
   }

   #[test]
   fn a_submenu_grows_only_so_far() {
      let rows: Vec<LookOfRow> = (0..MOST_GROWN + 20)
         .map(|at| row(&format!("Row {at}"), None))
         .collect();
      let filled = filled(vec![child(0, "Pick")], Some(&rows));
      assert_eq!(filled.len(), MOST_GROWN);
   }

   #[test]
   fn only_the_submenu_of_a_plugin_grows() {
      let mut tab = child(0, "Pick");
      tab.owner = Owner::Tab(0);
      let rows = [row("One", None), row("Two", None)];
      assert_eq!(labels(&filled(vec![tab], Some(&rows))), ["Pick"]);
   }

   #[test]
   fn grown_rows_have_ids_of_their_own() {
      let ids = |parent: u64| {
         let mut first = child(0, "Pick");
         first.parent = Some(parent);
         let rows = [row("One", None), row("Two", None)];
         filled(vec![first], Some(&rows))
            .into_iter()
            .map(|entry| entry.id)
      };
      let all: HashSet<u64> = ids(PARENT).chain(ids(PARENT + 1)).collect();
      assert_eq!(all.len(), 4);
      for id in [PARENT, TAB_IDS + 3] {
         let entry = Entry {
            id,
            ..child(0, "Pick")
         };
         assert!(!entry.is_grown());
      }
   }

   #[test]
   fn a_place_is_told_by_its_number() {
      let ids = [
         WhereInMenu::StreamQuality,
         WhereInMenu::WatchedStream,
         WhereInMenu::Camera,
         WhereInMenu::Folder,
      ];
      assert_eq!(ids.map(|menu| Target::place(menu).id), [5, 6, 7, 8]);
   }
}
