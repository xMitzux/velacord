use velacord_sdk::{
   Trouble,
   app,
   coding,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   store,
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
      Picture,
      Stack,
      Touch,
      Words,
   },
};

use crate::{
   Hook,
   pin,
};

const NIGHT: &[u8] = include_bytes!("night.jpg");
const RED: u32 = 0x00F2_3F43;
const DOT: char = '•';
const PREVIEW: [u32; 2] = [430, 242];

struct Secret {
   node: Node,
   text: String,
}

struct PinWindow {
   current: Option<Secret>,
   new:     Secret,
   repeat:  Secret,
   problem: Node,
   save:    Node,
   remove:  Option<Node>,
   busy:    bool,
   _shown:  Shown,
}

struct PictureWindow {
   picture: Node,
   line:    Node,
   usual:   Node,
   _shown:  Shown,
}

pub enum Wish {
   Save { current: String, new: String },
   Remove { current: String },
}

velacord_sdk::memory! {
   PIN: Option<PinWindow>;
   PICTURE: Option<PictureWindow>;
}

fn words(text: &str, lettering: Lettering) -> Part {
   Part::from(Words::new(text, lettering))
}

fn problem(text: &str) -> Part {
   Part::from(Words::new(text, Lettering::Normal).tinted(RED))
}

fn button(label: &str, look: ButtonLook, locked: bool) -> Part {
   Part::from(Button::new(label, look).locked(locked))
}

fn column(tag: Hook) -> Result<Node, Trouble> {
   Node::new(
      tag.into(),
      &Part::Column(Stack::new(Gap::Medium, Align::Stretch)),
   )
}

fn footer() -> Result<Node, Trouble> {
   Node::new(
      Hook::Part.into(),
      &Part::Row(Stack::new(Gap::Small, Align::End)),
   )
}

fn put(into: &Node, tag: Hook, part: &Part) -> Result<Node, Trouble> {
   let node = Node::new(tag.into(), part)?;
   into.put(&node, None);
   Ok(node)
}

fn told(changed: Result<(), Trouble>) {
   if let Err(why) = changed {
      app::warn(&format!("discord-lock: window: {}", why.name()));
   }
}

impl Secret {
   fn new(into: &Node, tag: Hook, hint: &str) -> Result<Self, Trouble> {
      let node = put(
         into,
         tag,
         &Part::Input(Input {
            text:       String::new(),
            hint:       hint.to_owned(),
            look:       InputLook::Normal,
            many_lines: false,
         }),
      )?;
      Ok(Self {
         node,
         text: String::new(),
      })
   }

   fn typed(&mut self, shown: &str) {
      if let Some(dots) = hidden(&mut self.text, shown) {
         self.node.fill_in(&dots);
      }
   }

   fn clear(&mut self) {
      self.text.clear();
      self.node.fill_in("");
   }
}

fn hidden(text: &mut String, shown: &str) -> Option<String> {
   let before = shown.chars().take_while(|letter| *letter == DOT).count();
   let after = shown
      .chars()
      .rev()
      .take_while(|letter| *letter == DOT)
      .count();
   let letters = text.chars().collect::<Vec<_>>();
   let known = letters.len();
   let new = shown
      .chars()
      .filter(|letter| *letter != DOT)
      .collect::<Vec<_>>();
   *text = if new.is_empty() {
      letters.into_iter().take(before).collect()
   } else {
      let start = letters.iter().take(before.min(known));
      let end = letters.iter().skip(known - after.min(known));
      start.chain(&new).chain(end).collect()
   };
   let dots = DOT.to_string().repeat(text.chars().count());
   (dots != shown).then_some(dots)
}

