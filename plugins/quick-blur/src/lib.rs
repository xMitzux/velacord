use std::collections::BTreeSet;

use velacord_sdk::{
   Message,
   Spot,
   Verdict,
   app,
   chat,
   chat::{
      Gesture,
      Tap,
   },
   options,
   options::{
      OptionRow,
      Value,
   },
   screen,
   screen::{
      Fixed,
      Fixture,
      Keys,
      Slot,
   },
   store,
   typing,
   typing::{
      Moment,
      Stroke,
   },
   view::{
      Button,
      ButtonLook,
      Lettering,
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
const ONE_MINUTE: u32 = 60_000;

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

velacord_sdk::memory! {
   ACTIVE: Cell<bool>;
   PICKING: Cell<bool>;
   ROUND: Cell<u64>;
   PICKS: BTreeSet<u64>;
   KEYS: Option<screen::Shown>;
   TAPS: Option<chat::Watch>;
   PICK_KEYS: Option<typing::Watch>;
   PICK_SHORTCUTS: Vec<screen::Shown>;
   static INDICATOR: Fixture = Fixture::new(Slot::HeaderActions, Hook::Indicator as u32);
   static HINT: Fixture = Fixture::new(Slot::HeaderActions, Hook::Hint as u32);
}

fn set_up_settings() {
   options::show(&[
      OptionRow::line(
         [
            HOTKEY,
            "Toggle Hotkey",
            "Press this key combination anywhere in Discord to toggle Privacy Mode on or off. Type it like \
             F8 or Ctrl+Shift+P.",
         ],
         DEFAULT_HOTKEY,
      ),
      OptionRow::switch(
         [
            SHOW_INDICATOR,
            "Show Indicator",
            "Show a small lock icon in the top-right while Privacy Mode is active.",
         ],
         true,
      ),
      OptionRow::switch(
         [
            SHOW_TOAST,
            "Show Toast",
            "Show a small toast notification when Privacy Mode is toggled on or off.",
         ],
         true,
      ),
      OptionRow::one_of(
         [
            AUTO_DISABLE_MINUTES,
            "Auto Disable Minutes",
            "Automatically disable Privacy Mode after this many minutes. Set to 0 to keep it on indefinitely.",
         ],
         "0",
         &[
            ["0", "0"],
            ["5", "5"],
            ["15", "15"],
            ["30", "30"],
            ["60", "60"],
            ["120", "120"],
         ],
      ),
      OptionRow::button([
         TOGGLE,
         "Toggle Privacy Mode",
         "Turn Privacy Mode on or off right now.",
      ]),
      OptionRow::button([CLEAR, "Clear picked blurs", "Remove every pick at once."]),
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
         reason = "it stays in the range of the slider"
      )]
      Value::Number(number) if number.is_finite() => number.clamp(0.0, 120.0) as u32,
      _ => 0,
   }
}

fn bind_hotkey() {
   let typed = text(HOTKEY, DEFAULT_HOTKEY);
   let hint = "Use a function key like F8, or Ctrl or Alt plus a key";
   screen::bind(&KEYS, &typed, Keys::is_rarely_typed, |keys| {
      screen::shortcut(Hook::Hotkey, keys)
   })
   .tell("QuickBlur hotkey", &typed, hint, false);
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

fn show_indicator() {
   INDICATOR.show(ACTIVE.get() && flag(SHOW_INDICATOR, true), || {
      Button::new("PRIVACY", ButtonLook::Pill)
         .named("Lock")
         .lit(true)
         .into()
   });
}

fn show_hint() {
   HINT.show(ACTIVE.get() && PICKING.get(), || {
      Words::new(PICK_HINT, Lettering::Label).into()
   });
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
   let held = [(Hook::Done, "escape"), (Hook::ClearAll, "delete")]
      .into_iter()
      .filter_map(|(hook, key)| screen::shortcut(hook, &Keys::parse(key)?).ok())
      .collect::<Vec<_>>();
   PICK_SHORTCUTS.set(held);
   chat::pick_areas(true);
   PICKING.set(true);
   show_hint();
   if !HINT.is_shown() {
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

fn make_active(next: bool) {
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
   app::sleep(minutes.saturating_mul(ONE_MINUTE)).await;
   if ROUND.get() == round && ACTIVE.get() {
      make_active(false);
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
      set_up_settings();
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
         Hook::Hotkey => make_active(!ACTIVE.get()),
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
         TOGGLE => make_active(!ACTIVE.get()),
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
