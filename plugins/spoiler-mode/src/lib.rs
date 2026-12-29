use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Spot,
   ToJson as _,
   Tree,
   Verdict,
   app,
   options,
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Shown,
      Slot,
   },
   store,
   view::{
      Button,
      ButtonLook,
      Node,
      Part,
      Touch,
   },
};

const SENDING: u32 = 1;
const EYE: u32 = 2;
const SWITCH: &str = "enabled";
const MARKS: &str = "||";
const FILE_MARK: &str = "SPOILER_";
const LONGEST_MESSAGE: usize = 2000;
const OPEN_EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linejoin="round"><path d="M2 12Q12 -1 22 12Q12 25 2 12Z"/><circle cx="12" cy="12" r="3"/></svg>"##;
const COVERED_EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round"><path d="M2 10Q12 21 22 10"/><path d="M4.5 13L2.5 16M9 15.5L8 19M15 15.5L16 19M19.5 13L21.5 16"/></svg>"##;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "enabled",
      title = "Spoiler mode",
      about = "Everything you write or upload is covered until someone clicks it",
      usual = false
   )]
   enabled: bool,
}

struct ChatBar {
   _mounted: Shown,
   eye:      Node,
}

#[derive(Default)]
struct State {
   interceptors: Vec<rest::Watch>,
   chat_bar:     Option<ChatBar>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn eye(covering: bool) -> Part {
   let (label, svg) = if covering {
      ("Spoiler mode (on)", COVERED_EYE)
   } else {
      ("Spoiler mode (off)", OPEN_EYE)
   };
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Drawn(svg.to_owned())),
      look:     ButtonLook::Symbol,
      active:   covering,
      disabled: false,
   })
}

fn redraw(covering: bool) {
   STATE.with_borrow(|state| {
      if let Some(chat_bar) = &state.chat_bar
         && let Err(err) = chat_bar.eye.change(&eye(covering))
      {
         app::warn(&format!(
            "spoiler-mode: the eye button did not change: {}",
            err.name()
         ));
      }
   });
}

fn switch_to(covering: bool) -> bool {
   let saved = options::change(SWITCH, &options::Value::Switch(covering));
   if !saved {
      app::warn("spoiler-mode: the switch could not be saved");
   }
   saved
}

fn take_over_old_switch() {
   let Some(old) = store::load::<Tree>(SWITCH) else {
      return;
   };
   if old.as_truth().is_none_or(switch_to) {
      store::forget(SWITCH);
   }
}

fn cover_text(post: &Tree) -> bool {
   let Some(text) = post.text("content") else {
      return true;
   };
   if text.trim().is_empty() || text.contains(MARKS) {
      return true;
   }
   let covered = format!("{MARKS}{text}{MARKS}");
   if covered.chars().count() > LONGEST_MESSAGE {
      screen::toast("Message too long to wrap in spoilers");
      return true;
   }
   post.change("content", &covered.to_json())
}

fn cover_files(post: &Tree) -> bool {
   let files = post.list("attachments");
   files.iter().all(|file| {
      match file.text("filename") {
         Some(name) if !name.starts_with(FILE_MARK) => {
            file.change("filename", &format!("{FILE_MARK}{name}").to_json())
         },
         _ => true,
      }
   })
}

struct SpoilerMode;

#[velacord_sdk::plugin(
   options: Options,
   description: "Covers everything you write and upload as a spoiler while the eye button at the message box is on",
   version: "1.4.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpoilerMode {
   async fn start() -> Result<(), String> {
      take_over_old_switch();
      let forum_posts = Target::Around(("/channels/".to_owned(), "/threads".to_owned()));
      let interceptors = [Endpoint::Messages.into(), forum_posts]
         .into_iter()
         .map(|endpoint| rest::hold_requests(SENDING, &Route::to(endpoint).only(Method::Post)))
         .collect();
      let button = Node::new(EYE, &eye(Options::load().enabled))?;
      let mounted = screen::place(Slot::ComposerActions, &button);
      if let Err(err) = &mounted {
         app::warn(&format!(
            "spoiler-mode: no eye button here, the switch is in the settings: {}",
            err.name()
         ));
      }
      STATE.with_borrow_mut(|state| {
         state.interceptors = interceptors;
         state.chat_bar = mounted.ok().map(|mounted| {
            ChatBar {
               _mounted: mounted,
               eye:      button,
            }
         });
      });
      Ok(())
   }

   fn asked(_tag: u32, _request: Request, body: &Tree) -> Verdict {
      if !Options::load().enabled {
         return Verdict::Keep;
      }
      let Some(root) = body.at("") else {
         return Verdict::Keep;
      };
      let first_post = root.at("message");
      let covered = std::iter::once(&root)
         .chain(&first_post)
         .all(|post| cover_text(post) && cover_files(post));
      if !covered {
         app::warn("spoiler-mode: a message could not be covered, so it was not sent");
         screen::toast("Your message was not sent, because it could not be covered");
         return Verdict::Drop;
      }
      Verdict::Keep
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag != EYE || !matches!(event, Touch::Pressed) {
         return;
      }
      if switch_to(!Options::load().enabled) {
         redraw(Options::load().enabled);
      } else {
         screen::toast("Couldn't switch Spoiler mode");
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      redraw(options.enabled);
   }
}
