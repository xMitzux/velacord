use std::mem;

use velacord_sdk::{
   Tree,
   clock,
   data::Kind,
   options::{
      self,
      Value,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Align,
      ButtonLook,
      Check,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Touch,
   },
};

use super::{
   Entry,
   Hook,
   Options,
   STATE,
   extras::{
      button,
      clock,
      node,
      stack,
      text,
      time_of_day,
      when,
   },
   markup,
   names::{
      NAMES,
      WhileOnServer,
      find_names,
   },
   redraw_all,
};

const TABS_LIMIT: usize = 5;
const KEEP_EDITS: &str = "keepEdits";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
   text:    String,
   at:      Option<u64>,
   removed: Vec<String>,
   sent:    bool,
}

struct Window {
   _mounted: Shown,
   place:    Node,
   shown:    Node,
   in_chat:  Node,
   versions: Vec<Version>,
   picked:   usize,
}

velacord_sdk::memory! {
   WINDOW: Option<Window>;
}

pub fn written_at(id: u64, snapshot: &str) -> Option<u64> {
   let edited = Tree::parse(snapshot)?.at("edited_timestamp");
   match edited {
      Some(stamp) if stamp.sort() != Kind::Nothing => clock::read(&stamp.as_text()?),
      _ => Some(clock::made(id)),
   }
}

fn versions(id: u64, entry: &Entry, latest: Option<u64>) -> Vec<Version> {
   let mut found = Vec::new();
   let mut removed = Vec::new();
   let mut last_edit = None;
   for change in &entry.changes {
      if change.removed {
         removed.push(change.text.clone());
      } else {
         let at = change.since.or(last_edit);
         found.push(Version {
            text: change.text.clone(),
            at,
            removed: std::mem::take(&mut removed),
            sent: at == Some(clock::made(id)),
         });
      }
      last_edit = Some(change.at);
   }
   found.push(Version {
      text: entry.content.clone(),
      at: last_edit.or(latest),
      removed,
      sent: false,
   });
   found
}

fn tab_label(version: &Version) -> String {
   version.at.map_or_else(|| "Earlier".to_owned(), time_of_day)
}

fn about(version: &Version, last: bool) -> String {
   match (last, version.sent, version.at.map(when)) {
      (true, _, Some(time)) => format!("Latest version, edited {time}"),
      (true, _, None) => "Latest version".to_owned(),
      (false, true, Some(time)) => format!("Original, sent {time}"),
      (false, false, Some(time)) => format!("Edited {time}"),
      (false, _, None) => "An earlier version, the time isn't known".to_owned(),
   }
}

fn tabs(versions: &[Version], picked: usize) -> Pick {
   Pick {
      offers: versions
         .iter()
         .enumerate()
         .map(|(at, version)| {
            Offer {
               value: at.to_string(),
               label: tab_label(version),
            }
         })
         .collect(),
      chosen: Some(picked.to_string()),
   }
}

fn version_node(versions: &[Version], at: usize) -> Option<Node> {
   let version = versions.get(at)?;
   let column = node(0, &Part::Column(stack(Gap::Tiny, Align::Stretch)))?;
   column.put(
      &text(&about(version, at + 1 == versions.len()), Lettering::Quiet)?,
      None,
   );
   if version.text.trim().is_empty() {
      column.put(&text("No text in this version", Lettering::Quiet)?, None);
   } else {
      column.put(&text(&version.text, Lettering::Normal)?, None);
   }
   for name in &version.removed {
      column.put(
         &text(&format!("This edit removed {name}"), Lettering::Quiet)?,
         None,
      );
   }
   Some(column)
}

fn chat_switch(on: bool) -> Part {
   Part::Toggle(Check {
      label: "Show earlier versions in the chat too".to_owned(),
      on,
   })
}

