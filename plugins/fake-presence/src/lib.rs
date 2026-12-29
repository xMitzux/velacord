use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Choice,
      Control,
      OptionRow,
      Switch,
      Value,
   },
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Keys,
      Shown,
      Slot,
   },
   status::{
      TRIES,
      change,
      custom_in,
      decode_base64,
      encode_base64,
      fields,
      number_of,
      retry_after,
      status_in,
   },
   store,
   view::{
      self,
      Align,
      Badge,
      Button,
      ButtonLook,
      Check,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Stack,
      Words,
   },
   wire::{
      self,
      Op,
      State,
   },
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
   node:     Node,
   _mounted: Shown,
}

struct Menu {
   _mounted: Shown,
   pill:     Node,
   confirm:  Node,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static HOOK: RefCell<Option<wire::Watch>> = const { RefCell::new(None) };
   static SETTINGS_HOOK: RefCell<Option<Listener>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<PanelButton>> = const { RefCell::new(None) };
   static KEYS: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
   static PICKED: RefCell<Option<String>> = const { RefCell::new(None) };
   static CLEAR: Cell<Option<bool>> = const { Cell::new(None) };
}

async fn current_settings() -> Option<String> {
   let response = rest::get(SETTINGS_PATH.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!("reading status HTTP {}", response.status));
      return None;
   }
   response.body.tree()?.text("settings")
}

async fn current_status() -> Option<String> {
   Some(status_in(&current_settings().await?)?.unwrap_or_else(|| "online".to_owned()))
}

fn kept_text() -> Option<Vec<u8>> {
   let text = store::load::<Tree>(TEXT_KEY).and_then(|value| value.as_text())?;
   let custom = decode_base64(&text)?;
   let ends_at = number_of(&fields(&custom)?, 4).unwrap_or(0);
   (ends_at == 0 || ends_at > app::clock()).then_some(custom)
}

fn text_change(settings: &str, hide: bool) -> Option<Option<Vec<u8>>> {
   let current = custom_in(settings)?;
   if hide {
      if !current.is_empty()
         && let Err(err) = store::write(TEXT_KEY, &format!("\"{}\"", encode_base64(&current)))
      {
         app::warn(&format!("saving the custom status failed: {}", err.name()));
         return None;
      }
      return Some(Some(Vec::new()));
   }
   Some(kept_text().filter(|_| current.is_empty()))
}

async fn set_status(status: &str, active: bool) -> bool {
   let account = app::me();
   for _ in 0..TRIES {
      let hide = active && status != "invisible" && clear_activities();
      let body = current_settings().await.and_then(|settings| {
         let text = text_change(&settings, hide)?;
         change(&settings, status, text.as_deref(), app::clock())
      });
      let Some(body) = body else {
         app::warn("the current settings could not be read, status left alone");
         return false;
      };
      if ACTIVE.get() != active || app::me() != account {
         return false;
      }
      let result = rest::send(Method::Patch, SETTINGS_PATH.to_owned(), Some(body)).await;
      match result {
         Ok(response) if (200..300).contains(&response.status) => {
            if !hide {
               store::forget(TEXT_KEY);
            }
            return true;
         },
         Ok(response) if response.status == 429 => {
            app::sleep(retry_after(&response.body.text())).await
         },
         Ok(response) => {
            app::warn(&format!("setting status HTTP {}", response.status));
            return false;
         },
         Err(err) => {
            app::warn(&format!("setting status {err:?}"));
            return false;
         },
      }
   }
   app::warn("setting status: Discord kept asking to wait");
   false
}

fn previous() -> Option<String> {
   store::load::<Tree>(PREVIOUS_KEY)
      .and_then(|value| value.as_text())
      .filter(|value| STATUSES.iter().any(|(known, _)| known == value))
}

