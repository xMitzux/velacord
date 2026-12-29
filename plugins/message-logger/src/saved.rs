use std::{
   borrow::Cow,
   cell::RefCell,
   collections::HashMap,
   hash::{
      DefaultHasher,
      Hash as _,
      Hasher as _,
   },
   ops::Range,
};

use velacord_sdk::{
   FromJson as _,
   ToJson as _,
   app,
   store,
};

use crate::{
   Options,
   copies,
   excluded,
   excluded_entry,
   memory::{
      Change,
      Disk,
      Entries,
      Entry,
      File,
      has_history,
      last_at,
   },
};

pub const PREFIX: &str = "history:";
const MOST_ROWS: usize = 512;
const MOST_BYTES: usize = 1_000_000;
const DAY_MS: f64 = 86_400_000.0;
const USUAL_DAYS: f64 = 30.0;

#[derive(Clone, Debug, PartialEq, Eq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Row {
   id:          u64,
   author:      Option<u64>,
   bot:         Option<bool>,
   guild:       Option<u64>,
   pub channel: Option<u64>,
   content:     String,
   message:     Option<String>,
   attachments: Vec<File>,
   deleted_at:  Option<u64>,
   changes:     Vec<Change>,
}

impl Row {
   fn of(id: u64, entry: &Entry) -> Self {
      Self {
         id,
         author: entry.author,
         bot: entry.bot,
         guild: entry.guild,
         channel: entry.channel,
         content: entry.content.clone(),
         message: entry.message.clone(),
         attachments: entry.files.clone(),
         deleted_at: entry.deleted_at,
         changes: entry.changes.clone(),
      }
   }

   fn entry(self, copy: Option<copies::About>) -> Option<(u64, Entry)> {
      if self.changes.iter().any(|change| change.at == 0) {
         return None;
      }
      let fits = copy.filter(|copy| copy.id == Some(self.id) && self.author == Some(copy.author));
      let entry = Entry {
         content:    self.content,
         files:      self.attachments,
         changes:    self.changes,
         deleted_at: self.deleted_at,
         channel:    self.channel,
         guild:      self.guild,
         author:     self.author,
         bot:        self.bot.or(fits.map(|copy| copy.bot)),
         message:    self.message.filter(|_| fits.is_some()),
      };
      has_history(&entry).then_some((self.id, entry))
   }
}

fn oldest_allowed(days: f64, now: u64) -> u64 {
   let days = if days.is_finite() {
      days.floor().max(0.0)
   } else {
      USUAL_DAYS
   };
   if days == 0.0 {
      return 0;
   }
   now.saturating_sub((days * DAY_MS) as u64)
}

struct SavedText {
   fingerprint: u64,
   place:       Range<usize>,
}

#[derive(Default)]
struct List {
   text: String,
   rows: HashMap<u64, SavedText>,
}

thread_local! {
   static LAST: RefCell<List> = RefCell::default();
}

fn fingerprint(entry: &Entry) -> u64 {
   let mut hasher = DefaultHasher::new();
   entry.hash(&mut hasher);
   hasher.finish()
}

impl List {
   fn row(&self, id: u64, fingerprint: u64) -> Option<&str> {
      let row = self
         .rows
         .get(&id)
         .filter(|row| row.fingerprint == fingerprint)?;
      self.text.get(row.place.clone())
   }

   fn next(&self, entries: &Entries, oldest: u64, allowed: impl Fn(&Entry) -> bool) -> Self {
      let mut newest = entries
         .iter()
         .filter(|(_, entry)| has_history(entry) && last_at(entry) >= oldest && allowed(entry))
         .map(|(id, entry)| (last_at(entry), *id, entry))
         .collect::<Vec<_>>();
      newest.sort_unstable_by_key(|(at, id, _)| std::cmp::Reverse((*at, *id)));
      let mut size = 1;
      let mut chosen = Vec::new();
      for (_, id, entry) in newest.into_iter().take(MOST_ROWS) {
         let fingerprint = fingerprint(entry);
         let row = self
            .row(id, fingerprint)
            .map_or_else(|| Cow::Owned(Row::of(id, entry).to_json()), Cow::Borrowed);
         if row.len() + 2 > MOST_BYTES {
            continue;
         }
         if size + row.len() + 1 > MOST_BYTES {
            break;
         }
         size += row.len() + 1;
         chosen.push((id, fingerprint, row));
      }
      if chosen.is_empty() {
         return Self::default();
      }
      let mut text = String::with_capacity(size);
      let mut rows = HashMap::with_capacity(chosen.len());
      for (id, fingerprint, row) in chosen.into_iter().rev() {
         text.push(if text.is_empty() { '[' } else { ',' });
         let start = text.len();
         text.push_str(&row);
         rows.insert(id, SavedText {
            fingerprint,
            place: start..text.len(),
         });
      }
      text.push(']');
      Self { text, rows }
   }
}

