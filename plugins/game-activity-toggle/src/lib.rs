use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::{
   gateway_send_handler::Verdict,
   ui_handler::Event as UiEvent,
};
use velacord::plugin::{
   gateway_send::{
      SendHook,
      intercept,
      resend_presence,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Align,
      Button,
      ButtonStyle,
      Checkbox,
      Component,
      Dialog,
      DialogSize,
      Mounted,
      Node,
      Space,
      Stack,
      UiError,
      mount,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   SendOp,
   Slot,
};

const HIDDEN_KEY: &str = "hidden";
const SHOWN_KINDS_KEY: &str = "shownKinds";
const GAMEPAD: &str = "M3.06 20.4q-1.53 0-2.37-1.065T.06 16.74l1.26-9q.27-1.8 1.605-2.97T6.06 3.6h11.88q1.8 0 3.135 1.17t1.605 2.97l1.26 9q.21 1.53-.63 2.595T20.94 20.4q-.63 0-1.17-.225T18.78 19.5l-2.7-2.7H7.92l-2.7 2.7q-.45.45-.99.675t-1.17.225Zm14.94-7.2q.51 0 .855-.345T19.2 12q0-.51-.345-.855T18 10.8q-.51 0-.855.345T16.8 12q0 .51.345 .855T18 13.2Zm-2.4-3.6q.51 0 .855-.345T16.8 8.4q0-.51-.345-.855T15.6 7.2q-.51 0-.855.345T14.4 8.4q0 .51.345 .855T15.6 9.6ZM6.9 13.2h1.8v-2.1h2.1v-1.8h-2.1v-2.1h-1.8v2.1h-2.1v1.8h2.1v2.1Z";
const SLASH: &str = r##"<mask id="gap"><rect fill="#fff" width="24" height="24"/><path d="M23.27 4.73 19.27 .73 -.27 20.27 3.73 24.27Z"/></mask><path d="M22.7 2.7a1 1 0 0 0-1.4-1.4l-20 20a1 1 0 1 0 1.4 1.4Z"/>"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
   Games,
   Music,
   Videos,
   Streams,
   CustomStatus,
   Other,
}

impl Kind {
   const ALL: [Self; 6] = [
      Self::Games,
      Self::Music,
      Self::Videos,
      Self::Streams,
      Self::CustomStatus,
      Self::Other,
   ];

