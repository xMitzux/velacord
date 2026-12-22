use std::cell::{Cell, RefCell};

use exports::velacord::plugin::{gateway_send_handler::Verdict, rewrite_handler, ui_handler::Event as UiEvent};
use velacord::plugin::{
   discord::get as discord_get,
   discord_write::{Write, WriteMethod, send as discord_send},
   gateway::{Filter, Payload, Subscription},
   gateway_send::{SendHook, intercept, resend_presence},
   rewrite::intercept as intercept_event,
   host::{current_user, defer, now, sleep},
   json::Value as Json,
   log::{Level, write},
   settings::{Choice as SettingChoice, Kind, Select, Spec, SwitchSpec, Value, define, get},
   storage,
   types::{Icon, Place},
   ui::{
      Align, Badge, Button, ButtonStyle, Checkbox, Component, Dialog, DialogSize, Mounted, Node,
      Select as UiSelect, SelectEntry, Shortcut, Space, Stack, TextStyle, Text, add_shortcut,
      UiError, mount, open_dialog, toast,
   },
};
use velacord_sdk::{
   SendOp,
   Slot,
   status::{TRIES, change, custom_in, decode_base64, encode_base64, fields, number_of, retry_after, status_in},
};

const STATUS: &str = "status";
const CLEAR_ACTIVITIES: &str = "clearActivities";
const SHORTCUT: &str = "shortcut";
const SHOW_BUTTON: &str = "showButton";
const SHOW_TOAST: &str = "showToastOnToggle";
const OPEN_MENU: &str = "openMenu";
const TOGGLE_NOW: &str = "toggleNow";
const DEFAULT_SHORTCUT: &str = "Ctrl+F10";
const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const PREVIOUS_KEY: &str = "realStatus";
const TEXT_KEY: &str = "realCustomStatus";
const GREEN: u32 = 0x23_A55A;
const GREY: u32 = 0x80_848E;
const STATUSES: [(&str, &str); 4] = [
   ("invisible", "Invisible / Offline"),
   ("dnd", "Do Not Disturb (red)"),
   ("idle", "Idle (yellow moon)"),
   ("online", "Online (green dot)"),
];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   PresenceSend,
   Button,
   Shortcut,
   MenuRoot,
   MenuStatus,
   MenuClear,
   MenuClose,
   MenuConfirm,
   Sync,
   SettingsUpdate,
}

struct PanelButton {
   node: Node,
   _mounted: Mounted,
}

struct Menu {
   _mounted: Mounted,
   pill: Node,
   confirm: Node,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
   static SETTINGS_HOOK: RefCell<Option<Subscription>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<PanelButton>> = const { RefCell::new(None) };
   static KEYS: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
   static PICKED: RefCell<Option<String>> = const { RefCell::new(None) };
   static CLEAR: Cell<Option<bool>> = const { Cell::new(None) };
}

async fn current_settings() -> Option<String> {
   let response = discord_get(SETTINGS_PATH.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("reading status HTTP {}", response.status));
      return None;
   }
   Json::parse(&response.body)?.get("settings")?.text()
}

async fn current_status() -> Option<String> {
   Some(status_in(&current_settings().await?)?.unwrap_or_else(|| "online".to_owned()))
}

fn kept_text() -> Option<Vec<u8>> {
   let text = storage::get(TEXT_KEY)
      .and_then(|text| Json::parse(&text))
      .and_then(|value| value.text())?;
   let custom = decode_base64(&text)?;
   let ends_at = number_of(&fields(&custom)?, 4).unwrap_or(0);
   (ends_at == 0 || ends_at > now()).then_some(custom)
}

fn text_change(settings: &str, hide: bool) -> Option<Option<Vec<u8>>> {
   let current = custom_in(settings)?;
   if hide {
      if !current.is_empty()
         && let Err(err) = storage::set(TEXT_KEY, &format!("\"{}\"", encode_base64(&current)))
      {
         write(Level::Warn, &format!("saving the custom status failed: {}", err.name()));
         return None;
      }
      return Some(Some(Vec::new()));
   }
   Some(kept_text().filter(|_| current.is_empty()))
}

