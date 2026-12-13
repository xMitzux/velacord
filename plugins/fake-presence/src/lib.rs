use std::cell::{Cell, RefCell};

use exports::velacord::plugin::{gateway_send_handler::Verdict, ui_handler::Event as UiEvent};
use velacord::plugin::{
   gateway_send::{SendHook, intercept, resend_presence},
   host::now,
   json::Value as Json,
   log::{Level, write},
   settings::{Choice as SettingChoice, Kind, Select, Spec, SwitchSpec, Value, define, get},
   types::{Icon, Place},
   ui::{
      Align, Badge, Button, ButtonStyle, Checkbox, Component, Dialog, DialogSize, Mounted, Node,
      Select as UiSelect, SelectEntry, Shortcut, Space, Stack, TextStyle, Text, add_shortcut,
      mount, open_dialog, toast,
   },
};
use velacord_sdk::{SendOp, Slot};

const STATUS: &str = "status";
const CLEAR_ACTIVITIES: &str = "clearActivities";
const SHORTCUT: &str = "shortcut";
const SHOW_BUTTON: &str = "showButton";
const SHOW_TOAST: &str = "showToastOnToggle";
const OPEN_MENU: &str = "openMenu";
const TOGGLE_NOW: &str = "toggleNow";
const DEFAULT_SHORTCUT: &str = "Ctrl+F10";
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
   static BUTTON: RefCell<Option<PanelButton>> = const { RefCell::new(None) };
   static KEYS: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
   static PICKED: RefCell<Option<String>> = const { RefCell::new(None) };
   static CLEAR: Cell<Option<bool>> = const { Cell::new(None) };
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
   redraw();
   refresh_menu();
   let sent = resend();
   if !flag(SHOW_TOAST, true) {
      return;
   }
   match (on, sent) {
      (true, true) => toast(&format!(
         "FakePresence: ON — others now see you as {}",
         status().to_uppercase()
      )),
      (true, false) => toast(&format!(
         "FakePresence: ON — others see you as {} the next time Discord sends your status",
         status().to_uppercase()
      )),
      (false, true) => toast("FakePresence: OFF — others now see your real status"),
      (false, false) => {
         toast("FakePresence: OFF — pick your status once more to show the real one right away");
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
   Node::create(
      tag,
      &if vertical {
         Component::Column(stack)
      } else {
         Component::Row(stack)
      },
   )
   .ok()
}

fn open_menu() {
   MENU.set(None);
   let opened = (|| {
      let root = stack(Hook::MenuRoot.into(), true, Space::Md)?;
      let pill = Node::create_badge(0, &pill_badge(ACTIVE.get())).ok()?;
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
      let confirm = Node::create(Hook::MenuConfirm.into(), &confirm_look(ACTIVE.get())).ok()?;
      footer.insert(&confirm, None);
      let mounted = open_dialog(
         &Dialog {
            title: "🎭 FakePresence".to_owned(),
            subtitle: None,
            size: DialogSize::Small,
         },
         &root,
         Some(&footer),
      )
      .ok()?;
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
   grants: [gateway_send],
   description: "Toggle a fake presence status (default invisible) via hotkey (default Ctrl+F10). Discord and everyone else sees you as the chosen status, while you keep using Discord normally. Can also auto-clear activities (games / Spotify / custom status) so nothing leaks.",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakePresence {
   async fn init() -> Result<(), String> {
      define_settings();
      let hook = intercept(Hook::PresenceSend.into(), SendOp::PresenceUpdate.op())?;
      HOOK.set(Some(hook));
      show_button(flag(SHOW_BUTTON, true));
      bind_shortcut(false);
      Ok(())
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
                  resend();
               }
            }
         },
         (Hook::MenuClear, UiEvent::Toggled(on)) => {
            CLEAR.set(Some(on));
            if ACTIVE.get() {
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
