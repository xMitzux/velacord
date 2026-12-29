use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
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
   past,
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Card,
      Gap,
      Lettering,
      Node,
      Part,
      Stack,
      Touch,
      Words,
   },
};

const SHORTEST: usize = 12;
const SHORTEST_INLINE: usize = 16;
const LONGEST_INLINE: usize = 160;
const MOST_INLINE: usize = 2;
const MAX_REMEMBERED: usize = 2000;
const MUTED: u32 = 0xFF80_848E;
const LONGEST_SHOWN: usize = 4000;
const RED: u32 = 0xED_4245;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Part,
   Copy,
   Close,
   Inline,
}

struct Shown {
   decoded:  String,
   _nodes:   Vec<Node>,
   _mounted: screen::Shown,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
}

#[derive(Default)]
struct Notes {
   found: HashMap<u64, Option<String>>,
   order: VecDeque<u64>,
}

impl Notes {
   fn remember(&mut self, id: u64, note: Option<String>) {
      if self.found.insert(id, note).is_none() {
         self.order.push_back(id);
      }
      while self.order.len() > MAX_REMEMBERED {
         if let Some(old) = self.order.pop_front() {
            self.found.remove(&old);
         }
      }
   }
}

fn sextet(byte: u8) -> Option<u32> {
   match byte {
      b'A'..=b'Z' => Some(u32::from(byte - b'A')),
      b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
      b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
      b'+' | b'-' => Some(62),
      b'/' | b'_' => Some(63),
      _ => None,
   }
}

