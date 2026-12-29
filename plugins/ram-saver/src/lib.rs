use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   Spot,
   app,
   desktop::{
      self,
      MemoryUse,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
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
      Shown,
      Slot,
   },
   store,
   view::{
      self,
      Button,
      ButtonLook,
      Node,
      Part,
   },
};

const SHOW_BUTTON: &str = "showButton";
const BACKGROUND_MINUTES: &str = "backgroundMinutes";
const RESTART_ABOVE_MB: &str = "restartAboveMb";
const SHOW_TOASTS: &str = "showToasts";
const CLEAN_NOW: &str = "cleanupNow";
const LAST_RELOAD: &str = "lastReload";

const CHECK_EVERY_MS: u32 = 30_000;
const BUTTON_EVERY_MS: u32 = 5_000;
const REPEAT_IN_BACKGROUND_MS: u64 = 15 * 60_000;
const RELOAD_COOLDOWN_MS: u64 = 60 * 60_000;
const SETTLE_MS: u32 = 1_500;
const MINUTE_MS: u64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Button,
   Watch,
   ButtonClock,
   Voice,
   Ready,
}

struct Cleaned {
   before: MemoryUse,
   after:  MemoryUse,
}

struct RamButton {
   node:     Node,
   _mounted: Shown,
}

thread_local! {
   static BUSY: Cell<bool> = const { Cell::new(false) };
   static BACKGROUND_SINCE: Cell<Option<u64>> = const { Cell::new(None) };
   static LAST_BACKGROUND_CLEANUP: Cell<u64> = const { Cell::new(0) };
   static IN_CALL: Cell<Option<bool>> = const { Cell::new(None) };
   static BUTTON: RefCell<Option<RamButton>> = const { RefCell::new(None) };
   static BUTTON_ROUND: Cell<u64> = const { Cell::new(0) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static LAST_RESULT: RefCell<Option<(u64, String)>> = const { RefCell::new(None) };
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

fn select(
   key: &str,
   title: &str,
   description: &str,
   options: &[(&str, &str)],
   default: &str,
) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Choice(Choice {
         offers: options
            .iter()
            .map(|(value, label)| {
               Offer {
                  value: (*value).to_owned(),
                  label: (*label).to_owned(),
               }
            })
            .collect(),
         usual:  default.to_owned(),
      }),
   }
}

fn status() -> String {
   let mut text = desktop::memory().map_or_else(
      || "Restart Discord once completely so RAM Saver can measure it.".to_owned(),
      |usage| format!("Discord now: {}", mb(usage.window_mb)),
   );
   LAST_RESULT.with_borrow(|last| {
      if let Some((at, line)) = last {
         text.push_str(&format!("\nLast cleanup {}: {line}", clock(*at)));
      }
   });
   text
}

fn clock(at: u64) -> String {
   let offset = app::utc_offset(at).map_or(0, i64::from);
   let seconds = i64::try_from(at / 1000)
      .unwrap_or(0)
      .saturating_add(offset)
      .rem_euclid(86_400);
   format!(
      "{:02}:{:02}:{:02}",
      seconds / 3600,
      seconds / 60 % 60,
      seconds % 60
   )
}

