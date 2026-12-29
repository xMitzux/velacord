use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Verdict,
   app,
   chat::{
      self,
      Gesture,
      Tap,
   },
   options::{
      self,
      Choice,
      Control,
      Offer,
      OptionRow,
      Switch,
      Value,
   },
   screen::{
      self,
      Keys,
      Slot,
   },
   store,
   typing::{
      self,
      Moment,
      Stroke,
   },
   view::{
      Button,
      ButtonLook,
      Lettering,
      Node,
      Part,
      Touch,
      Words,
   },
};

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
   _mounted: screen::Shown,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static PICKING: Cell<bool> = const { Cell::new(false) };
   static ROUND: Cell<u64> = const { Cell::new(0) };
   static PICKS: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
   static KEYS: RefCell<Option<screen::Shown>> = const { RefCell::new(None) };
   static TAPS: RefCell<Option<chat::Watch>> = const { RefCell::new(None) };
   static PICK_KEYS: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static PICK_SHORTCUTS: RefCell<Vec<screen::Shown>> = const { RefCell::new(Vec::new()) };
   static INDICATOR: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static HINT: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn switch(key: &str, title: &str, description: &str, default: bool) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Switch(Switch {
         on:    default,
         holds: None,
      }),
   }
}

fn choices(options: &[(&str, &str)]) -> Vec<Offer> {
   options
      .iter()
      .map(|(value, label)| {
         Offer {
            value: (*value).to_owned(),
            label: (*label).to_owned(),
         }
      })
      .collect()
}

fn button(key: &str, title: &str, description: &str) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Button(None),
   }
}

