use std::{
   cell::{Cell, RefCell},
   collections::BTreeSet,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   discord::get as discord_get,
   discord_write::{Write, WriteMethod, send},
   host::{defer, sleep},
   json::Value as Json,
   log::{Level, write},
   settings::{
      Choice as SettingChoice, IdKind, IdList, Kind, Select, Spec, SwitchSpec, Value, define,
      define_id_lists, get,
   },
   types::{Icon, Place},
   ui::{
      Align, Badge, Button, ButtonStyle, Component, Dialog, DialogSize, Input, InputStyle,
      Mounted, Node, Select as UiSelect, SelectEntry, Shortcut, Space, Stack, Text, TextStyle,
      add_shortcut, current_place, mount, open_dialog, toast,
   },
};
use velacord_sdk::Slot;

const MODE: &str = "mode";
const CHANNEL_IDS: &str = "channelIds";
const INTERVAL: &str = "intervalSeconds";
const SHORTCUT: &str = "shortcut";
const SHOW_BUTTON: &str = "showButton";
const SHOW_TOAST: &str = "showToastOnToggle";
const OPEN_MENU: &str = "openMenu";
const TOGGLE_NOW: &str = "toggleNow";
const DEFAULT_SHORTCUT: &str = "Ctrl+F11";
const GREEN: u32 = 0x23_A55A;
const GREY: u32 = 0x80_848E;
const TARGETS: [(&str, &str); 3] = [
   ("current", "Current channel (wherever you're viewing)"),
   ("manual", "Custom list (paste IDs below)"),
   ("dms", "All open DMs (chaos mode)"),
];
const GAP_MS: u32 = 120;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Button,
   Shortcut,
   Loop,
   MenuRoot,
   MenuTarget,
   MenuIds,
   MenuInterval,
   MenuClose,
   MenuConfirm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
   Current,
   Manual,
   DirectMessages,
}

struct ComposerButton {
   node: Node,
   _mounted: Mounted,
}

struct Menu {
   _mounted: Mounted,
   pill: Node,
   confirm: Node,
   ids_holder: Node,
   ids: Option<Node>,
}

thread_local! {
   static ROUND: Cell<u64> = const { Cell::new(0) };
   static RUNNING: Cell<bool> = const { Cell::new(false) };
   static BUTTON: RefCell<Option<ComposerButton>> = const { RefCell::new(None) };
   static KEYS: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static COUNT: Cell<usize> = const { Cell::new(0) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
   static PICKED_MODE: Cell<Option<Mode>> = const { Cell::new(None) };
   static PICKED_IDS: RefCell<Option<String>> = const { RefCell::new(None) };
   static PICKED_INTERVAL: Cell<Option<f64>> = const { Cell::new(None) };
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
         key: MODE.to_owned(),
         title: "Mode".to_owned(),
         description: Some("Which channels to spam typing in".to_owned()),
         kind: Kind::Select(Select {
            options: vec![
               option("current", "Current channel (whatever you're viewing)"),
               option("manual", "Custom list (paste channel IDs below)"),
               option("dms", "All open DMs (chaos mode)"),
            ],
            default: "current".to_owned(),
         }),
      },
      Spec {
         key: CHANNEL_IDS.to_owned(),
         title: "Channel IDs".to_owned(),
         description: Some(
            "Custom mode: comma- or newline-separated channel IDs to spam typing in".to_owned(),
         ),
         kind: Kind::Text(String::new()),
      },
      Spec {
         key: INTERVAL.to_owned(),
         title: "Interval seconds".to_owned(),
         description: Some(
            "How often to refresh typing (seconds). Discord's typing lasts ~10s, so 8 is a safe \
             default. Below 5 risks rate limits."
               .to_owned(),
         ),
         kind: Kind::Number(8.0),
      },
      Spec {
         key: SHORTCUT.to_owned(),
         title: "Toggle hotkey".to_owned(),
         description: Some(
            "Press this key combination anywhere in Discord to turn fake typing on or off, like \
             Ctrl+F11. It needs Ctrl or Alt. Leave empty to turn it off."
               .to_owned(),
         ),
         kind: Kind::Text(DEFAULT_SHORTCUT.to_owned()),
      },
      switch(
         SHOW_BUTTON,
         "Show indicator",
         "Show a fake typing button in the chat bar that lights up while active",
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
         title: "Open Fake Typing menu".to_owned(),
         description: Some("Pick where to type and start it".to_owned()),
         kind: Kind::Button(None),
      },
      Spec {
         key: TOGGLE_NOW.to_owned(),
         title: "Toggle Fake Typing (skip menu)".to_owned(),
         description: Some("Start or stop fake typing right away".to_owned()),
         kind: Kind::Button(None),
      },
   ]);
   define_id_lists(&[IdList {
      key:  CHANNEL_IDS.to_owned(),
      kind: IdKind::Channels,
   }]);
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn mode_value(mode: Mode) -> &'static str {
   match mode {
      Mode::Current => "current",
      Mode::Manual => "manual",
      Mode::DirectMessages => "dms",
   }
}