fn open_pin(exists: bool) -> Result<PinWindow, Trouble> {
   let root = column(Hook::PinWindow)?;
   put(
      &root,
      Hook::Part,
      &words(
         if exists {
            "To change or remove your PIN, enter the current one."
         } else {
            "Discord can't be locked until you set a PIN. This PC only keeps a check value, never the PIN itself."
         },
         Lettering::Quiet,
      ),
   )?;
   let current = exists
      .then(|| Secret::new(&root, Hook::Current, "Current PIN"))
      .transpose()?;
   let new = Secret::new(&root, Hook::New, if exists { "New PIN" } else { "PIN" })?;
   let repeat = Secret::new(&root, Hook::Repeat, "Repeat PIN")?;
   let problem = put(&root, Hook::Part, &problem(""))?;
   let footer = footer()?;
   let remove = exists
      .then(|| {
         put(
            &footer,
            Hook::Remove,
            &button("Remove PIN", ButtonLook::Danger, false),
         )
      })
      .transpose()?;
   put(
      &footer,
      Hook::Cancel,
      &button("Cancel", ButtonLook::Second, false),
   )?;
   let save = put(
      &footer,
      Hook::Save,
      &button("Save", ButtonLook::Main, false),
   )?;
   let title = if exists {
      "Change your PIN"
   } else {
      "Set your PIN"
   };
   let shown = screen::open_dialog(
      &Dialog {
         title:    title.to_owned(),
         subtitle: Some("Numbers, a word or a whole sentence, 4 characters or more".to_owned()),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   Ok(PinWindow {
      current,
      new,
      repeat,
      problem,
      save,
      remove,
      busy: false,
      _shown: shown,
   })
}

pub fn ask_pin(exists: bool) {
   PIN.set(None);
   match open_pin(exists) {
      Ok(window) => PIN.set(Some(window)),
      Err(why) => {
         told(Err(why));
         screen::toast("The PIN window didn't open. Try again in a moment");
      },
   }
}

fn busy(window: &mut PinWindow, busy: bool) {
   window.busy = busy;
   told(window.save.change(&button("Save", ButtonLook::Main, busy)));
   if let Some(remove) = &window.remove {
      told(remove.change(&button("Remove PIN", ButtonLook::Danger, busy)));
   }
}

pub fn refuse(why: &str) {
   PIN.with_borrow_mut(|window| {
      let Some(window) = window else {
         return;
      };
      busy(window, false);
      if let Some(current) = &mut window.current {
         current.clear();
      }
      told(window.problem.change(&problem(why)));
   });
}

fn wish(removes: bool) -> Option<Wish> {
   PIN.with_borrow_mut(|window| {
      let window = window.as_mut().filter(|window| !window.busy)?;
      let current = window
         .current
         .as_ref()
         .map_or_else(String::new, |current| current.text.clone());
      let why = if removes {
         None
      } else {
         pin::refused(&window.new.text, &window.repeat.text)
      };
      told(window.problem.change(&problem(why.unwrap_or_default())));
      if why.is_some() {
         return None;
      }
      busy(window, true);
      Some(if removes {
         Wish::Remove { current }
      } else {
         Wish::Save {
            current,
            new: window.new.text.clone(),
         }
      })
   })
}

fn typed(tag: Hook, shown: &str) {
   PIN.with_borrow_mut(|window| {
      let Some(window) = window else {
         return;
      };
      let secret = match tag {
         Hook::Current => window.current.as_mut(),
         Hook::New => Some(&mut window.new),
         _ => Some(&mut window.repeat),
      };
      if let Some(secret) = secret {
         secret.typed(shown);
      }
   });
}

pub fn close() {
   PIN.set(None);
}

fn data(bytes: &[u8]) -> String {
   format!("data:image/jpeg;base64,{}", coding::base64(bytes))
}

fn preview(own: Option<&str>) -> Part {
   let url = own
      .and_then(store::open_file)
      .map_or_else(|| data(NIGHT), |bytes| data(&bytes));
   let [width, height] = PREVIEW;
   Part::Picture(Picture { url, width, height })
}

fn picture_line(own: Option<&str>) -> Part {
   words(
      if own.is_some() {
         "Your own picture. The lock screen shows it a little darker, so that everything stays readable."
      } else {
         "The night sky of Velacord."
      },
      Lettering::Quiet,
   )
}

fn usual_button(own: Option<&str>) -> Part {
   button("Use the night sky", ButtonLook::Second, own.is_none())
}

fn open_picture(own: Option<&str>) -> Result<PictureWindow, Trouble> {
   let root = column(Hook::PictureWindow)?;
   let picture = put(&root, Hook::Part, &preview(own))?;
   let line = put(&root, Hook::Part, &picture_line(own))?;
   let footer = footer()?;
   let usual = put(&footer, Hook::UsualPicture, &usual_button(own))?;
   put(
      &footer,
      Hook::OwnPicture,
      &button("Choose a picture", ButtonLook::Main, false),
   )?;
   let shown = screen::open_dialog(
      &Dialog {
         title:    "Lock screen picture".to_owned(),
         subtitle: Some("What fills the window while Discord is locked".to_owned()),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   Ok(PictureWindow {
      picture,
      line,
      usual,
      _shown: shown,
   })
}

pub fn show_picture(own: Option<&str>) {
   PICTURE.set(None);
   match open_picture(own) {
      Ok(window) => PICTURE.set(Some(window)),
      Err(why) => {
         told(Err(why));
         screen::toast("The picture window didn't open. Try again in a moment");
      },
   }
}

pub fn redraw_picture(own: Option<&str>) {
   PICTURE.with_borrow(|window| {
      if let Some(window) = window {
         told(window.picture.change(&preview(own)));
         told(window.line.change(&picture_line(own)));
         told(window.usual.change(&usual_button(own)));
      }
   });
}

pub fn touched(tag: Hook, touch: Touch) -> Option<Wish> {
   match (tag, touch) {
      (Hook::Current | Hook::New | Hook::Repeat, Touch::Typed(shown)) => {
         typed(tag, &shown);
         None
      },
      (Hook::Current | Hook::New | Hook::Repeat, Touch::Entered(shown)) => {
         typed(tag, &shown);
         wish(false)
      },
      (Hook::Save, Touch::Pressed) => wish(false),
      (Hook::Remove, Touch::Pressed) => wish(true),
      (Hook::Cancel, Touch::Pressed) | (Hook::PinWindow, Touch::Closed) => {
         close();
         None
      },
      (Hook::PictureWindow, Touch::Closed) => {
         PICTURE.set(None);
         None
      },
      _ => None,
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_field_shows_dots_and_keeps_the_letters() {
      let mut text = String::new();
      assert_eq!(hidden(&mut text, "a").as_deref(), Some("•"));
      assert_eq!(hidden(&mut text, "•b").as_deref(), Some("••"));
      assert_eq!(hidden(&mut text, "••c").as_deref(), Some("•••"));
      assert_eq!(text, "abc");
      assert_eq!(hidden(&mut text, "•••"), None);
      assert_eq!(hidden(&mut text, "•X••").as_deref(), Some("••••"));
      assert_eq!(text, "aXbc");
      assert_eq!(hidden(&mut text, "•••"), None);
      assert_eq!(text, "aXb");
      assert_eq!(hidden(&mut text, "word").as_deref(), Some("••••"));
      assert_eq!(text, "word");
      assert_eq!(hidden(&mut text, ""), None);
      assert_eq!(text, "");
   }
}
