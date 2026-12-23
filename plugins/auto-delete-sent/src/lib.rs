use std::{
   cell::{Cell, RefCell},
   collections::{BTreeSet, HashMap},
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   discord_write::{Write, WriteMethod, send},
   gateway::{Filter, Payload, Subscription, subscribe},
   host::{current_user, defer, sleep},
   json::Value as Json,
   log::{Level, write},
   settings::{Kind, Spec, SwitchSpec, Value, define, get},
   storage,
   stores::{Cell as SqlCell, sql},
   types::{Icon, Place},
   ui::{
      Action, Button, ButtonStyle, Choice, Component, MenuAction, MenuTarget, Mounted, Node,
      add_menu_action, current_place, mount, notify, place_moved, toast,
   },
};
use velacord_sdk::{Event, Slot};

const CHANNELS_KEY: &str = "channels";
const DELAY: &str = "delaySeconds";
const SKIP: &str = "skipKeyword";
const SHOW_BUTTON: &str = "showButton";
const SHOW_MENU: &str = "showMenu";
const TOAST_ON_TOGGLE: &str = "toastOnToggle";
const TURN_OFF_ALL: &str = "turnOffEverywhere";
const CANCEL_PENDING: &str = "cancelPending";
const LIST_CHANNELS: &str = "listChannels";
const WATCH_EVERY_MS: u32 = 700;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Composer,
   MessageCreate,
   Delete,
   Watch,
   MenuOn,
   MenuOff,
}

struct ComposerButton {
   node: Node,
   _mounted: Mounted,
}

thread_local! {
   static ACTIVE: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
   static PENDING: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
   static BUTTON: RefCell<Option<ComposerButton>> = const { RefCell::new(None) };
   static SHOWN_LOOK: Cell<Option<(Option<u64>, bool, u32)>> = const { Cell::new(None) };
   static LABEL: RefCell<(Option<u64>, String)> = const { RefCell::new((None, String::new())) };
   static WATCH_ROUND: Cell<u64> = const { Cell::new(0) };
   static MENUS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
   static SUBSCRIPTION: RefCell<Option<Subscription>> = const { RefCell::new(None) };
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

fn button_spec(key: &str, title: &str, description: &str) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind: Kind::Button(None),
   }
}

fn define_settings() {
   define(&[
      Spec {
         key: DELAY.to_owned(),
         title: "Delay seconds".to_owned(),
         description: Some("Seconds before deletion (default 30)".to_owned()),
         kind: Kind::Number(30.0),
      },
      Spec {
         key: SKIP.to_owned(),
         title: "Skip keyword".to_owned(),
         description: Some(
            "Don't delete messages containing this text (leave empty to disable)".to_owned(),
         ),
         kind: Kind::Text("!keep".to_owned()),
      },
      switch(
         SHOW_BUTTON,
         "Show chat bar button",
         "Show a chat bar button to quickly toggle it on/off per channel",
         true,
      ),
      switch(
         SHOW_MENU,
         "Show context menu",
         "Show an auto-delete row in the channel's right-click menu",
         true,
      ),
      switch(
         TOAST_ON_TOGGLE,
         "Toast on toggle",
         "Show a toast on every toggle",
         true,
      ),
      button_spec(
         LIST_CHANNELS,
         "List active channels",
         "Show every channel and DM where auto-delete is on",
      ),
      button_spec(
         CANCEL_PENDING,
         "Cancel pending deletes",
         "Keep the messages that are still waiting to be deleted",
      ),
      button_spec(
         TURN_OFF_ALL,
         "Turn off auto-delete everywhere",
         "Disable every channel and cancel the pending deletes",
      ),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn delay_seconds() -> u32 {
   match get(DELAY) {
      Value::Number(seconds) if seconds.is_finite() => seconds.clamp(1.0, 3600.0) as u32,
      _ => 30,
   }
}

fn skip_word() -> Option<String> {
   match get(SKIP) {
      Value::Text(word) if !word.trim().is_empty() => Some(word.trim().to_owned()),
      Value::Text(_) => None,
      _ => Some("!keep".to_owned()),
   }
}

fn load_channels() {
   let saved = storage::get(CHANNELS_KEY)
      .and_then(|text| Json::parse(&text))
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.text().and_then(|id| id.parse::<u64>().ok()))
            .collect::<BTreeSet<_>>()
      })
      .unwrap_or_default();
   ACTIVE.set(saved);
}

fn save_channels() {
   let json = ACTIVE.with_borrow(|active| {
      let ids = active
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",");
      format!("[{ids}]")
   });
   if let Err(err) = storage::set(CHANNELS_KEY, &json) {
      write(Level::Warn, &format!("saving channels: {}", err.name()));
   }
}

fn is_active(channel: u64) -> bool {
   ACTIVE.with_borrow(|active| active.contains(&channel))
}

