use std::collections::BTreeMap;

use serde::{
   Deserialize,
   Deserializer,
   de::Error as _,
};
use serde_json::Value;

use crate::Color;

const MOST: usize = 16;
const LONGEST_NAME: usize = 32;
const SHADER_WORDS: &str =
   "NULL Self abstract active alias alignas alignof as asm asm_fragment async attribute auto \
    await become break case cast catch class co_await co_return co_yield coherent column_major \
    common compile compile_fragment concept const const_assert const_cast consteval constexpr \
    constinit continue continuing crate debugger decltype default delete demote demote_to_helper \
    diagnostic discard do dynamic_cast else enable enum explicit export extends extern external \
    fallthrough false filter final finally fn for friend from fxgroup get goto groupshared highp \
    if impl implements import inline instanceof interface layout let loop lowp macro macro_rules \
    match mediump meta mod module move mut mutable namespace new nil noexcept noinline \
    nointerpolation non_coherent noncoherent noperspective null nullptr of operator override \
    package packoffset partition pass patch pixelfragment precise precision premerge priv \
    protected pub public readonly ref regardless register reinterpret_cast require requires \
    resource restrict return self set shared sizeof smooth snorm static static_assert static_cast \
    std struct subroutine super switch target template this thread_local throw trait true try \
    type typedef typeid typename typeof union unless unorm unsafe unsized use using var varying \
    virtual volatile wgsl where while with writeonly yield";

pub type Picked = BTreeMap<String, Value>;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Param {
   pub name:  String,
   #[serde(default)]
   pub label: String,
   #[serde(flatten)]
   pub kind:  ParamKind,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ParamKind {
   Number {
      default: f64,
      min:     Option<f64>,
      max:     Option<f64>,
   },
   Color {
      #[serde(deserialize_with = "hex_color")]
      default: [u8; 3],
   },
   Switch {
      default: bool,
   },
   Select {
      options: Vec<String>,
   },
}

fn hex_color<'de, D: Deserializer<'de>>(input: D) -> Result<[u8; 3], D::Error> {
   let text = String::deserialize(input)?;
   parse_hex(&text).ok_or_else(|| D::Error::custom("not a #rrggbb color"))
}

#[must_use]
pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
   let text = text.trim();
   let color =
      Color::from_css(text).filter(|_| text.starts_with('#') && matches!(text.len(), 4 | 7))?;
   Some([color.r, color.g, color.b])
}

#[must_use]
pub fn to_hex([r, g, b]: [u8; 3]) -> String {
   format!("#{r:02x}{g:02x}{b:02x}")
}

fn between(value: f64, min: Option<f64>, max: Option<f64>) -> f64 {
   value
      .max(min.unwrap_or(f64::MIN))
      .min(max.unwrap_or(f64::MAX))
}

fn fits_a_shader(name: &str) -> bool {
   name.len() <= LONGEST_NAME
      && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
      && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
      && name != "_"
      && !name.starts_with("__")
      && SHADER_WORDS.split(' ').all(|word| word != name)
}

impl Param {
   pub(crate) fn variable(&self) -> String {
      format!("--param-{}", self.name)
   }

   #[must_use]
   pub fn accept(&self, value: &Value) -> Option<Value> {
      match &self.kind {
         ParamKind::Number { min, max, .. } => {
            value
               .as_f64()
               .map(|number| between(number, *min, *max).into())
         },
         ParamKind::Color { .. } => {
            value
               .as_str()
               .and_then(parse_hex)
               .map(|color| to_hex(color).into())
         },
         ParamKind::Switch { .. } => value.as_bool().map(Value::Bool),
         ParamKind::Select { options } => {
            options
               .iter()
               .find(|option| value == option.as_str())
               .map(|option| option.as_str().into())
         },
      }
   }

