use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Verdict,
   app,
   options::{
      self,
      Choice,
      Control,
      OptionRow,
      Switch,
      Value,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Keys,
      Shown,
      Slot,
   },
   view::{
      self,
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
   wire::{
      self,
      Op,
      State,
   },
};

const MODE: &str = "mode";
const FAKE_CAMERA: &str = "fakeCamera";
const SHORTCUT: &str = "shortcut";
const SHOW_BUTTON: &str = "showButton";
const SHOW_TOAST: &str = "showToastOnToggle";
const OPEN_MENU: &str = "openMenu";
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

struct PanelButton {
   node:     Node,
   _mounted: Shown,
}

struct Menu {
   _mounted: Shown,
   deaf:     Node,
   camera:   Node,
   confirm:  Node,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static HOOK: RefCell<Option<wire::Watch>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<PanelButton>> = const { RefCell::new(None) };
   static KEYS: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static IN_VOICE: Cell<Option<bool>> = const { Cell::new(None) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
   static CAMERA: Cell<bool> = const { Cell::new(false) };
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
         key: MODE.to_owned(),
         title: "Mode".to_owned(),
         about: Some("What others see while fake is active".to_owned()),
         control: Control::Choice(Choice {
            offers: vec![
               option("both", "Deafened (headphones + mic crossed out)"),
               option("mute", "Muted only (mic crossed out)"),
               option("deaf", "Deafened only (headphones crossed)"),
            ],
            usual: "both".to_owned(),
         }),
      },
      switch(
         FAKE_CAMERA,
         "Fake camera on",
         "Also pretend your camera is on (rarely useful, purely cosmetic)",
         false,
      ),
      OptionRow {
         key: SHORTCUT.to_owned(),
         title: "Toggle hotkey".to_owned(),
         about: Some(
            "Press this key combination anywhere in Discord to fake-deafen on or off, like Ctrl+F9. \
             It needs Ctrl or Alt. Leave empty to turn it off."
               .to_owned(),
         ),
         control: Control::Line(DEFAULT_SHORTCUT.to_owned()),
      },
      switch(
         SHOW_BUTTON,
         "Show indicator",
         "Show a fake deafen button next to your mic that lights up while active",
         true,
      ),
      switch(
         SHOW_TOAST,
         "Show toast on toggle",
         "Show a toast notification when toggled on/off",
         true,
      ),
      OptionRow {
         key: OPEN_MENU.to_owned(),
         title: "Open Fake Deafen menu".to_owned(),
         about: Some("Open the quick menu with the fake camera switch".to_owned()),
         control: Control::Button(None),
      },
      OptionRow {
         key: TOGGLE_NOW.to_owned(),
         title: "Toggle Fake Deafen (skip menu)".to_owned(),
         about: Some("Turn fake deafen on or off right away".to_owned()),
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
         screen::toast("Fake deafen shortcut is off");
      }
      return;
   }
   let Some(shortcut) = parse_shortcut(&text) else {
      screen::toast(
         "That fake deafen shortcut does not work. Use Ctrl or Alt plus a key, like Ctrl+F9",
      );
      return;
   };
   match screen::shortcut(Hook::Shortcut, &shortcut) {
      Ok(held) => {
         KEYS.set(Some(held));
         if announce {
            screen::toast(&format!("Fake deafen shortcut is now {}", text.trim()));
         }
      },
      Err(err) => {
         app::note(&format!("no shortcut: {}", err.name()));
         screen::toast("Could not set the fake deafen shortcut. Try another key");
      },
   }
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
   Part::Button(Button {
      label:    if on {
         "Fake deafen: on".to_owned()
      } else {
         "Fake deafen: off".to_owned()
      },
      icon:     Some(Icon::Drawn(headphones_icon(on))),
      look:     ButtonLook::Symbol,
      active:   on,
      disabled: false,
   })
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
   if on && IN_VOICE.get() == Some(false) {
      if flag(SHOW_TOAST, true) {
         screen::toast("FakeDeafen: join a voice channel first");
      }
      return;
   }
   ACTIVE.set(on);
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.change(&look(on));
      }
   });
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
   Part::Button(Button {
      label:    if active {
         "Deactivate Deaf"
      } else {
         "Activate Deaf"
      }
      .to_owned(),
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
   let stack = Stack {
      gap:   Gap::Small,
      align: if vertical {
         Align::Stretch
      } else {
         Align::Middle
      },
      wraps: false,
   };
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

fn open_menu() {
   MENU.set(None);
   let opened = (|| {
      let root = Node::new(
         Hook::MenuRoot.into(),
         &Part::Column(Stack {
            gap:   Gap::Medium,
            align: Align::Stretch,
            wraps: false,
         }),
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
      open_menu();
   }
}

fn rewrite(d: &str) -> Verdict {
   let Some(state) = Tree::parse(d) else {
      return Verdict::Keep;
   };
   let in_voice = state
      .at("channel_id")
      .is_some_and(|channel| channel.as_id().is_some());
   IN_VOICE.set(Some(in_voice));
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
   if fake_camera && in_voice {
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
      define_settings();
      let hook = wire::follow(Hook::VoiceSend, Op::Voice)?;
      HOOK.set(Some(hook));
      CAMERA.set(flag(FAKE_CAMERA, false));
      show_button(flag(SHOW_BUTTON, true));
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
         OPEN_MENU => open_menu(),
         TOGGLE_NOW => toggle(),
         _ => {},
      }
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_BUTTON => show_button(flag(SHOW_BUTTON, true)),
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
