use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   host::{
      defer,
      running_on,
      sleep,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      SwitchSpec,
      Value,
      define,
      get,
   },
   system::{
      CaptureShield,
      SystemError,
      hide_from_capture,
   },
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      Shortcut,
      add_shortcut,
      mount,
      toast,
   },
};
use velacord_sdk::Slot;

const HOTKEY: &str = "hotkey";
const ENABLE_ON_START: &str = "enableOnStart";
const REAPPLY: &str = "reapplyOnShow";
const SHOW_INDICATOR: &str = "showIndicator";
const SHOW_TOAST: &str = "showToastOnToggle";
const TOGGLE: &str = "toggle";
const DEFAULT_HOTKEY: &str = "F7";
const REAPPLY_EVERY_MS: u32 = 3000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Hotkey,
   Indicator,
   Reapply,
}

struct Indicator {
   _node:    Node,
   _mounted: Mounted,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static SHIELD: RefCell<Option<CaptureShield>> = const { RefCell::new(None) };
   static ROUND: Cell<u64> = const { Cell::new(0) };
   static KEYS: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static INDICATOR: RefCell<Option<Indicator>> = const { RefCell::new(None) };
}

fn switch(key: &str, title: &str, description: &str, default: bool) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind: Kind::Switch(SwitchSpec {
         default,
         holds: None,
      }),
   }
}

