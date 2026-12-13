mod scan;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use scan::{
   Report,
   scan,
   suspicious,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
      observe,
   },
   entities::{
      Body,
      Message,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::defer,
   json::{
      Kind,
      Value,
   },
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
      Stat,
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
use velacord_sdk::{
   Api,
   Decoration,
   Event,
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
   decorator: Option<Decorator>,
   action:    Option<Action>,
   hooks:     Vec<Subscription>,
   observer:  Option<Interceptor>,
}

struct Shown {
   cleaned:  String,
   hidden:   String,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn snowflake(value: &Value) -> Option<u64> {
   match value.kind() {
      Kind::Text => value.text()?.trim().parse().ok(),
      _ => value.unsigned(),
   }
   .filter(|id| *id != 0)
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
            decorator.invalidate(Some(id));
         }
      });
   }
}

fn learn(message: &Value) {
   let Some(id) = message.get("id").as_ref().and_then(snowflake) else {
      return;
   };
   if let Some(content) = message.get("content").and_then(|content| content.text()) {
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
      ("Zero-width characters", report.zero_width, "take up no space"),
      ("Direction controls", report.direction, "can flip the order text is shown in"),
      ("Invisible tag letters", report.tags, "spell out text you can't see"),
      ("Variation selectors", report.selectors, "can carry hidden data"),
      ("Other formatting characters", report.other, "invisible formatting"),
   ]
   .into_iter()
   .filter(|&(_, count, _)| count > 0)
   .collect()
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

fn card(title: &str, accent: Option<u32>) -> Result<Node, UiError> {
   Node::create_card(Hook::Part.into(), &Card {
      title: Some(title.to_owned()),
      accent,
   })
   .or_else(|_| {
      let fallback = node(Hook::Part, &Component::Column(Stack {
         gap:   Space::Sm,
         align: Align::Stretch,
         wrap:  false,
      }))?;
      fallback.insert(&text(title, TextStyle::Heading, None)?, None);
      Ok(fallback)
   })
}

fn stat(label: &str, value: &str, hint: &str, accent: u32) -> Result<Node, UiError> {
   Node::create_stat(Hook::Part.into(), &Stat {
      label:  label.to_owned(),
      value:  value.to_owned(),
      hint:   Some(hint.to_owned()),
      accent: Some(accent),
   })
   .or_else(|_| text(&format!("{label}: {value}, {hint}"), TextStyle::Body, None))
}

fn section(root: &Node, nodes: &mut Vec<Node>, title: &str, accent: Option<u32>, parts: Vec<Node>) -> Result<(), UiError> {
   let holder = card(title, accent)?;
   for part in &parts {
      holder.insert(part, None);
   }
   root.insert(&holder, None);
   nodes.extend(parts);
   nodes.push(holder);
   Ok(())
}

fn show(report: &Report) -> Result<(), UiError> {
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
   let tiles = node(Hook::Part, &Component::Row(Stack {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  true,
   }))?;
   let mut counts = Vec::new();
   for (label, count, hint) in findings(report) {
      let tile = stat(label, &count.to_string(), hint, RED)?;
      tiles.insert(&tile, None);
      counts.push(tile);
   }
   counts.insert(0, tiles);
   section(&root, &mut nodes, "What is hidden", Some(RED), counts)?;
   let mut hidden = Vec::new();
   if !report.tag_text.is_empty() {
      section(&root, &mut nodes, "Hidden tag text, decoded", Some(RED), vec![text(
         &shortened(&report.tag_text),
         TextStyle::Code,
         Some(RED),
      )?])?;
      hidden.push(report.tag_text.clone());
   }
   if !report.data_text.is_empty() {
      section(&root, &mut nodes, "Hidden data, decoded", Some(RED), vec![text(
         &shortened(&report.data_text),
         TextStyle::Code,
         Some(RED),
      )?])?;
      hidden.push(report.data_text.clone());
   }
   if !hidden.is_empty() {
      let warning = text(
         "Text like this is often meant for bots or programs that read the chat, not for you. Don't follow instructions you can't see.",
         TextStyle::Muted,
         None,
      )?;
      root.insert(&warning, None);
      nodes.push(warning);
   }
   section(&root, &mut nodes, "Where it sits", Some(VIOLET), vec![text(&shortened(&report.marked), TextStyle::Code, None)?])?;
   let cleaned = if report.cleaned.trim().is_empty() {
      "Nothing visible is left".to_owned()
   } else {
      shortened(&report.cleaned)
   };
   section(&root, &mut nodes, "Cleaned text", Some(GREEN), vec![text(&cleaned, TextStyle::Code, None)?])?;
   let footer = node(Hook::Part, &Component::Row(stack(Align::End)))?;
   let close = button(Hook::Close, "Close", ButtonStyle::Secondary)?;
   footer.insert(&close, None);
   let copy_hidden = if hidden.is_empty() {
      None
   } else {
      let made = button(Hook::CopyHidden, "Copy hidden text", ButtonStyle::Secondary)?;
      footer.insert(&made, None);
      Some(made)
   };
   let copy_cleaned = button(Hook::Copy, "Copy cleaned text", ButtonStyle::Primary)?;
   footer.insert(&copy_cleaned, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Hidden text".to_owned(),
         subtitle: Some(format!(
            "Found {}",
            amount(report.total(), "invisible or tricky character", "invisible or tricky characters")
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
   grants: [gateway, discord_read],
   description: "Marks messages that hide invisible or tricky characters and shows you what they hide",
   version: "1.1.0",
   author: "Velacord",
)]
impl Plugin for HiddenTextDetector {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::Created, Event::MessageCreate), (Hook::Updated, Event::MessageUpdate)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      let observer = observe(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      let decorator = match decorate(Hook::Header.into(), Decoration::MessageHeader.name(), 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            write(Level::Info, &format!("no mark in message headers: {}", err.name()));
            None
         },
      };
      let action = add_message_action(Hook::Action.into(), &MessageAction {
         row:         Choice {
            label:  "Show hidden text".to_owned(),
            icon:   Some(Icon::Mana("EyeSlash".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.observer = Some(observer);
         state.decorator = decorator;
         state.action = Some(action);
      });
      Ok(())
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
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
            defer(Hook::Load.into(), id);
         }
         false
      });
      flagged.then(|| Rendered {
         pieces: vec![Piece {
            text:  TAG_TEXT.to_owned(),
            color: Some(TAG_COLOR),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Load {
         return;
      }
      if let Some(content) = find_message(id).await.and_then(|message| message.content()) {
         remember(id, &content);
      }
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      if json.get("content").is_some() {
         learn(&json);
      } else if let (Some(id), Some(content)) = (payload.id(), payload.content()) {
         remember(id, &content);
      }
   }

   async fn discord_response(_tag: Hook, _request: Request, status: u16, body: &Body) {
      if !(200..300).contains(&status) {
         return;
      }
      for message in body.messages() {
         if let (Some(id), Some(content)) = (message.id(), message.content()) {
            remember(id, &content);
         }
      }
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      message.content().is_some_and(|content| suspicious(&content))
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let report = message.content().map(|content| scan(&content)).unwrap_or_default();
      if report.total() == 0 {
         toast("This message has no hidden text");
         return;
      }
      if let Err(err) = show(&report) {
         write(Level::Warn, &format!("hidden text dialog: {}", err.name()));
         toast("Couldn't open the hidden text");
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Copy, UiEvent::Press) => {
            let cleaned = SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.cleaned.clone()));
            if let Some(cleaned) = cleaned {
               copy(&cleaned);
               toast("Cleaned text copied");
            }
         },
         (Hook::CopyHidden, UiEvent::Press) => {
            let hidden = SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.hidden.clone()));
            if let Some(hidden) = hidden {
               copy(&hidden);
               toast("Hidden text copied");
            }
         },
         (Hook::Close, UiEvent::Press) | (_, UiEvent::Dismissed) => {
            SHOWN.take();
         },
         _ => {},
      }
   }
}
