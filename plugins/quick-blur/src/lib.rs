use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::BTreeSet,
};

use exports::velacord::plugin::{
   composer_handler::KeyVerdict,
   ui_handler::Event,
};
use velacord::plugin::{
   composer::{
      KeyHook,
      Keystroke,
      hook_keys,
   },
   entities::Message,
   host::{
      defer,
      sleep,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Choice,
      Kind,
      Select,
      Spec,
      SwitchSpec,
      Value,
      define,
      get,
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
      Gesture,
      Mounted,
      Node,
      Shortcut,
      Text,
      TextStyle,
      add_single_tap,
      set_blurred,
      set_picker,
      show_picked_areas,
      clear_picked_areas,
      add_shortcut,
      mount,
      toast,
   },
};
use velacord_sdk::Slot;

const HOTKEY: &str = "hotkey";
const PICKED_BLURS: &str = "pickedBlurs";
const SHOW_INDICATOR: &str = "showIndicator";
const SHOW_TOAST: &str = "showToast";
const AUTO_DISABLE_MINUTES: &str = "autoDisableMinutes";
const TOGGLE: &str = "togglePrivacyMode";
const CLEAR: &str = "clearPickedBlurs";

const DEFAULT_HOTKEY: &str = "F8";
const MINUTE_MS: u32 = 60_000;

const PICK_HINT: &str = "Click = blur / unblur · Esc = done · Del = clear all";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Hotkey,
   Indicator,
   Hint,
   Picking,
   AutoDisable,
   Done,
   ClearAll,
}

struct Shown {
   _node:    Node,
   _mounted: Mounted,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static PICKING: Cell<bool> = const { Cell::new(false) };
   static ROUND: Cell<u64> = const { Cell::new(0) };
   static PICKS: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
   static KEYS: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static TAPS: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static PICK_KEYS: RefCell<Option<KeyHook>> = const { RefCell::new(None) };
   static PICK_SHORTCUTS: RefCell<Vec<Mounted>> = const { RefCell::new(Vec::new()) };
   static INDICATOR: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static HINT: RefCell<Option<Shown>> = const { RefCell::new(None) };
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

fn choices(options: &[(&str, &str)]) -> Vec<Choice> {
   options
      .iter()
      .map(|(value, label)| {
         Choice {
            value: (*value).to_owned(),
            label: (*label).to_owned(),
         }
      })
      .collect()
}

fn button(key: &str, title: &str, description: &str) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind: Kind::Button(None),
   }
}