pub fn key(account: u64) -> String {
   format!("{PREFIX}{account}")
}

pub struct Saved<'a>(pub &'a Options);

impl Disk for Saved<'_> {
   fn load(&self, account: u64) -> Entries {
      if !self.0.keep_across_restarts {
         return Entries::new();
      }
      let Some(text) = store::read(&key(account)) else {
         return Entries::new();
      };
      let Some(rows) = Vec::<Row>::parse(&text) else {
         app::warn("the saved history could not be read");
         return Entries::new();
      };
      let oldest = oldest_allowed(self.0.days_to_keep, app::clock());
      rows
         .into_iter()
         .filter_map(|row| {
            let copy = row.message.as_deref().and_then(copies::about);
            row.entry(copy)
         })
         .filter(|(_, entry)| {
            last_at(entry) >= oldest
               && !excluded(self.0, entry.bot, entry.author, entry.channel, entry.guild)
         })
         .collect()
   }

   fn save(&self, account: u64, entries: &Entries) -> bool {
      if !self.0.keep_across_restarts {
         return true;
      }
      let oldest = oldest_allowed(self.0.days_to_keep, app::clock());
      let allowed = |entry: &Entry| !excluded_entry(self.0, entry, Some(account));
      let list = LAST.with_borrow(|last| last.next(entries, oldest, allowed));
      let saved = if list.rows.is_empty() {
         store::forget(&key(account));
         true
      } else {
         store::write(&key(account), &list.text)
            .inspect_err(|err| app::warn(&format!("saving the history: {}", err.name())))
            .is_ok()
      };
      LAST.set(list);
      saved
   }
}

