use std::cell::RefCell;

use velacord_sdk::{
   Trouble,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Node,
      Part,
      Stack,
      Touch,
   },
};

use crate::{
   Hook,
   notes,
};

struct Window {
   message:  u64,
   _mounted: Shown,
   _nodes:   [Node; 2],
}

thread_local! {
   static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
   static DRAFT: RefCell<String> = RefCell::default();
}

fn button(hook: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   let look = Button {
      label:    label.to_owned(),
      icon:     None,
      look:     style,
      active:   false,
      disabled: false,
   };
   Node::new(hook.into(), &Part::Button(look))
}

pub fn open(message: u64) -> Result<(), Trouble> {
   let draft = notes::on(message).unwrap_or_default();
   let stack = Stack {
      gap:   Gap::Small,
      align: Align::Stretch,
      wraps: false,
   };
   let field = Input {
      text:       draft.clone(),
      hint:       "What do you want to remember?".to_owned(),
      look:       InputLook::Normal,
      many_lines: false,
   };
   let body = Node::new(Hook::Window.into(), &Part::Column(stack))?;
   body.put(&Node::new(Hook::Draft.into(), &Part::Input(field))?, None);
   let buttons = Node::new(Hook::Window.into(), &Part::Row(stack))?;
   buttons.put(
      &button(Hook::Remove, "Remove note", ButtonLook::Second)?,
      None,
   );
   buttons.put(&button(Hook::Save, "Save note", ButtonLook::Main)?, None);
   let dialog = Dialog {
      title:    "Your note".to_owned(),
      subtitle: Some("Only you can see it".to_owned()),
      size:     DialogSize::Small,
   };
   let mounted = screen::open_dialog(&dialog, &body, Some(&buttons))?;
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

pub fn react(hook: Hook, event: Touch) {
   let text = match (hook, event) {
      (Hook::Draft, Touch::Typed(text)) => return DRAFT.set(text),
      (Hook::Save, Touch::Pressed) => DRAFT.with_borrow(String::clone),
      (Hook::Remove, Touch::Pressed) => String::new(),
      (_, Touch::Closed) => return close(),
      _ => return,
   };
   let message = WINDOW.with_borrow(|window| window.as_ref().map(|window| window.message));
   match message.map(|message| notes::write(message, &text)) {
      Some(Err(problem)) => screen::toast(&problem),
      _ => close(),
   }
}