fn mode() -> Mode {
   if let Some(picked) = PICKED_MODE.get() {
      return picked;
   }
   match get(MODE) {
      Value::Text(text) if text == "manual" => Mode::Manual,
      Value::Text(text) if text == "dms" => Mode::DirectMessages,
      _ => Mode::Current,
   }
}

fn interval_seconds() -> f64 {
   if let Some(picked) = PICKED_INTERVAL.get() {
      return picked;
   }
   match get(INTERVAL) {
      Value::Number(seconds) if seconds.is_finite() => seconds,
      _ => 8.0,
   }
}

fn interval_ms() -> u32 {
   let seconds = interval_seconds();
   if seconds.is_finite() {
      (seconds.clamp(2.0, 600.0) * 1000.0) as u32
   } else {
      8000
   }
}

fn ids_text() -> String {
   if let Some(picked) = PICKED_IDS.with_borrow(Clone::clone) {
      return picked;
   }
   match get(CHANNEL_IDS) {
      Value::Text(text) => text,
      _ => String::new(),
   }
}

fn manual_ids() -> Vec<u64> {
   let text = ids_text();
   text
      .split(|c: char| c == ',' || c.is_whitespace())
      .map(str::trim)
      .filter(|part| (17..=21).contains(&part.len()))
      .filter_map(|part| part.parse::<u64>().ok())
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect()
}

async fn direct_message_ids() -> Result<Vec<u64>, String> {
   let response = discord_get("/users/@me/channels".to_owned())
      .await
      .map_err(|err| err.name().to_owned())?;
   if !(200..300).contains(&response.status) {
      return Err(format!("status {}", response.status));
   }
   let list = Json::parse(&response.body).ok_or_else(|| "unreadable answer".to_owned())?;
   Ok(list
      .items()
      .iter()
      .filter_map(|channel| channel.get("id").and_then(|id| id.unsigned()))
      .collect())
}

async fn targets() -> Result<Vec<u64>, String> {
   match mode() {
      Mode::Current => Ok(current_place().channel.into_iter().collect()),
      Mode::Manual => Ok(manual_ids()),
      Mode::DirectMessages => direct_message_ids().await,
   }
}

enum Typing {
   Shown,
   Failed,
   TooFast(u32),
}

