use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   options::{
      self,
      Value,
   },
};

use crate::{
   Hook,
   Options,
   ShowIcon,
};

const ICON_KEY: &str = "folderIcon";

thread_local! {
   static ROWS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

struct Switch {
   key:   &'static str,
   label: &'static str,
   on:    fn(&Options) -> bool,
}

const BAR: [Switch; 3] = [
   Switch {
      key:   "secondBar",
      label: "Show the second bar",
      on:    |options| options.second_bar,
   },
   Switch {
      key:   "animate",
      label: "Slide it in and out",
      on:    |options| options.animate,
   },
   Switch {
      key:   "keepIcons",
      label: "Keep the small server icons",
      on:    |options| options.keep_icons,
   },
];

const ICONS: [(ShowIcon, &str, &str); 3] = [
   (ShowIcon::Always, "always", "Folder icon: always"),
   (
      ShowIcon::Several,
      "several",
      "Folder icon: with several open folders",
   ),
   (ShowIcon::Never, "never", "Folder icon: never"),
];

const CLOSING: [Switch; 5] = [
   Switch {
      key:   "oneAtATime",
      label: "Only one open folder",
      on:    |options| options.one_at_a_time,
   },
   Switch {
      key:   "openWithServer",
      label: "Open the folder of a server you go to",
      on:    |options| options.open_with_server,
   },
   Switch {
      key:   "closeAfterPick",
      label: "Close after you pick a server",
      on:    |options| options.close_after_pick,
   },
   Switch {
      key:   "closeOnOtherServer",
      label: "Close all when you leave folders",
      on:    |options| options.close_on_other_server,
   },
   Switch {
      key:   "closeOnHome",
      label: "Close all with the Home button",
      on:    |options| options.close_on_home,
   },
];

fn row(label: &str, icon: Option<&str>) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   icon.map(|name| Icon::Named(name.to_owned())),
      danger: false,
   }
}

fn switch_row(switch: &Switch, options: &Options) -> Choice {
   let mark = if (switch.on)(options) {
      "velacord:check-on"
   } else {
      "velacord:check-off"
   };
   row(switch.label, Some(mark))
}

pub fn children(tag: Hook, options: &Options) -> Vec<Choice> {
   match tag {
      Hook::Bar => {
         BAR.iter()
            .map(|switch| switch_row(switch, options))
            .chain(ICONS.iter().map(|&(icon, _, label)| {
               let mark = if icon == options.icon {
                  "velacord:radio-on"
               } else {
                  "velacord:radio-off"
               };
               row(label, Some(mark))
            }))
            .collect()
      },
      Hook::Closing => {
         CLOSING
            .iter()
            .map(|switch| switch_row(switch, options))
            .collect()
      },
   }
}

fn picked(tag: Hook, at: usize, options: &Options) -> Option<(&'static str, Value)> {
   let turned = |switch: &Switch| (switch.key, Value::Switch(!(switch.on)(options)));
   match tag {
      Hook::Bar => {
         BAR.get(at).map(turned).or_else(|| {
            let &(_, value, _) = ICONS.get(at.checked_sub(BAR.len())?)?;
            Some((ICON_KEY, Value::Text(value.to_owned())))
         })
      },
      Hook::Closing => CLOSING.get(at).map(turned),
   }
}

pub fn pressed(tag: Hook, child: Option<u32>) {
   let at = child.and_then(|child| usize::try_from(child).ok());
   if let Some((key, value)) = at.and_then(|at| picked(tag, at, &Options::load()))
      && !options::change(key, &value)
   {
      app::warn(&format!("better-folders: {key} can't be saved"));
   }
}

pub fn show(options: &Options) {
   let rows = (0..)
      .zip([
         (Hook::Bar, "Second server bar"),
         (Hook::Closing, "Open and close folders"),
      ])
      .filter_map(|(priority, (tag, label))| {
         let action = Row {
            face:       row(label, None),
            order:      priority,
            asks_first: false,
            children:   children(tag, options),
         };
         menus::add(tag, Menu::Folder, &action)
            .inspect_err(|err| {
               app::note(&format!(
                  "better-folders: no rows on folders: {}",
                  err.name()
               ));
            })
            .ok()
      })
      .collect();
   ROWS.set(rows);
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::tests::usual;

   fn marked(rows: &[Choice], name: &str) -> Vec<String> {
      rows
         .iter()
         .filter(|row| matches!(&row.icon, Some(Icon::Named(icon)) if icon == name))
         .map(|row| row.label.clone())
         .collect()
   }

   #[test]
   fn the_marks_follow_the_settings() {
      let rows = children(Hook::Bar, &usual());
      assert_eq!(rows.len(), BAR.len() + ICONS.len());
      assert_eq!(marked(&rows, "velacord:check-on"), [
         "Show the second bar",
         "Slide it in and out"
      ]);
      assert_eq!(marked(&rows, "velacord:check-off"), [
         "Keep the small server icons"
      ]);
      assert_eq!(marked(&rows, "velacord:radio-on"), ["Folder icon: always"]);
      assert_eq!(
         marked(&children(Hook::Closing, &usual()), "velacord:check-off").len(),
         5
      );
   }

   #[test]
   fn a_click_turns_only_its_own_switch() {
      let options = usual();
      for (tag, switches) in [(Hook::Bar, &BAR[..]), (Hook::Closing, &CLOSING[..])] {
         for (at, switch) in switches.iter().enumerate() {
            let Some((key, Value::Switch(on))) = picked(tag, at, &options) else {
               panic!("{} is no switch", switch.label);
            };
            assert_eq!(key, switch.key);
            assert_ne!(on, (switch.on)(&options));
         }
      }
      assert!(picked(Hook::Closing, CLOSING.len(), &options).is_none());
      assert!(picked(Hook::Bar, BAR.len() + ICONS.len(), &options).is_none());
   }

   #[test]
   fn an_icon_row_picks_its_own_value() {
      for (at, &(_, value, _)) in ICONS.iter().enumerate() {
         let Some((ICON_KEY, Value::Text(text))) = picked(Hook::Bar, BAR.len() + at, &usual())
         else {
            panic!("{value} is no icon choice");
         };
         assert_eq!(text, value);
      }
   }
}
