mod scan;

use std::collections::HashSet;

use scan::{
   Report,
   scan,
   suspicious,
};
use velacord_sdk::{
   Hold,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
   events,
   events::{
      Event,
      Heard,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
   menus,
   menus::{
      Menu,
      Row,
   },
   past,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   screen::{
      Dialog,
      DialogSize,
   },
   stay,
   view,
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
      Stat,
      Words,
   },
};

const CHECKED_LIMIT: usize = 50_000;
const FLAGGED_LIMIT: usize = 5_000;
const LONGEST_SHOWN: usize = 4_000;
const TAG_TEXT: &str = "HIDDEN TEXT";
const TAG_COLOR: u32 = 0xFFF0_B232;
const RED: u32 = 0xED_4245;
const GREEN: u32 = 0x57_F287;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Load,
   Created,
   Updated,
   MessagesGet,
   Action,
   Part,
   Copy,
   CopyHidden,
   Close,
}

#[derive(Default)]
struct State {
   flagged:   HashSet<u64>,
   checked:   HashSet<u64>,
   decorator: Option<Marker>,
}

struct Shown {
   cleaned:  String,
   hidden:   String,
   _nodes:   Vec<Node>,
   _mounted: screen::Shown,
}

velacord_sdk::memory! {
   STATE: State;
   SHOWN: Option<Shown>;
}

fn remember(id: u64, content: &str) {
   let hidden = suspicious(content);
   let changed = STATE.with_borrow_mut(|state| {
      if state.checked.len() >= CHECKED_LIMIT {
         state.checked.clear();
      }
      state.checked.insert(id);
      if hidden {
         if state.flagged.len() >= FLAGGED_LIMIT {
            state.flagged.clear();
         }
         state.flagged.insert(id)
      } else {
         state.flagged.remove(&id)
      }
   });
   if changed {
      STATE.with_borrow(|state| {
         if let Some(decorator) = &state.decorator {
            decorator.refresh(Some(id));
         }
      });
   }
}

fn learn(message: &Tree) {
   let Some(id) = message.id("id") else {
      return;
   };
   if let Some(content) = message.text("content") {
      remember(id, &content);
   }
}

fn shortened(value: &str) -> String {
   if value.chars().count() <= LONGEST_SHOWN {
      return value.to_owned();
   }
   let cut = value.chars().take(LONGEST_SHOWN).collect::<String>();
   format!("{cut}…")
}

