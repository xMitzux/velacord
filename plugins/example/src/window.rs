use std::cell::RefCell;

use crate::{
   Hook,
   exports::velacord::plugin::ui_handler::Event,
   notes,
   velacord::plugin::ui::{
      self,
      Component,
      Node,
      UiError,
   },
};

struct Window {
   message:  u64,
   _mounted: ui::Mounted,
   _nodes:   [Node; 2],
}

thread_local! {
   static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
   static DRAFT: RefCell<String> = RefCell::default();
}

fn button(hook: Hook, label: &str, style: ui::ButtonStyle) -> Result<Node, UiError> {
   let look = ui::Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   };
   Node::create(hook.into(), &Component::Button(look))
}

pub fn open(message: u64) -> Result<(), UiError> {
   let draft = notes::on(message).unwrap_or_default();
   let stack = ui::Stack {
      gap:   ui::Space::Sm,
      align: ui::Align::Stretch,
      wrap:  false,
   };
   let field = ui::Input {
      initial:     draft.clone(),
      placeholder: "What do you want to remember?".to_owned(),
      style:       ui::InputStyle::Plain,
      multiline:   false,
   };
   let body = Node::create(Hook::Window.into(), &Component::Column(stack))?;
   body.insert(&Node::create(Hook::Draft.into(), &Component::Input(field))?, None);
   let buttons = Node::create(Hook::Window.into(), &Component::Row(stack))?;
   buttons.insert(&button(Hook::Remove, "Remove note", ui::ButtonStyle::Secondary)?, None);
   buttons.insert(&button(Hook::Save, "Save note", ui::ButtonStyle::Primary)?, None);
   let dialog = ui::Dialog {
      title:    "Your note".to_owned(),
      subtitle: Some("Only you can see it".to_owned()),
      size:     ui::DialogSize::Small,
   };
   let mounted = ui::open_dialog(&dialog, &body, Some(&buttons))?;
   DRAFT.set(draft);
   WINDOW.set(Some(Window {
      message,
      _mounted: mounted,
      _nodes: [body, buttons],
   }));
   Ok(())
}

pub fn close() {
   WINDOW.set(None);
}

pub fn react(hook: Hook, event: Event) {
   let text = match (hook, event) {
      (Hook::Draft, Event::Input(text)) => return DRAFT.set(text),
      (Hook::Save, Event::Press) => DRAFT.with_borrow(String::clone),
      (Hook::Remove, Event::Press) => String::new(),
      (_, Event::Dismissed) => return close(),
      _ => return,
   };
   let message = WINDOW.with_borrow(|window| window.as_ref().map(|window| window.message));
   match message.map(|message| notes::write(message, &text)) {
      Some(Err(problem)) => ui::toast(&problem),
      _ => close(),
   }
}
