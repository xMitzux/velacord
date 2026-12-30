use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   coding,
   events,
   events::{
      Heard,
      Only,
   },
   options,
   options::{
      OptionRow,
      Value,
   },
   proto::Proto,
   screen,
   screen::{
      Dialog,
      DialogSize,
      Fixed,
      Fixture,
      Keys,
      Shown,
      Slot,
   },
   status,
   status::{
      Custom,
      Outcome,
   },
   store,
   view,
   view::{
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
   wire,
   wire::{
      Op,
      State,
   },
};

const STATUS: &str = "status";
const CLEAR_ACTIVITIES: &str = "clearActivities";
const SHORTCUT: &str = "shortcut";
const PLACE_BUTTON: &str = "showButton";
const SHOW_TOAST: &str = "showToastOnToggle";
const BRING_MENU: &str = "openMenu";
const TOGGLE_NOW: &str = "toggleNow";
const DEFAULT_SHORTCUT: &str = "Ctrl+F10";
const PREVIOUS_KEY: &str = "realStatus";
const TEXT_KEY: &str = "realCustomStatus";
const GREEN: u32 = 0x23_A55A;
const GREY: u32 = 0x80_848E;
const STATUSES: [(&str, &str); 4] = [
   ("invisible", "Invisible / Offline"),
   ("dnd", "Red, for do not disturb"),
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

struct Menu {
   _mounted: Shown,
   pill:     Node,
   confirm:  Node,
}

velacord_sdk::memory! {
   ACTIVE: Cell<bool>;
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Button as u32);
   KEYS: Option<Shown>;
   MENU: Option<Menu>;
   PICKED: Option<String>;
   CLEAR: Cell<Option<bool>>;
}

fn kept_text() -> Option<Vec<u8>> {
   let custom = coding::from_base64(&store::load::<String>(TEXT_KEY)?)?;
   let ends_at = Proto::read(&custom)?.number(4).unwrap_or(0);
   (ends_at == 0 || ends_at > app::clock()).then_some(custom)
}

fn text_change(settings: &str, hide: bool) -> Custom {
   let Some(current) = status::custom_of(settings) else {
      return Custom::Stop;
   };
   if !hide {
      let kept = kept_text().filter(|_| current.is_empty());
      return kept.map_or(Custom::Keep, Custom::Put);
   }
   if !current.is_empty() && !store::keep(TEXT_KEY, &coding::base64(&current)) {
      return Custom::Stop;
   }
   Custom::Put(Vec::new())
}

async fn use_status(status: &str, active: bool) -> bool {
   let hide = active && status != "invisible" && clear_activities();
   let outcome = status::set(
      status,
      |settings| text_change(settings, hide),
      |_| ACTIVE.get() == active,
   )
   .await;
   let is_set = outcome == Outcome::Set;
   if is_set && !hide {
      store::forget(TEXT_KEY);
   }
   is_set
}

fn previous() -> Option<String> {
   store::load::<Tree>(PREVIOUS_KEY)
      .and_then(|value| value.as_text())
      .filter(|value| STATUSES.iter().any(|(known, _)| known == value))
}

async fn sync_status() {
   if ACTIVE.get() {
      if previous().is_none() {
         let Some(real) = status::current().await else {
            screen::toast("FakePresence: could not read your status, try again");
            return;
         };
         if let Err(err) = store::write(PREVIOUS_KEY, &format!("\"{real}\"")) {
            app::warn(&format!("the status can't be saved: {}", err.name()));
         }
      }
      if !use_status(&status(), true).await && ACTIVE.get() {
         screen::toast("FakePresence: Discord did not accept the status, try again");
      }
   } else if let Some(real) = previous() {
      if use_status(&real, false).await {
         store::forget(PREVIOUS_KEY);
      } else if !ACTIVE.get() {
         screen::toast("FakePresence: could not set your real status back, try again");
      }
   }
}