async fn send_typing(channel: u64) -> Typing {
   let request = Write {
      method: WriteMethod::Post,
      path: format!("/channels/{channel}/typing"),
      body: None,
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => Typing::Shown,
      Ok(response) if response.status == 429 => {
         let wait = Json::parse(&response.body)
            .and_then(|body| body.get("retry_after")?.number())
            .unwrap_or(5.0);
         #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped"
         )]
         Typing::TooFast((wait * 1000.0).clamp(1000.0, 60_000.0) as u32)
      },
      _ => Typing::Failed,
   }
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
         toast("Fake typing hotkey is off");
      }
      return;
   }
   let Some(shortcut) = parse_shortcut(&text) else {
      toast("That hotkey does not work. Use Ctrl or Alt plus a key, like Ctrl+F11");
      return;
   };
   match add_shortcut(Hook::Shortcut.into(), &shortcut) {
      Ok(held) => {
         KEYS.set(Some(held));
         if announce {
            toast(&format!("Fake typing hotkey is now {}", text.trim()));
         }
      },
      Err(err) => {
         write(Level::Info, &format!("no shortcut: {}", err.name()));
         toast("Could not set that hotkey. Try another key");
      },
   }
}

fn pencil_icon(on: bool) -> String {
   let body = r##"<path fill="#000" d="M4 17.25V20h2.75L17.8 8.94l-2.75-2.75L4 17.25Zm15.71-10.21a1 1 0 0 0 0-1.41l-1.34-1.34a1 1 0 0 0-1.41 0l-1.05 1.05 2.75 2.75 1.05-1.05Z"/><circle cx="12" cy="21" r="1.2" fill="#000"/><circle cx="16" cy="21" r="1.2" fill="#000"/><circle cx="20" cy="21" r="1.2" fill="#000"/>"##;
   if on {
      format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#)
   } else {
      format!(
         r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><path d="M3 3 21 21" stroke="#000" stroke-width="5" stroke-linecap="round"/></mask></defs><g mask="url(#cut)">{body}</g><path d="M3 3 21 21" stroke="#000" stroke-width="2" stroke-linecap="round"/></svg>"##
      )
   }
}

fn look(on: bool) -> Component {
   Component::Button(Button {
      label: if on {
         match COUNT.get() {
            0 => "FAKE TYPING".to_owned(),
            count => format!("FAKE TYPING · {count}"),
         }
      } else {
         "Fake typing: off".to_owned()
      },
      icon: Some(Icon::Svg(pencil_icon(on))),
      style: ButtonStyle::Icon,
      active: on,
      disabled: false,
   })
}

fn redraw() {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look(RUNNING.get()));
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
   let made = Node::create(Hook::Button.into(), &look(RUNNING.get()))
      .and_then(|node| Ok((mount(Slot::ComposerActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(ComposerButton {
            node,
            _mounted: mounted,
         }));
      },
      Err(err) => write(Level::Info, &format!("no chat bar button: {}", err.name())),
   }
}

async fn my_name() -> String {
   let Ok(response) = discord_get("/users/@me".to_owned()).await else {
      return "you".to_owned();
   };
   Json::parse(&response.body)
      .and_then(|me| {
         ["global_name", "username"]
            .into_iter()
            .find_map(|key| me.get(key).and_then(|name| name.text()).filter(|name| !name.is_empty()))
      })
      .unwrap_or_else(|| "you".to_owned())
}

async fn start() {
   let toasts = flag(SHOW_TOAST, true);
   let found = match targets().await {
      Ok(found) => found,
      Err(reason) => {
         write(Level::Warn, &format!("loading DMs: {reason}"));
         toast("Could not load your direct messages. Try again in a moment");
         return;
      },
   };
   if found.is_empty() {
      if toasts {
         toast("FakeTyping: no target channels (check mode + list)");
      }
      return;
   }
   let round = ROUND.get() + 1;
   ROUND.set(round);
   RUNNING.set(true);
   COUNT.set(found.len());
   redraw();
   refresh_menu();
   if toasts {
      toast(&format!(
         "FakeTyping: ON — {} is now \"typing\" in {} channel(s)",
         my_name().await,
         found.len()
      ));
   }
   defer(Hook::Loop.into(), round);
}

fn stop(announce: bool) {
   ROUND.set(ROUND.get() + 1);
   let was_running = RUNNING.replace(false);
   COUNT.set(0);
   redraw();
   refresh_menu();
   if announce && was_running && flag(SHOW_TOAST, true) {
      toast("FakeTyping: OFF");
   }
}

