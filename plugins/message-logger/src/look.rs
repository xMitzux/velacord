use std::cell::RefCell;

use velacord_sdk::{
   Trouble,
   app,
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
      self,
      Align,
      ButtonLook,
      Check,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Offer,
      Pick,
      Scroll,
      Touch,
      Words,
   },
};

use super::{
   DELETED_TEXT,
   Hook,
   Look,
   Options,
   SHOWN_ABOVE,
   Spot,
   extras::{
      button,
      card,
      node,
      stack,
      text,
      when,
   },
   move_history,
   redraw_all,
};

pub const RED: u32 = 0xF2_3F43;
pub const RED_CODE: &str = "#f23f43";
const OPAQUE: u32 = 0xFF00_0000;
const LOOK: &str = "deletedLook";
const TIME: &str = "deletedTime";
const IN_CHAT: &str = "keepEdits";
const PLACE: &str = "earlierPlace";
const OWN: &str = "own";
const GRAY: &str = "gray";
const COLORS: [(&str, &str); 7] = [
   (RED_CODE, "Red"),
   ("#f57c00", "Orange"),
   ("#f0b232", "Yellow"),
   ("#23a55a", "Green"),
   ("#4e9bf5", "Blue"),
   ("#a970ff", "Purple"),
   ("#f47fff", "Pink"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
   Deleted,
   Edited,
}

impl Part {
   const fn key(self) -> &'static str {
      match self {
         Self::Deleted => "deletedColor",
         Self::Edited => "editedColor",
      }
   }

   const fn normal(self) -> &'static str {
      match self {
         Self::Deleted => RED_CODE,
         Self::Edited => "",
      }
   }

   const fn pick_hook(self) -> Hook {
      match self {
         Self::Deleted => Hook::LookDeletedColor,
         Self::Edited => Hook::LookEditedColor,
      }
   }

   const fn code_hook(self) -> Hook {
      match self {
         Self::Deleted => Hook::LookDeletedCode,
         Self::Edited => Hook::LookEditedCode,
      }
   }

   fn saved(self, options: &Options) -> &str {
      match self {
         Self::Deleted => &options.deleted_color,
         Self::Edited => &options.edited_color,
      }
   }

   fn rows(self) -> Vec<(&'static str, &'static str)> {
      let gray = (self == Self::Edited).then_some((GRAY, "Gray"));
      gray.into_iter().chain(COLORS).collect()
   }

   fn row_of(self, code: &str) -> &'static str {
      let normal = match self {
         Self::Deleted => RED_CODE,
         Self::Edited => GRAY,
      };
      let Some(color) = parse(code) else {
         return normal;
      };
      COLORS
         .iter()
         .find(|(value, _)| parse(value) == Some(color))
         .map_or(OWN, |(value, _)| *value)
   }
}

struct ColorField {
   part: Part,
   both: Node,
   pick: Node,
   code: Node,
}

struct Preview {
   place: Node,
   shown: Node,
}

impl Preview {
   fn new(shown: Node) -> Option<Self> {
      let place = node(0, &view::Part::Column(stack(Gap::None, Align::Stretch)))?;
      place.put(&shown, None);
      Some(Self { place, shown })
   }

   fn replace(&mut self, fresh: Option<Node>) {
      let Some(fresh) = fresh else {
         return;
      };
      self.place.take(&self.shown);
      self.place.put(&fresh, None);
      self.shown = fresh;
   }
}

struct Window {
   _mounted: Shown,
   deleted:  Preview,
   edited:   Preview,
   time:     Node,
   in_chat:  Node,
   colors:   [ColorField; 2],
}

thread_local! {
   static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn parse(code: &str) -> Option<u32> {
   let digits = code.trim().trim_start_matches('#');
   if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
      return None;
   }
   u32::from_str_radix(digits, 16).ok()
}

pub fn deleted_color(options: &Options) -> u32 {
   OPAQUE | parse(&options.deleted_color).unwrap_or(RED)
}

pub fn edited_color(options: &Options) -> Option<u32> {
   parse(&options.edited_color).map(|color| OPAQUE | color)
}

pub(super) fn look(options: &Options) -> Look {
   if DELETED_TEXT.with_borrow(Option::is_some) {
      options.deleted_look
   } else {
      Look::Background
   }
}

pub(super) const fn shows_time(wanted: bool, look: Look, has_text: bool) -> bool {
   wanted || (matches!(look, Look::Text) && !has_text)
}

