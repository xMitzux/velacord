use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   Verdict,
   app,
   options,
   options::{
      OptionRow,
      Value,
   },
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
   view,
   view::{
      Align,
      Badge,
      Button,
      ButtonLook,
      Check,
      Gap,
      Node,
      Part,
      Stack,
   },
   wire,
   wire::{
      Op,
      State,
   },
};

const MODE: &str = "mode";
const FAKE_CAMERA: &str = "fakeCamera";
const SHORTCUT: &str = "shortcut";
const PLACE_BUTTON: &str = "showButton";
const SHOW_TOAST: &str = "showToastOnToggle";
const BRING_MENU: &str = "openMenu";
const TOGGLE_NOW: &str = "toggleNow";
const DEFAULT_SHORTCUT: &str = "Ctrl+F9";
const GREEN: u32 = 0x23_A55A;
const GREY: u32 = 0x80_848E;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   VoiceSend,
   Button,
   Shortcut,
   MenuRoot,
   MenuCamera,
   MenuClose,
   MenuConfirm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
   Deafened,
   Muted,
   DeafOnly,
}

struct Menu {
   _mounted: Shown,
   deaf:     Node,
   camera:   Node,
   confirm:  Node,
}

velacord_sdk::memory! {
   ACTIVE: Cell<bool>;
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Button as u32);
   KEYS: Option<Shown>;
   IN_VOICE: Cell<Option<bool>>;
   MENU: Option<Menu>;
   CAMERA: Cell<bool>;
}

