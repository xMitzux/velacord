#![allow(dead_code)]

use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use crate::velacord::plugin::{
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};

const MOST_MARKS: usize = 400;

struct Shelf {
   rules: Rules,
   shown: Vec<(u64, String)>,
}

#[derive(Default)]
struct Marks {
   decorator: Option<Decorator>,
   shelves:   Vec<Shelf>,
   people:    BTreeMap<u64, (String, u32)>,
}

thread_local! {
   static MARKS: RefCell<Marks> = RefCell::default();
}

pub fn start(tag: u32, chat: Option<&str>, lists: &[SideList]) {
   let decorator = chat.and_then(|place| match decorate(tag, place, 0) {
      Ok(decorator) => Some(decorator),
      Err(err) => {
         write(Level::Info, &format!("no {place} decoration: {}", err.name()));
         None
      },
   });
   let shelves = lists
      .iter()
      .filter(|list| abilities(**list).mark)
      .filter_map(|list| rules_for(*list).ok())
      .map(|rules| Shelf {
         rules,
         shown: Vec::new(),
      })
      .collect();
   MARKS.with_borrow_mut(|marks| {
      marks.decorator = decorator;
      marks.shelves = shelves;
   });
   publish();
}

pub fn stop_chat() {
   MARKS.with_borrow_mut(|marks| marks.decorator = None);
}

pub fn stop_lists() {
   MARKS.with_borrow_mut(|marks| {
      for shelf in &marks.shelves {
         shelf.rules.clear();
      }
      marks.shelves.clear();
   });
}

fn publish() {
   MARKS.with_borrow_mut(|marks| {
      let wanted = marks
         .people
         .iter()
         .take(MOST_MARKS)
         .map(|(user, (text, _))| (*user, text.clone()))
         .collect::<Vec<_>>();
      let colors = marks.people.iter().map(|(user, (_, color))| (*user, *color)).collect::<BTreeMap<_, _>>();
      for shelf in &mut marks.shelves {
         if wanted == shelf.shown {
            continue;
         }
         let list = wanted
            .iter()
            .map(|(user, text)| Marked {
               id:   *user,
               mark: Mark {
                  text:  text.clone(),
                  color: colors.get(user).copied(),
               },
            })
            .collect::<Vec<_>>();
         match shelf.rules.mark(&list) {
            Ok(()) => shelf.shown.clone_from(&wanted),
            Err(err) => write(Level::Info, &format!("marking people: {}", err.name())),
         }
      }
   });
}

fn refresh(user: Option<u64>) {
   MARKS.with_borrow(|marks| {
      if let Some(decorator) = &marks.decorator {
         decorator.invalidate(user);
      }
   });
   publish();
}

pub fn set(user: u64, text: &str, color: u32) -> bool {
   let changed = MARKS.with_borrow_mut(|marks| {
      let fresh = (text.to_owned(), color);
      if marks.people.get(&user) == Some(&fresh) {
         return false;
      }
      marks.people.insert(user, fresh);
      true
   });
   if changed {
      refresh(Some(user));
   }
   changed
}

pub fn set_many(found: Vec<(u64, String, u32)>) {
   let changed = MARKS.with_borrow_mut(|marks| {
      let mut changed = false;
      for (user, text, color) in found {
         let fresh = (text, color);
         if marks.people.get(&user) != Some(&fresh) {
            marks.people.insert(user, fresh);
            changed = true;
         }
      }
      changed
   });
   if changed {
      refresh(None);
   }
}

pub fn remove(user: u64) {
   let removed = MARKS.with_borrow_mut(|marks| marks.people.remove(&user).is_some());
   if removed {
      refresh(Some(user));
   }
}

pub fn clear() {
   MARKS.with_borrow_mut(|marks| marks.people.clear());
   refresh(None);
}

pub fn has(user: u64) -> bool {
   MARKS.with_borrow(|marks| marks.people.contains_key(&user))
}

pub fn label(user: u64) -> Option<String> {
   MARKS.with_borrow(|marks| marks.people.get(&user).map(|(text, _)| text.clone()))
}

pub fn count() -> usize {
   MARKS.with_borrow(|marks| marks.people.len())
}

pub fn render(user: u64) -> Option<Rendered> {
   let (text, color) = MARKS.with_borrow(|marks| marks.people.get(&user).cloned())?;
   Some(Rendered {
      pieces: vec![Piece {
         text,
         color: Some(color),
         icons: Vec::new(),
      }],
      tint:   None,
   })
}