fn define_settings() {
   options::show(&[
      OptionRow {
         key: HOTKEY.to_owned(),
         title: "Toggle Hotkey".to_owned(),
         about: Some(
            "Press this key combination anywhere in Discord to toggle Privacy Mode on or off. Type it like \
             F8 or Ctrl+Shift+P."
               .to_owned(),
         ),
         control: Control::Line(DEFAULT_HOTKEY.to_owned()),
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
      OptionRow {
         key: AUTO_DISABLE_MINUTES.to_owned(),
         title: "Auto Disable Minutes".to_owned(),
         about: Some(
            "Automatically disable Privacy Mode after this many minutes. Set to 0 to keep it on indefinitely."
               .to_owned(),
         ),
         control: Control::Choice(Choice {
            offers: choices(&[
               ("0", "0"),
               ("5", "5"),
               ("15", "15"),
               ("30", "30"),
               ("60", "60"),
               ("120", "120"),
            ]),
            usual: "0".to_owned(),
         }),
      },
      button(TOGGLE, "Toggle Privacy Mode", "Turn Privacy Mode on or off right now."),
      button(CLEAR, "Clear picked blurs", "Remove every pick at once."),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn text(key: &str, default: &str) -> String {
   match options::read(key) {
      Value::Text(text) => text,
      _ => default.to_owned(),
   }
}

fn auto_disable_minutes() -> u32 {
   match options::read(AUTO_DISABLE_MINUTES) {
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

fn parse_hotkey(text: &str) -> Option<Keys> {
   let mut shortcut = Keys {
      key:   String::new(),
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   for part in text
      .split('+')
      .map(str::trim)
      .filter(|part| !part.is_empty())
   {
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
      screen::toast(
         "That QuickBlur hotkey does not work. Use a function key like F8, or Ctrl or Alt plus a key",
      );
      return;
   };
   match screen::shortcut(Hook::Hotkey, &shortcut) {
      Ok(held) => KEYS.set(Some(held)),
      Err(err) => {
         app::warn(&format!("no hotkey: {}", err.name()));
         screen::toast("Could not set the QuickBlur hotkey. Try another key");
      },
   }
}

fn load_picks() {
   let stored = store::read(PICKED_BLURS).unwrap_or_default();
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
   if let Err(err) = store::write(PICKED_BLURS, &json) {
      app::warn(&format!("saving picks: {err:?}"));
   }
}

fn shown(tag: Hook, component: &Part) -> Option<Shown> {
   let made = Node::new(tag.into(), component)
      .and_then(|node| Ok((screen::place(Slot::HeaderActions, &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         Some(Shown {
            _node:    node,
            _mounted: mounted,
         })
      },
      Err(err) => {
         app::note(&format!("nothing shown in the header: {}", err.name()));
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
   let look = Part::Button(Button {
      label:    "PRIVACY".to_owned(),
      icon:     Some(Icon::Named("Lock".to_owned())),
      look:     ButtonLook::Pill,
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
   let look = Part::Words(Words {
      text:      PICK_HINT.to_owned(),
      lettering: Lettering::Label,
      color:     None,
   });
   HINT.set(shown(Hook::Hint, &look));
}

fn start_picking() {
   if PICKING.get() {
      return;
   }
   match chat::watch_taps(Hook::Picking, Tap::One) {
      Ok(taps) => TAPS.set(Some(taps)),
      Err(err) => {
         app::warn(&format!("no clicks on messages: {}", err.name()));
         screen::toast("QuickBlur can't pick messages on this Discord version");
         return;
      },
   }
   match typing::follow(Hook::Picking, Moment::Key) {
      Ok(keys) => PICK_KEYS.set(Some(keys)),
      Err(err) => app::note(&format!("no Esc and Del while picking: {err:?}")),
   }
   let bare = |key: &str| {
      Keys {
         key:   key.to_owned(),
         ctrl:  false,
         shift: false,
         alt:   false,
      }
   };
   let held = [(Hook::Done, "escape"), (Hook::ClearAll, "delete")]
      .into_iter()
      .filter_map(|(hook, key)| screen::shortcut(hook, &bare(key)).ok())
      .collect::<Vec<_>>();
   PICK_SHORTCUTS.set(held);
   chat::pick_areas(true);
   PICKING.set(true);
   show_hint();
   if HINT.with_borrow(Option::is_none) {
      screen::toast(PICK_HINT);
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
   chat::pick_areas(false);
   show_hint();
}

fn show_picks(on: bool) {
   PICKS.with_borrow(|picks| {
      for id in picks {
         chat::blur(*id, on);
      }
   });
}

fn clear_picks() {
   show_picks(false);
   chat::forget_areas();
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
   chat::blur(id, picked && ACTIVE.get());
   save_picks();
}

fn schedule_auto_disable() {
   ROUND.set(ROUND.get() + 1);
   if ACTIVE.get() && auto_disable_minutes() >= 1 {
      app::later(Hook::AutoDisable, ROUND.get());
   }
}

fn set_active(next: bool) {
   if next == ACTIVE.get() {
      return;
   }
   ACTIVE.set(next);
   show_picks(next);
   chat::show_areas(next);
   if next {
      start_picking();
   } else {
      stop_picking();
   }
   show_indicator();
   show_hint();
   if flag(SHOW_TOAST, true) {
      screen::toast(if next {
         "Privacy Mode On"
      } else {
         "Privacy Mode Off"
      });
   }
   schedule_auto_disable();
}

async fn auto_disable(round: u64) {
   let minutes = auto_disable_minutes();
   if minutes < 1 {
      return;
   }
   app::sleep(minutes.saturating_mul(MINUTE_MS)).await;
   if ROUND.get() == round && ACTIVE.get() {
      set_active(false);
   }
}

struct QuickBlur;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   description: "Toggle Privacy Mode with a single hotkey, then click exactly what you want blurred. Click again to unblur, Esc when done. Your picks are remembered. Only what you pick is blurred, so check your screen before you share it. Outside of messages a blur stays at its place on the screen: if a list scrolls or you open another channel, it covers something else.",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for QuickBlur {
   async fn start() -> Result<(), String> {
      define_settings();
      load_picks();
      bind_hotkey();
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag == Hook::AutoDisable {
         auto_disable(id).await;
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         return;
      }
      match tag {
         Hook::Hotkey => set_active(!ACTIVE.get()),
         Hook::Done => stop_picking(),
         Hook::ClearAll => clear_picks(),
         _ => {},
      }
   }

   fn tapped(_tag: Hook, message: &Message) -> Option<Gesture> {
      if PICKING.get()
         && let Some(id) = message.id("id")
      {
         toggle_pick(id);
      }
      None
   }

   fn before_key(_tag: Hook, key: Stroke, _place: Spot) -> Verdict {
      if !PICKING.get() {
         return Verdict::Keep;
      }
      match key.key.to_ascii_lowercase().as_str() {
         "escape" => {
            stop_picking();
            Verdict::Drop
         },
         "delete" => {
            clear_picks();
            Verdict::Drop
         },
         _ => Verdict::Keep,
      }
   }

   async fn pressed(key: String) {
      match key.as_str() {
         TOGGLE => set_active(!ACTIVE.get()),
         CLEAR => clear_picks(),
         _ => {},
      }
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         HOTKEY => bind_hotkey(),
         SHOW_INDICATOR => show_indicator(),
         _ => {},
      }
   }
}
