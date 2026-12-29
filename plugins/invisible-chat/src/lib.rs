mod sha;

use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   app::{
      self,
      Os,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
      Slot,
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

const START: char = '\u{2063}';
const END: char = '\u{2064}';
const DIGITS: [char; 4] = ['\u{200C}', '\u{200D}', '\u{2061}', '\u{2062}'];
const VERSION: u8 = 1;
const MESSAGE_LIMIT: usize = 2000;
const REVEALED_LIMIT: usize = 512;
const TEAL: u32 = 0xFF45_C8C8;

const BUTTON: u32 = 1;
const ACTION: u32 = 2;
const DECOR: u32 = 3;
const HIDE_ROOT: u32 = 10;
const HIDE_COVER: u32 = 11;
const HIDE_SECRET: u32 = 12;
const HIDE_PASSWORD: u32 = 13;
const HIDE_ADD: u32 = 14;
const OPEN_ROOT: u32 = 20;
const OPEN_PASSWORD: u32 = 21;
const OPEN_GO: u32 = 22;

const LOCK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path fill="#000" d="M32 9c-7.17 0-13 5.83-13 13v5.35A6 6 0 0 0 15 33v16a6 6 0 0 0 6 6h22a6 6 0 0 0 6-6V33a6 6 0 0 0-4-5.65V22c0-7.17-5.83-13-13-13Zm0 4c4.96 0 9 4.04 9 9v5H23v-5c0-4.96 4.04-9 9-9Z"/></svg>"##;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "savedPasswords",
      title = "Saved passwords",
      about = "Passwords to try first, separated by commas. The first one is filled in when you hide a message",
      usual = "password, Password"
   )]
   passwords:   String,
   #[option(
      key = "showButton",
      title = "Chat bar button",
      about = "Show the lock button in the chat bar",
      usual = true
   )]
   show_button: bool,
}

#[derive(Default)]
struct Hiding {
   _mounted: Option<Shown>,
   cover:    String,
   secret:   String,
   password: String,
}

#[derive(Default)]
struct Opening {
   _mounted: Option<Shown>,
   message:  u64,
   content:  String,
   password: String,
}

#[derive(Default)]
struct State {
   button:    Option<(Node, Shown)>,
   action:    Option<Entry>,
   decorator: Option<Marker>,
   revealed:  HashMap<u64, String>,
   hiding:    Option<Hiding>,
   opening:   Option<Opening>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SALT_COUNTER: Cell<u64> = const { Cell::new(0) };
}

fn passwords() -> Vec<String> {
   Options::load()
      .passwords
      .split(',')
      .map(str::trim)
      .filter(|password| !password.is_empty())
      .map(str::to_owned)
      .collect()
}

fn keystream(password: &str, salt: &[u8], length: usize) -> Vec<u8> {
   let mut out = Vec::with_capacity(length + 32);
   let mut counter = 0u32;
   while out.len() < length {
      let mut block = Vec::with_capacity(password.len() + salt.len() + 4);
      block.extend_from_slice(password.as_bytes());
      block.extend_from_slice(salt);
      block.extend_from_slice(&counter.to_be_bytes());
      out.extend_from_slice(&sha::digest(&block));
      counter = counter.wrapping_add(1);
   }
   out.truncate(length);
   out
}

fn check(password: &str, salt: &[u8], plain: &[u8]) -> [u8; 4] {
   let mut block = Vec::with_capacity(password.len() + salt.len() + plain.len() + 5);
   block.extend_from_slice(b"check");
   block.extend_from_slice(password.as_bytes());
   block.extend_from_slice(salt);
   block.extend_from_slice(plain);
   let hash = sha::digest(&block);
   [hash[0], hash[1], hash[2], hash[3]]
}

fn fresh_salt(secret: &str) -> [u8; 4] {
   let counter = SALT_COUNTER.get().wrapping_add(1);
   SALT_COUNTER.set(counter);
   let mut seed = Vec::new();
   seed.extend_from_slice(&app::clock().to_be_bytes());
   seed.extend_from_slice(&counter.to_be_bytes());
   seed.extend_from_slice(secret.as_bytes());
   let hash = sha::digest(&seed);
   [hash[0], hash[1], hash[2], hash[3]]
}

fn seal(secret: &str, password: &str) -> Vec<u8> {
   let plain = secret.as_bytes();
   let salt = fresh_salt(secret);
   let mut out = vec![VERSION];
   out.extend_from_slice(&salt);
   out.extend_from_slice(&check(password, &salt, plain));
   let stream = keystream(password, &salt, plain.len());
   out.extend(plain.iter().zip(stream).map(|(byte, key)| byte ^ key));
   out
}

fn unseal(bytes: &[u8], password: &str) -> Option<String> {
   if bytes.len() < 9 || bytes[0] != VERSION {
      return None;
   }
   let salt = &bytes[1..5];
   let tag = &bytes[5..9];
   let sealed = &bytes[9..];
   let stream = keystream(password, salt, sealed.len());
   let plain = sealed
      .iter()
      .zip(stream)
      .map(|(byte, key)| byte ^ key)
      .collect::<Vec<_>>();
   if check(password, salt, &plain) != tag {
      return None;
   }
   String::from_utf8(plain).ok()
}