fn define_settings() {
   options::show(&[
      OptionRow {
         key:     CLEAN_NOW.to_owned(),
         title:   "Clean up now".to_owned(),
         about:   Some(status()),
         control: Control::Button(None),
      },
      switch(
         SHOW_BUTTON,
         "RAM button",
         "Button above the server list: shows Discord's current RAM, click it to clean up right away.",
         true,
      ),
      select(
         BACKGROUND_MINUTES,
         "Clean up in the background",
         "Clean up once Discord has been minimized or in the tray this many minutes, then again every 15 minutes.",
         &[
            ("1", "1"),
            ("2", "2"),
            ("3", "3"),
            ("5", "5"),
            ("10", "10"),
            ("15", "15"),
         ],
         "3",
      ),
      select(
         RESTART_ABOVE_MB,
         "Restart limit",
         "If the Discord window still uses more than this many MB after a cleanup, Discord restarts quietly in the background (Windows only, it lands in the tray like at startup; at most once an hour, never during a voice call). Freshly started it uses about 500 MB. 0 = off.",
         &[
            ("0", "0"),
            ("800", "800"),
            ("1000", "1000"),
            ("1500", "1500"),
            ("2000", "2000"),
         ],
         "1000",
      ),
      switch(
         SHOW_TOASTS,
         "Show the result",
         "After an automatic cleanup, briefly show how much was freed.",
         false,
      ),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn number(key: &str, default: u64) -> u64 {
   match options::read(key) {
      Value::Text(text) => text.trim().parse().unwrap_or(default),
      Value::Number(value) if value.is_finite() && value >= 0.0 => {
         #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked to be finite and not negative"
         )]
         let whole = value as u64;
         whole
      },
      _ => default,
   }
}

fn mb(value: u32) -> String {
   if value >= 1024 {
      let gb = f64::from(value) / 1024.0;
      format!("{gb:.2} GB")
   } else {
      format!("{value} MB")
   }
}

fn short_mb(value: u32) -> String {
   if value >= 1024 {
      let gb = f64::from(value) / 1024.0;
      format!("{gb:.1} GB")
   } else {
      format!("{value} MB")
   }
}

fn describe(result: &Cleaned) -> String {
   let [before, after] = [&result.before, &result.after].map(|usage| usage.window_mb);
   let saved = before.saturating_sub(after);
   let tail = if saved > 0 {
      format!(" (−{})", mb(saved))
   } else {
      " (nothing to free right now)".to_owned()
   };
   format!("Discord: {} → {}{tail}", mb(before), mb(after))
}

async fn cleanup() -> Option<Cleaned> {
   if BUSY.replace(true) {
      return None;
   }
   let result = async {
      let before = desktop::memory()?;
      if let Err(err) = desktop::trim_memory() {
         app::note(&format!("ram-saver: trim: {}", err.name()));
      }
      app::sleep(SETTLE_MS).await;
      let after = desktop::memory()?;
      app::note(&format!(
         "ram-saver: window {} MB -> {} MB",
         before.window_mb, after.window_mb
      ));
      Some(Cleaned { before, after })
   }
   .await;
   BUSY.set(false);
   if let Some(result) = &result {
      LAST_RESULT.set(Some((app::clock(), describe(result))));
      define_settings();
   }
   result
}

fn last_reload() -> u64 {
   store::read(LAST_RELOAD)
      .and_then(|text| text.trim().parse().ok())
      .unwrap_or(0)
}

fn may_reload() -> bool {
   app::clock().saturating_sub(last_reload()) > RELOAD_COOLDOWN_MS
}

fn away() -> Option<bool> {
   desktop::minimized().or_else(|| desktop::in_front().map(|focused| !focused))
}

async fn check() {
   if BUSY.get() {
      return;
   }
   let Some(unseen) = away() else {
      return;
   };
   let at = app::clock();
   if !unseen {
      BACKGROUND_SINCE.set(None);
      LAST_BACKGROUND_CLEANUP.set(0);
      return;
   }
   let since = BACKGROUND_SINCE.get().unwrap_or(at);
   BACKGROUND_SINCE.set(Some(since));
   if at.saturating_sub(since) < number(BACKGROUND_MINUTES, 3) * MINUTE_MS {
      return;
   }
   if at.saturating_sub(LAST_BACKGROUND_CLEANUP.get()) < REPEAT_IN_BACKGROUND_MS {
      return;
   }
   LAST_BACKGROUND_CLEANUP.set(at);
   let Some(result) = cleanup().await else {
      return;
   };
   show_usage(result.after);
   if flag(SHOW_TOASTS, false) {
      screen::toast(&format!("RamSaver: {}", describe(&result)));
   }
   let limit = number(RESTART_ABOVE_MB, 1000);
   let in_call = IN_CALL.get().unwrap_or(true);
   if limit == 0 || u64::from(result.after.window_mb) <= limit || in_call || !may_reload() {
      return;
   }
   if !away().unwrap_or(false) {
      return;
   }
   app::note(&format!(
      "ram-saver: still {} MB after cleanup (limit {limit} MB), restarting Discord in the tray",
      result.after.window_mb
   ));
   if let Err(err) = store::write(LAST_RELOAD, &app::clock().to_string()) {
      app::warn(&format!("ram-saver: saving {LAST_RELOAD}: {}", err.name()));
   }
   app::sleep(SETTLE_MS).await;
   if let Err(err) = desktop::restart_hidden() {
      app::warn(&format!("ram-saver: restart: {}", err.name()));
   }
}

fn look(label: String) -> Part {
   Part::Button(Button {
      label,
      icon: None,
      look: ButtonLook::Second,
      active: false,
      disabled: false,
   })
}

fn usage_label(usage: Option<MemoryUse>) -> String {
   usage.map_or_else(|| "RAM –".to_owned(), |usage| short_mb(usage.window_mb))
}

fn show_usage(usage: MemoryUse) {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.change(&look(usage_label(Some(usage))));
      }
   });
}

