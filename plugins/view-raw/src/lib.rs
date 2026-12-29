use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen::{
      self,
      Shown,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
      Stack,
      Touch,
      Words,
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
            .text("author/username")
            .unwrap_or_else(|| "unknown".to_owned()),
         text:   message.content().unwrap_or_default(),
         json:   message.json(true),
         id:     message
            .id("id")
            .map(|id| id.to_string())
            .unwrap_or_default(),
      }
   }
}

struct Viewer {
   _mounted: Shown,
   _root:    Node,
   source:   Source,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static VIEWER: RefCell<Option<Viewer>> = const { RefCell::new(None) };
}

fn column(tag: Hook) -> Result<Node, Trouble> {
   Node::new(
      tag.into(),
      &Part::Column(Stack {
         gap:   Gap::Medium,
         align: Align::Stretch,
         wraps: false,
      }),
   )
}

fn text(value: &str, style: Lettering) -> Result<Node, Trouble> {
   Node::new(
      Hook::Part.into(),
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     None,
      }),
   )
}

fn copy_buttons(source: &Source) -> Result<Node, Trouble> {
   let row = Node::new(
      Hook::Part.into(),
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: true,
      }),
   )?;
   let buttons = [
      (Hook::CopyText, "Copy raw message", &source.text),
      (Hook::CopyJson, "Copy raw JSON", &source.json),
      (Hook::CopyId, "Copy message ID", &source.id),
   ];
   for (tag, label, copied) in buttons {
      if copied.is_empty() {
         continue;
      }
      let button = Node::new(
         tag.into(),
         &Part::Button(Button {
            label:    label.to_owned(),
            icon:     None,
            look:     ButtonLook::Second,
            active:   false,
            disabled: false,
         }),
      )?;
      row.put(&button, None);
   }
   Ok(row)
}

fn contents(source: &Source) -> Result<Node, Trouble> {
   let scroll = Node::new(
      Hook::Part.into(),
      &Part::Scroll(Scroll {
         tallest: None,
         columns: 1,
      }),
   )?;
   let sections = column(Hook::Part)?;
   if !source.text.is_empty() {
      sections.put(&text("Raw message", Lettering::Title)?, None);
      sections.put(&text(&source.text, Lettering::Code)?, None);
   }
   sections.put(&text("Raw JSON", Lettering::Title)?, None);
   let json = text(&source.json, Lettering::Code)?;
   if let Err(err) = json.color_code(true) {
      app::note(&format!("view-raw: the JSON has no colors: {}", err.name()));
   }
   sections.put(&json, None);
   scroll.put(&sections, None);
   Ok(scroll)
}

fn open(source: Source) -> Result<Viewer, Trouble> {
   let root = column(Hook::Page)?;
   root.put(&copy_buttons(&source)?, None);
   root.put(&contents(&source)?, None);
   let mounted = screen::open_page(&format!("View Raw \u{b7} {}", source.author), &root)?;
   Ok(Viewer {
      _mounted: mounted,
      _root: root,
      source,
   })
}

fn copy_from_viewer(pick: impl Fn(&Source) -> &str, done: &str) {
   VIEWER.with_borrow(|viewer| {
      if let Some(viewer) = viewer {
         screen::copy(pick(&viewer.source));
         screen::toast(done);
      }
   });
}

struct ViewRaw;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shows the text of a message exactly as it was typed, and everything Discord knows about it as JSON",
   version: "1.3.1",
   author: "Velacord",
)]
impl Plugin for ViewRaw {
   async fn start() -> Result<(), String> {
      let row = menus::add(Hook::Row, Menu::Message, &Row {
         face:       Choice {
            label:  "View raw".to_owned(),
            icon:   Some(Icon::Named("AngleBrackets".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      VIEWER.set(None);
      match open(Source::of(message)) {
         Ok(viewer) => VIEWER.set(Some(viewer)),
         Err(err) => {
            app::warn(&format!("view-raw: the page did not open: {}", err.name()));
            screen::toast("Couldn't open the raw message");
         },
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::CopyText, Touch::Pressed) => {
            copy_from_viewer(|source| &source.text, "Copied raw message")
         },
         (Hook::CopyJson, Touch::Pressed) => {
            copy_from_viewer(|source| &source.json, "Copied raw JSON")
         },
         (Hook::CopyId, Touch::Pressed) => {
            copy_from_viewer(|source| &source.id, "Copied message ID")
         },
         (Hook::Page, Touch::Closed) => VIEWER.set(None),
         _ => {},
      }
   }
}