async fn sync_status() {
   if ACTIVE.get() {
      if previous().is_none() {
         let Some(real) = current_status().await else {
            screen::toast("FakePresence: could not read your status, try again");
            return;
         };
         if let Err(err) = store::write(PREVIOUS_KEY, &format!("\"{real}\"")) {
            app::warn(&format!("saving status failed: {}", err.name()));
         }
      }
      if !set_status(&status(), true).await && ACTIVE.get() {
         screen::toast("FakePresence: Discord did not accept the status, try again");
      }
   } else if let Some(real) = previous() {
      if set_status(&real, false).await {
         store::forget(PREVIOUS_KEY);
      } else if !ACTIVE.get() {
         screen::toast("FakePresence: could not set your real status back, try again");
      }
   }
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

fn option(value: &str, label: &str) -> options::Offer {
   options::Offer {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn define_settings() {
   options::show(&[
      OptionRow {
         key:     STATUS.to_owned(),
         title:   "Fake status".to_owned(),
         about:   Some("Which status to broadcast while fake presence is on".to_owned()),
         control: Control::Choice(Choice {
            offers: vec![
               option("invisible", "Invisible / Offline"),
               option("dnd", "Do Not Disturb (red)"),
               option("idle", "Idle (yellow)"),
               option("online", "Online (green)"),
            ],
            usual:  "invisible".to_owned(),
         }),
      },
      switch(
         CLEAR_ACTIVITIES,
         "Clear activities",
         "Also clear all activities (game / Spotify / custom status) while fake is on",
         true,
      ),
      OptionRow {
         key:     SHORTCUT.to_owned(),
         title:   "Toggle hotkey".to_owned(),
         about:   Some(
            "Press this key combination anywhere in Discord to turn fake presence on or off, like \
             Ctrl+F10. It needs Ctrl or Alt. Leave empty to turn it off."
               .to_owned(),
         ),
         control: Control::Line(DEFAULT_SHORTCUT.to_owned()),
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
      OptionRow {
         key:     OPEN_MENU.to_owned(),
         title:   "Open Fake Presence menu".to_owned(),
         about:   Some("Pick the fake status and turn it on".to_owned()),
         control: Control::Button(None),
      },
      OptionRow {
         key:     TOGGLE_NOW.to_owned(),
         title:   "Toggle Fake Presence (skip menu)".to_owned(),
         about:   Some("Turn fake presence on or off right away".to_owned()),
         control: Control::Button(None),
      },
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn status() -> String {
   if let Some(picked) = PICKED.with_borrow(Clone::clone) {
      return picked;
   }
   match options::read(STATUS) {
      Value::Text(text) if ["invisible", "dnd", "idle", "online"].contains(&text.as_str()) => text,
      _ => "invisible".to_owned(),
   }
}

fn clear_activities() -> bool {
   CLEAR.get().unwrap_or_else(|| flag(CLEAR_ACTIVITIES, true))
}

fn shortcut_text() -> String {
   match options::read(SHORTCUT) {
      Value::Text(text) => text,
      _ => DEFAULT_SHORTCUT.to_owned(),
   }
}

fn parse_shortcut(text: &str) -> Option<Keys> {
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
   (!shortcut.key.is_empty() && (shortcut.ctrl || shortcut.alt)).then_some(shortcut)
}

fn bind_shortcut(announce: bool) {
   KEYS.set(None);
   let text = shortcut_text();
   if text.trim().is_empty() {
      if announce {
         screen::toast("Fake presence hotkey is off");
      }
      return;
   }
   let Some(shortcut) = parse_shortcut(&text) else {
      screen::toast("That hotkey does not work. Use Ctrl or Alt plus a key, like Ctrl+F10");
      return;
   };
   match screen::shortcut(Hook::Shortcut, &shortcut) {
      Ok(held) => {
         KEYS.set(Some(held));
         if announce {
            screen::toast(&format!("Fake presence hotkey is now {}", text.trim()));
         }
      },
      Err(err) => {
         app::note(&format!("no shortcut: {}", err.name()));
         screen::toast("Could not set that hotkey. Try another key");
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

fn look(on: bool) -> Part {
   Part::Button(Button {
      label:    if on {
         format!("FAKE {}", status().to_uppercase())
      } else {
         "Fake presence: off".to_owned()
      },
      icon:     Some(Icon::Drawn(status_icon(on))),
      look:     ButtonLook::Symbol,
      active:   on,
      disabled: false,
   })
}

fn redraw() {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.change(&look(ACTIVE.get()));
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
   let made = Node::new(Hook::Button.into(), &look(ACTIVE.get()))
      .and_then(|node| Ok((screen::place(Slot::AccountActions, &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(PanelButton {
            node,
            _mounted: mounted,
         }));
      },
      Err(err) => app::note(&format!("no account button: {}", err.name())),
   }
}

fn toggle() {
   let on = !ACTIVE.get();
   ACTIVE.set(on);
   app::later(Hook::Sync, 0);
   redraw();
   refresh_menu();
   let sent = resend();
   if !flag(SHOW_TOAST, true) {
      return;
   }
   match (on, sent) {
      (true, true) => {
         screen::toast(&format!(
            "FakePresence ON: others now see you as {}",
            status().to_uppercase()
         ))
      },
      (true, false) => {
         screen::toast(&format!(
            "FakePresence ON: others see you as {} the next time Discord sends your status",
            status().to_uppercase()
         ))
      },
      (false, true) => screen::toast("FakePresence OFF: others now see your real status"),
      (false, false) => {
         screen::toast(
            "FakePresence OFF: pick your status once more to show the real one right away",
         );
      },
   }
}

fn resend() -> bool {
   match wire::repeat(State::Presence) {
      Ok(()) => true,
      Err(err) => {
         app::note(&format!("presence not resent: {}", err.name()));
         false
      },
   }
}

fn pill_badge(on: bool) -> Badge {
   Badge {
      text:  if on { "ON" } else { "OFF" }.to_owned(),
      color: Some(if on { GREEN } else { GREY }),
   }
}

fn confirm_look(active: bool) -> Part {
   Part::Button(Button {
      label:    if active { "Deactivate" } else { "Activate" }.to_owned(),
      icon:     None,
      look:     if active {
         ButtonLook::Danger
      } else {
         ButtonLook::Main
      },
      active:   false,
      disabled: false,
   })
}

fn refresh_menu() {
   MENU.with_borrow(|menu| {
      if let Some(menu) = menu {
         let _ = menu.pill.change(&Part::Badge(pill_badge(ACTIVE.get())));
         let _ = menu.confirm.change(&confirm_look(ACTIVE.get()));
      }
   });
}

fn stack(tag: u32, vertical: bool, gap: Gap) -> Option<Node> {
   let stack = Stack {
      gap,
      align: if vertical {
         Align::Stretch
      } else {
         Align::Middle
      },
      wraps: false,
   };
   built(
      "layout",
      Node::new(
         tag,
         &if vertical {
            Part::Column(stack)
         } else {
            Part::Row(stack)
         },
      ),
   )
}

fn built<T>(part: &str, made: Result<T, Trouble>) -> Option<T> {
   match made {
      Ok(made) => Some(made),
      Err(err) => {
         app::warn(&format!("menu: {part} not made: {}", err.name()));
         None
      },
   }
}

fn open_menu() {
   MENU.set(None);
   let opened = (|| {
      let root = stack(Hook::MenuRoot.into(), true, Gap::Medium)?;
      let pill = built(
         "badge",
         Node::new(0, &Part::Badge(pill_badge(ACTIVE.get()))),
      )?;
      let top = stack(0, false, Gap::Small)?;
      top.put(&pill, None);
      root.put(&top, None);
      if let Ok(label) = Node::new(
         0,
         &Part::Words(Words {
            text:      "Status".to_owned(),
            lettering: Lettering::Label,
            color:     None,
         }),
      ) {
         root.put(&label, None);
      }
      let picked = status();
      if let Ok(radio) = Node::new(
         Hook::MenuStatus.into(),
         &Part::Radio(view::Pick {
            offers: STATUSES
               .iter()
               .map(|&(value, label)| {
                  Offer {
                     value: value.to_owned(),
                     label: label.to_owned(),
                  }
               })
               .collect(),
            chosen: Some(picked),
         }),
      ) {
         root.put(&radio, None);
      }
      if let Ok(check) = Node::new(
         Hook::MenuClear.into(),
         &Part::Checkbox(Check {
            label: "Clear activities (hide games / Spotify / custom status)".to_owned(),
            on:    clear_activities(),
         }),
      ) {
         root.put(&check, None);
      }
      let footer = stack(0, false, Gap::Small)?;
      if let Ok(close) = Node::new(
         Hook::MenuClose.into(),
         &Part::Button(Button {
            label:    "Close".to_owned(),
            icon:     None,
            look:     ButtonLook::Second,
            active:   false,
            disabled: false,
         }),
      ) {
         footer.put(&close, None);
      }
      let confirm = built(
         "button",
         Node::new(Hook::MenuConfirm.into(), &confirm_look(ACTIVE.get())),
      )?;
      footer.put(&confirm, None);
      let mounted = built(
         "dialog",
         screen::open_dialog(
            &Dialog {
               title:    "🎭 FakePresence".to_owned(),
               subtitle: None,
               size:     DialogSize::Small,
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
      None => screen::toast("Couldn't open the Fake Presence menu"),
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
   let Some(presence) = Tree::parse(d) else {
      return Verdict::Keep;
   };
   let status = status();
   let idle = status == "idle";
   let mut changed = presence.change("status", &format!("\"{status}\""));
   changed |= presence.change("afk", if idle { "true" } else { "false" });
   let since = if idle {
      app::clock().to_string()
   } else {
      "0".to_owned()
   };
   changed |= presence.change("since", &since);
   if clear_activities() {
      changed |= presence.change("activities", "[]");
   }
   if changed {
      Verdict::Swap(presence.json(false))
   } else {
      Verdict::Keep
   }
}

struct FakePresence;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   description: "Toggle a fake presence status (default invisible) via hotkey (default Ctrl+F10). Discord and everyone else sees you as the chosen status, while you keep using Discord normally. Can also clear your activities (games / Spotify / custom status) from what others see while it is on.",
   warning: "Changes the real status setting of your account while it is on, and takes your custom status away for that time if it should be hidden. Switch it off before you disable the plugin, or it stays that way",
   version: "1.1.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakePresence {
   async fn start() -> Result<(), String> {
      define_settings();
      let hook = wire::follow(Hook::PresenceSend, Op::Presence)?;
      HOOK.set(Some(hook));
      let all = Only::ALL;
      match events::listen_first(Hook::SettingsUpdate, "USER_SETTINGS_PROTO_UPDATE", all) {
         Ok(subscription) => SETTINGS_HOOK.set(Some(subscription)),
         Err(err) => app::note(&format!("settings updates not tracked: {err:?}")),
      }
      show_button(flag(SHOW_BUTTON, true));
      bind_shortcut(false);
      if previous().is_some() {
         app::later(Hook::Sync, 0);
      }
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      if !matches!(tag, Hook::SettingsUpdate) || !ACTIVE.get() {
         return true;
      }
      let incoming = payload
         .text("settings/proto")
         .and_then(|proto| status_in(&proto))
         .flatten();
      if incoming.as_deref() == Some(status().as_str()) {
         false
      } else {
         true
      }
   }

   async fn later(tag: Hook, _id: u64) {
      if matches!(tag, Hook::Sync) {
         sync_status().await;
      }
   }

   fn leaving(tag: Hook, op: u32, d: String) -> Verdict {
      if matches!(tag, Hook::PresenceSend) && op == Op::Presence.number() {
         rewrite(&d)
      } else {
         Verdict::Keep
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Button | Hook::Shortcut, view::Touch::Pressed) => shortcut_pressed(),
         (Hook::MenuRoot, view::Touch::Closed) => MENU.set(None),
         (Hook::MenuClose, view::Touch::Pressed) => MENU.set(None),
         (Hook::MenuConfirm, view::Touch::Pressed) => {
            toggle();
            MENU.set(None);
         },
         (Hook::MenuStatus, view::Touch::Typed(value)) => {
            if STATUSES.iter().any(|(known, _)| *known == value) {
               PICKED.set(Some(value));
               redraw();
               if ACTIVE.get() {
                  app::later(Hook::Sync, 0);
                  resend();
               }
            }
         },
         (Hook::MenuClear, view::Touch::Switched(on)) => {
            CLEAR.set(Some(on));
            if ACTIVE.get() {
               app::later(Hook::Sync, 0);
               resend();
            }
         },
         _ => {},
      }
   }

   async fn pressed(key: String) {
      match key.as_str() {
         OPEN_MENU => open_menu(),
         TOGGLE_NOW => toggle(),
         _ => {},
      }
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_BUTTON => show_button(flag(SHOW_BUTTON, true)),
         SHORTCUT => bind_shortcut(true),
         STATUS => {
            PICKED.set(None);
            redraw();
            if ACTIVE.get() {
               app::later(Hook::Sync, 0);
               if resend() {
                  screen::toast("Saved. Others now see the new status");
               } else {
                  screen::toast(
                     "Saved. Others see the new status the next time Discord sends your status",
                  );
               }
            }
         },
         CLEAR_ACTIVITIES => {
            CLEAR.set(None);
            if ACTIVE.get() {
               app::later(Hook::Sync, 0);
               if resend() {
                  screen::toast("Saved. This applies now");
               } else {
                  screen::toast("Saved. This applies the next time Discord sends your status");
               }
            }
         },
         _ => {},
      }
   }
}