fn set_up_settings() {
   options::show(&[
      OptionRow::one_of(
         [MODE, "Mode", "What others see while fake is active"],
         "both",
         &[
            ["both", "Deafened (headphones + mic crossed out)"],
            ["mute", "Muted only (mic crossed out)"],
            ["deaf", "Deafened only (headphones crossed)"],
         ],
      ),
      OptionRow::switch(
         [
            FAKE_CAMERA,
            "Fake camera on",
            "Also pretend your camera is on (rarely useful, purely cosmetic)",
         ],
         false,
      ),
      OptionRow::line(
         [
            SHORTCUT,
            "Toggle hotkey",
            "Press this key combination anywhere in Discord to fake-deafen on or off, like Ctrl+F9. \
             It needs Ctrl or Alt. Leave empty to turn it off.",
         ],
         DEFAULT_SHORTCUT,
      ),
      OptionRow::switch(
         [
            PLACE_BUTTON,
            "Show indicator",
            "Show a fake deafen button next to your mic that lights up while active",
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
         "Open Fake Deafen menu",
         "Open the quick menu with the fake camera switch",
      ]),
      OptionRow::button([
         TOGGLE_NOW,
         "Toggle Fake Deafen (skip menu)",
         "Turn fake deafen on or off right away",
      ]),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn mode() -> Mode {
   match options::read(MODE) {
      Value::Text(text) if text == "mute" => Mode::Muted,
      Value::Text(text) if text == "deaf" => Mode::DeafOnly,
      _ => Mode::Deafened,
   }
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
      "fake deafen shortcut",
      &text,
      "Use Ctrl or Alt plus a key, like Ctrl+F9",
      announce,
   );
}

const HEADPHONES: &str = "M12 3a9 9 0 0 0-9 9v6a3 3 0 0 0 3 3h2v-8H5v-1a7 7 0 0 1 14 0v1h-3v8h2a3 3 0 0 0 3-3v-6a9 9 0 0 0-9-9Z";

fn headphones_icon(on: bool) -> String {
   if on {
      format!(
         r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><path d="M3 3 21 21" stroke="#000" stroke-width="5" stroke-linecap="round"/></mask></defs><g mask="url(#cut)"><path fill="#000" d="{HEADPHONES}"/></g><path d="M3 3 21 21" stroke="#000" stroke-width="2" stroke-linecap="round"/></svg>"##
      )
   } else {
      format!(
         r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="{HEADPHONES}"/></svg>"##
      )
   }
}

fn look(on: bool) -> Part {
   Part::from(
      Button::new(
         if on {
            "Fake deafen: on".to_owned()
         } else {
            "Fake deafen: off".to_owned()
         },
         ButtonLook::Symbol,
      )
      .drawn(headphones_icon(on))
      .lit(on),
   )
}

fn toggle() {
   let on = !ACTIVE.get();
   if on && IN_VOICE.get() == Some(false) {
      if flag(SHOW_TOAST, true) {
         screen::toast("FakeDeafen needs you in a voice channel");
      }
      return;
   }
   ACTIVE.set(on);
   BUTTON.draw(|| look(on));
   refresh_menu();
   let sent = resend();
   if !flag(SHOW_TOAST, true) {
      return;
   }
   screen::toast(match (on, sent, mode()) {
      (true, true, Mode::Deafened | Mode::DeafOnly) => {
         "FakeDeafen ON: others now see you as deafened"
      },
      (true, true, Mode::Muted) => "FakeDeafen ON: others now see you as muted",
      (true, false, _) => "FakeDeafen ON: others see it with your next voice change",
      (false, true, _) => "FakeDeafen OFF: others now see your real state",
      (false, false, _) => {
         "FakeDeafen OFF: mute and unmute once to show your real state right away"
      },
   });
}

fn resend() -> bool {
   match wire::repeat(State::Voice) {
      Ok(()) => true,
      Err(err) => {
         app::note(&format!("voice state not resent: {}", err.name()));
         false
      },
   }
}

fn pill(text: &str, on: bool) -> Option<Node> {
   Node::new(
      0,
      &Part::Badge(Badge {
         text:  text.to_owned(),
         color: Some(if on { GREEN } else { GREY }),
      }),
   )
   .ok()
}

fn pill_text(name: &str, on: bool) -> String {
   format!("{name} {}", if on { "ON" } else { "OFF" })
}

fn camera_look(on: bool) -> Part {
   Part::Toggle(Check {
      label: "📷 Fake camera (independent toggle)".to_owned(),
      on,
   })
}

fn confirm_look(active: bool) -> Part {
   Part::from(Button::new(
      if active {
         "Deactivate Deaf"
      } else {
         "Activate Deaf"
      }
      .to_owned(),
      if active {
         ButtonLook::Danger
      } else {
         ButtonLook::Main
      },
   ))
}

fn refresh_menu() {
   MENU.with_borrow(|menu| {
      let Some(menu) = menu else {
         return;
      };
      let deaf = ACTIVE.get();
      let camera = CAMERA.get();
      let _ = menu.deaf.change(&Part::Badge(Badge {
         text:  pill_text("DEAF", deaf),
         color: Some(if deaf { GREEN } else { GREY }),
      }));
      let _ = menu.camera.change(&Part::Badge(Badge {
         text:  pill_text("CAM", camera),
         color: Some(if camera { GREEN } else { GREY }),
      }));
      let _ = menu.confirm.change(&confirm_look(deaf));
   });
}

fn stack(vertical: bool) -> Option<Node> {
   let stack = Stack::new(
      Gap::Small,
      if vertical {
         Align::Stretch
      } else {
         Align::Middle
      },
   );
   Node::new(
      0,
      &if vertical {
         Part::Column(stack)
      } else {
         Part::Row(stack)
      },
   )
   .ok()
}

fn bring_menu() {
   MENU.set(None);
   let opened = (|| {
      let root = Node::new(
         Hook::MenuRoot.into(),
         &Part::Column(Stack::new(Gap::Medium, Align::Stretch)),
      )
      .ok()?;
      let pills = stack(false)?;
      let deaf = pill(&pill_text("DEAF", ACTIVE.get()), ACTIVE.get())?;
      let camera_on = CAMERA.get();
      let camera = pill(&pill_text("CAM", camera_on), camera_on)?;
      pills.put(&deaf, None);
      pills.put(&camera, None);
      root.put(&pills, None);
      let body = stack(true)?;
      if let Ok(toggle) = Node::new(Hook::MenuCamera.into(), &camera_look(camera_on)) {
         body.put(&toggle, None);
      }
      root.put(&body, None);
      let footer = stack(false)?;
      if let Ok(close) = Node::new(
         Hook::MenuClose.into(),
         &Part::from(Button::new("Close", ButtonLook::Second)),
      ) {
         footer.put(&close, None);
      }
      let confirm = Node::new(Hook::MenuConfirm.into(), &confirm_look(ACTIVE.get())).ok()?;
      footer.put(&confirm, None);
      let mounted = screen::open_dialog(
         &Dialog {
            title:    "🎧 FakeDeafen".to_owned(),
            subtitle: None,
            size:     DialogSize::Small,
         },
         &root,
         Some(&footer),
      )
      .ok()?;
      Some(Menu {
         _mounted: mounted,
         deaf,
         camera,
         confirm,
      })
   })();
   match opened {
      Some(menu) => MENU.set(Some(menu)),
      None => screen::toast("Couldn't open the Fake Deafen menu"),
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
   let Some(state) = Tree::parse(d) else {
      return Verdict::Keep;
   };
   let is_on_a_call = state
      .at("channel_id")
      .is_some_and(|channel| channel.as_id().is_some());
   IN_VOICE.set(Some(is_on_a_call));
   let fake_camera = CAMERA.get();
   if !ACTIVE.get() && !fake_camera {
      return Verdict::Keep;
   }
   let mut changed = false;
   if ACTIVE.get() {
      let mode = mode();
      if mode != Mode::DeafOnly {
         changed |= state.change("self_mute", "true");
      }
      if mode != Mode::Muted {
         changed |= state.change("self_deaf", "true");
      }
   }
   if fake_camera && is_on_a_call {
      changed |= state.change("self_video", "true");
   }
   if changed {
      Verdict::Swap(state.json(false))
   } else {
      Verdict::Keep
   }
}

fn camera_changed(on: bool, announce: bool) {
   CAMERA.set(on);
   refresh_menu();
   let sent = IN_VOICE.get() != Some(false) && resend();
   if !announce {
      return;
   }
   screen::toast(match (on, sent) {
      (true, true) => "Fake camera is on. Others now see it",
      (true, false) => "Fake camera is on. Others see it with your next voice change",
      (false, true) => "Fake camera is off. Others now see your real camera state",
      (false, false) => {
         "Fake camera is off. Your real camera state shows with your next voice change"
      },
   });
}

struct FakeDeafen;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   description: "Toggle a fake deafen via hotkey (default Ctrl+F9). Others in your voice channel see your headphone icon crossed out, but you still hear them perfectly. Your real mute/deafen state is restored when you toggle off. It doesn't turn off your microphone, so mute yourself if nobody should hear you.",
   warning: "While it is on, others in your voice channel see you as deafened, but you still hear them, and they hear you unless you mute yourself",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakeDeafen {
   async fn start() -> Result<(), String> {
      set_up_settings();
      wire::follow(Hook::VoiceSend, Op::Voice).hold()?;
      CAMERA.set(flag(FAKE_CAMERA, false));
      BUTTON.show(flag(PLACE_BUTTON, true), || look(ACTIVE.get()));
      bind_shortcut(false);
      Ok(())
   }

   fn leaving(tag: Hook, op: u32, d: String) -> Verdict {
      if matches!(tag, Hook::VoiceSend) && op == Op::Voice.number() {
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
         (Hook::MenuCamera, view::Touch::Switched(on)) => camera_changed(on, false),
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
         MODE => {
            if ACTIVE.get() {
               if resend() {
                  screen::toast("Saved. Others now see the new look");
               } else {
                  screen::toast("Saved. The new look shows with your next voice change");
               }
            }
         },
         FAKE_CAMERA => camera_changed(flag(FAKE_CAMERA, false), true),
         _ => {},
      }
   }
}