fn to_invisible(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len() * 4 + 2);
   out.push(START);
   for byte in bytes {
      for shift in [6, 4, 2, 0] {
         out.push(DIGITS[usize::from((byte >> shift) & 3)]);
      }
   }
   out.push(END);
   out
}

fn from_invisible(content: &str) -> Option<Vec<u8>> {
   let start = content.find(START)?;
   let rest = &content[start + START.len_utf8()..];
   let end = rest.find(END)?;
   let digits = rest[..end]
      .chars()
      .filter_map(|letter| DIGITS.iter().position(|digit| *digit == letter))
      .filter_map(|digit| u8::try_from(digit).ok())
      .collect::<Vec<_>>();
   if digits.len() % 4 != 0 {
      return None;
   }
   Some(
      digits
         .chunks(4)
         .map(|four| four.iter().fold(0u8, |byte, digit| (byte << 2) | digit))
         .collect(),
   )
}

fn has_secret(content: &str) -> bool {
   content
      .find(START)
      .is_some_and(|start| content[start..].contains(END))
}

fn hide(cover: &str, secret: &str, password: &str) -> Result<String, &'static str> {
   let cover = cover.trim();
   if cover.is_empty() {
      return Err("Write a cover message people will see");
   }
   if secret.trim().is_empty() {
      return Err("Write the secret you want to hide");
   }
   if password.is_empty() {
      return Err("Pick a password");
   }
   let hidden = to_invisible(&seal(secret, password));
   let out = match cover.find(' ') {
      Some(space) => format!("{}{hidden}{}", &cover[..=space], &cover[space + 1..]),
      None => format!("{cover}{hidden}"),
   };
   if out.chars().count() > MESSAGE_LIMIT {
      return Err("That secret is too long for one message");
   }
   Ok(out)
}

fn reveal(content: &str, password: &str) -> Option<String> {
   unseal(&from_invisible(content)?, password)
}

fn node(tag: u32, component: &Part) -> Option<Node> {
   Node::new(tag, component)
      .inspect_err(|err| app::warn(&format!("building a dialog: {}", err.name())))
      .ok()
}

fn column(tag: u32) -> Option<Node> {
   node(
      tag,
      &Part::Column(Stack {
         gap:   Gap::Medium,
         align: Align::Stretch,
         wraps: false,
      }),
   )
}

fn label(value: &str) -> Option<Node> {
   node(
      0,
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: Lettering::Label,
         color:     None,
      }),
   )
}

fn input(tag: u32, initial: &str, placeholder: &str, multiline: bool) -> Option<Node> {
   node(
      tag,
      &Part::Input(Input {
         text:       initial.to_owned(),
         hint:       placeholder.to_owned(),
         look:       InputLook::Normal,
         many_lines: multiline,
      }),
   )
}

fn primary(tag: u32, text: &str) -> Option<Node> {
   node(
      tag,
      &Part::Button(Button {
         label:    text.to_owned(),
         icon:     None,
         look:     ButtonLook::Main,
         active:   false,
         disabled: false,
      }),
   )
}

fn open_hide() -> Option<()> {
   let password = passwords().into_iter().next().unwrap_or_default();
   let root = column(HIDE_ROOT)?;
   root.put(&label("Cover message, everyone sees this")?, None);
   root.put(
      &input(HIDE_COVER, "", "Hey, how was your day?", false)?,
      None,
   );
   root.put(
      &label("Secret, only people with the password see this")?,
      None,
   );
   root.put(&input(HIDE_SECRET, "", "Your hidden message", true)?, None);
   root.put(&label("Password")?, None);
   root.put(&input(HIDE_PASSWORD, &password, "Password", false)?, None);
   let footer = primary(HIDE_ADD, "Add to chat bar")?;
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Hide a secret message".to_owned(),
         subtitle: Some("The secret is tucked invisibly into the cover message".to_owned()),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )
   .ok()?;
   STATE.with_borrow_mut(|state| {
      state.hiding = Some(Hiding {
         _mounted: Some(mounted),
         password,
         ..Hiding::default()
      });
   });
   Some(())
}

fn open_password(message: u64, content: String) -> Option<()> {
   let root = column(OPEN_ROOT)?;
   root.put(
      &label("None of your saved passwords fit. Type the password for this message")?,
      None,
   );
   root.put(&input(OPEN_PASSWORD, "", "Password", false)?, None);
   let footer = primary(OPEN_GO, "Reveal")?;
   let mounted = screen::open_dialog(
      &Dialog {
         size:     DialogSize::Small,
         title:    "Reveal hidden message".to_owned(),
         subtitle: None,
      },
      &root,
      Some(&footer),
   )
   .ok()?;
   STATE.with_borrow_mut(|state| {
      state.opening = Some(Opening {
         _mounted: Some(mounted),
         message,
         content,
         password: String::new(),
      });
   });
   Some(())
}