fn show_button() {
   if !flag(SHOW_BUTTON, true) {
      BUTTON.set(None);
      BUTTON_ROUND.set(BUTTON_ROUND.get() + 1);
      return;
   }
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::new(Hook::Button.into(), &look(usage_label(desktop::memory())))
      .and_then(|node| Ok((screen::place(Slot::ServerList, &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(RamButton {
            node,
            _mounted: mounted,
         }));
         BUTTON_ROUND.set(BUTTON_ROUND.get() + 1);
         app::later(Hook::ButtonClock, BUTTON_ROUND.get());
      },
      Err(err) => app::note(&format!("ram-saver: no server list button: {}", err.name())),
   }
}

async fn press() {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.change(&look("RAM …".to_owned()));
      }
   });
   match cleanup().await {
      Some(result) => {
         show_usage(result.after);
         screen::toast(&describe(&result));
      },
      None => {
         if let Some(usage) = desktop::memory() {
            show_usage(usage);
         }
      },
   }
}

fn follow_voice(payload: &Heard) {
   let json = payload;
   let me = app::me();
   let user = json.at("user_id").and_then(|id| {
      id.as_text()
         .and_then(|text| text.parse().ok())
         .or_else(|| id.as_id())
   });
   if me.is_none() || user != me {
      return;
   }
   let in_call = json
      .at("channel_id")
      .is_some_and(|channel| channel.as_text().is_some() || channel.as_id().is_some());
   IN_CALL.set(Some(in_call));
}

struct RamSaver;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: ["windows-x86_64", "linux-x86_64"],
   description: "Frees Discord's memory while it is in the background, and restarts it in the tray when it still uses too much. Everything stays on your PC, nothing is sent to Discord.",
   version: "1.0.9",
   author: "Velacord",
   warning: "Restarts Discord by itself while it is in the background and still uses more than the Restart limit (1000 MB by default) after a cleanup, at most once an hour and never during a call. Set the limit to 0 to turn this off",
)]
impl Plugin for RamSaver {
   async fn start() -> Result<(), String> {
      define_settings();
      let anywhere = || Only::ALL;
      let mut hooks = Vec::new();
      for (tag, event) in [
         (Hook::Voice, Event::VoiceStateUpdate),
         (Hook::Ready, Event::Ready),
      ] {
         match events::listen(tag, event, anywhere()) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("ram-saver: no {}: {err:?}", event.name())),
         }
      }
      HOOKS.set(hooks);
      show_button();
      app::later(Hook::Watch, 0);
      Ok(())
   }

   async fn later(tag: Hook, round: u64) {
      match tag {
         Hook::Watch => {
            loop {
               app::sleep(CHECK_EVERY_MS).await;
               check().await;
            }
         },
         Hook::ButtonClock => {
            loop {
               app::sleep(BUTTON_EVERY_MS).await;
               if BUTTON_ROUND.get() != round || BUTTON.with_borrow(Option::is_none) {
                  return;
               }
               if !BUSY.get()
                  && let Some(usage) = desktop::memory()
               {
                  show_usage(usage);
               }
            }
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Ready => IN_CALL.set(Some(false)),
         Hook::Voice => follow_voice(payload),
         _ => {},
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if tag == Hook::Button && matches!(event, view::Touch::Pressed) {
         press().await;
      }
   }

   async fn pressed(key: String) {
      if key != CLEAN_NOW {
         return;
      }
      match cleanup().await {
         Some(result) => {
            show_usage(result.after);
            screen::toast(&describe(&result));
         },
         None => screen::toast("RAM Saver can't measure memory here."),
      }
   }

   async fn changed(key: String, _value: Value) {
      if key == SHOW_BUTTON {
         show_button();
      }
   }
}
