use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      local_offset,
      now,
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
   system::{
      MemoryUsage,
      memory_use,
      restart_in_background,
      trim_memory,
      window_focused,
      window_minimized,
   },
   types::Place,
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
   Event,
   Slot,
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
   before: MemoryUsage,
   after:  MemoryUsage,
}

struct RamButton {
   node:     Node,
   _mounted: Mounted,
}

thread_local! {
   static BUSY: Cell<bool> = const { Cell::new(false) };
   static BACKGROUND_SINCE: Cell<Option<u64>> = const { Cell::new(None) };
   static LAST_BACKGROUND_CLEANUP: Cell<u64> = const { Cell::new(0) };
   static IN_CALL: Cell<Option<bool>> = const { Cell::new(None) };
   static BUTTON: RefCell<Option<RamButton>> = const { RefCell::new(None) };
   static BUTTON_ROUND: Cell<u64> = const { Cell::new(0) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static LAST_RESULT: RefCell<Option<(u64, String)>> = const { RefCell::new(None) };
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

fn select(key: &str, title: &str, description: &str, options: &[(&str, &str)], default: &str) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind: Kind::Select(Select {
         options: options
            .iter()
            .map(|(value, label)| {
               Choice {
                  value: (*value).to_owned(),
                  label: (*label).to_owned(),
               }
            })
            .collect(),
         default: default.to_owned(),
      }),
   }
}

fn status() -> String {
   let mut text = memory_use().map_or_else(
      || "Restart Discord once completely so RAM Saver can measure it.".to_owned(),
      |usage| {
         format!(
            "Discord window now: {} · Discord in total (all processes): {}",
            mb(usage.window_mb),
            mb(usage.total_mb)
         )
      },
   );
   LAST_RESULT.with_borrow(|last| {
      if let Some((at, line)) = last {
         text.push_str(&format!("\nLast cleanup {}: {line}", clock(*at)));
      }
   });
   text
}