   #[must_use]
   pub fn value(&self, picked: &Picked) -> Value {
      let own = picked.get(&self.name).and_then(|value| self.accept(value));
      own.unwrap_or_else(|| {
         match &self.kind {
            ParamKind::Number { default, .. } => (*default).into(),
            ParamKind::Color { default } => to_hex(*default).into(),
            ParamKind::Switch { default } => (*default).into(),
            ParamKind::Select { options } => {
               options
                  .first()
                  .map_or(Value::Null, |option| option.as_str().into())
            },
         }
      })
   }

   pub(crate) fn css(&self, picked: &Picked) -> String {
      match self.value(picked) {
         Value::String(text) => text,
         Value::Bool(on) => u8::from(on).to_string(),
         other => other.to_string(),
      }
   }

   pub(crate) fn read(tag: &str) -> Option<Self> {
      let mut words = tag.split_whitespace();
      let [name, kind, value] = [words.next()?, words.next()?, words.next()?];
      let mut label: Vec<&str> = words.collect();
      let kind = match kind.to_ascii_lowercase().as_str() {
         "number" => {
            let range = label.first().and_then(|word| word.split_once(".."));
            let (min, max) = match range.map(|(min, max)| (min.parse().ok(), max.parse().ok())) {
               None | Some((None, None)) => (None, None),
               Some((Some(min), Some(max))) => {
                  label.remove(0);
                  (Some(min), Some(max))
               },
               Some(_) => return None,
            };
            ParamKind::Number {
               default: value.parse().ok()?,
               min,
               max,
            }
         },
         "color" => {
            ParamKind::Color {
               default: parse_hex(value)?,
            }
         },
         "switch" => {
            match value.to_ascii_lowercase().as_str() {
               "on" | "true" => ParamKind::Switch { default: true },
               "off" | "false" => ParamKind::Switch { default: false },
               _ => return None,
            }
         },
         "select" => {
            ParamKind::Select {
               options: value.split('|').map(str::to_owned).collect(),
            }
         },
         _ => return None,
      };
      Some(Self {
         name: name.to_owned(),
         label: label.join(" "),
         kind,
      })
   }

   fn checked(mut self) -> Option<Self> {
      match &mut self.kind {
         ParamKind::Number { default, min, max } => {
            if ![Some(*default), *min, *max]
               .into_iter()
               .flatten()
               .all(f64::is_finite)
            {
               return None;
            }
            if min.zip(*max).is_some_and(|(min, max)| min >= max) {
               (*min, *max) = (None, None);
            }
            *default = between(*default, *min, *max);
         },
         ParamKind::Select { options } => {
            options.retain(|option| !option.is_empty());
            if !(1..=MOST).contains(&options.len()) {
               return None;
            }
         },
         ParamKind::Color { .. } | ParamKind::Switch { .. } => {},
      }
      if self.label.trim().is_empty() {
         self.label.clone_from(&self.name);
      }
      fits_a_shader(&self.name).then_some(self)
   }
}