fn define_settings() {
   define(&[
      Spec {
         key: HOTKEY.to_owned(),
         title: "Toggle Hotkey".to_owned(),
         description: Some(
            "Press this combo to make Discord visible/invisible to screen capture. Type it like F7 or \
             Ctrl+Shift+P, or leave it empty to turn the hotkey off."
               .to_owned(),
         ),
         kind: Kind::Text(DEFAULT_HOTKEY.to_owned()),
      },
      switch(ENABLE_ON_START, "Enable On Start", "Automatically enable on Discord start", false),
      switch(
         REAPPLY,
         "Reapply On Show",
         "Re-apply protection on window show/restore/focus (recommended ON)",
         true,
      ),
      switch(
         SHOW_INDICATOR,
         "Show Indicator",
         "Show a small 'STREAM-PROOF' indicator in the top-right corner while active",
         true,
      ),
      switch(SHOW_TOAST, "Show Toast On Toggle", "Show a toast notification when toggled on/off", true),
      Spec {
         key: TOGGLE.to_owned(),
         title: "Toggle Stream-Proof".to_owned(),
         description: Some("Turn StreamProof on or off right now.".to_owned()),
         kind: Kind::Button(None),
      },
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn hotkey_text() -> String {
   match get(HOTKEY) {
      Value::Text(text) => text,
      _ => DEFAULT_HOTKEY.to_owned(),
   }
}

fn is_function_key(key: &str) -> bool {
   key.strip_prefix('f')
      .filter(|number| !number.starts_with('0'))
      .and_then(|number| number.parse::<u8>().ok())
      .is_some_and(|number| (1..=24).contains(&number))
}

fn parse_hotkey(text: &str) -> Option<Shortcut> {
   let mut shortcut = Shortcut {
      key:   String::new(),
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   for part in text.split('+').map(str::trim).filter(|part| !part.is_empty()) {
      match part.to_ascii_lowercase().as_str() {
         "ctrl" | "control" => shortcut.ctrl = true,
         "shift" => shortcut.shift = true,
         "alt" => shortcut.alt = true,
         key if shortcut.key.is_empty() => shortcut.key = key.to_owned(),
         _ => return None,
      }
   }
   let usable = shortcut.ctrl || shortcut.alt || is_function_key(&shortcut.key);
   (!shortcut.key.is_empty() && usable).then_some(shortcut)
}

fn bind_hotkey(announce: bool) {
   KEYS.set(None);
   let text = hotkey_text();
   if text.trim().is_empty() {
      if announce {
         toast("StreamProof hotkey is off");
      }
      return;
   }
   let Some(shortcut) = parse_hotkey(&text) else {
      toast("That StreamProof hotkey does not work. Use a function key like F7, or Ctrl or Alt plus a key");
      return;
   };
   match add_shortcut(Hook::Hotkey.into(), &shortcut) {
      Ok(held) => {
         KEYS.set(Some(held));
         if announce {
            toast(&format!("StreamProof hotkey is now {}", text.trim()));
         }
      },
      Err(err) => {
         write(Level::Info, &format!("no hotkey: {}", err.name()));
         toast("Could not set the StreamProof hotkey. Try another key");
      },
   }
}

fn indicator_look() -> Component {
   Component::Button(Button {
      label:    "STREAM-PROOF".to_owned(),
      icon:     Some(Icon::Mana("EyeSlash".to_owned())),
      style:    ButtonStyle::Pill,
      active:   true,
      disabled: false,
   })
}

fn show_indicator() {
   let wanted = ACTIVE.get() && flag(SHOW_INDICATOR, true);
   if !wanted {
      INDICATOR.set(None);
      return;
   }
   if INDICATOR.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::create(Hook::Indicator.into(), &indicator_look())
      .and_then(|node| Ok((mount(Slot::HeaderActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         INDICATOR.set(Some(Indicator {
            _node:    node,
            _mounted: mounted,
         }));
      },
      Err(err) => write(Level::Info, &format!("no indicator: {}", err.name())),
   }
}

fn set_active(next: bool) {
   if next == ACTIVE.get() {
      return;
   }
   if next {
      match hide_from_capture() {
         Ok(shield) => SHIELD.set(Some(shield)),
         Err(err) => {
            write(Level::Warn, &format!("capture protection: {}", err.name()));
            match err {
               SystemError::NotOnThisPlatform => {
                  toast("StreamProof only works on Windows 10 (build 19041+) and newer");
               },
               SystemError::Failed => {
                  toast("StreamProof could not change Discord's window. Try again in a moment");
               },
            }
            return;
         },
      }
   } else {
      SHIELD.set(None);
   }
   ACTIVE.set(next);
   ROUND.set(ROUND.get() + 1);
   show_indicator();
   if next && flag(REAPPLY, true) {
      defer(Hook::Reapply.into(), ROUND.get());
   }
   if flag(SHOW_TOAST, true) {
      toast(if next {
         "StreamProof: ON — Discord is now invisible to OBS / screen-share"
      } else {
         "StreamProof: OFF — Discord visible again"
      });
   }
}

async fn keep_applied(round: u64) {
   loop {
      sleep(REAPPLY_EVERY_MS).await;
      if ROUND.get() != round || !ACTIVE.get() || !flag(REAPPLY, true) {
         return;
      }
      SHIELD.with_borrow(|shield| {
         if let Some(shield) = shield {
            shield.renew();
         }
      });
   }
}

struct StreamProof;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   description: "Toggle (default F7) to make the Discord window invisible to screen capture and screen-share. You still see Discord normally, but OBS / Twitch / Zoom / Discord-share / PrintScreen / Snipping Tool all see nothing where Discord is. Needs Windows 10 (version 2004) or newer. It can't stop cameras or capture cards pointed at your screen.",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for StreamProof {
   async fn init() -> Result<(), String> {
      define_settings();
      bind_hotkey(false);
      match running_on() {
         Platform::Macos => toast("StreamProof only works on Windows"),
         Platform::Linux => toast("StreamProof only works on Windows"),
         _ => {},
      }
      if flag(ENABLE_ON_START, false) {
         set_active(true);
      }
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag == Hook::Reapply {
         keep_applied(id).await;
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      if tag == Hook::Hotkey && matches!(event, Event::Press) {
         set_active(!ACTIVE.get());
      }
   }

   async fn setting_pressed(key: String) {
      if key == TOGGLE {
         set_active(!ACTIVE.get());
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         HOTKEY => bind_hotkey(true),
         SHOW_INDICATOR => show_indicator(),
         REAPPLY if ACTIVE.get() && flag(REAPPLY, true) => {
            ROUND.set(ROUND.get() + 1);
            defer(Hook::Reapply.into(), ROUND.get());
         },
         _ => {},
      }
   }
}