async fn set_status(status: &str, active: bool) -> bool {
   let account = current_user();
   for _ in 0..TRIES {
      let hide = active && status != "invisible" && clear_activities();
      let body = current_settings().await.and_then(|settings| {
         let text = text_change(&settings, hide)?;
         change(&settings, status, text.as_deref(), now())
      });
      let Some(body) = body else {
         write(Level::Warn, "the current settings could not be read, status left alone");
         return false;
      };
      if ACTIVE.get() != active || current_user() != account {
         return false;
      }
      let result = discord_send(Write {
         method: WriteMethod::Patch,
         path:   SETTINGS_PATH.to_owned(),
         body:   Some(body),
      })
      .await;
      match result {
         Ok(response) if (200..300).contains(&response.status) => {
            if !hide {
               storage::delete(TEXT_KEY);
            }
            return true;
         },
         Ok(response) if response.status == 429 => sleep(retry_after(&response.body)).await,
         Ok(response) => {
            write(Level::Warn, &format!("setting status HTTP {}", response.status));
            return false;
         },
         Err(err) => {
            write(Level::Warn, &format!("setting status {err:?}"));
            return false;
         },
      }
   }
   write(Level::Warn, "setting status: Discord kept asking to wait");
   false
}

fn previous() -> Option<String> {
   storage::get(PREVIOUS_KEY)
      .and_then(|text| Json::parse(&text))
      .and_then(|value| value.text())
      .filter(|value| STATUSES.iter().any(|(known, _)| known == value))
}