fn show_revealed(message: u64, text: String) {
   STATE.with_borrow_mut(|state| {
      if state.revealed.len() >= REVEALED_LIMIT {
         state.revealed.clear();
      }
      state.revealed.insert(message, text);
      if let Some(decorator) = &state.decorator {
         decorator.refresh(Some(message));
      }
   });
   screen::toast("Hidden message revealed below the message");
}

fn button_look() -> Part {
   Part::Button(Button {
      label:    "Hide a secret message".to_owned(),
      icon:     Some(Icon::Drawn(LOCK.to_owned())),
      look:     ButtonLook::Symbol,
      active:   false,
      disabled: false,
   })
}

fn place_button(show: bool) {
   let desktop = matches!(app::system(), Os::Windows | Os::Linux | Os::Macos);
   let shown = STATE.with_borrow(|state| state.button.is_some());
   if !show || !desktop {
      STATE.with_borrow_mut(|state| state.button = None);
      return;
   }
   if shown {
      return;
   }
   let Ok(node) = Node::new(BUTTON, &button_look()) else {
      return;
   };
   match screen::place(Slot::ComposerActions, &node) {
      Ok(mounted) => STATE.with_borrow_mut(|state| state.button = Some((node, mounted))),
      Err(err) => app::note(&format!("no chat bar button: {}", err.name())),
   }
}

fn try_password() {
   let Some((id, found)) = STATE.with_borrow(|state| {
      let opening = state.opening.as_ref()?;
      Some((opening.message, reveal(&opening.content, &opening.password)))
   }) else {
      return;
   };
   match found {
      Some(text) => {
         STATE.with_borrow_mut(|state| state.opening = None);
         show_revealed(id, text);
      },
      None => screen::toast("That password doesn't open this message"),
   }
}

struct InvisibleChat;

#[velacord_sdk::plugin(
   options: Options,
   description: "Hides a password protected secret inside a normal looking message, and reveals ones sent to you",
   version: "1.0.2",
   author: "Velacord",
   warning: "The hiding is simple and not strong encryption, and anyone with this plugin can open messages hidden with the default password. Your saved passwords are kept as plain text on this PC, so never use a real one",
   enabled: false,
)]
impl Plugin for InvisibleChat {
   async fn start() -> Result<(), String> {
      let action = menus::add(ACTION, Menu::Message, &Row {
         face:       Choice {
            label:  "Reveal hidden message".to_owned(),
            icon:   Some(Icon::Named("LockUnlocked".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| format!("no message menu: {}", err.name()))?;
      let decorator = marks::add(DECOR, Place::MessageContent, 0)
         .inspect_err(|err| app::note(&format!("no reveal line: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.action = Some(action);
         state.decorator = decorator;
      });
      place_button(Options::load().show_button);
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      place_button(options.show_button);
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|content| has_secret(&content))
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = STATE.with_borrow(|state| state.revealed.get(&id).cloned())?;
      Some(Drawing {
         pieces: vec![Piece {
            text:    format!("Hidden message: {text}"),
            color:   Some(TEAL),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let (Some(id), Some(content)) = (message.id("id"), message.content()) else {
         screen::toast("Couldn't read this message");
         return;
      };
      if from_invisible(&content).is_none() {
         screen::toast("This message has no hidden text");
         return;
      }
      if let Some(text) = passwords()
         .iter()
         .find_map(|password| reveal(&content, password))
      {
         show_revealed(id, text);
         return;
      }
      if open_password(id, content).is_none() {
         screen::toast("Couldn't open the password box");
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (BUTTON, Touch::Pressed) => {
            if open_hide().is_none() {
               screen::toast("Couldn't open the secret message box");
            }
         },
         (HIDE_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.hiding = None),
         (OPEN_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.opening = None),
         (HIDE_COVER | HIDE_SECRET | HIDE_PASSWORD, Touch::Typed(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(hiding) = state.hiding.as_mut() {
                  match tag {
                     HIDE_COVER => hiding.cover = value,
                     HIDE_SECRET => hiding.secret = value,
                     _ => hiding.password = value,
                  }
               }
            });
         },
         (OPEN_PASSWORD, Touch::Typed(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(opening) = state.opening.as_mut() {
                  opening.password = value;
               }
            });
         },
         (HIDE_ADD, Touch::Pressed) => {
            let Some(made) = STATE.with_borrow(|state| {
               let hiding = state.hiding.as_ref()?;
               Some(hide(&hiding.cover, &hiding.secret, &hiding.password))
            }) else {
               return;
            };
            match made {
               Ok(text) => {
                  match screen::write(&text) {
                     Ok(()) => {
                        STATE.with_borrow_mut(|state| state.hiding = None);
                        screen::toast(
                           "Secret message added to the chat bar. Send it when you are ready",
                        );
                     },
                     Err(err) => {
                        app::warn(&format!("filling the chat bar: {}", err.name()));
                        screen::toast("Couldn't reach the chat bar. Open a channel first");
                     },
                  }
               },
               Err(reason) => screen::toast(reason),
            }
         },
         (OPEN_PASSWORD, Touch::Entered(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(opening) = state.opening.as_mut() {
                  opening.password = value;
               }
            });
            try_password();
         },
         (OPEN_GO, Touch::Pressed) => try_password(),
         _ => {},
      }
   }
}
