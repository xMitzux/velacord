use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   host::defer,
   log::{
      Level,
      write,
   },
   stores::find_message,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Card,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      MessageAction,
      Mounted,
      Node,
      Piece,
      Rendered,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_message_action,
      copy,
      decorate,
      open_dialog,
      toast,
   },
};
use velacord_sdk::Decoration;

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
   _mounted: Mounted,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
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
      .filter(|token| token.bytes().all(|byte| sextet(byte).is_some() || byte == b'='))
      .filter_map(|token| String::from_utf8(decode(token)?).ok())
      .filter(|text| readable(text))
      .collect()
}

fn found_in(message: &Message) -> Vec<String> {
   message.content().map(|content| candidates(&content)).unwrap_or_default()
}

fn node(tag: Hook, component: &Component) -> Result<Node, UiError> {
   Node::create(tag.into(), component)
}

fn text(value: &str, style: TextStyle, color: Option<u32>) -> Result<Node, UiError> {
   node(Hook::Part, &Component::Text(Text {
      value: value.to_owned(),
      style,
      color,
   }))
}

fn button(tag: Hook, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   node(tag, &Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   }))
}

fn card(title: Option<String>, accent: Option<u32>) -> Result<Node, UiError> {
   Node::create_card(Hook::Part.into(), &Card {
      title: title.clone(),
      accent,
   })
   .or_else(|_| {
      let fallback = node(Hook::Part, &Component::Column(Stack {
         gap:   Space::Sm,
         align: Align::Stretch,
         wrap:  false,
      }))?;
      if let Some(title) = title {
         fallback.insert(&text(&title, TextStyle::Heading, None)?, None);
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

fn show(decoded: Vec<String>) -> Result<(), UiError> {
   let stack = |align| Stack {
      gap: Space::Sm,
      align,
      wrap: false,
   };
   let root = node(Hook::Part, &Component::Column(Stack {
      gap:   Space::Md,
      align: Align::Stretch,
      wrap:  false,
   }))?;
   let mut nodes = Vec::new();
   let joined = decoded.join("\n\n");
   if joined.contains("://") || joined.contains("www.") {
      let warning = card(Some("Hidden link".to_owned()), Some(RED))?;
      let line = text(
         "This hides a link. Only open it if you trust the person who sent it.",
         TextStyle::Label,
         Some(RED),
      )?;
      warning.insert(&line, None);
      root.insert(&warning, None);
      nodes.extend([warning, line]);
   }
   let numbered = decoded.len() > 1;
   for (index, piece) in (1u32..).zip(&decoded) {
      let title = numbered.then(|| format!("Piece {index}"));
      let holder = card(title, Some(VIOLET))?;
      let code = text(&shortened(piece), TextStyle::Code, None)?;
      holder.insert(&code, None);
      root.insert(&holder, None);
      nodes.extend([holder, code]);
   }
   let footer = node(Hook::Part, &Component::Row(stack(Align::End)))?;
   let close = button(Hook::Close, "Close", ButtonStyle::Secondary)?;
   let copy_button = button(Hook::Copy, "Copy decoded text", ButtonStyle::Primary)?;
   footer.insert(&close, None);
   footer.insert(&copy_button, None);
   let subtitle = if decoded.len() == 1 {
      "Found 1 piece of Base64 text".to_owned()
   } else {
      format!("Found {} pieces of Base64 text", decoded.len())
   };
   let mounted = open_dialog(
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
      .filter(|token| token.bytes().all(|byte| sextet(byte).is_some() || byte == b'='))
      .filter_map(|token| String::from_utf8(decode(token)?).ok())
      .filter(|text| readable(text) && plain_enough(text))
      .take(MOST_INLINE)
      .map(|text| {
         let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
         if flat.chars().count() <= LONGEST_INLINE {
            flat
         } else {
            format!("{}\u{2026}", flat.chars().take(LONGEST_INLINE).collect::<String>().trim_end())
         }
      })
      .map(|text| format!("Base64 says: {text}"))
      .collect::<Vec<_>>();
   (!lines.is_empty()).then(|| lines.join("\n"))
}

async fn look_up(id: u64) {
   let note = find_message(id)
      .await
      .and_then(|message| inline_note(&message.content().unwrap_or_default()));
   let shown = note.is_some();
   NOTES.with_borrow_mut(|notes| notes.remember(id, note));
   if shown {
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.invalidate(Some(id));
         }
      });
   }
}

struct DecodeBase64;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   description: "Shows what hidden Base64 text in a message says right under it, with the full text to read or copy from the message menu",
   version: "1.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DecodeBase64 {
   async fn init() -> Result<(), String> {
      let action = add_message_action(Hook::Row.into(), &MessageAction {
         row:         Choice {
            label:  "Decode Base64".to_owned(),
            icon:   Some(Icon::Mana("AngleBrackets".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      if let Ok(decorator) = decorate(Hook::Inline.into(), Decoration::MessageContent.name(), 0) {
         DECORATOR.set(Some(decorator));
      }
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let text = NOTES.with_borrow_mut(|notes| {
         match notes.found.get(&id) {
            Some(note) => note.clone(),
            None => {
               notes.remember(id, None);
               defer(Hook::Inline.into(), id);
               None
            },
         }
      })?;
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: Hook, id: u64) {
      look_up(id).await;
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      !found_in(message).is_empty()
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let decoded = found_in(message);
      if decoded.is_empty() {
         toast("No Base64 text found in this message");
         return;
      }
      if let Err(err) = show(decoded) {
         write(Level::Warn, &format!("decode-base64: {}", err.name()));
         toast("Couldn't open the decoded text");
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::Copy, Event::Press) => {
            let decoded = SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.decoded.clone()));
            if let Some(decoded) = decoded {
               copy(&decoded);
               toast("Decoded text copied");
            }
         },
         (Hook::Close, Event::Press) | (_, Event::Dismissed) => {
            SHOWN.take();
         },
         _ => {},
      }
   }
}
