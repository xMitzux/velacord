use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Art,
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
   past,
};

const KEPT: usize = 4096;
const MOST_SWATCHES: usize = 8;
const SWATCH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="5"/></svg>"#;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "showCode",
      title = "Show the code next to each swatch",
      about = "When off, only the colored squares show",
      usual = true
   )]
   show_code: bool,
   #[option(
      key = "shortHex",
      title = "Short codes like #f0a",
      about = "Also show three digit color codes. These sometimes match other things, like issue numbers",
      usual = false
   )]
   short_hex: bool,
}

#[derive(Clone)]
struct Swatch {
   code: String,
   argb: u32,
}

#[derive(Default)]
struct State {
   found:     HashMap<u64, Vec<Swatch>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   decorator: Option<Marker>,
   updates:   Option<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn hex_value(text: &str) -> Option<u32> {
   let expanded = if text.len() == 3 {
      text
         .chars()
         .flat_map(|letter| [letter, letter])
         .collect::<String>()
   } else {
      text.to_owned()
   };
   u32::from_str_radix(&expanded, 16).ok()
}

fn hsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> u32 {
   let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
   let sector = (hue / 60.0).rem_euclid(6.0);
   let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
   let (red, green, blue) = match sector {
      value if value < 1.0 => (chroma, second, 0.0),
      value if value < 2.0 => (second, chroma, 0.0),
      value if value < 3.0 => (0.0, chroma, second),
      value if value < 4.0 => (0.0, second, chroma),
      value if value < 5.0 => (second, 0.0, chroma),
      _ => (chroma, 0.0, second),
   };
   let base = lightness - chroma / 2.0;
   let channel = |value: f64| ((value + base) * 255.0).round().clamp(0.0, 255.0) as u32;
   (channel(red) << 16) | (channel(green) << 8) | channel(blue)
}

fn numbers_in(inside: &str) -> Vec<f64> {
   inside
      .split(|letter: char| letter == ',' || letter == '/' || letter.is_whitespace())
      .map(|part| part.trim().trim_end_matches('%').trim_end_matches("deg"))
      .filter(|part| !part.is_empty())
      .filter_map(|part| part.parse::<f64>().ok())
      .collect()
}

fn function_color(name: &str, inside: &str) -> Option<u32> {
   let numbers = numbers_in(inside);
   if numbers.len() < 3 {
      return None;
   }
   if name.starts_with("rgb") {
      let channel = |value: f64| {
         (0.0..=255.0)
            .contains(&value)
            .then_some(value.round() as u32)
      };
      return Some(
         (channel(numbers[0])? << 16) | (channel(numbers[1])? << 8) | channel(numbers[2])?,
      );
   }
   let in_range = (0.0..=100.0).contains(&numbers[1]) && (0.0..=100.0).contains(&numbers[2]);
   in_range.then(|| hsl_to_rgb(numbers[0], numbers[1] / 100.0, numbers[2] / 100.0))
}

fn swatches_in(content: &str, short_hex: bool) -> Vec<Swatch> {
   let mut found: Vec<Swatch> = Vec::new();
   let mut push = |code: String, rgb: u32| {
      if found.len() < MOST_SWATCHES
         && !found
            .iter()
            .any(|seen| seen.code.eq_ignore_ascii_case(&code))
      {
         found.push(Swatch {
            code,
            argb: 0xFF00_0000 | rgb,
         });
      }
   };
   let bytes = content.as_bytes();
   let mut at = 0;
   while at < bytes.len() {
      let before_ok = at == 0
         || !(bytes[at - 1].is_ascii_alphanumeric()
            || bytes[at - 1] == b'<'
            || bytes[at - 1] == b'&');
      if bytes[at] == b'#' && before_ok {
         let run = bytes[at + 1..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric())
            .count();
         let digits = &content[at + 1..at + 1 + run];
         let all_hex = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
         let short_ok = run == 3
            && short_hex
            && digits.bytes().any(|byte| byte.is_ascii_digit())
            && digits.bytes().any(|byte| byte.is_ascii_alphabetic());
         if all_hex
            && (run == 6 || short_ok)
            && let Some(rgb) = hex_value(digits)
         {
            push(format!("#{digits}"), rgb);
         }
         at += 1 + run;
         continue;
      }
      let rest = &content[at..];
      let lower = rest
         .chars()
         .take(5)
         .collect::<String>()
         .to_ascii_lowercase();
      let name = ["rgba(", "hsla(", "rgb(", "hsl("]
         .into_iter()
         .find(|name| lower.starts_with(name));
      if let Some(name) = name
         && before_ok
         && let Some(close) = rest.find(')')
      {
         let inside = &rest[name.len()..close];
         if inside.len() <= 40
            && let Some(rgb) = function_color(name, inside)
         {
            push(rest[..=close].to_owned(), rgb);
         }
         at += close + 1;
         continue;
      }
      at += rest.chars().next().map_or(1, char::len_utf8);
   }
   found
}

fn remember(id: u64, swatches: Vec<Swatch>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      if state.found.insert(id, swatches).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.found.remove(&old);
         }
      }
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.refresh(Some(id));
      }
   });
}

fn forget_all() {
   STATE.with_borrow_mut(|state| {
      state.found.clear();
      state.order.clear();
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.refresh(None);
      }
   });
}

struct MessageColors;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows a small color swatch under messages that mention color codes like #ff0042 or rgb(88, 101, 242)",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageColors {
   async fn start() -> Result<(), String> {
      let decorator =
         marks::add(0u32, Place::MessageContent, 0).map_err(|err| err.name().to_owned())?;
      let updates = events::listen(0u32, Event::MessageUpdate, Only::ALL)
         .map_err(|err| format!("no message updates: {err:?}"))?;
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.updates = Some(updates);
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let (Some(id), Some(content)) = (payload.id("id"), payload.content()) else {
         return;
      };
      remember(id, swatches_in(&content, Options::load().short_hex));
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let known = STATE.with_borrow(|state| state.found.get(&id).cloned());
      let Some(swatches) = known else {
         if STATE.with_borrow_mut(|state| state.pending.insert(id)) {
            app::later(0u32, id);
         }
         return None;
      };
      if swatches.is_empty() {
         return None;
      }
      let show_code = Options::load().show_code;
      let mut pieces = Vec::new();
      for swatch in swatches {
         pieces.push(Piece {
            text:    String::new(),
            color:   None,
            symbols: vec![Symbol {
               art:   Art::Still(SWATCH.to_owned()),
               color: Some(swatch.argb),
               link:  None,
            }],
         });
         pieces.push(Piece {
            text:    if show_code {
               format!(" {}   ", swatch.code)
            } else {
               " ".to_owned()
            },
            color:   None,
            symbols: Vec::new(),
         });
      }
      Some(Drawing { pieces, wash: None })
   }

   async fn later(_tag: u32, id: u64) {
      let content = past::message(id)
         .await
         .and_then(|message| message.content())
         .unwrap_or_default();
      remember(id, swatches_in(&content, Options::load().short_hex));
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      forget_all();
   }
}