fn set_up_settings() {
   options::show(&[
      OptionRow::one_of(
         [
            STATUS,
            "Fake status",
            "Which status to broadcast while fake presence is on",
         ],
         "invisible",
         &[
            ["invisible", "Invisible / Offline"],
            ["dnd", "Red, for do not disturb"],
            ["idle", "Idle (yellow)"],
            ["online", "Online (green)"],
         ],
      ),
      OptionRow::switch(
         [
            CLEAR_ACTIVITIES,
            "Clear activities",
            "Also clear all activities (game / Spotify / custom status) while fake is on",
         ],
         true,
      ),
      OptionRow::line(
         [
            SHORTCUT,
            "Toggle hotkey",
            "Press this key combination anywhere in Discord to turn fake presence on or off, like \
             Ctrl+F10. It needs Ctrl or Alt. Leave empty to turn it off.",
         ],
         DEFAULT_SHORTCUT,
      ),
      OptionRow::switch(
         [
            PLACE_BUTTON,
            "Show indicator",
            "Show a fake presence button next to your mic that lights up while active",
         ],
         true,
      ),
      OptionRow::switch(
         [
            SHOW_TOAST,
            "Show toast on toggle",
            "Show a toast notification when toggled on/off",
         ],
         true,
      ),
      OptionRow::button([
         BRING_MENU,
         "Open Fake Presence menu",
         "Pick the fake status and turn it on",
      ]),
      OptionRow::button([
         TOGGLE_NOW,
         "Toggle Fake Presence (skip menu)",
         "Turn fake presence on or off right away",
      ]),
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

fn bind_shortcut(announce: bool) {
   let text = shortcut_text();
   screen::bind(&KEYS, &text, Keys::needs_two_hands, |keys| {
      screen::shortcut(Hook::Shortcut, keys)
   })
   .tell(
      "fake presence hotkey",
      &text,
      "Use Ctrl or Alt plus a key, like Ctrl+F10",
      announce,
   );
}

fn status_icon(on: bool) -> String {
   if on {
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" fill-rule="evenodd" d="M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18Zm0 4.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9Z"/></svg>"##.to_owned()
   } else {
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18Z"/></svg>"##.to_owned()
   }
}

fn look(on: bool) -> Part {
   Part::from(
      Button::new(
         if on {
            format!("FAKE {}", status().to_uppercase())
         } else {
            "Fake presence: off".to_owned()
         },
         ButtonLook::Symbol,
      )
      .drawn(status_icon(on))
      .lit(on),
   )
}

fn redraw() {
   BUTTON.draw(|| look(ACTIVE.get()));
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
   Part::from(Button::new(
      if active { "Deactivate" } else { "Activate" }.to_owned(),
      if active {
         ButtonLook::Danger
      } else {
         ButtonLook::Main
      },
   ))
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
   let stack = Stack::new(
      gap,
      if vertical {
         Align::Stretch
      } else {
         Align::Middle
      },
   );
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

fn bring_menu() {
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
      if let Ok(label) = Node::new(0, &Part::from(Words::new("Status", Lettering::Label))) {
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
         &Part::from(Button::new("Close", ButtonLook::Second)),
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
      bring_menu();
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
      set_up_settings();
      wire::follow(Hook::PresenceSend, Op::Presence).hold()?;
      let all = Only::ALL;
      events::listen_first(Hook::SettingsUpdate, "USER_SETTINGS_PROTO_UPDATE", all)
         .offer("settings updates not tracked");
      BUTTON.show(flag(PLACE_BUTTON, true), || look(ACTIVE.get()));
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
         .and_then(|settings| status::of(&settings));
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
         BRING_MENU => bring_menu(),
         TOGGLE_NOW => toggle(),
         _ => {},
      }
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         PLACE_BUTTON => BUTTON.show(flag(PLACE_BUTTON, true), || look(ACTIVE.get())),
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