fn cell_text(cell: &SqlCell) -> Option<String> {
   match cell {
      SqlCell::Text(text) => Some(text.clone()),
      SqlCell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn channel_name(channel: u64) -> Option<String> {
   let name = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ?".to_owned(),
      vec![format!("%:{channel:0>20}")],
   )
   .await
   .ok()
   .and_then(|rows| rows.rows.into_iter().next())
   .and_then(|row| row.first().and_then(cell_text))
   .filter(|name| !name.is_empty());
   name.map(|name| format!("#{name}"))
}

async fn channel_label(channel: u64) -> String {
   channel_name(channel).await.unwrap_or_else(|| "this channel".to_owned())
}

async fn learn_label(channel: Option<u64>) {
   if LABEL.with_borrow(|label| label.0 == channel) {
      return;
   }
   let name = match channel {
      Some(channel) => channel_name(channel).await.unwrap_or_else(|| "DM".to_owned()),
      None => String::new(),
   };
   LABEL.set((channel, name));
   refresh_button(true);
}

fn look(channel: Option<u64>) -> Component {
   let on = channel.is_some_and(is_active);
   let place = LABEL.with_borrow(|label| {
      if label.0 == channel && !label.1.is_empty() {
         format!(" for {}", label.1)
      } else {
         String::new()
      }
   });
   let label = if on {
      format!("Auto-delete ON ({}s). Click to turn off{place}", delay_seconds())
   } else {
      format!("Auto-delete OFF. Click to turn on{place}")
   };
   Component::Button(Button {
      label,
      icon: Some(Icon::Svg(trash_icon(on))),
      style: ButtonStyle::Icon,
      active: on,
      disabled: channel.is_none(),
   })
}

fn trash_icon(on: bool) -> String {
   let body = r##"<path fill="#000" d="M9 2.5h6l.75 1.5H20v2H4V4h4.25L9 2.5ZM5.5 8h13l-1 12.25A2 2 0 0 1 15.5 22h-7a2 2 0 0 1-2-1.75L5.5 8Zm4 3v8h1.5v-8H9.5Zm3.5 0v8h1.5v-8H13Z"/>"##;
   if on {
      format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#)
   } else {
      format!(
         r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><path d="M3 3 21 21" stroke="#000" stroke-width="5" stroke-linecap="round"/></mask></defs><g mask="url(#cut)">{body}</g><path d="M3 3 21 21" stroke="#000" stroke-width="2" stroke-linecap="round"/></svg>"##
      )
   }
}

fn refresh_button(force: bool) {
   let channel = current_place().channel;
   let wanted = (channel, channel.is_some_and(is_active), delay_seconds());
   if !force && SHOWN_LOOK.get() == Some(wanted) {
      return;
   }
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look(channel));
         SHOWN_LOOK.set(Some(wanted));
      }
   });
}

fn show_button(on: bool) {
   if !on {
      BUTTON.set(None);
      SHOWN_LOOK.set(None);
      WATCH_ROUND.set(WATCH_ROUND.get() + 1);
      return;
   }
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   let channel = current_place().channel;
   let made = Node::create(Hook::Composer.into(), &look(channel))
      .and_then(|node| Ok((mount(Slot::ComposerActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(ComposerButton {
            node,
            _mounted: mounted,
         }));
         SHOWN_LOOK.set(None);
         refresh_button(true);
         let round = WATCH_ROUND.get() + 1;
         WATCH_ROUND.set(round);
         defer(Hook::Watch.into(), round);
      },
      Err(err) => write(Level::Info, &format!("no chat bar button: {}", err.name())),
   }
}

fn menu_row(label: &str, struck: bool) -> MenuAction {
   MenuAction {
      row: Choice {
         label: label.to_owned(),
         icon: Some(Icon::Mana(if struck { "ClockX" } else { "Timer" }.to_owned())),
         danger: false,
      },
      priority: 0,
      conditional: true,
      children: Vec::new(),
   }
}

fn show_menu(on: bool) {
   if !on {
      MENUS.with_borrow_mut(Vec::clear);
      return;
   }
   if MENUS.with_borrow(|menus| !menus.is_empty()) {
      return;
   }
   let mut made = Vec::new();
   for (hook, row) in [
      (Hook::MenuOn, menu_row("Turn on auto-delete", false)),
      (Hook::MenuOff, menu_row("Turn off auto-delete", true)),
   ] {
      match add_menu_action(hook.into(), MenuTarget::Channel, &row) {
         Ok(action) => made.push(action),
         Err(err) => write(Level::Info, &format!("no channel menu row: {}", err.name())),
      }
   }
   MENUS.set(made);
}

async fn set_channel(channel: u64, on: bool) {
   ACTIVE.with_borrow_mut(|active| {
      if on {
         active.insert(channel);
      } else {
         active.remove(&channel);
      }
   });
   save_channels();
   refresh_button(true);
   if !flag(TOAST_ON_TOGGLE, true) {
      return;
   }
   let label = channel_label(channel).await;
   if on {
      toast(&format!("Auto-delete ON for {label} ({}s)", delay_seconds()));
   } else {
      toast(&format!("Auto-delete OFF for {label}"));
   }
}

fn cancel_pending() -> usize {
   PENDING.with_borrow_mut(|pending| {
      let count = pending.len();
      pending.clear();
      count
   })
}

async fn delete(channel: u64, id: u64) -> Result<(), String> {
   let request = Write {
      method: WriteMethod::Delete,
      path: format!("/channels/{channel}/messages/{id}"),
      body: None,
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) || response.status == 404 => Ok(()),
      Ok(response) => Err(format!("status {}", response.status)),
      Err(err) => Err(err.name().to_owned()),
   }
}