fn define_settings() {
   define(&[
      Spec {
         key: HOTKEY.to_owned(),
         title: "Toggle Hotkey".to_owned(),
         description: Some(
            "Press this key combination anywhere in Discord to toggle Privacy Mode on or off. Type it like \
             F8 or Ctrl+Shift+P."
               .to_owned(),
         ),
         kind: Kind::Text(DEFAULT_HOTKEY.to_owned()),
      },
      switch(
         SHOW_INDICATOR,
         "Show Indicator",
         "Show a small lock icon in the top-right while Privacy Mode is active.",
         true,
      ),
      switch(
         SHOW_TOAST,
         "Show Toast",
         "Show a small toast notification when Privacy Mode is toggled on or off.",
         true,
      ),
      Spec {
         key: AUTO_DISABLE_MINUTES.to_owned(),
         title: "Auto Disable Minutes".to_owned(),
         description: Some(
            "Automatically disable Privacy Mode after this many minutes. Set to 0 to keep it on indefinitely."
               .to_owned(),
         ),
         kind: Kind::Select(Select {
            options: choices(&[
               ("0", "0"),
               ("5", "5"),
               ("15", "15"),
               ("30", "30"),
               ("60", "60"),
               ("120", "120"),
            ]),
            default: "0".to_owned(),
         }),
      },
      button(TOGGLE, "Toggle Privacy Mode", "Turn Privacy Mode on or off right now."),
      button(CLEAR, "Clear picked blurs", "Remove every pick at once."),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn text(key: &str, default: &str) -> String {
   match get(key) {
      Value::Text(text) => text,
      _ => default.to_owned(),
   }
}

fn auto_disable_minutes() -> u32 {
   match get(AUTO_DISABLE_MINUTES) {
      Value::Text(text) => text.trim().parse().unwrap_or(0),
      #[expect(
         clippy::cast_possible_truncation,
         clippy::cast_sign_loss,
         reason = "clamped to the slider range first"
      )]
      Value::Number(number) if number.is_finite() => number.clamp(0.0, 120.0) as u32,
      _ => 0,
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

fn bind_hotkey() {
   KEYS.set(None);
   let typed = text(HOTKEY, DEFAULT_HOTKEY);
   if typed.trim().is_empty() {
      return;
   }
   let Some(shortcut) = parse_hotkey(&typed) else {
      toast("That QuickBlur hotkey does not work. Use a function key like F8, or Ctrl or Alt plus a key");
      return;
   };
   match add_shortcut(Hook::Hotkey.into(), &shortcut) {
      Ok(held) => KEYS.set(Some(held)),
      Err(err) => {
         write(Level::Warn, &format!("no hotkey: {}", err.name()));
         toast("Could not set the QuickBlur hotkey. Try another key");
      },
   }
}

fn load_picks() {
   let stored = storage::get(PICKED_BLURS).unwrap_or_default();
   let picks = stored
      .split(|letter: char| !letter.is_ascii_digit())
      .filter_map(|part| part.parse::<u64>().ok())
      .collect();
   PICKS.set(picks);
}

fn save_picks() {
   let json = PICKS.with_borrow(|picks| {
      let list = picks
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",");
      format!("[{list}]")
   });
   if let Err(err) = storage::set(PICKED_BLURS, &json) {
      write(Level::Warn, &format!("saving picks: {err:?}"));
   }
}

fn shown(tag: Hook, component: &Component) -> Option<Shown> {
   let made = Node::create(tag.into(), component)
      .and_then(|node| Ok((mount(Slot::HeaderActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         Some(Shown {
            _node:    node,
            _mounted: mounted,
         })
      },
      Err(err) => {
         write(Level::Info, &format!("nothing shown in the header: {}", err.name()));
         None
      },
   }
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
   let look = Component::Button(Button {
      label:    "PRIVACY".to_owned(),
      icon:     Some(Icon::Mana("Lock".to_owned())),
      style:    ButtonStyle::Pill,
      active:   true,
      disabled: false,
   });
   INDICATOR.set(shown(Hook::Indicator, &look));
}

fn show_hint() {
   if !(ACTIVE.get() && PICKING.get()) {
      HINT.set(None);
      return;
   }
   if HINT.with_borrow(Option::is_some) {
      return;
   }
   let look = Component::Text(Text {
      value: PICK_HINT.to_owned(),
      style: TextStyle::Label,
      color: None,
   });
   HINT.set(shown(Hook::Hint, &look));
}

fn start_picking() {
   if PICKING.get() {
      return;
   }
   match add_single_tap(Hook::Picking.into()) {
      Ok(taps) => TAPS.set(Some(taps)),
      Err(err) => {
         write(Level::Warn, &format!("no clicks on messages: {}", err.name()));
         toast("QuickBlur can't pick messages on this Discord version");
         return;
      },
   }
   match hook_keys(Hook::Picking.into()) {
      Ok(keys) => PICK_KEYS.set(Some(keys)),
      Err(err) => write(Level::Info, &format!("no Esc and Del while picking: {err:?}")),
   }
   let bare = |key: &str| Shortcut {
      key:   key.to_owned(),
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   let held = [(Hook::Done, "escape"), (Hook::ClearAll, "delete")]
      .into_iter()
      .filter_map(|(hook, key)| add_shortcut(hook.into(), &bare(key)).ok())
      .collect::<Vec<_>>();
   PICK_SHORTCUTS.set(held);
   set_picker(true);
   PICKING.set(true);
   show_hint();
   if HINT.with_borrow(Option::is_none) {
      toast(PICK_HINT);
   }
}

fn stop_picking() {
   if !PICKING.get() {
      return;
   }
   PICKING.set(false);
   TAPS.set(None);
   PICK_KEYS.set(None);
   PICK_SHORTCUTS.set(Vec::new());
   set_picker(false);
   show_hint();
}

fn show_picks(on: bool) {
   PICKS.with_borrow(|picks| {
      for id in picks {
         set_blurred(*id, on);
      }
   });
}

fn clear_picks() {
   show_picks(false);
   clear_picked_areas();
   PICKS.with_borrow_mut(BTreeSet::clear);
   save_picks();
}

fn toggle_pick(id: u64) {
   let picked = PICKS.with_borrow_mut(|picks| {
      if picks.remove(&id) {
         false
      } else {
         picks.insert(id);
         true
      }
   });
   set_blurred(id, picked && ACTIVE.get());
   save_picks();
}

fn schedule_auto_disable() {
   ROUND.set(ROUND.get() + 1);
   if ACTIVE.get() && auto_disable_minutes() >= 1 {
      defer(Hook::AutoDisable.into(), ROUND.get());
   }
}

fn set_active(next: bool) {
   if next == ACTIVE.get() {
      return;
   }
   ACTIVE.set(next);
   show_picks(next);
   show_picked_areas(next);
   if next {
      start_picking();
   } else {
      stop_picking();
   }
   show_indicator();
   show_hint();
   if flag(SHOW_TOAST, true) {
      toast(if next { "Privacy Mode On" } else { "Privacy Mode Off" });
   }
   schedule_auto_disable();
}

async fn auto_disable(round: u64) {
   let minutes = auto_disable_minutes();
   if minutes < 1 {
      return;
   }
   sleep(minutes.saturating_mul(MINUTE_MS)).await;
   if ROUND.get() == round && ACTIVE.get() {
      set_active(false);
   }
}

struct QuickBlur;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   grants: [messages],
   description: "Toggle Privacy Mode with a single hotkey, then click exactly what you want blurred. Click again to unblur, Esc when done. Your picks are remembered. Only what you pick is blurred, so check your screen before you share it. Outside of messages a blur stays at its place on the screen: if a list scrolls or you open another channel, it covers something else.",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for QuickBlur {
   async fn init() -> Result<(), String> {
      define_settings();
      load_picks();
      bind_hotkey();
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag == Hook::AutoDisable {
         auto_disable(id).await;
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         return;
      }
      match tag {
         Hook::Hotkey => set_active(!ACTIVE.get()),
         Hook::Done => stop_picking(),
         Hook::ClearAll => clear_picks(),
         _ => {},
      }
   }

   fn double_tapped(_tag: Hook, message: &Message) -> Option<Gesture> {
      if PICKING.get()
         && let Some(id) = message.id()
      {
         toggle_pick(id);
      }
      None
   }

   fn composer_key(_tag: Hook, key: Keystroke, _place: Place) -> KeyVerdict {
      if !PICKING.get() {
         return KeyVerdict::Keep;
      }
      match key.key.to_ascii_lowercase().as_str() {
         "escape" => {
            stop_picking();
            KeyVerdict::Drop
         },
         "delete" => {
            clear_picks();
            KeyVerdict::Drop
         },
         _ => KeyVerdict::Keep,
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         TOGGLE => set_active(!ACTIVE.get()),
         CLEAR => clear_picks(),
         _ => {},
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         HOTKEY => bind_hotkey(),
         SHOW_INDICATOR => show_indicator(),
         _ => {},
      }
   }
}
