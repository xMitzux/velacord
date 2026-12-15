mod sha;

use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   host::{
      now,
      running_on,
   },
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      Input,
      InputStyle,
      MessageAction,
      Mounted,
      Node,
      Piece,
      Rendered,
      Space,
      Stack,
      Text,
      TextStyle,
      add_message_action,
      decorate,
      insert_composer,
      mount,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Slot,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "savedPasswords",
      title = "Saved passwords",
      description = "Passwords to try first, separated by commas. The first one is filled in when you hide a message",
      default = "password, Password"
   )]
   passwords:   String,
   #[setting(
      key = "showButton",
      title = "Chat bar button",
      description = "Show the lock button in the chat bar",
      default = true
   )]
   show_button: bool,
}

#[derive(Default)]
struct Hiding {
   _mounted: Option<Mounted>,
   cover:    String,
   secret:   String,
   password: String,
}

#[derive(Default)]
struct Opening {
   _mounted: Option<Mounted>,
   message:  u64,
   content:  String,
   password: String,
}

#[derive(Default)]
struct State {
   button:    Option<(Node, Mounted)>,
   action:    Option<Action>,
   decorator: Option<Decorator>,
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
   seed.extend_from_slice(&now().to_be_bytes());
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
   let plain = sealed.iter().zip(stream).map(|(byte, key)| byte ^ key).collect::<Vec<_>>();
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
   content.find(START).is_some_and(|start| content[start..].contains(END))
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

fn node(tag: u32, component: &Component) -> Option<Node> {
   Node::create(tag, component)
      .inspect_err(|err| write(Level::Warn, &format!("building a dialog: {}", err.name())))
      .ok()
}

fn column(tag: u32) -> Option<Node> {
   node(
      tag,
      &Component::Column(Stack {
         gap:   Space::Md,
         align: Align::Stretch,
         wrap:  false,
      }),
   )
}

fn label(value: &str) -> Option<Node> {
   node(
      0,
      &Component::Text(Text {
         value: value.to_owned(),
         style: TextStyle::Label,
         color: None,
      }),
   )
}

fn input(tag: u32, initial: &str, placeholder: &str, multiline: bool) -> Option<Node> {
   node(
      tag,
      &Component::Input(Input {
         initial: initial.to_owned(),
         placeholder: placeholder.to_owned(),
         style: InputStyle::Plain,
         multiline,
      }),
   )
}

fn primary(tag: u32, text: &str) -> Option<Node> {
   node(
      tag,
      &Component::Button(Button {
         label:    text.to_owned(),
         icon:     None,
         style:    ButtonStyle::Primary,
         active:   false,
         disabled: false,
      }),
   )
}

fn open_hide() -> Option<()> {
   let password = passwords().into_iter().next().unwrap_or_default();
   let root = column(HIDE_ROOT)?;
   root.insert(&label("Cover message, everyone sees this")?, None);
   root.insert(&input(HIDE_COVER, "", "Hey, how was your day?", false)?, None);
   root.insert(&label("Secret, only people with the password see this")?, None);
   root.insert(&input(HIDE_SECRET, "", "Your hidden message", true)?, None);
   root.insert(&label("Password")?, None);
   root.insert(&input(HIDE_PASSWORD, &password, "Password", false)?, None);
   let footer = primary(HIDE_ADD, "Add to chat bar")?;
   let mounted = open_dialog(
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
   root.insert(&label("None of your saved passwords fit. Type the password for this message")?, None);
   root.insert(&input(OPEN_PASSWORD, "", "Password", false)?, None);
   let footer = primary(OPEN_GO, "Reveal")?;
   let mounted = open_dialog(
      &Dialog {
         title:    "Reveal hidden message".to_owned(),
         subtitle: None,
         size:     DialogSize::Small,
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
         decorator.invalidate(Some(message));
      }
   });
   toast("Hidden message revealed below the message");
}

fn button_look() -> Component {
   Component::Button(Button {
      label:    "Hide a secret message".to_owned(),
      icon:     Some(Icon::Svg(LOCK.to_owned())),
      style:    ButtonStyle::Icon,
      active:   false,
      disabled: false,
   })
}

fn place_button(show: bool) {
   let desktop = matches!(running_on(), Platform::Windows | Platform::Linux | Platform::Macos);
   let shown = STATE.with_borrow(|state| state.button.is_some());
   if !show || !desktop {
      STATE.with_borrow_mut(|state| state.button = None);
      return;
   }
   if shown {
      return;
   }
   let Ok(node) = Node::create(BUTTON, &button_look()) else {
      return;
   };
   match mount(Slot::ComposerActions.name(), &node) {
      Ok(mounted) => STATE.with_borrow_mut(|state| state.button = Some((node, mounted))),
      Err(err) => write(Level::Info, &format!("no chat bar button: {}", err.name())),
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
      None => toast("That password doesn't open this message"),
   }
}

struct InvisibleChat;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Hides a password protected secret inside a normal looking message, and reveals ones sent to you",
   version: "1.0.2",
   author: "Velacord",
   warning: "The hiding is simple and not strong encryption, and anyone with this plugin can open messages hidden with the default password. Your saved passwords are kept as plain text on this PC, so never use a real one",
   enabled: false,
)]
impl Plugin for InvisibleChat {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ACTION, &MessageAction {
         row:         Choice {
            label:  "Reveal hidden message".to_owned(),
            icon:   Some(Icon::Mana("LockUnlocked".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| format!("no message menu: {}", err.name()))?;
      let decorator = decorate(DECOR, Decoration::MessageContent.name(), 0)
         .inspect_err(|err| write(Level::Info, &format!("no reveal line: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.action = Some(action);
         state.decorator = decorator;
      });
      place_button(Options::load().show_button);
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      place_button(options.show_button);
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.content().is_some_and(|content| has_secret(&content))
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let text = STATE.with_borrow(|state| state.revealed.get(&id).cloned())?;
      Some(Rendered {
         pieces: vec![Piece {
            text:  format!("Hidden message: {text}"),
            color: Some(TEAL),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let (Some(id), Some(content)) = (message.id(), message.content()) else {
         toast("Couldn't read this message");
         return;
      };
      if from_invisible(&content).is_none() {
         toast("This message has no hidden text");
         return;
      }
      if let Some(text) = passwords().iter().find_map(|password| reveal(&content, password)) {
         show_revealed(id, text);
         return;
      }
      if open_password(id, content).is_none() {
         toast("Couldn't open the password box");
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (BUTTON, Event::Press) => {
            if open_hide().is_none() {
               toast("Couldn't open the secret message box");
            }
         },
         (HIDE_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.hiding = None),
         (OPEN_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.opening = None),
         (HIDE_COVER | HIDE_SECRET | HIDE_PASSWORD, Event::Input(value)) => {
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
         (OPEN_PASSWORD, Event::Input(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(opening) = state.opening.as_mut() {
                  opening.password = value;
               }
            });
         },
         (HIDE_ADD, Event::Press) => {
            let Some(made) = STATE.with_borrow(|state| {
               let hiding = state.hiding.as_ref()?;
               Some(hide(&hiding.cover, &hiding.secret, &hiding.password))
            }) else {
               return;
            };
            match made {
               Ok(text) => {
                  match insert_composer(&text) {
                     Ok(()) => {
                        STATE.with_borrow_mut(|state| state.hiding = None);
                        toast("Secret message added to the chat bar. Send it when you are ready");
                     },
                     Err(err) => {
                        write(Level::Warn, &format!("filling the chat bar: {}", err.name()));
                        toast("Couldn't reach the chat bar. Open a channel first");
                     },
                  }
               },
               Err(reason) => toast(reason),
            }
         },
         (OPEN_PASSWORD, Event::Submit(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(opening) = state.opening.as_mut() {
                  opening.password = value;
               }
            });
            try_password();
         },
         (OPEN_GO, Event::Press) => try_password(),
         _ => {},
      }
   }
}