pub async fn open(id: u64) {
   find_names(id).await;
   let Some(entry) = STATE.with_borrow(|state| state.seen.get(&id).cloned()) else {
      return;
   };
   let latest = entry
      .message
      .as_deref()
      .and_then(|snapshot| written_at(id, snapshot));
   let mut versions = versions(id, &entry, latest);
   NAMES.with_borrow(|names| {
      let names = WhileOnServer {
         names,
         guild: entry.guild,
      };
      for version in &mut versions {
         version.text = markup::plain(&version.text, &names, clock());
      }
   });
   let picked = versions.len() - 1;
   let built = (|| {
      let root = node(
         Hook::VersionsRoot.into(),
         &Part::Column(stack(Gap::Medium, Align::Stretch)),
      )?;
      if versions.len() > 1 {
         let tabs = tabs(&versions, picked);
         let picker = if versions.len() > TABS_LIMIT {
            Node::new(Hook::VersionsTab.into(), &Part::Dropdown(tabs))
         } else {
            Node::new(Hook::VersionsTab.into(), &Part::Segments(tabs.clone()))
               .or_else(|_| Node::new(Hook::VersionsTab.into(), &Part::Dropdown(tabs)))
         };
         root.put(&picker.ok()?, None);
      }
      let place = node(0, &Part::Column(stack(Gap::None, Align::Stretch)))?;
      let shown = version_node(&versions, picked)?;
      place.put(&shown, None);
      root.put(&place, None);
      root.put(&node(0, &Part::Line)?, None);
      let in_chat = node(
         Hook::VersionsInChat.into(),
         &chat_switch(Options::load().keep_edits),
      )?;
      root.put(&in_chat, None);
      let footer = node(0, &Part::Row(stack(Gap::Small, Align::Middle)))?;
      footer.put(
         &button(Hook::VersionsCopy, "Copy this version", ButtonLook::Second)?,
         None,
      );
      let dialog = Dialog {
         title:    "Edit history".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      };
      let mounted = screen::open_dialog(&dialog, &root, Some(&footer)).ok()?;
      Some((mounted, place, shown, in_chat))
   })();
   match built {
      Some((mounted, place, shown, in_chat)) => {
         WINDOW.set(Some(Window {
            _mounted: mounted,
            place,
            shown,
            in_chat,
            versions,
            picked,
         }));
      },
      None => screen::toast("Couldn't open the edit history"),
   }
}

fn pick(at: usize) {
   WINDOW.with_borrow_mut(|window| {
      if let Some(window) = window
         && let Some(version) = version_node(&window.versions, at)
      {
         let before = mem::replace(&mut window.shown, version);
         window.place.take(&before);
         window.place.put(&window.shown, None);
         window.picked = at;
      }
   });
}

pub fn when_clicked_on(tag: Hook, event: Touch) {
   match (tag, event) {
      (Hook::VersionsRoot, Touch::Closed) => WINDOW.set(None),
      (Hook::VersionsTab, Touch::Typed(value)) => {
         if let Ok(at) = value.parse() {
            pick(at);
         }
      },
      (Hook::VersionsCopy, Touch::Pressed) => {
         let picked = WINDOW.with_borrow(|window| {
            let window = window.as_ref()?;
            window
               .versions
               .get(window.picked)
               .map(|version| version.text.clone())
         });
         match picked {
            Some(picked) if !picked.trim().is_empty() => {
               screen::copy(&picked);
               screen::toast("Copied this version");
            },
            _ => screen::toast("Nothing to copy"),
         }
      },
      (Hook::VersionsInChat, Touch::Switched(on)) => {
         if options::change(KEEP_EDITS, &Value::Switch(on)) {
            redraw_all();
         } else {
            screen::toast("Couldn't save this setting");
         }
         WINDOW.with_borrow(|window| {
            if let Some(window) = window.as_ref()
               && window
                  .in_chat
                  .change(&chat_switch(Options::load().keep_edits))
                  .is_err()
            {
               screen::toast("Open this window again to see the switch");
            }
         });
      },
      _ => {},
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::memory::Change;

   const ID: u64 = 1_454_109_000_000_000_000;

   fn change(text: &str, removed: bool, since: Option<u64>, at: u64) -> Change {
      Change {
         text: text.to_owned(),
         removed,
         at,
         since,
      }
   }

   #[test]
   fn every_version_keeps_the_time_it_was_written() {
      let entry = Entry {
         content: "three".to_owned(),
         changes: vec![
            change("one", false, Some(clock::made(ID)), 5_000),
            change("two", false, None, 9_000),
         ],
         ..Entry::default()
      };
      let found = versions(ID, &entry, None);
      let seen = found
         .iter()
         .map(|version| (version.text.as_str(), version.at, version.sent))
         .collect::<Vec<_>>();
      assert_eq!(seen, [
         ("one", Some(clock::made(ID)), true),
         ("two", Some(5_000), false),
         ("three", Some(9_000), false),
      ]);
   }

   #[test]
   fn history_saved_by_older_versions_has_no_time_for_the_first_text() {
      let entry = Entry {
         content: "new".to_owned(),
         changes: vec![change("old", false, None, 5_000)],
         ..Entry::default()
      };
      let found = versions(ID, &entry, None);
      assert_eq!((found[0].at, found[0].sent), (None, false));
      assert_eq!(found[1].at, Some(5_000));
   }

   #[test]
   fn a_removed_file_belongs_to_the_version_after_the_edit() {
      let entry = Entry {
         content: "after".to_owned(),
         changes: vec![
            change("before", false, Some(clock::made(ID)), 5_000),
            change("cat.png", true, None, 5_000),
         ],
         ..Entry::default()
      };
      let found = versions(ID, &entry, None);
      assert_eq!(found.len(), 2);
      assert!(found[0].removed.is_empty());
      assert_eq!(found[1].removed, ["cat.png"]);
      assert_eq!(found[1].at, Some(5_000));
   }
}