pub fn add(params: &mut Vec<Param>, new: impl IntoIterator<Item = Param>) {
   for param in new.into_iter().filter_map(Param::checked) {
      if params.len() < MOST && params.iter().all(|known| known.name != param.name) {
         params.push(param);
      }
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn read(tag: &str) -> Option<Param> {
      let mut params = Vec::new();
      add(&mut params, Param::read(tag));
      params.pop()
   }

   fn number(default: f64, range: Option<(f64, f64)>) -> ParamKind {
      let (min, max) = range.unzip();
      ParamKind::Number { default, min, max }
   }

   #[test]
   fn a_tag_names_a_kind_a_default_and_a_label() {
      for (tag, kind, label) in [
         (
            "speed number 1 0.25..4 Speed up",
            number(1.0, Some((0.25, 4.0))),
            "Speed up",
         ),
         (
            "speed NUMBER 9 0..4",
            number(4.0, Some((0.0, 4.0))),
            "speed",
         ),
         (
            "speed number 2 4..1 Two words",
            number(2.0, None),
            "Two words",
         ),
         (
            "speed number -2 Wait... longer",
            number(-2.0, None),
            "Wait... longer",
         ),
         (
            "glow color #f80 Glow",
            ParamKind::Color {
               default: [0xFF, 0x88, 0x00],
            },
            "Glow",
         ),
         (
            "trails switch on",
            ParamKind::Switch { default: true },
            "trails",
         ),
         (
            "trails switch FALSE",
            ParamKind::Switch { default: false },
            "trails",
         ),
         (
            "mood select calm||wild",
            ParamKind::Select {
               options: vec!["calm".into(), "wild".into()],
            },
            "mood",
         ),
      ] {
         let param = read(tag).unwrap_or_else(|| panic!("{tag} is a setting"));
         assert_eq!((param.kind, param.label.as_str()), (kind, label), "{tag}");
      }
   }

   #[test]
   fn half_a_tag_is_no_setting() {
      let crowded = format!("mood select {}", ["x"; MOST + 1].join("|"));
      let long = format!("{} switch on", "a".repeat(LONGEST_NAME + 1));
      for tag in [
         "",
         "speed",
         "speed number",
         "speed number fast",
         "speed number inf",
         "speed number 1 0..inf",
         "speed number 1 ..5",
         "speed number 1 0..",
         "speed number 1 0..nan",
         "speed kind 1",
         "glow color red",
         "glow color #12345",
         "glow color #1234",
         "glow color #ggg",
         "trails switch maybe",
         "mood select |",
         "9lives switch on",
         "my-speed switch on",
         "__x switch on",
         "_ switch on",
         "loop switch on",
         "Self switch on",
         &crowded,
         &long,
      ] {
         assert_eq!(read(tag), None, "{tag:?}");
      }
      assert!(read("loops switch on").is_some());
   }

   #[test]
   fn the_first_of_a_name_stays_and_there_is_an_end() {
      let mut params = Vec::new();
      let tags = ["a number 1", "a switch on"].map(str::to_owned).into_iter();
      let tags = tags.chain((0..2 * MOST).map(|n| format!("p{n} switch on")));
      add(&mut params, tags.filter_map(|tag| Param::read(&tag)));
      assert_eq!(params.len(), MOST);
      assert_eq!(params[0].kind, number(1.0, None));
      assert_eq!(params[MOST - 1].name, format!("p{}", MOST - 2));
   }

   #[test]
   fn a_picked_value_counts_when_it_fits() {
      for (tag, picks) in [
         ("speed number 1 0..4", [
            (json!(9), "4.0"),
            (json!(2.5), "2.5"),
            (json!("fast"), "1.0"),
         ]),
         ("glow color #ff7a3c", [
            (json!(" #ABC "), "#aabbcc"),
            (json!("red"), "#ff7a3c"),
            (json!(3), "#ff7a3c"),
         ]),
         ("trails switch off", [
            (json!(true), "1"),
            (json!(false), "0"),
            (json!("on"), "0"),
         ]),
         ("mood select calm|wild", [
            (json!("wild"), "wild"),
            (json!("gone"), "calm"),
            (json!(null), "calm"),
         ]),
      ] {
         let param = read(tag).unwrap();
         for (value, css) in picks {
            assert_eq!(
               param.css(&Picked::from([(param.name.clone(), value.clone())])),
               css,
               "{tag}: {value}"
            );
         }
         assert_eq!(
            param.css(&Picked::new()),
            param.css(&Picked::from([(param.name.clone(), json!([]))]))
         );
      }
   }

   #[test]
   fn a_manifest_writes_settings_as_json() {
      let params: Vec<Param> = serde_json::from_value(json!([
         { "name": "glow", "label": "Glow", "kind": "color", "default": "#ff7a3c" },
         { "name": "speed", "kind": "number", "default": 2, "max": 3.5 },
      ]))
      .unwrap();
      assert_eq!(params[0], read("glow color #ff7a3c Glow").unwrap());
      assert_eq!(params[1].kind, ParamKind::Number {
         default: 2.0,
         min:     None,
         max:     Some(3.5),
      });
      assert!(
         serde_json::from_value::<Param>(
            json!({ "name": "glow", "kind": "color", "default": "red" })
         )
         .is_err()
      );
   }
}
