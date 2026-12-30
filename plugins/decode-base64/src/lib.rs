use velacord_sdk::{
   Hold,
   Message,
   Spot,
   Trouble,
   app,
   coding,
   marks::{
      Drawing,
      Notes,
      Place,
   },
   menus,
   menus::{
      Menu,
      Row,
   },
   past,
   screen,
   screen::{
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

velacord_sdk::memory! {
   SHOWN: Option<Shown>;
   NOTES: Notes<String>;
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
            .all(|byte| coding::six_bits(byte).is_some() || byte == b'=')
      })
      .filter_map(|token| String::from_utf8(coding::from_base64(token)?).ok())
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
      &Part::from(Words::new(value, style).tinted(color)),
   )
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(tag, &Part::from(Button::new(label, style)))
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
         &Part::Column(Stack::new(Gap::Small, Align::Stretch)),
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
   let stack = |align| Stack::new(Gap::Small, align);
   let root = node(
      Hook::Part,
      &Part::Column(Stack::new(Gap::Medium, Align::Stretch)),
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
   let copy_button = button(Hook::Copy, "Copy the Decoded Message", ButtonLook::Main)?;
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
            .all(|byte| coding::six_bits(byte).is_some() || byte == b'=')
      })
      .filter_map(|token| String::from_utf8(coding::from_base64(token)?).ok())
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

async fn search_for(id: u64) {
   let message = past::message(id).await;
   let note = message.and_then(|message| inline_note(&message.content()?));
   NOTES.with_borrow_mut(|notes| notes.set(id, note));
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
      menus::keep(
         Hook::Row,
         Menu::Message,
         Row::new("Decode Base64", "AngleBrackets").asking(),
      )?;
      NOTES
         .with_borrow_mut(|notes| notes.draws_at(Hook::Inline, Place::MessageContent, 0))
         .offer("no line under messages");
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let text = NOTES.with_borrow_mut(|notes| notes.of(id, Hook::Inline).cloned())?;
      Some(Drawing::words(text, MUTED))
   }

   async fn later(_tag: Hook, id: u64) {
      search_for(id).await;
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