fn decode(token: &str) -> Option<Vec<u8>> {
   let body = token.trim_end_matches('=');
   if body.len() % 4 == 1 {
      return None;
   }
   let mut out = Vec::with_capacity(body.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in body.bytes() {
      buffer = (buffer << 6) | sextet(byte)?;
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn readable(text: &str) -> bool {
   let total = text.chars().count();
   if total < 4 {
      return false;
   }
   let odd = text
      .chars()
      .filter(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
      .count();
   odd == 0 && text.chars().any(char::is_alphanumeric)
}

fn candidates(content: &str) -> Vec<String> {
   content
      .split(|character: char| character.is_whitespace() || "`'\"<>()[]{},;|".contains(character))
      .filter(|token| token.len() >= SHORTEST)
      .filter(|token| {
         token
            .bytes()
            .all(|byte| sextet(byte).is_some() || byte == b'=')
      })
      .filter_map(|token| String::from_utf8(decode(token)?).ok())
      .filter(|text| readable(text))
      .collect()
}

fn found_in(message: &Message) -> Vec<String> {
   message
      .content()
      .map(|content| candidates(&content))
      .unwrap_or_default()
}

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn text(value: &str, style: Lettering, color: Option<u32>) -> Result<Node, Trouble> {
   node(
      Hook::Part,
      &Part::Words(Words {
         text: value.to_owned(),
         lettering: style,
         color,
      }),
   )
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

fn card(title: Option<String>, accent: Option<u32>) -> Result<Node, Trouble> {
   Node::new(
      Hook::Part.into(),
      &Part::Card(Card {
         title: title.clone(),
         edge:  accent,
      }),
   )
   .or_else(|_| {
      let fallback = node(
         Hook::Part,
         &Part::Column(Stack {
            gap:   Gap::Small,
            align: Align::Stretch,
            wraps: false,
         }),
      )?;
      if let Some(title) = title {
         fallback.put(&text(&title, Lettering::Title, None)?, None);
      }
      Ok(fallback)
   })
}

fn shortened(value: &str) -> String {
   if value.chars().count() <= LONGEST_SHOWN {
      return value.to_owned();
   }
   let cut = value.chars().take(LONGEST_SHOWN).collect::<String>();
   format!("{cut}…")
}

fn show(decoded: Vec<String>) -> Result<(), Trouble> {
   let stack = |align| {
      Stack {
         gap: Gap::Small,
         align,
         wraps: false,
      }
   };
   let root = node(
      Hook::Part,
      &Part::Column(Stack {
         gap:   Gap::Medium,
         align: Align::Stretch,
         wraps: false,
      }),
   )?;
   let mut nodes = Vec::new();
   let joined = decoded.join("\n\n");
   if joined.contains("://") || joined.contains("www.") {
      let warning = card(Some("Hidden link".to_owned()), Some(RED))?;
      let line = text(
         "This hides a link. Only open it if you trust the person who sent it.",
         Lettering::Label,
         Some(RED),
      )?;
      warning.put(&line, None);
      root.put(&warning, None);
      nodes.extend([warning, line]);
   }
   let numbered = decoded.len() > 1;
   for (index, piece) in (1u32..).zip(&decoded) {
      let title = numbered.then(|| format!("Piece {index}"));
      let holder = card(title, Some(VIOLET))?;
      let code = text(&shortened(piece), Lettering::Code, None)?;
      holder.put(&code, None);
      root.put(&holder, None);
      nodes.extend([holder, code]);
   }
   let footer = node(Hook::Part, &Part::Row(stack(Align::End)))?;
   let close = button(Hook::Close, "Close", ButtonLook::Second)?;
   let copy_button = button(Hook::Copy, "Copy decoded text", ButtonLook::Main)?;
   footer.put(&close, None);
   footer.put(&copy_button, None);
   let subtitle = if decoded.len() == 1 {
      "Found 1 piece of Base64 text".to_owned()
   } else {
      format!("Found {} pieces of Base64 text", decoded.len())
   };
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Decoded text".to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   nodes.extend([root, footer, close, copy_button]);
   SHOWN.set(Some(Shown {
      decoded:  joined,
      _nodes:   nodes,
      _mounted: mounted,
   }));
   Ok(())
}

fn plain_enough(text: &str) -> bool {
   let total = text.chars().count();
   let plain = text
      .chars()
      .filter(|character| {
         character.is_ascii_alphanumeric()
            || character.is_whitespace()
            || ".,:;!?'\"-_/()@#&%+=*".contains(*character)
      })
      .count();
   let letters = text.chars().filter(char::is_ascii_alphabetic).count();
   total > 0 && plain * 10 >= total * 9 && letters * 2 >= total
}

fn inline_note(content: &str) -> Option<String> {
   let lines = content
      .split(|character: char| character.is_whitespace() || "`'\"<>()[]{},;|".contains(character))
      .filter(|token| token.len() >= SHORTEST_INLINE)
      .filter(|token| {
         token
            .bytes()
            .all(|byte| sextet(byte).is_some() || byte == b'=')
      })
      .filter_map(|token| String::from_utf8(decode(token)?).ok())
      .filter(|text| readable(text) && plain_enough(text))
      .take(MOST_INLINE)
      .map(|text| {
         let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
         if flat.chars().count() <= LONGEST_INLINE {
            flat
         } else {
            format!(
               "{}\u{2026}",
               flat
                  .chars()
                  .take(LONGEST_INLINE)
                  .collect::<String>()
                  .trim_end()
            )
         }
      })
      .map(|text| format!("Base64 says: {text}"))
      .collect::<Vec<_>>();
   (!lines.is_empty()).then(|| lines.join("\n"))
}

async fn look_up(id: u64) {
   let note = past::message(id)
      .await
      .and_then(|message| inline_note(&message.content().unwrap_or_default()));
   let shown = note.is_some();
   NOTES.with_borrow_mut(|notes| notes.remember(id, note));
   if shown {
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(Some(id));
         }
      });
   }
}

struct DecodeBase64;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shows what hidden Base64 text in a message says right under it, with the full text to read or copy from the message menu",
   version: "1.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DecodeBase64 {
   async fn start() -> Result<(), String> {
      let action = menus::add(Hook::Row, Menu::Message, &Row {
         face:       Choice {
            label:  "Decode Base64".to_owned(),
            icon:   Some(Icon::Named("AngleBrackets".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      if let Ok(decorator) = marks::add(Hook::Inline, Place::MessageContent, 0) {
         DECORATOR.set(Some(decorator));
      }
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let text = NOTES.with_borrow_mut(|notes| {
         match notes.found.get(&id) {
            Some(note) => note.clone(),
            None => {
               notes.remember(id, None);
               app::later(Hook::Inline, id);
               None
            },
         }
      })?;
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: Hook, id: u64) {
      look_up(id).await;
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      !found_in(message).is_empty()
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let decoded = found_in(message);
      if decoded.is_empty() {
         screen::toast("No Base64 text found in this message");
         return;
      }
      if let Err(err) = show(decoded) {
         app::warn(&format!("decode-base64: {}", err.name()));
         screen::toast("Couldn't open the decoded text");
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Copy, Touch::Pressed) => {
            let decoded =
               SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.decoded.clone()));
            if let Some(decoded) = decoded {
               screen::copy(&decoded);
               screen::toast("Decoded text copied");
            }
         },
         (Hook::Close, Touch::Pressed) | (_, Touch::Closed) => {
            SHOWN.take();
         },
         _ => {},
      }
   }
}
