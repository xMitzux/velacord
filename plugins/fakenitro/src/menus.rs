use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Trouble,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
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
   SendAs,
   Sharpen,
   video,
};

const PICKED: &str = "velacord:radio-on";
const OPEN: &str = "velacord:radio-off";
const USUAL: &str = "Discord's choice";
const NEARLY: f64 = 0.001;
const SEND_KEY: &str = "sendAs";
const SHARPEN_KEY: &str = "sharpenStreams";
const NAME_KEY: &str = "onlyPicture";

thread_local! {
   static ROWS: RefCell<Rows> = const { RefCell::new(Rows::new()) };
}

struct Rows {
   _places:   Vec<Entry>,
   _emojis:   Vec<Entry>,
   _stickers: Vec<Entry>,
}

impl Rows {
   const fn new() -> Self {
      Self {
         _places:   Vec::new(),
         _emojis:   Vec::new(),
         _stickers: Vec::new(),
      }
   }
}

#[derive(Clone, Copy)]
struct Dial {
   key:   &'static str,
   name:  &'static str,
   icon:  &'static str,
   steps: &'static [f64],
   shown: fn(f64) -> String,
}

const HEIGHT: Dial = Dial {
   key:   "streamHeight",
   name:  "Height",
   icon:  "Maximize",
   steps: &[720.0, 900.0, 1080.0, 1200.0, 1440.0, 1600.0, 1800.0, 2160.0],
   shown: |height| format!("{height}p"),
};
const RATE: Dial = Dial {
   key:   "streamRate",
   name:  "FPS",
   icon:  "Speedometer",
   steps: &[15.0, 24.0, 30.0, 45.0, 60.0, 90.0, 120.0, 144.0],
   shown: |rate| format!("{rate} FPS"),
};
const BITRATE: Dial = Dial {
   key:   "streamMegabits",
   name:  "Highest bitrate",
   icon:  "ConnectionFine",
   steps: &[2.0, 4.0, 6.0, 8.0, 12.0, 20.0, 30.0, 50.0],
   shown: |megabits| format!("{megabits} Mbit/s"),
};

fn dial_of(tag: Hook, options: &Options) -> Option<(Dial, f64)> {
   Some(match tag {
      Hook::OwnHeight => (HEIGHT, options.stream_height),
      Hook::OwnRate => (RATE, options.stream_rate),
      Hook::OwnBitrate => (BITRATE, options.stream_megabits),
      _ => return None,
   })
}

fn same(left: f64, right: f64) -> bool {
   (left - right).abs() < NEARLY
}

impl Dial {
   fn values(self, now: f64) -> Vec<f64> {
      let mut values = vec![0.0];
      values.extend(self.steps);
      if now > 0.0 && !values.iter().any(|&value| same(value, now)) {
         values.push(now);
      }
      values
   }

   fn named(self, value: f64) -> String {
      if value > 0.0 {
         (self.shown)(value)
      } else {
         USUAL.to_owned()
      }
   }

   fn rows(self, now: f64) -> Vec<Choice> {
      let now = now.max(0.0);
      self
         .values(now)
         .into_iter()
         .map(|value| radio(&self.named(value), same(value, now)))
         .collect()
   }
}

fn radio(label: &str, picked: bool) -> Choice {
   row(label, if picked { PICKED } else { OPEN })
}

fn row(label: &str, icon: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   Some(Icon::Named(icon.to_owned())),
      danger: false,
   }
}

const SHARPEN: [(Sharpen, &str, &str); 3] = [
   (Sharpen::Off, "off", "Off"),
   (Sharpen::AnyCard, "any", "On, any graphics card"),
   (Sharpen::Nvidia, "nvidia", "On, NVIDIA RTX"),
];

fn sharpen_rows(now: Sharpen) -> Vec<Choice> {
   SHARPEN
      .iter()
      .map(|&(value, _, label)| radio(label, value == now))
      .collect()
}

fn action(row: Choice, priority: i32, conditional: bool, children: Vec<Choice>) -> Row {
   Row {
      face: row,
      order: priority,
      asks_first: conditional,
      children,
   }
}

fn kept<T>(what: &str, made: Result<T, Trouble>) -> Option<T> {
   made
      .inspect_err(|err| app::note(&format!("no row in {what}: {}", err.name())))
      .ok()
}