fn on_message(payload: &Payload) {
   let (Some(id), Some(channel)) = (payload.id(), payload.channel()) else {
      return;
   };
   if !is_active(channel) {
      return;
   }
   let me = current_user();
   if me.is_none() || payload.author() != me {
      return;
   }
   if let Some(word) = skip_word()
      && payload.content().is_some_and(|text| text.contains(&word))
   {
      return;
   }
   PENDING.with_borrow_mut(|pending| pending.insert(id, channel));
   defer(Hook::Delete.into(), id);
}

async fn list_channels() {
   let channels = ACTIVE.with_borrow(|active| active.iter().copied().collect::<Vec<_>>());
   if channels.is_empty() {
      toast("No active channels");
      return;
   }
   let mut lines = Vec::new();
   for channel in &channels {
      let label = channel_label(*channel).await;
      lines.push(if label == "this channel" {
         format!("DM ({channel})")
      } else {
         label
      });
   }
   notify(
      &format!("{} active channels", channels.len()),
      Some(&lines.join("\n")),
      false,
   );
}

struct AutoDeleteSent;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   tags: Hook,
   grants: [gateway, discord_write],
   description: "Auto-deletes your messages X seconds after sending. Toggle it per channel via the chat bar button or the right-click menu. Nothing runs by default; you pick each channel/DM yourself. A skip keyword (default !keep) keeps individual messages from being deleted.",
   warning: "Permanently deletes messages you send in the chats where you turn it on. Deleted messages can't be brought back",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoDeleteSent {
   async fn init() -> Result<(), String> {
      define_settings();
      load_channels();
      let all = Filter {
         channel: None,
         guild: None,
         author: None,
      };
      let subscription = subscribe(Hook::MessageCreate.into(), Event::MessageCreate.name(), all)?;
      SUBSCRIPTION.set(Some(subscription));
      show_button(flag(SHOW_BUTTON, true));
      show_menu(flag(SHOW_MENU, true));
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      match tag {
         Hook::Delete => {
            sleep(delay_seconds() * 1000).await;
            let Some(channel) = PENDING.with_borrow_mut(|pending| pending.remove(&id)) else {
               return;
            };
            match delete(channel, id).await {
               Ok(()) => {},
               Err(reason) => {
                  write(Level::Warn, &format!("auto-delete: {reason}"));
                  toast("One of your messages could not be auto-deleted");
               },
            }
         },
         Hook::Watch => {
            while WATCH_ROUND.get() == id && BUTTON.with_borrow(Option::is_some) {
               learn_label(current_place().channel).await;
               refresh_button(false);
               place_moved(WATCH_EVERY_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if matches!(tag, Hook::MessageCreate) {
         on_message(payload);
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, place: Place) {
      if !matches!(tag, Hook::Composer) || !matches!(event, UiEvent::Press) {
         return;
      }
      let Some(channel) = place.channel.or_else(|| current_place().channel) else {
         toast("Open a chat first");
         return;
      };
      set_channel(channel, !is_active(channel)).await;
   }

   fn menu_action_visible(tag: Hook, _target: MenuTarget, id: u64) -> bool {
      match tag {
         Hook::MenuOn => !is_active(id),
         Hook::MenuOff => is_active(id),
         _ => false,
      }
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         Hook::MenuOn => set_channel(id, true).await,
         Hook::MenuOff => set_channel(id, false).await,
         _ => {},
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_BUTTON => show_button(flag(SHOW_BUTTON, true)),
         SHOW_MENU => show_menu(flag(SHOW_MENU, true)),
         DELAY => refresh_button(true),
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         LIST_CHANNELS => list_channels().await,
         CANCEL_PENDING => {
            let count = cancel_pending();
            toast(&format!("{count} pending deletes cancelled"));
         },
         TURN_OFF_ALL => {
            ACTIVE.with_borrow_mut(BTreeSet::clear);
            save_channels();
            let count = cancel_pending();
            refresh_button(true);
            write(Level::Info, &format!("cancelled {count} pending deletes"));
            toast("All channels disabled and pending deletes cancelled");
         },
         _ => {},
      }
   }
}