fn clock(at: u64) -> String {
   let offset = local_offset(at).map_or(0, i64::from);
   let seconds = i64::try_from(at / 1000).unwrap_or(0).saturating_add(offset).rem_euclid(86_400);
   format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn define_settings() {
   define(&[
      Spec {
         key: CLEAN_NOW.to_owned(),
         title: "Clean up now".to_owned(),
         description: Some(status()),
         kind: Kind::Button(None),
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
         "Clean up once Discord has been minimized or in the tray this many minutes, then again every 15 minutes. While you can see Discord, for example on a second screen, it is left alone.",
         &[("1", "1"), ("2", "2"), ("3", "3"), ("5", "5"), ("10", "10"), ("15", "15")],
         "3",
      ),
      select(
         RESTART_ABOVE_MB,
         "Restart limit",
         "If the Discord window still uses more than this many MB after a cleanup, Discord restarts quietly in the background (Windows only, it lands in the tray like at startup; at most once an hour, never during a voice call). Freshly started it uses about 500 MB. 0 = off.",
         &[("0", "0"), ("800", "800"), ("1000", "1000"), ("1500", "1500"), ("2000", "2000")],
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
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn number(key: &str, default: u64) -> u64 {
   match get(key) {
      Value::Text(text) => text.trim().parse().unwrap_or(default),
      Value::Number(value) if value.is_finite() && value >= 0.0 => {
         #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "checked to be finite and not negative")]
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
   let saved = result.before.total_mb.saturating_sub(result.after.total_mb);
   let tail = if saved > 0 {
      format!(" (−{})", mb(saved))
   } else {
      " (nothing to free right now)".to_owned()
   };
   format!("Discord: {} → {}{tail}", mb(result.before.total_mb), mb(result.after.total_mb))
}

async fn cleanup() -> Option<Cleaned> {
   if BUSY.replace(true) {
      return None;
   }
   let result = async {
      let before = memory_use()?;
      if let Err(err) = trim_memory() {
         write(Level::Info, &format!("ram-saver: trim: {}", err.name()));
      }
      sleep(SETTLE_MS).await;
      let after = memory_use()?;
      write(
         Level::Info,
         &format!("ram-saver: window {} MB -> {} MB", before.window_mb, after.window_mb),
      );
      Some(Cleaned { before, after })
   }
   .await;
   BUSY.set(false);
   if let Some(result) = &result {
      LAST_RESULT.set(Some((now(), describe(result))));
      define_settings();
   }
   result
}

fn last_reload() -> u64 {
   storage::get(LAST_RELOAD)
      .and_then(|text| text.trim().parse().ok())
      .unwrap_or(0)
}

fn may_reload() -> bool {
   now().saturating_sub(last_reload()) > RELOAD_COOLDOWN_MS
}

fn away() -> Option<bool> {
   window_minimized().or_else(|| window_focused().map(|focused| !focused))
}

async fn check() {
   if BUSY.get() {
      return;
   }
   let Some(unseen) = away() else {
      return;
   };
   let at = now();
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
      toast(&format!("RamSaver: {}", describe(&result)));
   }
   let limit = number(RESTART_ABOVE_MB, 1000);
   let in_call = IN_CALL.get().unwrap_or(true);
   if limit == 0 || u64::from(result.after.window_mb) <= limit || in_call || !may_reload() {
      return;
   }
   if !away().unwrap_or(false) {
      return;
   }
   write(
      Level::Info,
      &format!(
         "ram-saver: still {} MB after cleanup (limit {limit} MB), restarting Discord in the tray",
         result.after.window_mb
      ),
   );
   if let Err(err) = storage::set(LAST_RELOAD, &now().to_string()) {
      write(Level::Warn, &format!("ram-saver: saving {LAST_RELOAD}: {}", err.name()));
   }
   sleep(SETTLE_MS).await;
   if let Err(err) = restart_in_background() {
      write(Level::Warn, &format!("ram-saver: restart: {}", err.name()));
   }
}

fn look(label: String) -> Component {
   Component::Button(Button {
      label,
      icon: None,
      style: ButtonStyle::Secondary,
      active: false,
      disabled: false,
   })
}

fn usage_label(usage: Option<MemoryUsage>) -> String {
   usage.map_or_else(|| "RAM –".to_owned(), |usage| short_mb(usage.total_mb))
}

fn show_usage(usage: MemoryUsage) {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look(usage_label(Some(usage))));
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
   let made = Node::create(Hook::Button.into(), &look(usage_label(memory_use())))
      .and_then(|node| Ok((mount(Slot::ServerList.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(RamButton {
            node,
            _mounted: mounted,
         }));
         BUTTON_ROUND.set(BUTTON_ROUND.get() + 1);
         defer(Hook::ButtonClock.into(), BUTTON_ROUND.get());
      },
      Err(err) => write(Level::Info, &format!("ram-saver: no server list button: {}", err.name())),
   }
}

async fn press() {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look("RAM …".to_owned()));
      }
   });
   match cleanup().await {
      Some(result) => {
         show_usage(result.after);
         toast(&describe(&result));
      },
      None => {
         if let Some(usage) = memory_use() {
            show_usage(usage);
         }
      },
   }
}

fn follow_voice(payload: &Payload) {
   let json = payload.json();
   let me = current_user();
   let user = json.get("user_id").and_then(|id| id.text().and_then(|text| text.parse().ok()).or_else(|| id.unsigned()));
   if me.is_none() || user != me {
      return;
   }
   let in_call = json
      .get("channel_id")
      .is_some_and(|channel| channel.text().is_some() || channel.unsigned().is_some());
   IN_CALL.set(Some(in_call));
}

struct RamSaver;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: ["windows-x86_64", "linux-x86_64"],
   grants: [gateway],
   description: "Frees Discord's memory while it is in the background, and restarts it in the tray when it still uses too much. Everything stays on your PC, nothing is sent to Discord.",
   version: "1.0.7",
   author: "Velacord",
   warning: "Restarts Discord by itself while it is in the background and still uses more than the Restart limit (1000 MB by default) after a cleanup, at most once an hour and never during a call. Set the limit to 0 to turn this off",
)]
impl Plugin for RamSaver {
   async fn init() -> Result<(), String> {
      define_settings();
      let anywhere = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let mut hooks = Vec::new();
      for (tag, event) in [(Hook::Voice, Event::VoiceStateUpdate), (Hook::Ready, Event::Ready)] {
         match subscribe(tag.into(), event.name(), anywhere()) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("ram-saver: no {}: {err:?}", event.name())),
         }
      }
      HOOKS.set(hooks);
      show_button();
      defer(Hook::Watch.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, round: u64) {
      match tag {
         Hook::Watch => {
            loop {
               sleep(CHECK_EVERY_MS).await;
               check().await;
            }
         },
         Hook::ButtonClock => {
            loop {
               sleep(BUTTON_EVERY_MS).await;
               if BUTTON_ROUND.get() != round || BUTTON.with_borrow(Option::is_none) {
                  return;
               }
               if !BUSY.get()
                  && let Some(usage) = memory_use()
               {
                  show_usage(usage);
               }
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Ready => IN_CALL.set(Some(false)),
         Hook::Voice => follow_voice(payload),
         _ => {},
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if tag == Hook::Button && matches!(event, UiEvent::Press) {
         press().await;
      }
   }

   async fn setting_pressed(key: String) {
      if key != CLEAN_NOW {
         return;
      }
      match cleanup().await {
         Some(result) => {
            show_usage(result.after);
            toast(&describe(&result));
         },
         None => toast("RAM Saver can't measure memory here."),
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      if key == SHOW_BUTTON {
         show_button();
      }
   }
}