async fn sync_status() {
   if ACTIVE.get() {
      if previous().is_none() {
         let Some(real) = current_status().await else {
            toast("FakePresence: could not read your status, try again");
            return;
         };
         if let Err(err) = storage::set(PREVIOUS_KEY, &format!("\"{real}\"")) {
            write(Level::Warn, &format!("saving status failed: {}", err.name()));
         }
      }
      if !set_status(&status(), true).await && ACTIVE.get() {
         toast("FakePresence: Discord did not accept the status, try again");
      }
   } else if let Some(real) = previous() {
      if set_status(&real, false).await {
         storage::delete(PREVIOUS_KEY);
      } else if !ACTIVE.get() {
         toast("FakePresence: could not set your real status back, try again");
      }
   }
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

fn option(value: &str, label: &str) -> SettingChoice {
   SettingChoice {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn define_settings() {
   define(&[
      Spec {
         key: STATUS.to_owned(),
         title: "Fake status".to_owned(),
         description: Some("Which status to broadcast while fake presence is on".to_owned()),
         kind: Kind::Select(Select {
            options: vec![
               option("invisible", "Invisible / Offline"),
               option("dnd", "Do Not Disturb (red)"),
               option("idle", "Idle (yellow)"),
               option("online", "Online (green)"),
            ],
            default: "invisible".to_owned(),
         }),
      },
      switch(
         CLEAR_ACTIVITIES,
         "Clear activities",
         "Also clear all activities (game / Spotify / custom status) while fake is on",
         true,
      ),
      Spec {
         key: SHORTCUT.to_owned(),
         title: "Toggle hotkey".to_owned(),
         description: Some(
            "Press this key combination anywhere in Discord to turn fake presence on or off, like \
             Ctrl+F10. It needs Ctrl or Alt. Leave empty to turn it off."
               .to_owned(),
         ),
         kind: Kind::Text(DEFAULT_SHORTCUT.to_owned()),
      },
      switch(
         SHOW_BUTTON,
         "Show indicator",
         "Show a fake presence button next to your mic that lights up while active",
         true,
      ),
      switch(
         SHOW_TOAST,
         "Show toast on toggle",
         "Show a toast notification when toggled on/off",
         true,
      ),
      Spec {
         key: OPEN_MENU.to_owned(),
         title: "Open Fake Presence menu".to_owned(),
         description: Some("Pick the fake status and turn it on".to_owned()),
         kind: Kind::Button(None),
      },
      Spec {
         key: TOGGLE_NOW.to_owned(),
         title: "Toggle Fake Presence (skip menu)".to_owned(),
         description: Some("Turn fake presence on or off right away".to_owned()),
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

fn status() -> String {
   if let Some(picked) = PICKED.with_borrow(Clone::clone) {
      return picked;
   }
   match get(STATUS) {
      Value::Text(text) if ["invisible", "dnd", "idle", "online"].contains(&text.as_str()) => text,
      _ => "invisible".to_owned(),
   }
}

fn clear_activities() -> bool {
   CLEAR.get().unwrap_or_else(|| flag(CLEAR_ACTIVITIES, true))
}

fn shortcut_text() -> String {
   match get(SHORTCUT) {
      Value::Text(text) => text,
      _ => DEFAULT_SHORTCUT.to_owned(),
   }
}

fn parse_shortcut(text: &str) -> Option<Shortcut> {
   let mut shortcut = Shortcut {
      key: String::new(),
      ctrl: false,
      shift: false,
      alt: false,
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
   (!shortcut.key.is_empty() && (shortcut.ctrl || shortcut.alt)).then_some(shortcut)
}

fn bind_shortcut(announce: bool) {
   KEYS.set(None);
   let text = shortcut_text();
   if text.trim().is_empty() {
      if announce {
         toast("Fake presence hotkey is off");
      }
      return;
   }
   let Some(shortcut) = parse_shortcut(&text) else {
      toast("That hotkey does not work. Use Ctrl or Alt plus a key, like Ctrl+F10");
      return;
   };
   match add_shortcut(Hook::Shortcut.into(), &shortcut) {
      Ok(held) => {
         KEYS.set(Some(held));
         if announce {
            toast(&format!("Fake presence hotkey is now {}", text.trim()));
         }
      },
      Err(err) => {
         write(Level::Info, &format!("no shortcut: {}", err.name()));
         toast("Could not set that hotkey. Try another key");
      },
   }
}

fn status_icon(on: bool) -> String {
   if on {
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" fill-rule="evenodd" d="M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18Zm0 4.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9Z"/></svg>"##.to_owned()
   } else {
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18Z"/></svg>"##.to_owned()
   }
}

fn look(on: bool) -> Component {
   Component::Button(Button {
      label: if on {
         format!("FAKE {}", status().to_uppercase())
      } else {
         "Fake presence: off".to_owned()
      },
      icon: Some(Icon::Svg(status_icon(on))),
      style: ButtonStyle::Icon,
      active: on,
      disabled: false,
   })
}

fn redraw() {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look(ACTIVE.get()));
      }
   });
}

fn show_button(on: bool) {
   if !on {
      BUTTON.set(None);
      return;
   }
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::create(Hook::Button.into(), &look(ACTIVE.get()))
      .and_then(|node| Ok((mount(Slot::AccountActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(PanelButton {
            node,
            _mounted: mounted,
         }));
      },
      Err(err) => write(Level::Info, &format!("no account button: {}", err.name())),
   }
}

fn toggle() {
   let on = !ACTIVE.get();
   ACTIVE.set(on);
   defer(Hook::Sync.into(), 0);
   redraw();
   refresh_menu();
   let sent = resend();
   if !flag(SHOW_TOAST, true) {
      return;
   }
   match (on, sent) {
      (true, true) => toast(&format!(
         "FakePresence ON: others now see you as {}",
         status().to_uppercase()
      )),
      (true, false) => toast(&format!(
         "FakePresence ON: others see you as {} the next time Discord sends your status",
         status().to_uppercase()
      )),
      (false, true) => toast("FakePresence OFF: others now see your real status"),
      (false, false) => {
         toast("FakePresence OFF: pick your status once more to show the real one right away");
      },
   }
}

fn resend() -> bool {
   match resend_presence() {
      Ok(()) => true,
      Err(err) => {
         write(Level::Info, &format!("presence not resent: {}", err.name()));
         false
      },
   }
}

fn pill_badge(on: bool) -> Badge {
   Badge {
      text: if on { "ON" } else { "OFF" }.to_owned(),
      color: Some(if on { GREEN } else { GREY }),
   }
}

fn confirm_look(active: bool) -> Component {
   Component::Button(Button {
      label: if active { "Deactivate" } else { "Activate" }.to_owned(),
      icon: None,
      style: if active { ButtonStyle::Danger } else { ButtonStyle::Primary },
      active: false,
      disabled: false,
   })
}

fn refresh_menu() {
   MENU.with_borrow(|menu| {
      if let Some(menu) = menu {
         let _ = menu.pill.update_badge(&pill_badge(ACTIVE.get()));
         let _ = menu.confirm.update(&confirm_look(ACTIVE.get()));
      }
   });
}

fn stack(tag: u32, vertical: bool, gap: Space) -> Option<Node> {
   let stack = Stack {
      gap,
      align: if vertical { Align::Stretch } else { Align::Center },
      wrap: false,
   };
   built(
      "layout",
      Node::create(
         tag,
         &if vertical {
            Component::Column(stack)
         } else {
            Component::Row(stack)
         },
      ),
   )
}

fn built<T>(part: &str, made: Result<T, UiError>) -> Option<T> {
   match made {
      Ok(made) => Some(made),
      Err(err) => {
         write(Level::Warn, &format!("menu: {part} not made: {}", err.name()));
         None
      },
   }
}

fn open_menu() {
   MENU.set(None);
   let opened = (|| {
      let root = stack(Hook::MenuRoot.into(), true, Space::Md)?;
      let pill = built("badge", Node::create_badge(0, &pill_badge(ACTIVE.get())))?;
      let top = stack(0, false, Space::Sm)?;
      top.insert(&pill, None);
      root.insert(&top, None);
      if let Ok(label) = Node::create(
         0,
         &Component::Text(Text {
            value: "Status".to_owned(),
            style: TextStyle::Label,
            color: None,
         }),
      ) {
         root.insert(&label, None);
      }
      let picked = status();
      if let Ok(radio) = Node::create_radio(Hook::MenuStatus.into(), &UiSelect {
         entries: STATUSES
            .iter()
            .map(|&(value, label)| SelectEntry {
               value: value.to_owned(),
               label: label.to_owned(),
            })
            .collect(),
         selected: Some(picked),
      }) {
         root.insert(&radio, None);
      }
      if let Ok(check) = Node::create_checkbox(Hook::MenuClear.into(), &Checkbox {
         label: "Clear activities (hide games / Spotify / custom status)".to_owned(),
         checked: clear_activities(),
      }) {
         root.insert(&check, None);
      }
      let footer = stack(0, false, Space::Sm)?;
      if let Ok(close) = Node::create(
         Hook::MenuClose.into(),
         &Component::Button(Button {
            label: "Close".to_owned(),
            icon: None,
            style: ButtonStyle::Secondary,
            active: false,
            disabled: false,
         }),
      ) {
         footer.insert(&close, None);
      }
      let confirm = built("button", Node::create(Hook::MenuConfirm.into(), &confirm_look(ACTIVE.get())))?;
      footer.insert(&confirm, None);
      let mounted = built(
         "dialog",
         open_dialog(
            &Dialog {
               title: "🎭 FakePresence".to_owned(),
               subtitle: None,
               size: DialogSize::Small,
            },
            &root,
            Some(&footer),
         ),
      )?;
      Some(Menu {
         _mounted: mounted,
         pill,
         confirm,
      })
   })();
   match opened {
      Some(menu) => MENU.set(Some(menu)),
      None => toast("Couldn't open the Fake Presence menu"),
   }
}

fn shortcut_pressed() {
   if ACTIVE.get() {
      toggle();
   } else {
      open_menu();
   }
}

fn rewrite(d: &str) -> Verdict {
   if !ACTIVE.get() {
      return Verdict::Keep;
   }
   let Some(presence) = Json::parse(d) else {
      return Verdict::Keep;
   };
   let status = status();
   let idle = status == "idle";
   let mut changed = presence.set("status", &format!("\"{status}\""));
   changed |= presence.set("afk", if idle { "true" } else { "false" });
   let since = if idle {
      now().to_string()
   } else {
      "0".to_owned()
   };
   changed |= presence.set("since", &since);
   if clear_activities() {
      changed |= presence.set("activities", "[]");
   }
   if changed {
      Verdict::Replace(presence.to_text())
   } else {
      Verdict::Keep
   }
}

struct FakePresence;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   grants: [gateway_send, discord_write, rewrite],
   description: "Toggle a fake presence status (default invisible) via hotkey (default Ctrl+F10). Discord and everyone else sees you as the chosen status, while you keep using Discord normally. Can also clear your activities (games / Spotify / custom status) from what others see while it is on.",
   warning: "Changes the real status setting of your account while it is on, and takes your custom status away for that time if it should be hidden. Switch it off before you disable the plugin, or it stays that way",
   version: "1.1.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakePresence {
   async fn init() -> Result<(), String> {
      define_settings();
      let hook = intercept(Hook::PresenceSend.into(), SendOp::PresenceUpdate.op())?;
      HOOK.set(Some(hook));
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      match intercept_event(Hook::SettingsUpdate.into(), "USER_SETTINGS_PROTO_UPDATE", all) {
         Ok(subscription) => SETTINGS_HOOK.set(Some(subscription)),
         Err(err) => write(Level::Info, &format!("settings updates not tracked: {err:?}")),
      }
      show_button(flag(SHOW_BUTTON, true));
      bind_shortcut(false);
      if previous().is_some() {
         defer(Hook::Sync.into(), 0);
      }
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      if !matches!(tag, Hook::SettingsUpdate) || !ACTIVE.get() {
         return rewrite_handler::Verdict::Keep;
      }
      let incoming = payload
         .json()
         .get("settings")
         .and_then(|settings| settings.get("proto"))
         .and_then(|proto| proto.text())
         .and_then(|proto| status_in(&proto))
         .flatten();
      if incoming.as_deref() == Some(status().as_str()) {
         rewrite_handler::Verdict::Drop
      } else {
         rewrite_handler::Verdict::Keep
      }
   }

   async fn deferred(tag: Hook, _id: u64) {
      if matches!(tag, Hook::Sync) {
         sync_status().await;
      }
   }

   fn gateway_send(tag: Hook, op: u32, d: String) -> Verdict {
      if matches!(tag, Hook::PresenceSend) && op == SendOp::PresenceUpdate.op() {
         rewrite(&d)
      } else {
         Verdict::Keep
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Button | Hook::Shortcut, UiEvent::Press) => shortcut_pressed(),
         (Hook::MenuRoot, UiEvent::Dismissed) => MENU.set(None),
         (Hook::MenuClose, UiEvent::Press) => MENU.set(None),
         (Hook::MenuConfirm, UiEvent::Press) => {
            toggle();
            MENU.set(None);
         },
         (Hook::MenuStatus, UiEvent::Input(value)) => {
            if STATUSES.iter().any(|(known, _)| *known == value) {
               PICKED.set(Some(value));
               redraw();
               if ACTIVE.get() {
                  defer(Hook::Sync.into(), 0);
                  resend();
               }
            }
         },
         (Hook::MenuClear, UiEvent::Toggled(on)) => {
            CLEAR.set(Some(on));
            if ACTIVE.get() {
               defer(Hook::Sync.into(), 0);
               resend();
            }
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         OPEN_MENU => open_menu(),
         TOGGLE_NOW => toggle(),
         _ => {},
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_BUTTON => show_button(flag(SHOW_BUTTON, true)),
         SHORTCUT => bind_shortcut(true),
         STATUS => {
            PICKED.set(None);
            redraw();
            if ACTIVE.get() {
               defer(Hook::Sync.into(), 0);
               if resend() {
                  toast("Saved. Others now see the new status");
               } else {
                  toast("Saved. Others see the new status the next time Discord sends your status");
               }
            }
         },
         CLEAR_ACTIVITIES => {
            CLEAR.set(None);
            if ACTIVE.get() {
               defer(Hook::Sync.into(), 0);
               if resend() {
                  toast("Saved. This applies now");
               } else {
                  toast("Saved. This applies the next time Discord sends your status");
               }
            }
         },
         _ => {},
      }
   }
}
