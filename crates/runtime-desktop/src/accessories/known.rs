use phoenix_runtime::{
   Decoration as Spot,
   wasm_decorate,
   wasm_decorates,
};

use super::{
   item::{
      DrawnExtra,
      NameInk,
      last,
   },
   redraw,
};
use crate::{
   answers::Answers,
   headers,
};

const PLACES: [Spot; 5] = [
   Spot::MessageContentAbove,
   Spot::MessageContent,
   Spot::HeaderOfMessage,
   Spot::MessageContentMarkup,
   Spot::MessageText,
];

static ITEMS: Answers<Vec<DrawnExtra>> = Answers::new("velacord-msg-acc", ask_plugins);

pub fn active() -> bool {
   PLACES.into_iter().any(wasm_decorates)
}

fn ask_plugins(messages: Vec<u64>) {
   let mut is_changed = false;
   for message in messages {
      if !active() {
         break;
      }
      if let Some(turn) = ITEMS.turn(message) {
         is_changed |= ITEMS.settle(message, turn, items_of(message));
      }
   }
   if is_changed {
      redraw();
   }
}

fn items_of(message: u64) -> Vec<DrawnExtra> {
   let mut items = Vec::new();
   for place in PLACES {
      let rendered = wasm_decorate(place, message);
      let rendered = rendered.iter();
      items.extend(rendered.map(|one| DrawnExtra::of_message(place, one, message)));
   }
   items.sort_by_key(|item| item.priority);
   items
}

pub fn redecorate(message: Option<u64>) {
   match message {
      Some(message) if active() => {
         ITEMS.request_anew(message);
         return;
      },
      None if active() => {
         ITEMS.outdate(&[].into());
      },
      gone => ITEMS.forget(gone),
   }
   redraw();
}

pub fn for_row(message: u64) -> Vec<DrawnExtra> {
   let in_header = headers::shows_name(message);
   let here = |items: &Vec<DrawnExtra>| {
      let items = items.iter().filter(|item| !(in_header && item.header));
      items.cloned().collect()
   };
   ITEMS.get(message, here).unwrap_or_default()
}

pub fn name_parts(message: u64) -> Vec<DrawnExtra> {
   let in_header = |items: &Vec<DrawnExtra>| {
      let items = items.iter().filter(|item| item.header);
      items.cloned().collect()
   };
   ITEMS.peek(message, in_header).unwrap_or_default()
}

pub fn known_tint(message: u64) -> Option<u32> {
   ITEMS
      .peek(message, |items| last(items, |item| item.tint))
      .flatten()
}

pub fn text_tint(message: u64) -> Option<NameInk> {
   ITEMS.peek(message, |items| NameInk::of(items)).flatten()
}

#[cfg(x86_desktop)]
pub fn has_lines_above(message: u64) -> bool {
   let is_above = |item: &DrawnExtra| item.above && item.has_line();
   ITEMS
      .peek(message, |items| items.iter().any(is_above))
      .unwrap_or(false)
}

#[cfg(x86_desktop)]
pub fn lines_above(message: u64) -> Vec<crate::gpui::Line> {
   let above = |items: &Vec<DrawnExtra>| {
      let items = items.iter().filter(|item| item.above && item.has_line());
      items.cloned().map(DrawnExtra::line).collect()
   };
   ITEMS.peek(message, above).unwrap_or_default()
}
