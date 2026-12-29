use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const KEPT_NOTES: usize = 256;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
   Kilometer,
   Mile,
   Meter,
   Foot,
   Centimeter,
   Millimeter,
   Inch,
   Yard,
   Kilogram,
   Gram,
   Pound,
   Ounce,
   Liter,
   Milliliter,
   Gallon,
   FluidOunce,
   KilometerPerHour,
   MilePerHour,
   Celsius,
   Fahrenheit,
}

impl Unit {
   fn parse(word: &str, spaced: bool) -> Option<Self> {
      let lower = word.to_lowercase();
      let unit = match lower.as_str() {
         "km" | "kms" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Self::Kilometer,
         "mi" | "mile" | "miles" => Self::Mile,
         "m" | "meter" | "meters" | "metre" | "metres" => Self::Meter,
         "ft" | "foot" | "feet" => Self::Foot,
         "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Self::Centimeter,
         "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Self::Millimeter,
         "inch" | "inches" => Self::Inch,
         "in" if !spaced => Self::Inch,
         "yd" | "yds" | "yard" | "yards" => Self::Yard,
         "kg" | "kgs" | "kilo" | "kilos" | "kilogram" | "kilograms" => Self::Kilogram,
         "g" | "gram" | "grams" => Self::Gram,
         "lb" | "lbs" | "pound" | "pounds" => Self::Pound,
         "oz" | "ounce" | "ounces" => Self::Ounce,
         "l" | "liter" | "liters" | "litre" | "litres" => Self::Liter,
         "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Self::Milliliter,
         "gal" | "gallon" | "gallons" => Self::Gallon,
         "floz" => Self::FluidOunce,
         "km/h" | "kmh" | "kph" => Self::KilometerPerHour,
         "mph" => Self::MilePerHour,
         "°c" | "celsius" => Self::Celsius,
         "c" if !spaced => Self::Celsius,
         "°f" | "fahrenheit" => Self::Fahrenheit,
         "f" if !spaced => Self::Fahrenheit,
         _ => return None,
      };
      Some(unit)
   }

   const fn label(self) -> &'static str {
      match self {
         Self::Kilometer => "km",
         Self::Mile => "mi",
         Self::Meter => "m",
         Self::Foot => "ft",
         Self::Centimeter => "cm",
         Self::Millimeter => "mm",
         Self::Inch => "in",
         Self::Yard => "yd",
         Self::Kilogram => "kg",
         Self::Gram => "g",
         Self::Pound => "lb",
         Self::Ounce => "oz",
         Self::Liter => "L",
         Self::Milliliter => "ml",
         Self::Gallon => "gal",
         Self::FluidOunce => "fl oz",
         Self::KilometerPerHour => "km/h",
         Self::MilePerHour => "mph",
         Self::Celsius => "°C",
         Self::Fahrenheit => "°F",
      }
   }

   fn convert(self, value: f64) -> (f64, Self) {
      match self {
         Self::Kilometer => (value / 1.609_344, Self::Mile),
         Self::Mile => (value * 1.609_344, Self::Kilometer),
         Self::Meter => (value / 0.3048, Self::Foot),
         Self::Foot => (value * 0.3048, Self::Meter),
         Self::Centimeter => (value / 2.54, Self::Inch),
         Self::Millimeter => (value / 25.4, Self::Inch),
         Self::Inch => (value * 2.54, Self::Centimeter),
         Self::Yard => (value * 0.9144, Self::Meter),
         Self::Kilogram => (value / 0.453_592_37, Self::Pound),
         Self::Gram => (value / 28.349_523_125, Self::Ounce),
         Self::Pound => (value * 0.453_592_37, Self::Kilogram),
         Self::Ounce => (value * 28.349_523_125, Self::Gram),
         Self::Liter => (value / 3.785_411_784, Self::Gallon),
         Self::Milliliter => (value / 29.573_529_562_5, Self::FluidOunce),
         Self::Gallon => (value * 3.785_411_784, Self::Liter),
         Self::FluidOunce => (value * 29.573_529_562_5, Self::Milliliter),
         Self::KilometerPerHour => (value / 1.609_344, Self::MilePerHour),
         Self::MilePerHour => (value * 1.609_344, Self::KilometerPerHour),
         Self::Celsius => (value * 9.0 / 5.0 + 32.0, Self::Fahrenheit),
         Self::Fahrenheit => ((value - 32.0) * 5.0 / 9.0, Self::Celsius),
      }
   }
}

struct Note {
   id:   u64,
   text: String,
}