pub fn show(options: &Options) {
   let mut places = Vec::new();
   for (at, tag) in (0..).zip([Hook::OwnHeight, Hook::OwnRate, Hook::OwnBitrate]) {
      let Some((dial, now)) = dial_of(tag, options) else {
         continue;
      };
      let label = format!("{}: {}", dial.name, dial.named(now));
      places.extend(kept(
         "the stream menu",
         menus::add(
            tag,
            Menu::StreamQuality,
            &action(row(&label, dial.icon), at, false, dial.rows(now)),
         ),
      ));
   }
   for (at, what, place, label) in [
      (
         3,
         "the stream menu",
         Menu::StreamQuality,
         "Sharpen streams you watch",
      ),
      (
         0,
         "the menu of a stream",
         Menu::WatchedStream,
         "Sharper picture",
      ),
   ] {
      places.extend(kept(
         what,
         menus::add(
            Hook::SharpenRow,
            place,
            &action(
               row(label, "Sparkles"),
               at,
               false,
               sharpen_rows(options.sharpen),
            ),
         ),
      ));
   }
   for (at, tag, label, icon) in [
      (0, Hook::PickCamera, "Use your own picture", "ImagePlus"),
      (1, Hook::ForgetCamera, "Remove your own picture", "Trash"),
   ] {
      places.extend(kept(
         "the camera menu",
         menus::add(
            tag,
            Menu::Camera,
            &action(row(label, icon), at, tag == Hook::ForgetCamera, Vec::new()),
         ),
      ));
   }
   places.extend(kept(
      "your own menu",
      menus::add(
         Hook::OpenExtras,
         On::Person,
         &action(
            row("Choose your profile extras", "PaintPalette"),
            1,
            true,
            Vec::new(),
         ),
      ),
   ));
   let files = options.send_as == SendAs::File;
   let label = |what: &str| {
      format!(
         "Send {what} as {}",
         if files { "links" } else { "image files" }
      )
   };
   let icon = if files { "Link" } else { "ImageFile" };
   let mut emojis = Vec::new();
   let mut stickers = Vec::new();
   let mut in_pickers = |hook: Hook, emoji_row: &Choice, sticker_row: &Choice| {
      emojis.extend(kept(
         "the emoji picker",
         menus::add(hook, Menu::Emoji, &Row::of(emoji_row.clone())),
      ));
      stickers.extend(kept(
         "the sticker picker",
         menus::add(hook, Menu::Sticker, &Row::of(sticker_row.clone())),
      ));
   };
   in_pickers(
      Hook::SendAsRow,
      &row(&label("emojis"), icon),
      &row(&label("stickers"), icon),
   );
   if !files && options.use_hyper_links {
      let name_row = if options.only_picture {
         row("Show others the name too", "ImageText")
      } else {
         row("Show others only the picture", "Image")
      };
      in_pickers(Hook::NameRow, &name_row, &name_row);
   }
   ROWS.set(Rows {
      _places:   places,
      _emojis:   emojis,
      _stickers: stickers,
   });
}

pub fn visible(tag: Hook, id: u64) -> Option<bool> {
   Some(match tag {
      Hook::OwnHeight | Hook::OwnRate | Hook::OwnBitrate | Hook::SharpenRow | Hook::PickCamera => {
         true
      },
      Hook::ForgetCamera => video::has_camera(),
      Hook::OpenExtras => app::me() == Some(id) && Options::load().profile_extras,
      _ => return None,
   })
}

pub fn children(tag: Hook) -> Vec<Choice> {
   let options = Options::load();
   if tag == Hook::SharpenRow {
      return sharpen_rows(options.sharpen);
   }
   dial_of(tag, &options).map_or_else(Vec::new, |(dial, now)| dial.rows(now))
}

pub async fn pressed(tag: Hook, child: Option<u32>) -> bool {
   let at = child.and_then(|child| usize::try_from(child).ok());
   match tag {
      Hook::OwnHeight | Hook::OwnRate | Hook::OwnBitrate => {
         let picked = dial_of(tag, &Options::load())
            .and_then(|(dial, now)| Some((dial.key, *dial.values(now).get(at?)?)));
         if let Some((key, value)) = picked {
            save(key, &Value::Number(value));
         }
      },
      Hook::SharpenRow => {
         if let Some((_, value, _)) = at.and_then(|at| SHARPEN.get(at)) {
            save(SHARPEN_KEY, &Value::Text((*value).to_owned()));
         }
      },
      Hook::PickCamera => {
         video::choose_camera().await;
         show(&Options::load());
      },
      Hook::ForgetCamera => video::forget_camera(),
      Hook::OpenExtras => crate::page::open().await,
      _ => return false,
   }
   true
}

pub fn picker_row_pressed(tag: Hook) -> &'static str {
   if tag == Hook::NameRow {
      swap_name()
   } else {
      swap_send_as()
   }
}

fn swap_name() -> &'static str {
   let only_picture = !Options::load().only_picture;
   save(NAME_KEY, &Value::Switch(only_picture));
   if only_picture {
      "Others now see only the picture."
   } else {
      "Others now see the name next to the picture."
   }
}

fn swap_send_as() -> &'static str {
   let (value, said) = match Options::load().send_as {
      SendAs::Link => ("file", "Emojis and stickers now go out as image files."),
      SendAs::File => ("link", "Emojis and stickers now go out as links."),
   };
   save(SEND_KEY, &Value::Text(value.to_owned()));
   said
}

fn save(key: &str, value: &Value) {
   if !options::change(key, value) {
      app::warn(&format!("{key} can't be saved"));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn picked(rows: &[Choice]) -> Vec<&str> {
      rows
         .iter()
         .filter(|row| matches!(&row.icon, Some(Icon::Named(name)) if name == PICKED))
         .map(|row| row.label.as_str())
         .collect()
   }

   #[test]
   fn nothing_set_picks_discords_choice() {
      for dial in [HEIGHT, RATE, BITRATE] {
         let rows = dial.rows(0.0);
         assert_eq!(rows.len(), dial.steps.len() + 1);
         assert_eq!(picked(&rows), [USUAL]);
      }
   }

   #[test]
   fn a_number_from_the_settings_gets_its_own_row() {
      let rows = HEIGHT.rows(1000.0);
      assert_eq!(rows.len(), HEIGHT.steps.len() + 2);
      assert_eq!(picked(&rows), ["1000p"]);
      assert_eq!(picked(&BITRATE.rows(2.5)), ["2.5 Mbit/s"]);
      assert_eq!(picked(&RATE.rows(120.0)), ["120 FPS"]);
   }

   #[test]
   fn rows_and_values_line_up() {
      for now in [0.0, 1440.0, 1000.0] {
         let labels = HEIGHT
            .rows(now)
            .into_iter()
            .map(|row| row.label)
            .collect::<Vec<_>>();
         let values = HEIGHT
            .values(now)
            .into_iter()
            .map(|value| HEIGHT.named(value));
         assert!(values.eq(labels));
      }
   }

   #[test]
   fn sharpen_rows_mark_the_current_one() {
      assert_eq!(picked(&sharpen_rows(Sharpen::Nvidia)), ["On, NVIDIA RTX"]);
   }
}