fn amount(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

fn findings(report: &Report) -> Vec<(&'static str, usize, &'static str)> {
   [
      (
         "Zero-width characters",
         report.zero_width,
         "take up no space",
      ),
      (
         "Direction controls",
         report.direction,
         "can flip the order text is shown in",
      ),
      (
         "Invisible tag letters",
         report.tags,
         "spell out text you can't see",
      ),
      (
         "Variation selectors",
         report.selectors,
         "can carry hidden data",
      ),
      (
         "Other formatting characters",
         report.other,
         "invisible formatting",
      ),
   ]
   .into_iter()
   .filter(|&(_, count, _)| count > 0)
   .collect()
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

fn card(title: &str, accent: Option<u32>) -> Result<Node, Trouble> {
   Node::new(
      Hook::Part.into(),
      &Part::Card(Card {
         title: Some(title.to_owned()),
         edge:  accent,
      }),
   )
   .or_else(|_| {
      let fallback = node(
         Hook::Part,
         &Part::Column(Stack::new(Gap::Small, Align::Stretch)),
      )?;
      fallback.put(&text(title, Lettering::Title, None)?, None);
      Ok(fallback)
   })
}

fn stat(label: &str, value: &str, hint: &str, accent: u32) -> Result<Node, Trouble> {
   Node::new(
      Hook::Part.into(),
      &Part::Stat(Stat {
         label: label.to_owned(),
         value: value.to_owned(),
         hint:  Some(hint.to_owned()),
         color: Some(accent),
      }),
   )
   .or_else(|_| {
      text(
         &format!("{label}: {value}, {hint}"),
         Lettering::Normal,
         None,
      )
   })
}

fn section(
   root: &Node,
   nodes: &mut Vec<Node>,
   title: &str,
   accent: Option<u32>,
   parts: Vec<Node>,
) -> Result<(), Trouble> {
   let holder = card(title, accent)?;
   for part in &parts {
      holder.put(part, None);
   }
   root.put(&holder, None);
   nodes.extend(parts);
   nodes.push(holder);
   Ok(())
}

fn show(report: &Report) -> Result<(), Trouble> {
   let stack = |align| Stack::new(Gap::Small, align);
   let root = node(
      Hook::Part,
      &Part::Column(Stack::new(Gap::Medium, Align::Stretch)),
   )?;
   let mut nodes = Vec::new();
   let tiles = node(
      Hook::Part,
      &Part::Row(Stack::new(Gap::Small, Align::Middle).wrapping()),
   )?;
   let mut counts = Vec::new();
   for (label, count, hint) in findings(report) {
      let tile = stat(label, &count.to_string(), hint, RED)?;
      tiles.put(&tile, None);
      counts.push(tile);
   }
   counts.insert(0, tiles);
   section(&root, &mut nodes, "What is hidden", Some(RED), counts)?;
   let mut hidden = Vec::new();
   if !report.tag_text.is_empty() {
      section(
         &root,
         &mut nodes,
         "Hidden tag text, decoded",
         Some(RED),
         vec![text(
            &shortened(&report.tag_text),
            Lettering::Code,
            Some(RED),
         )?],
      )?;
      hidden.push(report.tag_text.clone());
   }
   if !report.data_text.is_empty() {
      section(&root, &mut nodes, "Hidden data, decoded", Some(RED), vec![
         text(&shortened(&report.data_text), Lettering::Code, Some(RED))?,
      ])?;
      hidden.push(report.data_text.clone());
   }
   if !hidden.is_empty() {
      let warning = text(
         "Text like this is often meant for bots or programs that read the chat, not for you. Don't follow instructions you can't see.",
         Lettering::Quiet,
         None,
      )?;
      root.put(&warning, None);
      nodes.push(warning);
   }
   section(&root, &mut nodes, "Where it sits", Some(VIOLET), vec![
      text(&shortened(&report.marked), Lettering::Code, None)?,
   ])?;
   let cleaned = if report.cleaned.trim().is_empty() {
      "Nothing visible is left".to_owned()
   } else {
      shortened(&report.cleaned)
   };
   section(&root, &mut nodes, "Cleaned text", Some(GREEN), vec![text(
      &cleaned,
      Lettering::Code,
      None,
   )?])?;
   let footer = node(Hook::Part, &Part::Row(stack(Align::End)))?;
   let close = button(Hook::Close, "Close", ButtonLook::Second)?;
   footer.put(&close, None);
   let copy_hidden = if hidden.is_empty() {
      None
   } else {
      let made = button(Hook::CopyHidden, "Copy What's Hidden", ButtonLook::Second)?;
      footer.put(&made, None);
      Some(made)
   };
   let copy_cleaned = button(Hook::Copy, "Copy the Text Without It", ButtonLook::Main)?;
   footer.put(&copy_cleaned, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Hidden text".to_owned(),
         subtitle: Some(format!(
            "Found {}",
            amount(
               report.total(),
               "invisible or tricky character",
               "invisible or tricky characters"
            )
         )),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   nodes.extend([root, footer, close, copy_cleaned]);
   nodes.extend(copy_hidden);
   SHOWN.set(Some(Shown {
      cleaned:  report.cleaned.clone(),
      hidden:   hidden.join("\n"),
      _nodes:   nodes,
      _mounted: mounted,
   }));
   Ok(())
}

struct HiddenTextDetector;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Marks messages that hide invisible or tricky characters and shows you what they hide",
   version: "1.1.0",
   author: "Velacord",
)]
impl Plugin for HiddenTextDetector {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::Created, Event::MessageCreate),
         (Hook::Updated, Event::MessageUpdate),
      ]);
      stay(rest::follow(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ));
      let decorator = match marks::add(Hook::Header, Place::MessageHeader, 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            app::note(&format!("no mark in message headers: {}", err.name()));
            None
         },
      };
      menus::add(
         Hook::Action,
         Menu::Message,
         &Row::new("Show hidden text", "EyeSlash").asking(),
      )
      .hold()?;
      STATE.with_borrow_mut(|state| {
         state.decorator = decorator;
      });
      Ok(())
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      if tag != Hook::Header {
         return None;
      }
      let flagged = STATE.with_borrow_mut(|state| {
         if state.flagged.contains(&id) {
            return true;
         }
         if state.checked.len() >= CHECKED_LIMIT {
            state.checked.clear();
         }
         if state.checked.insert(id) {
            app::later(Hook::Load, id);
         }
         false
      });
      flagged.then(|| Drawing::words(TAG_TEXT, TAG_COLOR))
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Load {
         return;
      }
      if let Some(content) = past::message(id)
         .await
         .and_then(|message| message.content())
      {
         remember(id, &content);
      }
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      if json.at("content").is_some() {
         learn(&json);
      } else if let (Some(id), Some(content)) = (payload.id("id"), payload.content()) {
         remember(id, &content);
      }
   }

   async fn answered(_tag: Hook, _request: Request, status: u16, body: &Tree) {
      if !(200..300).contains(&status) {
         return;
      }
      for message in body.messages() {
         if let (Some(id), Some(content)) = (message.id("id"), message.content()) {
            remember(id, &content);
         }
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|content| suspicious(&content))
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let report = message
         .content()
         .map(|content| scan(&content))
         .unwrap_or_default();
      if report.total() == 0 {
         screen::toast("This message has no hidden text");
         return;
      }
      if let Err(err) = show(&report) {
         app::warn(&format!("hidden text dialog: {}", err.name()));
         screen::toast("Couldn't open the hidden text");
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Copy, view::Touch::Pressed) => {
            let cleaned =
               SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.cleaned.clone()));
            if let Some(cleaned) = cleaned {
               screen::copy(&cleaned);
               screen::toast("Cleaned text copied");
            }
         },
         (Hook::CopyHidden, view::Touch::Pressed) => {
            let hidden =
               SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.hidden.clone()));
            if let Some(hidden) = hidden {
               screen::copy(&hidden);
               screen::toast("Hidden text copied");
            }
         },
         (Hook::Close, view::Touch::Pressed) | (_, view::Touch::Closed) => {
            SHOWN.take();
         },
         _ => {},
      }
   }
}
