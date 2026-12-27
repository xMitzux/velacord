use std::cell::RefCell;

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   ui_handler::Event,
};
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Value as Setting,
      set,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      mount,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Slot,
};

const SENDING: u32 = 1;
const EYE: u32 = 2;
const SWITCH: &str = "enabled";
const MARKS: &str = "||";
const FILE_MARK: &str = "SPOILER_";
const LONGEST_MESSAGE: usize = 2000;
const OPEN_EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linejoin="round"><path d="M2 12Q12 -1 22 12Q12 25 2 12Z"/><circle cx="12" cy="12" r="3"/></svg>"##;
const COVERED_EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round"><path d="M2 10Q12 21 22 10"/><path d="M4.5 13L2.5 16M9 15.5L8 19M15 15.5L16 19M19.5 13L21.5 16"/></svg>"##;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "enabled",
      title = "Spoiler mode",
      description = "Everything you write or upload is covered until someone clicks it",
      default = false
   )]
   enabled: bool,
}

struct ChatBar {
   _mounted: Mounted,
   eye:      Node,
}

#[derive(Default)]
struct State {
   interceptors: Vec<Interceptor>,
   chat_bar:     Option<ChatBar>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn eye(covering: bool) -> Component {
   let (label, svg) = if covering {
      ("Spoiler mode (on)", COVERED_EYE)
   } else {
      ("Spoiler mode (off)", OPEN_EYE)
   };
   Component::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Svg(svg.to_owned())),
      style:    ButtonStyle::Icon,
      active:   covering,
      disabled: false,
   })
}

fn redraw(covering: bool) {
   STATE.with_borrow(|state| {
      if let Some(chat_bar) = &state.chat_bar
         && let Err(err) = chat_bar.eye.update(&eye(covering))
      {
         write(Level::Warn, &format!("spoiler-mode: the eye button did not change: {}", err.name()));
      }
   });
}

fn switch_to(covering: bool) -> bool {
   let saved = set(SWITCH, &Setting::Switch(covering));
   if !saved {
      write(Level::Warn, "spoiler-mode: the switch could not be saved");
   }
   saved
}

fn take_over_old_switch() {
   let Some(old) = storage::get(SWITCH).and_then(|json| Value::parse(&json)) else {
      return;
   };
   if old.boolean().is_none_or(switch_to) {
      storage::delete(SWITCH);
   }
}

fn cover_text(post: &Value) -> bool {
   let Some(text) = post.get("content").and_then(|content| content.text()) else {
      return true;
   };
   if text.trim().is_empty() || text.contains(MARKS) {
      return true;
   }
   let covered = format!("{MARKS}{text}{MARKS}");
   if covered.chars().count() > LONGEST_MESSAGE {
      toast("Message too long to wrap in spoilers");
      return true;
   }
   post.set("content", &covered.to_json())
}

fn cover_files(post: &Value) -> bool {
   let files = post.get("attachments").map(|list| list.items()).unwrap_or_default();
   files.iter().all(|file| {
      match file.get("filename").and_then(|name| name.text()) {
         Some(name) if !name.starts_with(FILE_MARK) => {
            file.set("filename", &format!("{FILE_MARK}{name}").to_json())
         },
         _ => true,
      }
   })
}

struct SpoilerMode;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write, messages],
   description: "Covers everything you write and upload as a spoiler while the eye button at the message box is on",
   version: "1.4.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpoilerMode {
   async fn init() -> Result<(), String> {
      take_over_old_switch();
      let forum_posts = Endpoint::Path(Pattern {
         prefix: "/channels/".to_owned(),
         suffix: Some("/threads".to_owned()),
      });
      let interceptors = [Api::Messages.into(), forum_posts]
         .into_iter()
         .map(|endpoint| {
            intercept_requests(SENDING, &Route {
               method: Some(Method::Post),
               endpoint,
            })
         })
         .collect();
      let button = Node::create(EYE, &eye(Options::load().enabled))?;
      let mounted = mount(Slot::ComposerActions.name(), &button);
      if let Err(err) = &mounted {
         write(Level::Warn, &format!("spoiler-mode: no eye button here, the switch is in the settings: {}", err.name()));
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

   fn discord_request(_tag: u32, _request: Request, body: &Body) -> RequestVerdict {
      if !Options::load().enabled {
         return RequestVerdict::Keep;
      }
      let Some(root) = body.json() else {
         return RequestVerdict::Keep;
      };
      let first_post = root.get("message");
      let covered = std::iter::once(&root)
         .chain(&first_post)
         .all(|post| cover_text(post) && cover_files(post));
      if !covered {
         write(Level::Warn, "spoiler-mode: a message could not be covered, so it was not sent");
         toast("Your message was not sent, because it could not be covered");
         return RequestVerdict::Drop;
      }
      RequestVerdict::Keep
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag != EYE || !matches!(event, Event::Press) {
         return;
      }
      if switch_to(!Options::load().enabled) {
         redraw(Options::load().enabled);
      } else {
         toast("Couldn't switch Spoiler mode");
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      redraw(options.enabled);
   }
}