#[derive(Default)]
struct State {
   notes:     Vec<Note>,
   decorator: Option<Marker>,
   action:    Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number_text(value: f64) -> String {
   let rounded = format!("{value:.2}");
   let trimmed = rounded.trim_end_matches('0').trim_end_matches('.');
   if trimmed == "-0" {
      "0".to_owned()
   } else {
      trimmed.to_owned()
   }
}

fn read_number(chars: &[char], start: usize) -> Option<(f64, usize)> {
   let mut end = start;
   let mut text = String::new();
   if chars.get(end) == Some(&'-') {
      text.push('-');
      end += 1;
   }
   let digits_start = end;
   while chars.get(end).is_some_and(char::is_ascii_digit) {
      text.push(chars[end]);
      end += 1;
   }
   if end == digits_start {
      return None;
   }
   if let Some(&mark) = chars.get(end)
      && (mark == '.' || mark == ',')
   {
      let mut after = end + 1;
      let mut fraction = String::new();
      while chars.get(after).is_some_and(char::is_ascii_digit) {
         fraction.push(chars[after]);
         after += 1;
      }
      if !fraction.is_empty() {
         if mark == ',' && fraction.len() == 3 {
            text.push_str(&fraction);
         } else {
            text.push('.');
            text.push_str(&fraction);
         }
         end = after;
      }
   }
   Some((text.parse().ok()?, end))
}

fn read_unit(chars: &[char], start: usize) -> Option<(Unit, usize)> {
   let mut at = start;
   let spaced = chars.get(at) == Some(&' ');
   if spaced {
      at += 1;
   }
   let word_start = at;
   while chars
      .get(at)
      .is_some_and(|letter| letter.is_alphabetic() || *letter == '°' || *letter == '/')
   {
      at += 1;
   }
   let word = chars[word_start..at].iter().collect::<String>();
   if word.eq_ignore_ascii_case("fl") {
      let rest = chars[at..]
         .iter()
         .take(3)
         .collect::<String>()
         .to_lowercase();
      if rest == " oz" {
         return Some((Unit::FluidOunce, at + 3));
      }
      if rest.starts_with("oz") {
         return Some((Unit::FluidOunce, at + 2));
      }
   }
   if word.eq_ignore_ascii_case("degrees") || word.eq_ignore_ascii_case("degree") {
      let (unit, end) = read_unit(chars, at)?;
      return matches!(unit, Unit::Celsius | Unit::Fahrenheit).then_some((unit, end));
   }
   let word = word.trim_end_matches('/');
   if word.is_empty() {
      return None;
   }
   Unit::parse(word, spaced).map(|unit| (unit, word_start + word.chars().count()))
}

fn conversions(content: &str) -> Vec<String> {
   let chars = content.chars().collect::<Vec<_>>();
   let mut found = Vec::new();
   let mut at = 0;
   while at < chars.len() {
      let starts_number = chars[at].is_ascii_digit()
         || (chars[at] == '-' && chars.get(at + 1).is_some_and(char::is_ascii_digit));
      let glued = at > 0 && (chars[at - 1].is_alphanumeric() || chars[at - 1] == '.');
      if !starts_number || glued {
         at += 1;
         continue;
      }
      let Some((value, after_number)) = read_number(&chars, at) else {
         at += 1;
         continue;
      };
      match read_unit(&chars, after_number) {
         Some((unit, after_unit)) => {
            let (converted, into) = unit.convert(value);
            let line = format!(
               "{} {} ≈ {} {}",
               number_text(value),
               unit.label(),
               number_text(converted),
               into.label()
            );
            if !found.contains(&line) {
               found.push(line);
            }
            at = after_unit;
         },
         None => at = after_number,
      }
   }
   found
}

fn note_of(id: u64) -> Option<String> {
   STATE.with_borrow(|state| {
      state
         .notes
         .iter()
         .find(|note| note.id == id)
         .map(|note| note.text.clone())
   })
}

fn set_note(id: u64, text: Option<String>) {
   STATE.with_borrow_mut(|state| {
      state.notes.retain(|note| note.id != id);
      if let Some(text) = text {
         state.notes.push(Note { id, text });
         if state.notes.len() > KEPT_NOTES {
            state.notes.remove(0);
         }
      }
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.refresh(Some(id));
      }
   });
}

struct UnitConverter;

#[velacord_sdk::plugin(
   description: "Converts metric and imperial units in a message, like km to miles or °C to °F, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for UnitConverter {
   async fn start() -> Result<(), String> {
      let decorator = marks::add(0u32, Place::MessageContent, 0)?;
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Convert units".to_owned(),
            icon:   Some(Icon::Named("ArrowsLeftRight".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   vec![],
      })?;
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.action = Some(action);
      });
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.id("id").is_some_and(|id| note_of(id).is_some())
         || !conversions(&message.content().unwrap_or_default()).is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         screen::toast("Couldn't read this message");
         return;
      };
      if note_of(id).is_some() {
         set_note(id, None);
         screen::toast("Conversion hidden");
         return;
      }
      let found = conversions(&message.content().unwrap_or_default());
      if found.is_empty() {
         screen::toast("No units to convert in this message");
         return;
      }
      let text = found.join("  ·  ");
      set_note(id, Some(text));
      match found.len() {
         1 => screen::toast("Converted, see below the message"),
         count => screen::toast(&format!("Converted {count} values, see below the message")),
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = note_of(id)?;
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }
}
