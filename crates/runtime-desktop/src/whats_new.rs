use std::{
   fs,
   sync::Arc,
   thread,
   time::Duration,
};

use phoenix_runtime::update::{
   self,
   ChangedPart,
   Changes,
};

use crate::{
   gpui::RELEASE,
   modal::{
      self,
      DialogButton,
      DialogSection,
      PageDialogSpec,
   },
   notices::{
      self,
      Notice,
      NoticeButton,
   },
   settings,
   switches::Flag,
   tested_builds::parts,
};

const FILE: &str = "last-release.txt";
const WINDOW_TIME: Duration = Duration::from_mins(1);
const STAYS_FOR: Duration = Duration::from_secs(15);

static UNREAD: Flag = Flag::off();

pub fn is_unread() -> bool {
   UNREAD.is_on()
}

pub fn look_for_an_update(is_known_user: bool) {
   let Some(state) = phoenix_runtime::state() else {
      return;
   };
   let file = state.home.join(FILE);
   let before = fs::read_to_string(&file).ok();
   let before = before.as_deref().map(str::trim);
   if before == Some(RELEASE) {
      return;
   }
   if let Err(err) = fs::write(&file, RELEASE) {
      log::warn!("write {}: {err}", file.display());
      return;
   }
   if is_update(before, RELEASE, is_known_user) {
      UNREAD.turn(true);
      thread::spawn(tell);
   }
}

fn is_update(before: Option<&str>, now: &str, is_known_user: bool) -> bool {
   before.map_or(is_known_user, |before| parts(before) < parts(now))
}

fn tell() {
   let body = format!("You have version {RELEASE} now.");
   let notice = Notice {
      actions: vec![NoticeButton::new("What's new", true, open)],
      stays_for: Some(STAYS_FOR),
      ..Notice::plain("Velacord", "Velacord was updated", Some(&body))
   };
   if notices::show_once_possible(notice, WINDOW_TIME).is_none() {
      log::info!("what's new: no window for the notice, the settings still show it");
   }
}

pub fn open() {
   if UNREAD.turn(false) {
      settings::refresh();
   }
   let id = modal::open_page(plain("Loading..."));
   let page = match update::changes() {
      Ok(all) if !all.is_empty() => page(id, &all.into(), 0),
      Ok(_) => plain("There is nothing here yet."),
      Err(err) => {
         log::warn!("what's new: {err}");
         plain("The list of changes didn't load. Please try again later.")
      },
   };
   modal::swap_page(id, page);
}

fn plain(text: &str) -> PageDialogSpec {
   PageDialogSpec {
      title:    "What's new".to_owned(),
      sections: vec![DialogSection::Text {
         title: None,
         text:  text.to_owned(),
      }],
   }
}

fn page(id: u64, all: &Arc<[Changes]>, at: usize) -> PageDialogSpec {
   let shown = &all[at];
   let about = (!shown.about.is_empty()).then(|| {
      DialogSection::Text {
         title: None,
         text:  shown.about.clone(),
      }
   });
   let others = (0..all.len()).filter(|other| *other != at);
   let others: Vec<_> = others.map(|other| button(id, all, other)).collect();
   let others = (!others.is_empty()).then(|| {
      DialogSection::Buttons {
         title:   Some("Other updates".to_owned()),
         buttons: others,
      }
   });
   PageDialogSpec {
      title:    format!("What's new in {}", shown.name),
      sections: about
         .into_iter()
         .chain(shown.parts.iter().map(part))
         .chain(others)
         .collect(),
   }
}

fn part(part: &ChangedPart) -> DialogSection {
   let lines: Vec<_> = part.lines.iter().map(|line| format!("• {line}")).collect();
   DialogSection::Text {
      title: Some(part.title.clone()),
      text:  lines.join("\n"),
   }
}

fn button(id: u64, all: &Arc<[Changes]>, at: usize) -> DialogButton {
   let label = all[at].name.clone();
   let all = Arc::clone(all);
   DialogButton {
      label,
      primary: false,
      danger: false,
      on_press: Arc::new(move || {
         modal::swap_page(id, page(id, &all, at));
      }),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn changes(name: &str, about: &str) -> Changes {
      Changes {
         name:  name.to_owned(),
         about: about.to_owned(),
         parts: vec![ChangedPart {
            title: "Fixed".to_owned(),
            lines: vec!["one".to_owned(), "two".to_owned()],
         }],
      }
   }

   #[test]
   fn only_a_newer_release_is_an_update() {
      assert!(is_update(Some("1.23.0"), "1.24.0", true));
      assert!(is_update(Some("1.9.0"), "1.10.0", true));
      assert!(!is_update(Some("1.24.0"), "1.23.0", true));
      assert!(is_update(None, "1.24.0", true));
      assert!(!is_update(None, "1.24.0", false));
   }

   #[test]
   fn the_page_shows_one_update_and_leads_to_the_others() {
      let all: Arc<[Changes]> = vec![
         changes("Update 3", "Hello"),
         changes("Update 2", ""),
         changes("Update 1", ""),
      ]
      .into();
      let newest = page(1, &all, 0);
      assert_eq!(newest.title, "What's new in Update 3");
      let [
         DialogSection::Text {
            title: None,
            text: about,
         },
         DialogSection::Text {
            title: Some(title),
            text,
         },
         DialogSection::Buttons { buttons, .. },
      ] = newest.sections.as_slice()
      else {
         panic!("another set of sections");
      };
      assert_eq!((about.as_str(), title.as_str()), ("Hello", "Fixed"));
      assert_eq!(text, "• one\n• two");
      let labels: Vec<_> = buttons.iter().map(|button| button.label.as_str()).collect();
      assert_eq!(labels, ["Update 2", "Update 1"]);
      assert_eq!(page(1, &all, 1).sections.len(), 2);
      assert_eq!(
         page(1, &vec![changes("Update 1", "")].into(), 0)
            .sections
            .len(),
         1
      );
   }
}