   const fn key(self) -> &'static str {
      match self {
         Self::Games => "games",
         Self::Music => "music",
         Self::Videos => "videos",
         Self::Streams => "streams",
         Self::CustomStatus => "customStatus",
         Self::Other => "other",
      }
   }

   const fn label(self) -> &'static str {
      match self {
         Self::Games => "Games",
         Self::Music => "Music, like Spotify",
         Self::Videos => "Videos, like YouTube",
         Self::Streams => "Streams, like Twitch",
         Self::CustomStatus => "Custom status (Discord may clear it, set it again after)",
         Self::Other => "Everything else",
      }
   }

   const fn hook(self) -> Hook {
      match self {
         Self::Games => Hook::Games,
         Self::Music => Hook::Music,
         Self::Videos => Hook::Videos,
         Self::Streams => Hook::Streams,
         Self::CustomStatus => Hook::CustomStatus,
         Self::Other => Hook::Other,
      }
   }

   fn of(activity: &Value) -> Self {
      match activity.get("type").and_then(|kind| kind.unsigned()) {
         None | Some(0 | 5) => Self::Games,
         Some(1) => Self::Streams,
         Some(2) => Self::Music,
         Some(3) => Self::Videos,
         Some(4) => Self::CustomStatus,
         Some(_) => Self::Other,
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Press,
   PresenceSend,
   Menu,
   Games,
   Music,
   Videos,
   Streams,
   CustomStatus,
   Other,
   Switch,
   Close,
}

struct Held {
   node:     Node,
   _mounted: Mounted,
   _hook:    SendHook,
}

struct Menu {
   switch:   Node,
   _mounted: Mounted,
}

thread_local! {
   static HIDDEN: Cell<bool> = const { Cell::new(false) };
   static SHOWN_KINDS: RefCell<Vec<Kind>> = const { RefCell::new(Vec::new()) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn stays_visible(kind: Kind) -> bool {
   SHOWN_KINDS.with_borrow(|shown| shown.contains(&kind))
}

fn panel_button(hidden: bool) -> Component {
   let (label, slash, mask) = if hidden {
      ("Activities: hidden from others", SLASH, r#" mask="url(#gap)""#)
   } else {
      ("Activities: shown", "", "")
   };
   Component::Button(Button {
      label: label.to_owned(),
      icon: Some(Icon::Svg(format!(
         r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{slash}<path{mask} d="{GAMEPAD}"/></svg>"#
      ))),
      style: ButtonStyle::Icon,
      active: hidden,
      disabled: false,
   })
}

fn menu_button(label: &str, style: ButtonStyle) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   })
}

fn switch_button(hidden: bool) -> Component {
   menu_button(
      if hidden { "Show again" } else { "Hide now" },
      ButtonStyle::Primary,
   )
}

fn without_hidden(d: &str) -> Option<String> {
   let presence = Value::parse(d)?;
   let all = presence.get("activities")?.items();
   let kept = all
      .iter()
      .filter(|activity| stays_visible(Kind::of(activity)))
      .map(Value::to_text)
      .collect::<Vec<_>>();
   if kept.len() == all.len() {
      return None;
   }
   presence
      .set("activities", &format!("[{}]", kept.join(",")))
      .then(|| presence.to_text())
}

fn send_again() -> bool {
   match resend_presence() {
      Ok(()) => true,
      Err(err) => {
         write(Level::Info, &format!("game-activity-toggle: presence not sent again: {}", err.name()));
         false
      },
   }
}

fn save(key: &str, json: &str) {
   if let Err(err) = storage::set(key, json) {
      write(Level::Warn, &format!("game-activity-toggle: {key} not saved: {}", err.name()));
   }
}

fn saved_kinds() -> Vec<Kind> {
   let Some(names) = storage::get(SHOWN_KINDS_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items())
   else {
      return vec![Kind::CustomStatus];
   };
   Kind::ALL
      .into_iter()
      .filter(|kind| names.iter().any(|name| name.text().as_deref() == Some(kind.key())))
      .collect()
}

fn pick(kind: Kind, hide: bool) {
   let names = SHOWN_KINDS.with_borrow_mut(|shown| {
      shown.retain(|known| *known != kind);
      if !hide {
         shown.push(kind);
      }
      shown
         .iter()
         .map(|kind| format!("\"{}\"", kind.key()))
         .collect::<Vec<_>>()
   });
   save(SHOWN_KINDS_KEY, &format!("[{}]", names.join(",")));
   if HIDDEN.get() {
      send_again();
   }
}

fn redraw() {
   let hidden = HIDDEN.get();
   let panel = HELD.with_borrow(|held| held.as_ref().map(|held| held.node.update(&panel_button(hidden))));
   let menu = MENU.with_borrow(|menu| menu.as_ref().map(|menu| menu.switch.update(&switch_button(hidden))));
   for err in [panel, menu].into_iter().flatten().filter_map(Result::err) {
      write(Level::Warn, &format!("game-activity-toggle: button not updated: {}", err.name()));
   }
}

fn switch() {
   let hidden = !HIDDEN.get();
   HIDDEN.set(hidden);
   save(HIDDEN_KEY, if hidden { "true" } else { "false" });
   redraw();
   toast(match (hidden, send_again()) {
      (true, true) => "Hidden. Others no longer see what you picked",
      (true, false) => "Hidden. It disappears for others the next time your status changes",
      (false, true) => "Others see your activities again",
      (false, false) => "Others see your activities again the next time your status changes",
   });
}

fn build_menu() -> Result<Menu, UiError> {
   let root = Node::create(
      Hook::Menu.into(),
      &Component::Column(Stack {
         gap:   Space::Md,
         align: Align::Stretch,
         wrap:  false,
      }),
   )?;
   for kind in Kind::ALL {
      let check = Node::create_checkbox(kind.hook().into(), &Checkbox {
         label:   kind.label().to_owned(),
         checked: !stays_visible(kind),
      })?;
      root.insert(&check, None);
   }
   let footer = Node::create(
      0,
      &Component::Row(Stack {
         gap:   Space::Sm,
         align: Align::Center,
         wrap:  false,
      }),
   )?;
   let close = Node::create(Hook::Close.into(), &menu_button("Close", ButtonStyle::Secondary))?;
   footer.insert(&close, None);
   let switch = Node::create(Hook::Switch.into(), &switch_button(HIDDEN.get()))?;
   footer.insert(&switch, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Hide activities".to_owned(),
         subtitle: Some("Pick what others should not see. You still see it yourself".to_owned()),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   Ok(Menu {
      switch,
      _mounted: mounted,
   })
}

fn open_menu() {
   MENU.set(None);
   match build_menu() {
      Ok(menu) => MENU.set(Some(menu)),
      Err(err) => {
         write(Level::Warn, &format!("game-activity-toggle: menu not opened: {}", err.name()));
         toast("Could not open the menu. Try again in a moment");
      },
   }
}

struct GameActivityToggle;

#[velacord_sdk::plugin(
   grants: [gateway_send],
   description: "Adds a gamepad button to your panel that hides what you do from others: games, Spotify, videos, streams or your custom status. You pick which",
   warning: "Only hides what Discord on this PC shows. Your phone or console can still show a game. Remembers on this PC what you picked and if it is hidden",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
   platform: "desktop",
   tags: Hook,
)]
impl Plugin for GameActivityToggle {
   async fn init() -> Result<(), String> {
      let hidden = storage::get(HIDDEN_KEY).as_deref() == Some("true");
      HIDDEN.set(hidden);
      SHOWN_KINDS.set(saved_kinds());
      let hook = intercept(Hook::PresenceSend.into(), SendOp::PresenceUpdate.op())?;
      let node = Node::create(Hook::Press.into(), &panel_button(hidden))?;
      let mounted = mount(Slot::AccountActions.name(), &node)?;
      HELD.set(Some(Held {
         node,
         _mounted: mounted,
         _hook: hook,
      }));
      if hidden {
         send_again();
      }
      Ok(())
   }

   fn gateway_send(tag: Hook, op: u32, d: String) -> Verdict {
      if tag != Hook::PresenceSend || op != SendOp::PresenceUpdate.op() || !HIDDEN.get() {
         return Verdict::Keep;
      }
      without_hidden(&d).map_or(Verdict::Keep, Verdict::Replace)
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Press, UiEvent::Press) => open_menu(),
         (Hook::Switch, UiEvent::Press) => {
            switch();
            MENU.set(None);
         },
         (Hook::Close, UiEvent::Press) | (Hook::Menu, UiEvent::Dismissed) => MENU.set(None),
         (tag, UiEvent::Toggled(hide)) => {
            if let Some(kind) = Kind::ALL.into_iter().find(|kind| kind.hook() == tag) {
               pick(kind, hide);
            }
         },
         _ => {},
      }
   }

   async fn stopping() {
      if HIDDEN.replace(false) {
         send_again();
      }
   }
}
