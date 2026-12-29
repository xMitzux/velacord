use std::cell::RefCell;

use velacord_sdk::{
   app,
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
      Lettering,
      Node,
      Part,
      Stack,
      Touch,
      Words,
   },
};

use crate::{
   Hook,
   check_pin,
   finish,
   set_pin,
};

const DOT: char = '•';
const MIN_PIN: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
   Set,
   Unlock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Done {
   Unlocked,
   PinSaved,
   Change(u64, bool),
}

struct Open {
   _mounted:    Shown,
   mode:        Mode,
   done:        Done,
   pin:         String,
   repeat:      String,
   busy:        bool,
   pin_node:    Node,
   repeat_node: Option<Node>,
   error:       Node,
   submit:      Node,
}

thread_local! {
   static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

fn column(tag: Hook) -> Option<Node> {
   Node::new(
      tag.into(),
      &Part::Column(Stack {
         gap:   Gap::Medium,
         align: Align::Stretch,
         wraps: false,
      }),
   )
   .ok()
}

fn row() -> Option<Node> {
   Node::new(
      Hook::Inert.into(),
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::End,
         wraps: false,
      }),
   )
   .ok()
}

fn input(tag: Hook, placeholder: &str) -> Option<Node> {
   Node::new(
      tag.into(),
      &Part::Input(Input {
         text:       String::new(),
         hint:       placeholder.to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )
   .ok()
}

fn error_text(text: &str) -> Part {
   Part::Words(Words {
      text:      text.to_owned(),
      lettering: Lettering::Normal,
      color:     Some(0x00F2_3F43),
   })
}

fn button(label: &str, style: ButtonLook, disabled: bool) -> Part {
   Part::Button(Button {
      label: label.to_owned(),
      icon: None,
      look: style,
      active: false,
      disabled,
   })
}

fn submit_label(mode: Mode) -> &'static str {
   match mode {
      Mode::Set => "Save",
      Mode::Unlock => "Unlock",
   }
}

pub fn ask(mode: Mode, done: Done) {
   if OPEN.with_borrow(Option::is_some) {
      return;
   }
   let opened = (|| {
      let root = column(Hook::PinRoot)?;
      if mode == Mode::Set {
         let note = Node::new(
            Hook::Inert.into(),
            &Part::Words(Words {
               text: "You unlock Hidden Chats with this PIN. Only a hash of it is stored, never the PIN itself."
                  .to_owned(),
               lettering: Lettering::Quiet,
               color: None,
            }),
         )
         .ok()?;
         root.put(&note, None);
      }
      let pin_node = input(Hook::PinInput, "PIN")?;
      root.put(&pin_node, None);
      let repeat_node = if mode == Mode::Set {
         let repeat = input(Hook::PinRepeat, "Repeat PIN")?;
         root.put(&repeat, None);
         Some(repeat)
      } else {
         None
      };
      let error = Node::new(Hook::Inert.into(), &error_text("")).ok()?;
      root.put(&error, None);
      let footer = row()?;
      let cancel = Node::new(
         Hook::PinCancel.into(),
         &button("Cancel", ButtonLook::Second, false),
      )
      .ok()?;
      footer.put(&cancel, None);
      let submit = Node::new(
         Hook::PinSubmit.into(),
         &button(submit_label(mode), ButtonLook::Main, false),
      )
      .ok()?;
      footer.put(&submit, None);
      let title = match mode {
         Mode::Set => "🔒 Set your Hidden Chats PIN",
         Mode::Unlock => "🔒 Unlock Hidden Chats",
      };
      let mounted = screen::open_dialog(
         &Dialog {
            title:    title.to_owned(),
            subtitle: None,
            size:     DialogSize::Small,
         },
         &root,
         Some(&footer),
      )
      .inspect_err(|err| app::warn(&format!("PIN dialog: {}", err.name())))
      .ok()?;
      Some(Open {
         _mounted: mounted,
         mode,
         done,
         pin: String::new(),
         repeat: String::new(),
         busy: false,
         pin_node,
         repeat_node,
         error,
         submit,
      })
   })();
   OPEN.set(opened);
}

fn close() {
   OPEN.set(None);
}

fn masked(real: &mut String, shown: &str) -> Option<String> {
   let kept = shown.chars().filter(|&letter| letter == DOT).count();
   let added = shown
      .chars()
      .filter(|&letter| letter != DOT)
      .collect::<String>();
   let mut next = real.chars().take(kept).collect::<String>();
   next.push_str(&added);
   *real = next;
   let dots = DOT.to_string().repeat(real.chars().count());
   (dots != shown).then_some(dots)
}

fn typed(repeat: bool, shown: &str) {
   OPEN.with_borrow_mut(|open| {
      let Some(open) = open.as_mut() else {
         return;
      };
      let (real, node) = if repeat {
         let Some(node) = open.repeat_node.as_ref() else {
            return;
         };
         (&mut open.repeat, node)
      } else {
         (&mut open.pin, &open.pin_node)
      };
      if let Some(dots) = masked(real, shown) {
         node.fill_in(&dots);
      }
   });
}

fn show_error(text: &str) {
   OPEN.with_borrow(|open| {
      if let Some(open) = open.as_ref() {
         let _ = open.error.change(&error_text(text));
      }
   });
}

fn set_busy(busy: bool) {
   OPEN.with_borrow_mut(|open| {
      if let Some(open) = open.as_mut() {
         open.busy = busy;
         let _ = open
            .submit
            .change(&button(submit_label(open.mode), ButtonLook::Main, busy));
      }
   });
}

async fn submit() {
   let Some((mode, done, pin, repeat)) = OPEN.with_borrow(|open| {
      let open = open.as_ref().filter(|open| !open.busy)?;
      Some((open.mode, open.done, open.pin.clone(), open.repeat.clone()))
   }) else {
      return;
   };
   show_error("");
   if mode == Mode::Set {
      if pin.chars().count() < MIN_PIN {
         show_error("At least 4 characters.");
         return;
      }
      if pin != repeat {
         show_error("The two PINs don't match.");
         return;
      }
      set_busy(true);
      set_pin(&pin).await;
      close();
      finish(done).await;
      return;
   }
   set_busy(true);
   let ok = check_pin(&pin).await;
   set_busy(false);
   if !ok {
      OPEN.with_borrow_mut(|open| {
         if let Some(open) = open.as_mut() {
            open.pin.clear();
            open.pin_node.fill_in("");
         }
      });
      show_error("Wrong PIN.");
      return;
   }
   close();
   finish(done).await;
}

pub async fn event(tag: Hook, event: Touch) {
   match (tag, event) {
      (Hook::PinInput, Touch::Typed(shown)) => typed(false, &shown),
      (Hook::PinRepeat, Touch::Typed(shown)) => typed(true, &shown),
      (Hook::PinInput | Hook::PinRepeat, Touch::Entered(shown)) => {
         typed(tag == Hook::PinRepeat, &shown);
         submit().await;
      },
      (Hook::PinSubmit, Touch::Pressed) => submit().await,
      (Hook::PinCancel, Touch::Pressed) | (Hook::PinRoot, Touch::Closed) => close(),
      _ => {},
   }
}