async fn toggle() {
   if RUNNING.get() {
      stop(true);
   } else {
      start().await;
   }
}

fn pill_badge(on: bool) -> Badge {
   Badge {
      text: if on { "ON" } else { "OFF" }.to_owned(),
      color: Some(if on { GREEN } else { GREY }),
   }
}

fn plain_button(label: &str, style: ButtonStyle) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   })
}

fn confirm_look(running: bool) -> Component {
   if running {
      plain_button("Stop", ButtonStyle::Danger)
   } else {
      plain_button("Start typing", ButtonStyle::Primary)
   }
}

fn refresh_menu() {
   MENU.with_borrow(|menu| {
      if let Some(menu) = menu {
         let _ = menu.pill.update_badge(&pill_badge(RUNNING.get()));
         let _ = menu.confirm.update(&confirm_look(RUNNING.get()));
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

fn label(text: &str) -> Option<Node> {
   Node::create(
      0,
      &Component::Text(Text {
         value: text.to_owned(),
         style: TextStyle::Label,
         color: None,
      }),
   )
   .ok()
}

fn input(tag: Hook, initial: &str, placeholder: &str, multiline: bool) -> Option<Node> {
   Node::create(
      tag.into(),
      &Component::Input(Input {
         initial: initial.to_owned(),
         placeholder: placeholder.to_owned(),
         style: InputStyle::Plain,
         multiline,
      }),
   )
   .ok()
}

fn ids_field() -> Option<Node> {
   let column = stack(0, true, Space::Xs)?;
   if let Some(text) = label("Channel IDs (comma or newline separated)") {
      column.insert(&text, None);
   }
   let field = input(
      Hook::MenuIds,
      &ids_text(),
      "123456789012345678\n987654321098765432",
      true,
   )?;
   column.insert(&field, None);
   Some(column)
}

fn sync_ids_field() {
   MENU.with_borrow_mut(|menu| {
      let Some(menu) = menu else {
         return;
      };
      let wanted = mode() == Mode::Manual;
      match (&menu.ids, wanted) {
         (None, true) => {
            if let Some(field) = ids_field() {
               menu.ids_holder.insert(&field, None);
               menu.ids = Some(field);
            }
         },
         (Some(field), false) => {
            menu.ids_holder.remove(field);
            menu.ids = None;
         },
         _ => {},
      }
   });
}

fn open_menu() {
   MENU.set(None);
   let opened = (|| {
      let root = stack(Hook::MenuRoot.into(), true, Space::Md)?;
      let top = stack(0, false, Space::Sm)?;
      let pill = Node::create_badge(0, &pill_badge(RUNNING.get())).ok()?;
      top.insert(&pill, None);
      root.insert(&top, None);
      if let Some(text) = label("Target") {
         root.insert(&text, None);
      }
      if let Ok(radio) = Node::create_radio(Hook::MenuTarget.into(), &UiSelect {
         entries: TARGETS
            .iter()
            .map(|&(value, label)| SelectEntry {
               value: value.to_owned(),
               label: label.to_owned(),
            })
            .collect(),
         selected: Some(mode_value(mode()).to_owned()),
      }) {
         root.insert(&radio, None);
      }
      let ids_holder = stack(0, true, Space::None)?;
      root.insert(&ids_holder, None);
      if let Some(text) = label("Refresh interval (seconds)") {
         root.insert(&text, None);
      }
      if let Some(field) = input(Hook::MenuInterval, &format!("{}", interval_seconds()), "8", false) {
         root.insert(&field, None);
      }
      let footer = stack(0, false, Space::Sm)?;
      if let Ok(close) = Node::create(Hook::MenuClose.into(), &plain_button("Close", ButtonStyle::Secondary)) {
         footer.insert(&close, None);
      }
      let confirm = Node::create(Hook::MenuConfirm.into(), &confirm_look(RUNNING.get())).ok()?;
      footer.insert(&confirm, None);
      let mounted = open_dialog(
         &Dialog {
            title: "⌨️ FakeTyping".to_owned(),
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
         ids_holder,
         ids: None,
      })
   })();
   match opened {
      Some(menu) => {
         MENU.set(Some(menu));
         sync_ids_field();
      },
      None => toast("Couldn't open the Fake Typing menu"),
   }
}

async fn shortcut_pressed() {
   if RUNNING.get() {
      stop(true);
   } else {
      open_menu();
   }
}

async fn typing_loop(round: u64) {
   let mut first = true;
   let mut cached_direct_messages: Option<Vec<u64>> = None;
   while ROUND.get() == round {
      let channels = match mode() {
         Mode::DirectMessages => {
            if cached_direct_messages.is_none() {
               cached_direct_messages = direct_message_ids().await.ok();
            }
            cached_direct_messages.clone().unwrap_or_default()
         },
         _ => targets().await.unwrap_or_default(),
      };
      let mut failed = 0;
      for (index, channel) in channels.iter().enumerate() {
         if ROUND.get() != round {
            return;
         }
         if index > 0 {
            sleep(GAP_MS).await;
         }
         match send_typing(*channel).await {
            Typing::Shown => {},
            Typing::Failed => failed += 1,
            Typing::TooFast(wait) => {
               sleep(wait).await;
               break;
            },
         }
      }
      if first && failed > 0 {
         toast(&format!(
            "Could not show typing in {failed} of {} channel(s). You may not be allowed to write there",
            channels.len()
         ));
      }
      if !channels.is_empty() && COUNT.get() != channels.len() {
         COUNT.set(channels.len());
         redraw();
      }
      first = false;
      sleep(interval_ms()).await;
   }
}

struct FakeTyping;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [discord_write],
   description: "Toggle (default Ctrl+F11) to make others see you as permanently typing in chosen channels. Choose between current channel, a custom list, or every open DM. Refreshes every N seconds so the typing indicator never disappears. Pure prank — no message is ever sent.",
   warning: "While it is on, your account keeps sending typing signals to the chats you picked",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakeTyping {
   async fn init() -> Result<(), String> {
      define_settings();
      show_button(flag(SHOW_BUTTON, true));
      bind_shortcut(false);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if matches!(tag, Hook::Loop) {
         typing_loop(id).await;
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Button | Hook::Shortcut, UiEvent::Press) => shortcut_pressed().await,
         (Hook::MenuRoot, UiEvent::Dismissed) => MENU.set(None),
         (Hook::MenuClose, UiEvent::Press) => MENU.set(None),
         (Hook::MenuConfirm, UiEvent::Press) => {
            MENU.set(None);
            toggle().await;
         },
         (Hook::MenuTarget, UiEvent::Input(value)) => {
            let picked = match value.as_str() {
               "manual" => Mode::Manual,
               "dms" => Mode::DirectMessages,
               _ => Mode::Current,
            };
            PICKED_MODE.set(Some(picked));
            sync_ids_field();
         },
         (Hook::MenuIds, UiEvent::Input(text)) => PICKED_IDS.set(Some(text)),
         (Hook::MenuInterval, UiEvent::Input(text)) => {
            if let Ok(seconds) = text.trim().parse::<f64>()
               && seconds.is_finite()
            {
               PICKED_INTERVAL.set(Some(seconds.max(2.0)));
            }
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         OPEN_MENU => open_menu(),
         TOGGLE_NOW => toggle().await,
         _ => {},
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_BUTTON => show_button(flag(SHOW_BUTTON, true)),
         SHORTCUT => bind_shortcut(true),
         MODE => PICKED_MODE.set(None),
         CHANNEL_IDS => PICKED_IDS.set(None),
         INTERVAL => PICKED_INTERVAL.set(None),
         _ => {},
      }
   }
}
