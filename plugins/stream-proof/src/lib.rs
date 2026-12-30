use velacord_sdk::{
   Spot,
   Trouble,
   app,
   app::Os,
   desktop,
   desktop::Shade,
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
      Shown,
      Slot,
   },
   view::{
      Button,
      ButtonLook,
      Part,
      Touch,
   },
};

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

velacord_sdk::memory! {
   ACTIVE: Cell<bool>;
   SHIELD: Option<Shade>;
   ROUND: Cell<u64>;
   KEYS: Option<Shown>;
   static INDICATOR: Fixture = Fixture::new(Slot::HeaderActions, Hook::Indicator as u32);
}

fn set_up_settings() {
   options::show(&[
      OptionRow::line(
         [
            HOTKEY,
            "Toggle Hotkey",
            "Press this combo to make Discord visible/invisible to screen capture. Type it like F7 or \
             Ctrl+Shift+P, or leave it empty to turn the hotkey off.",
         ],
         DEFAULT_HOTKEY,
      ),
      OptionRow::switch(
         [
            ENABLE_ON_START,
            "Enable On Start",
            "Automatically enable on Discord start",
         ],
         false,
      ),
      OptionRow::switch(
         [
            REAPPLY,
            "Reapply On Show",
            "Re-apply protection on window show/restore/focus (recommended ON)",
         ],
         true,
      ),
      OptionRow::switch(
         [
            SHOW_INDICATOR,
            "Show Indicator",
            "Show a small 'STREAM-PROOF' indicator in the top-right corner while active",
         ],
         true,
      ),
      OptionRow::switch(
         [
            SHOW_TOAST,
            "Show Toast On Toggle",
            "Show a toast notification when toggled on/off",
         ],
         true,
      ),
      OptionRow::button([
         TOGGLE,
         "Toggle Stream-Proof",
         "Turn StreamProof on or off right now.",
      ]),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn hotkey_text() -> String {
   match options::read(HOTKEY) {
      Value::Text(text) => text,
      _ => DEFAULT_HOTKEY.to_owned(),
   }
}

fn bind_hotkey(announce: bool) {
   let text = hotkey_text();
   let hint = "Use a function key like F7, or Ctrl or Alt plus a key";
   screen::bind(&KEYS, &text, Keys::is_rarely_typed, |keys| {
      screen::shortcut(Hook::Hotkey, keys)
   })
   .tell("StreamProof hotkey", &text, hint, announce);
}

fn indicator_look() -> Part {
   Part::from(
      Button::new("STREAM-PROOF", ButtonLook::Pill)
         .named("EyeSlash")
         .lit(true),
   )
}

fn show_indicator() {
   INDICATOR.show(ACTIVE.get() && flag(SHOW_INDICATOR, true), indicator_look);
}

fn make_active(next: bool) {
   if next == ACTIVE.get() {
      return;
   }
   if next {
      match desktop::keep_off_captures() {
         Ok(shield) => SHIELD.set(Some(shield)),
         Err(err) => {
            app::warn(&format!("capture protection: {}", err.name()));
            match err {
               Trouble::OtherSystem => {
                  screen::toast("StreamProof only works on Windows 10 (build 19041+) and newer");
               },
               _ => {
                  screen::toast(
                     "StreamProof could not change Discord's window. Try again in a moment",
                  );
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
      app::later(Hook::Reapply, ROUND.get());
   }
   if flag(SHOW_TOAST, true) {
      screen::toast(if next {
         "StreamProof: ON — Discord is now invisible to OBS / screen-share"
      } else {
         "StreamProof: OFF — Discord visible again"
      });
   }
}

async fn keep_applied(round: u64) {
   loop {
      app::sleep(REAPPLY_EVERY_MS).await;
      if ROUND.get() != round || !ACTIVE.get() || !flag(REAPPLY, true) {
         return;
      }
      SHIELD.with_borrow(|shield| {
         if let Some(shield) = shield {
            shield.again();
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
   async fn start() -> Result<(), String> {
      set_up_settings();
      bind_hotkey(false);
      match app::system() {
         Os::Macos => screen::toast("StreamProof only works on Windows"),
         Os::Linux => screen::toast("StreamProof only works on Windows"),
         _ => {},
      }
      if flag(ENABLE_ON_START, false) {
         make_active(true);
      }
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag == Hook::Reapply {
         keep_applied(id).await;
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      if tag == Hook::Hotkey && matches!(event, Touch::Pressed) {
         make_active(!ACTIVE.get());
      }
   }

   async fn pressed(key: String) {
      if key == TOGGLE {
         make_active(!ACTIVE.get());
      }
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         HOTKEY => bind_hotkey(true),
         SHOW_INDICATOR => show_indicator(),
         REAPPLY if ACTIVE.get() && flag(REAPPLY, true) => {
            ROUND.set(ROUND.get() + 1);
            app::later(Hook::Reapply, ROUND.get());
         },
         _ => {},
      }
   }
}
