use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      MessageAction,
      Mounted,
      Node,
      Scroll,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_message_action,
      copy,
      open_page,
      toast,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Page,
   Part,
   CopyText,
   CopyJson,
   CopyId,
}

struct Source {
   author: String,
   text:   String,
   json:   String,
   id:     String,
}

impl Source {
   fn of(message: &Message) -> Self {
      Self {
         author: message
            .author()
            .and_then(|author| author.username())
            .unwrap_or_else(|| "unknown".to_owned()),
         text:   message.content().unwrap_or_default(),
         json:   message.json().to_pretty_text(),
         id:     message.id().map(|id| id.to_string()).unwrap_or_default(),
      }
   }
}

struct Viewer {
   _mounted: Mounted,
   _root:    Node,
   source:   Source,
}

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static VIEWER: RefCell<Option<Viewer>> = const { RefCell::new(None) };
}

fn column(tag: Hook) -> Result<Node, UiError> {
   Node::create(tag.into(), &Component::Column(Stack {
      gap:   Space::Md,
      align: Align::Stretch,
      wrap:  false,
   }))
}

fn text(value: &str, style: TextStyle) -> Result<Node, UiError> {
   Node::create(Hook::Part.into(), &Component::Text(Text {
      value: value.to_owned(),
      style,
      color: None,
   }))
}

fn copy_buttons(source: &Source) -> Result<Node, UiError> {
   let row = Node::create(Hook::Part.into(), &Component::Row(Stack {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  true,
   }))?;
   let buttons = [
      (Hook::CopyText, "Copy raw message", &source.text),
      (Hook::CopyJson, "Copy raw JSON", &source.json),
      (Hook::CopyId, "Copy message ID", &source.id),
   ];
   for (tag, label, copied) in buttons {
      if copied.is_empty() {
         continue;
      }
      let button = Node::create(tag.into(), &Component::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         style:    ButtonStyle::Secondary,
         active:   false,
         disabled: false,
      }))?;
      row.insert(&button, None);
   }
   Ok(row)
}

fn contents(source: &Source) -> Result<Node, UiError> {
   let scroll = Node::create(Hook::Part.into(), &Component::Scroll(Scroll {
      max_height: None,
      columns:    1,
   }))?;
   let sections = column(Hook::Part)?;
   if !source.text.is_empty() {
      sections.insert(&text("Raw message", TextStyle::Heading)?, None);
      sections.insert(&text(&source.text, TextStyle::Code)?, None);
   }
   sections.insert(&text("Raw JSON", TextStyle::Heading)?, None);
   let json = text(&source.json, TextStyle::Code)?;
   if let Err(err) = json.set_code_highlight(true) {
      write(Level::Info, &format!("view-raw: the JSON has no colors: {}", err.name()));
   }
   sections.insert(&json, None);
   scroll.insert(&sections, None);
   Ok(scroll)
}

fn open(source: Source) -> Result<Viewer, UiError> {
   let root = column(Hook::Page)?;
   root.insert(&copy_buttons(&source)?, None);
   root.insert(&contents(&source)?, None);
   let mounted = open_page(&format!("View Raw \u{b7} {}", source.author), &root)?;
   Ok(Viewer {
      _mounted: mounted,
      _root: root,
      source,
   })
}

fn copy_from_viewer(pick: impl Fn(&Source) -> &str, done: &str) {
   VIEWER.with_borrow(|viewer| {
      if let Some(viewer) = viewer {
         copy(pick(&viewer.source));
         toast(done);
      }
   });
}

struct ViewRaw;

#[velacord_sdk::plugin(
   grants: [],
   tags: Hook,
   description: "Shows the text of a message exactly as it was typed, and everything Discord knows about it as JSON",
   version: "1.3.1",
   author: "Velacord",
)]
impl Plugin for ViewRaw {
   async fn init() -> Result<(), String> {
      let row = add_message_action(Hook::Row.into(), &MessageAction {
         row:         Choice {
            label:  "View raw".to_owned(),
            icon:   Some(Icon::Mana("AngleBrackets".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      VIEWER.set(None);
      match open(Source::of(message)) {
         Ok(viewer) => VIEWER.set(Some(viewer)),
         Err(err) => {
            write(Level::Warn, &format!("view-raw: the page did not open: {}", err.name()));
            toast("Couldn't open the raw message");
         },
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::CopyText, Event::Press) => copy_from_viewer(|source| &source.text, "Copied raw message"),
         (Hook::CopyJson, Event::Press) => copy_from_viewer(|source| &source.json, "Copied raw JSON"),
         (Hook::CopyId, Event::Press) => copy_from_viewer(|source| &source.id, "Copied message ID"),
         (Hook::Page, Event::Dismissed) => VIEWER.set(None),
         _ => {},
      }
   }
}