pub fn erase(except: Option<u64>) {
   LAST.take();
   let kept = except.map(key);
   for key in store::keys() {
      if key.starts_with(PREFIX) && kept.as_ref() != Some(&key) {
         store::forget(&key);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const COPY: &str = r#"{"id":"1454109000000000001","author":{"id":"333","username":"ada"},"content":"see you at 8","timestamp":"2025-12-26T07:00:00.000000+00:00"}"#;

   fn change(text: &str, removed: bool, since: Option<u64>) -> Change {
      Change {
         text: text.to_owned(),
         removed,
         at: 1_766_700_000_000,
         since,
      }
   }

   fn row() -> Row {
      Row {
         id:          1_454_109_000_000_000_001,
         content:     "see you at 8".to_owned(),
         attachments: vec![File {
            id:       555,
            filename: "map.png".to_owned(),
            gone:     None,
         }],
         changes:     vec![
            change("see you at 7", false, Some(1_766_699_000_000)),
            change("cat.png", true, None),
         ],
         deleted_at:  Some(1_766_700_100_000),
         channel:     Some(222),
         guild:       Some(444),
         author:      Some(333),
         bot:         Some(false),
         message:     Some(COPY.to_owned()),
      }
   }

   fn list(entries: &Entries, oldest: u64, allowed: impl Fn(&Entry) -> bool) -> Option<String> {
      let list = List::default().next(entries, oldest, allowed);
      (!list.rows.is_empty()).then_some(list.text)
   }

   const fn about(id: u64, author: u64, bot: bool) -> Option<copies::About> {
      Some(copies::About {
         id: Some(id),
         author,
         bot,
      })
   }

   #[test]
   fn a_full_row_comes_back_the_way_it_was_saved() {
      let (id, entry) = row().entry(about(row().id, 333, false)).unwrap();
      assert_eq!(last_at(&entry), 1_766_700_100_000);
      let saved = list(&Entries::from([(id, entry)]), 0, |_| true).unwrap();
      let copy = COPY.replace('"', "\\\"");
      assert_eq!(
         saved,
         format!(
            "[{{\"id\":1454109000000000001,\"author\":333,\"bot\":false,\"guild\":444,\"channel\":222,\"content\":\"see you at 8\",\"message\":\"{copy}\",\"attachments\":[{{\"id\":555,\"filename\":\"map.png\"}}],\"deleted_at\":1766700100000,\"changes\":[{{\"text\":\"see you at 7\",\"removed\":false,\"at\":1766700000000,\"since\":1766699000000}},{{\"text\":\"cat.png\",\"removed\":true,\"at\":1766700000000,\"since\":null}}]}}]"
         )
      );
   }

   #[test]
   fn rows_from_older_versions_load() {
      let edited = Row {
         id: 10,
         changes: vec![change("a", false, None)],
         deleted_at: None,
         author: Some(3),
         bot: None,
         message: None,
         ..row()
      };
      let (_, entry) = edited.clone().entry(None).unwrap();
      assert_eq!((entry.bot, entry.message), (None, None));
      assert_eq!(
         edited.clone().entry(about(10, 3, true)).unwrap().1.bot,
         Some(true)
      );

      let bare = Row {
         id: 11,
         content: String::new(),
         attachments: Vec::new(),
         changes: Vec::new(),
         author: None,
         bot: None,
         message: None,
         ..row()
      };
      let (id, entry) = bare.entry(None).unwrap();
      assert_eq!((id, entry.channel, entry.guild), (11, Some(222), Some(444)));
      assert!(!entry.is_known());
   }

   #[test]
   fn a_copy_that_does_not_fit_is_left_out() {
      for copy in [None, about(1, 333, true), about(row().id, 4, true)] {
         let (_, entry) = row().entry(copy).unwrap();
         assert_eq!((entry.message, entry.bot), (None, Some(false)));
      }
   }

   #[test]
   fn broken_times_and_rows_without_history_are_left_out() {
      let mut broken = row();
      broken.changes[1].at = 0;
      assert!(broken.entry(None).is_none());
      let empty = Row {
         changes: Vec::new(),
         deleted_at: None,
         ..row()
      };
      assert!(empty.entry(None).is_none());
   }

   fn many(count: u64, text: &str) -> Entries {
      (1..=count)
         .map(|id| {
            (id, Entry {
               content: text.to_owned(),
               deleted_at: Some(1_000 + id),
               ..Entry::default()
            })
         })
         .collect()
   }

   fn saved_ids(text: &str) -> Vec<u64> {
      text
         .split("{\"id\":")
         .skip(1)
         .map(|rest| rest.split(',').next().unwrap().parse().unwrap())
         .collect()
   }

   #[test]
   fn the_newest_are_saved_oldest_first() {
      let ids = saved_ids(&list(&many(600, "x"), 0, |_| true).unwrap());
      assert_eq!(ids, (89..=600).collect::<Vec<_>>());
      let recent = saved_ids(&list(&many(20, "x"), 1_015, |_| true).unwrap());
      assert_eq!(recent, (15..=20).collect::<Vec<_>>());
      assert_eq!(list(&many(20, "x"), 0, |_| false), None);
   }

   #[test]
   fn a_long_history_keeps_what_fits() {
      let text = list(&many(300, &"\"".repeat(4000)), 0, |_| true).unwrap();
      assert!(
         (MOST_BYTES - 9_000..=MOST_BYTES).contains(&text.len()),
         "{}",
         text.len()
      );
      let ids = saved_ids(&text);
      assert_eq!(ids.last(), Some(&300));
      assert_eq!(ids.len() as u64, 300 - ids[0] + 1);

      let mut entries = many(3, "small");
      entries.get_mut(&3).unwrap().content = "x".repeat(MOST_BYTES);
      assert_eq!(saved_ids(&list(&entries, 0, |_| true).unwrap()), [1, 2]);
   }

   #[test]
   fn a_file_that_was_put_back_is_remembered_as_gone() {
      let mut row = row();
      row.attachments[0].gone = Some(true);
      let saved = list(
         &Entries::from([row.clone().entry(None).unwrap()]),
         0,
         |_| true,
      )
      .unwrap();
      assert!(
         saved.contains(r#""attachments":[{"id":555,"filename":"map.png","gone":true}]"#),
         "{saved}"
      );
   }

   #[test]
   fn days_are_whole_and_never_negative() {
      let now = 100 * 86_400_000;
      assert_eq!(oldest_allowed(30.9, now), 70 * 86_400_000);
      assert_eq!(oldest_allowed(f64::NAN, now), 70 * 86_400_000);
      for forever in [0.0, 0.5, -3.0, 1e300] {
         assert_eq!(oldest_allowed(forever, now), 0);
      }
   }

   #[test]
   fn texts_are_only_reused_for_unchanged_messages() {
      let mut entries = many(40, "x");
      let mut last = List::default().next(&entries, 0, |_| true);
      entries.get_mut(&7).unwrap().content = "changed".to_owned();
      entries.get_mut(&8).unwrap().deleted_at = Some(5_000);
      entries.get_mut(&9).unwrap().message = Some("{}".to_owned());
      entries
         .get_mut(&10)
         .unwrap()
         .note(change("before", false, None));
      entries.remove(&11);
      entries.extend(many(45, "y").into_iter().filter(|(id, _)| *id > 40));
      for allowed in [40, 20, 45] {
         let next = last.next(&entries, 1_004, |entry| {
            entry.deleted_at <= Some(1_000 + allowed)
         });
         let fresh = list(&entries, 1_004, |entry| {
            entry.deleted_at <= Some(1_000 + allowed)
         });
         assert_eq!(Some(&next.text), fresh.as_ref());
         last = next;
      }
      assert!(
         last
            .row(7, fingerprint(&entries[&7]))
            .unwrap()
            .contains("changed")
      );
      assert_eq!(last.row(7, 0), None);
      assert!(last.next(&Entries::new(), 0, |_| true).text.is_empty());
   }
}