fn color_rows(part: Part, code: &str) -> Pick {
   let picked = part.row_of(code);
   let own = (picked == OWN).then_some((OWN, "Your own color"));
   Pick {
      offers: part
         .rows()
         .into_iter()
         .chain(own)
         .map(|(value, label)| {
            Offer {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      chosen: Some(picked.to_owned()),
   }
}

fn time_switch(options: &Options) -> view::Part {
   view::Part::Toggle(Check {
      label: "Show when it was deleted".to_owned(),
      on:    options.deleted_time,
   })
}

fn chat_switch(options: &Options) -> view::Part {
   view::Part::Toggle(Check {
      label: "Show earlier versions in the chat".to_owned(),
      on:    options.keep_edits,
   })
}

fn colored(value: &str, style: Lettering, color: Option<u32>) -> Option<Node> {
   node(
      0,
      &view::Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     color.map(|color| color & !OPAQUE),
      }),
   )
}

fn sample(name: &str, accent: Option<u32>, lines: &[Option<Node>]) -> Option<Node> {
   let holder = card(None, accent.map(|color| color & !OPAQUE))?;
   let message = node(0, &view::Part::Column(stack(Gap::Tiny, Align::Stretch)))?;
   message.put(&colored(name, Lettering::Label, accent)?, None);
   for line in lines.iter().flatten() {
      message.put(line, None);
   }
   holder.put(&message, None);
   Some(holder)
}

const fn look_hook(style: Look) -> Hook {
   match style {
      Look::Background => Hook::LookBackground,
      Look::Text => Hook::LookText,
   }
}

fn look_option(style: Look, options: &Options) -> Option<Node> {
   let color = deleted_color(options);
   let time = when(app::clock());
   let used = look(options) == style;
   let column = node(0, &view::Part::Column(stack(Gap::Small, Align::Stretch)))?;
   let deleted = sample("Ada", (style == Look::Background).then_some(color), &[
      colored("A deleted message", Lettering::Normal, Some(color)),
      options
         .deleted_time
         .then(|| colored(&format!("Deleted · {time}"), Lettering::Quiet, Some(color)))
         .flatten(),
   ])?;
   column.put(&deleted, None);
   let (label, button_style) = match (style, used) {
      (Look::Background, true) => ("Background · in use", ButtonLook::Main),
      (Look::Text, true) => ("Only the text · in use", ButtonLook::Main),
      (Look::Background, false) => ("Color the background", ButtonLook::Second),
      (Look::Text, false) => ("Color only the text", ButtonLook::Second),
   };
   column.put(&button(look_hook(style), label, button_style)?, None);
   Some(column)
}

fn side_by_side() -> Option<Node> {
   node(
      0,
      &view::Part::Scroll(Scroll {
         tallest: None,
         columns: 2,
      }),
   )
}

fn deleted_preview(options: &Options) -> Option<Node> {
   let grid = side_by_side()?;
   for style in [Look::Background, Look::Text] {
      grid.put(&look_option(style, options)?, None);
   }
   Some(grid)
}

const fn place_hook(place: Spot) -> Hook {
   match place {
      Spot::Below => Hook::LookBelow,
      Spot::Above => Hook::LookAbove,
   }
}

fn place_option(place: Spot, options: &Options) -> Option<Node> {
   let used = (place == Spot::Above) == SHOWN_ABOVE.get();
   let column = node(0, &view::Part::Column(stack(Gap::Small, Align::Stretch)))?;
   let current = text("See you at 8", Lettering::Normal);
   let earlier = colored(
      &format!("See you at 7 · edited {}", when(app::clock())),
      Lettering::Quiet,
      edited_color(options),
   );
   let lines = match place {
      Spot::Below => [current, earlier],
      Spot::Above => [earlier, current],
   };
   column.put(&sample("Ben", None, &lines)?, None);
   let (label, button_style) = match (place, used) {
      (Spot::Below, true) => ("Below the message · in use", ButtonLook::Main),
      (Spot::Above, true) => ("Above the message · in use", ButtonLook::Main),
      (Spot::Below, false) => ("Show it below the message", ButtonLook::Second),
      (Spot::Above, false) => ("Show it above the message", ButtonLook::Second),
   };
   column.put(&button(place_hook(place), label, button_style)?, None);
   Some(column)
}

fn edited_preview(options: &Options) -> Option<Node> {
   if !options.keep_edits {
      return sample("Ben", None, &[text("See you at 8", Lettering::Normal)]);
   }
   let grid = side_by_side()?;
   for place in [Spot::Below, Spot::Above] {
      grid.put(&place_option(place, options)?, None);
   }
   Some(grid)
}

fn labelled(label: &str, fields: &[&Node]) -> Option<Node> {
   let group = node(0, &view::Part::Column(stack(Gap::Small, Align::Stretch)))?;
   group.put(&text(label, Lettering::Label)?, None);
   for field in fields {
      group.put(field, None);
   }
   Some(group)
}

fn code_input(part: Part, code: &str) -> Option<Node> {
   node(
      part.code_hook().into(),
      &view::Part::Input(Input {
         text:       code.to_owned(),
         hint:       "Or a code like #f23f43".to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )
}

fn color_field(part: Part, options: &Options) -> Option<ColorField> {
   let code = part.saved(options);
   let pick = Node::new(
      part.pick_hook().into(),
      &view::Part::Dropdown(color_rows(part, code)),
   )
   .ok()?;
   let code = code_input(part, code)?;
   let both = side_by_side()?;
   both.put(&pick, None);
   both.put(&code, None);
   Some(ColorField {
      part,
      both,
      pick,
      code,
   })
}

pub fn open() {
   let options = Options::load();
   let built = (|| {
      let root = node(
         Hook::LookRoot.into(),
         &view::Part::Column(stack(Gap::Large, Align::Stretch)),
      )?;
      let deleted_shown = Preview::new(deleted_preview(&options)?)?;
      let edited_shown = Preview::new(edited_preview(&options)?)?;
      let time = node(Hook::LookTime.into(), &time_switch(&options))?;
      let in_chat = node(Hook::LookInChat.into(), &chat_switch(&options))?;
      let deleted = color_field(Part::Deleted, &options)?;
      let edited = color_field(Part::Edited, &options)?;
      root.put(
         &labelled("Deleted messages", &[
            &deleted_shown.place,
            &deleted.both,
            &time,
         ])?,
         None,
      );
      root.put(
         &labelled("Edited messages", &[
            &edited_shown.place,
            &edited.both,
            &in_chat,
         ])?,
         None,
      );
      let footer = node(0, &view::Part::Row(stack(Gap::Small, Align::Middle)))?;
      footer.put(
         &button(
            Hook::LookReset,
            "Back to the normal style",
            ButtonLook::Second,
         )?,
         None,
      );
      let dialog = Dialog {
         title:    "Message Logger style".to_owned(),
         subtitle: Some("Only for deleted and edited messages. Changes show right away".to_owned()),
         size:     DialogSize::Medium,
      };
      let mounted = screen::open_dialog(&dialog, &root, Some(&footer)).ok()?;
      Some(Window {
         _mounted: mounted,
         deleted: deleted_shown,
         edited: edited_shown,
         time,
         in_chat,
         colors: [deleted, edited],
      })
   })();
   match built {
      Some(window) => WINDOW.set(Some(window)),
      None => screen::toast("Couldn't open the style window"),
   }
}

fn save(key: &str, value: &Value) -> bool {
   let saved = options::change(key, value);
   if !saved {
      screen::toast("Couldn't save this setting");
   }
   saved
}

fn show_preview() {
   redraw_all();
   WINDOW.with_borrow_mut(|window| {
      let Some(window) = window.as_mut() else {
         return;
      };
      let options = Options::load();
      window.deleted.replace(deleted_preview(&options));
      window.edited.replace(edited_preview(&options));
   });
}

fn show_color(part: Part, typed: bool) {
   WINDOW.with_borrow_mut(|window| {
      let Some(field) = window
         .as_mut()
         .and_then(|window| window.colors.iter_mut().find(|field| field.part == part))
      else {
         return;
      };
      let options = Options::load();
      let code = part.saved(&options);
      report(
         field
            .pick
            .change(&view::Part::Dropdown(color_rows(part, code))),
      );
      if !typed && let Some(fresh) = code_input(part, code) {
         field.both.take(&field.code);
         field.both.put(&fresh, None);
         field.code = fresh;
      }
   });
}

fn show_switches() {
   WINDOW.with_borrow(|window| {
      let Some(window) = window.as_ref() else {
         return;
      };
      let options = Options::load();
      report(window.time.change(&time_switch(&options)));
      report(window.in_chat.change(&chat_switch(&options)));
   });
}

fn report(outcome: Result<(), Trouble>) {
   if outcome.is_err() {
      screen::toast("Couldn't update this window, open it again to see the current style");
   }
}

fn pick_look(style: Look) {
   if save(LOOK, &Value::Text(style.name().to_owned())) {
      show_preview();
   }
}

fn pick_place(place: Spot) {
   if !save(PLACE, &Value::Text(place.name().to_owned())) {
      return;
   }
   move_history(place);
   if place == Spot::Above && !SHOWN_ABOVE.get() {
      screen::toast("This needs the newest Velacord. Restart Discord to get it");
   }
   show_preview();
}

fn pick_color(part: Part, row: &str) {
   if row == OWN {
      return;
   }
   let code = if row == GRAY { "" } else { row };
   if save(part.key(), &Value::Text(code.to_owned())) {
      show_color(part, false);
      show_preview();
   }
}

fn type_color(part: Part, code: &str) {
   let code = code.trim();
   let clears = code.is_empty() && part == Part::Edited;
   if (clears || parse(code).is_some())
      && code != part.saved(&Options::load())
      && save(part.key(), &Value::Text(code.to_owned()))
   {
      show_color(part, true);
      show_preview();
   }
}

fn reset() {
   let done = save(LOOK, &Value::Text(Look::Background.name().to_owned()))
      && save(TIME, &Value::Switch(true))
      && save(IN_CHAT, &Value::Switch(true))
      && save(PLACE, &Value::Text(Spot::Below.name().to_owned()))
      && [Part::Deleted, Part::Edited]
         .into_iter()
         .all(|part| save(part.key(), &Value::Text(part.normal().to_owned())));
   move_history(Options::load().earlier_place);
   if done {
      screen::toast("Back to the normal style");
   }
   show_switches();
   show_color(Part::Deleted, false);
   show_color(Part::Edited, false);
   show_preview();
}

pub fn ui_event(tag: Hook, event: Touch) {
   match (tag, event) {
      (Hook::LookRoot, Touch::Closed) => WINDOW.set(None),
      (Hook::LookBackground, Touch::Pressed) => pick_look(Look::Background),
      (Hook::LookText, Touch::Pressed) => pick_look(Look::Text),
      (Hook::LookBelow, Touch::Pressed) => pick_place(Spot::Below),
      (Hook::LookAbove, Touch::Pressed) => pick_place(Spot::Above),
      (Hook::LookTime, Touch::Switched(on)) => {
         if save(TIME, &Value::Switch(on)) {
            show_preview();
         }
         show_switches();
      },
      (Hook::LookInChat, Touch::Switched(on)) => {
         if save(IN_CHAT, &Value::Switch(on)) {
            show_preview();
         }
         show_switches();
      },
      (Hook::LookDeletedColor, Touch::Typed(row)) => pick_color(Part::Deleted, &row),
      (Hook::LookEditedColor, Touch::Typed(row)) => pick_color(Part::Edited, &row),
      (Hook::LookDeletedCode, Touch::Typed(code) | Touch::Entered(code)) => {
         type_color(Part::Deleted, &code)
      },
      (Hook::LookEditedCode, Touch::Typed(code) | Touch::Entered(code)) => {
         type_color(Part::Edited, &code)
      },
      (Hook::LookReset, Touch::Pressed) => reset(),
      _ => {},
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_whole_color_codes_are_taken() {
      assert_eq!(parse(" #F23f43 "), Some(RED));
      assert_eq!(parse("f23f43"), Some(RED));
      for wrong in ["", "#f23", "#f23f4", "#f23f4g", "red", "+12345"] {
         assert_eq!(parse(wrong), None, "{wrong}");
      }
      assert_eq!(parse(RED_CODE), Some(RED));
   }

   #[test]
   fn the_list_shows_the_color_that_is_really_used() {
      assert_eq!(Part::Deleted.row_of("#F0B232"), "#f0b232");
      assert_eq!(Part::Deleted.row_of("nonsense"), RED_CODE);
      assert_eq!(Part::Edited.row_of("nonsense"), GRAY);
      assert_eq!(Part::Edited.row_of(""), GRAY);
      assert_eq!(Part::Edited.row_of(RED_CODE), RED_CODE);
      for part in [Part::Deleted, Part::Edited] {
         let plain = color_rows(part, part.normal());
         let own = color_rows(part, "#123456");
         assert_eq!(own.chosen.as_deref(), Some(OWN));
         assert_eq!(own.offers.len(), plain.offers.len() + 1);
         assert!(
            plain
               .offers
               .iter()
               .any(|entry| Some(&entry.value) == plain.chosen.as_ref())
         );
      }
   }

   #[test]
   fn a_deleted_picture_is_always_marked() {
      assert!(shows_time(true, Look::Text, true));
      assert!(!shows_time(false, Look::Text, true));
      assert!(
         shows_time(false, Look::Text, false),
         "nothing else would show it was deleted"
      );
      assert!(!shows_time(false, Look::Background, false));
   }
}
