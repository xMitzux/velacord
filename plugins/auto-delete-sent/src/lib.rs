use std::collections::{
   BTreeSet,
   HashMap,
};

use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   menus,
   menus::{
      Entry,
      On,
      Row,
   },
   names,
   options,
   options::{
      Control,
      OptionRow,
      Value,
   },
   rest,
   rest::Method,
   screen,
   screen::{
      Fixed,
      Fixture,
      Note,
      Slot,
   },
   store,
   view,
   view::{
      Button,
      ButtonLook,
      Part,
   },
};

const CHANNELS_KEY: &str = "channels";
const DELAY: &str = "delaySeconds";
const SKIP: &str = "skipKeyword";
const PLACE_BUTTON: &str = "showButton";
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

velacord_sdk::memory! {
   ACTIVE: BTreeSet<u64>;
   PENDING: HashMap<u64, u64>;
   static BUTTON: Fixture = Fixture::new(Slot::ComposerActions, Hook::Composer as u32);
   SHOWN_LOOK: Cell<Option<(Option<u64>, bool, u32)>>;
   LABEL: (Option<u64>, String) = const { (None, String::new()) };
   WATCH_ROUND: Cell<u64>;
   MENUS: Vec<Entry>;
}

fn set_up_settings() {
   options::show(&[
      OptionRow::of(
         [
            DELAY,
            "Delay seconds",
            "Seconds before deletion (default 30)",
         ],
         Control::Number(30.0),
      ),
      OptionRow::line(
         [
            SKIP,
            "Skip keyword",
            "Don't delete messages containing this text (leave empty to disable)",
         ],
         "!keep",
      ),
      OptionRow::switch(
         [
            PLACE_BUTTON,
            "Button at the message box",
            "Show a chat bar button to quickly toggle it on/off per channel",
         ],
         true,
      ),
      OptionRow::switch(
         [
            SHOW_MENU,
            "Entry in the menu",
            "Show an auto-delete row in the channel's right-click menu",
         ],
         true,
      ),
      OptionRow::switch(
         [
            TOAST_ON_TOGGLE,
            "Toast on toggle",
            "Show a toast on every toggle",
         ],
         true,
      ),
      OptionRow::button([
         LIST_CHANNELS,
         "List active channels",
         "Show every channel and DM where auto-delete is on",
      ]),
      OptionRow::button([
         CANCEL_PENDING,
         "Cancel pending deletes",
         "Keep the messages that are still waiting to be deleted",
      ]),
      OptionRow::button([
         TURN_OFF_ALL,
         "Turn off auto-delete everywhere",
         "Disable every channel and cancel the pending deletes",
      ]),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn delay_seconds() -> u32 {
   match options::read(DELAY) {
      Value::Number(seconds) if seconds.is_finite() => seconds.clamp(1.0, 3600.0) as u32,
      _ => 30,
   }
}

fn skip_word() -> Option<String> {
   match options::read(SKIP) {
      Value::Text(word) if !word.trim().is_empty() => Some(word.trim().to_owned()),
      Value::Text(_) => None,
      _ => Some("!keep".to_owned()),
   }
}

fn load_channels() {
   let saved = store::load::<Tree>(CHANNELS_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.as_text().and_then(|id| id.parse::<u64>().ok()))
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
   if let Err(err) = store::write(CHANNELS_KEY, &json) {
      app::warn(&format!("saving channels: {}", err.name()));
   }
}

fn is_active(channel: u64) -> bool {
   ACTIVE.with_borrow(|active| active.contains(&channel))
}

async fn channel_label(channel: u64) -> String {
   names::hashed(channel)
      .await
      .unwrap_or_else(|| "this channel".to_owned())
}

async fn learn_label(channel: Option<u64>) {
   if LABEL.with_borrow(|label| label.0 == channel) {
      return;
   }
   let name = match channel {
      Some(channel) => {
         names::hashed(channel)
            .await
            .unwrap_or_else(|| "DM".to_owned())
      },
      None => String::new(),
   };
   LABEL.set((channel, name));
   refresh_button(true);
}

fn look(channel: Option<u64>) -> Part {
   let on = channel.is_some_and(is_active);
   let place = LABEL.with_borrow(|label| {
      if label.0 == channel && !label.1.is_empty() {
         format!(" for {}", label.1)
      } else {
         String::new()
      }
   });
   let label = if on {
      format!(
         "Auto-delete ON ({}s). Click to turn off{place}",
         delay_seconds()
      )
   } else {
      format!("Auto-delete OFF. Click to turn on{place}")
   };
   Part::from(
      Button::new(label, ButtonLook::Symbol)
         .drawn(trash_icon(on))
         .lit(on)
         .locked(channel.is_none()),
   )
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
   let channel = screen::here().channel;
   let wanted = (channel, channel.is_some_and(is_active), delay_seconds());
   if BUTTON.is_shown() && (force || SHOWN_LOOK.get() != Some(wanted)) {
      BUTTON.draw(|| look(channel));
      SHOWN_LOOK.set(Some(wanted));
   }
}

fn place_button(on: bool) {
   let round = WATCH_ROUND.get() + 1;
   WATCH_ROUND.set(round);
   SHOWN_LOOK.set(None);
   BUTTON.show(on, || look(screen::here().channel));
   if BUTTON.is_shown() {
      app::later(Hook::Watch, round);
   }
}

fn row_for_menu(label: &str, struck: bool) -> Row {
   Row::new(label, if struck { "ClockX" } else { "Timer" }).asking()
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
      (Hook::MenuOn, row_for_menu("Turn on auto-delete", false)),
      (Hook::MenuOff, row_for_menu("Turn off auto-delete", true)),
   ] {
      match menus::add(hook, On::Channel, &row) {
         Ok(action) => made.push(action),
         Err(err) => {
            app::note(&format!(
               "the menu of channels stays without its row: {}",
               err.name()
            ))
         },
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
      screen::toast(&format!(
         "Auto-delete ON for {label} ({}s)",
         delay_seconds()
      ));
   } else {
      screen::toast(&format!("Auto-delete OFF for {label}"));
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
   let path = format!("/channels/{channel}/messages/{id}");
   let answer = rest::send(Method::Delete, path, None)
      .await
      .map_err(|err| err.name().to_owned())?;
   match answer.status {
      200..300 | 404 => Ok(()),
      status => Err(format!("status {status}")),
   }
}

fn on_message(payload: &Heard) {
   let (Some(id), Some(channel)) = (payload.id("id"), payload.channel()) else {
      return;
   };
   if !is_active(channel) {
      return;
   }
   let me = app::me();
   if me.is_none() || payload.author() != me {
      return;
   }
   if let Some(word) = skip_word()
      && payload.content().is_some_and(|text| text.contains(&word))
   {
      return;
   }
   PENDING.with_borrow_mut(|pending| pending.insert(id, channel));
   app::later(Hook::Delete, id);
}

async fn list_channels() {
   let channels = ACTIVE.with_borrow(|active| active.iter().copied().collect::<Vec<_>>());
   if channels.is_empty() {
      screen::toast("It's on in no channel");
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
   screen::notify(&Note::new(
      &format!("{} active channels", channels.len()),
      &lines.join("\n"),
   ));
}

struct AutoDeleteSent;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Auto-deletes your messages X seconds after sending. Toggle it per channel via the chat bar button or the right-click menu. Nothing runs by default; you pick each channel/DM yourself. A skip keyword (default !keep) keeps individual messages from being deleted.",
   warning: "Permanently deletes messages you send in the chats where you turn it on. Deleted messages can't be brought back",
   version: "1.0.5",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoDeleteSent {
   async fn start() -> Result<(), String> {
      set_up_settings();
      load_channels();
      let all = Only::ALL;
      events::listen(Hook::MessageCreate, Event::MessageCreate, all).hold()?;
      place_button(flag(PLACE_BUTTON, true));
      show_menu(flag(SHOW_MENU, true));
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      match tag {
         Hook::Delete => {
            app::sleep(delay_seconds() * 1000).await;
            let Some(channel) = PENDING.with_borrow_mut(|pending| pending.remove(&id)) else {
               return;
            };
            match delete(channel, id).await {
               Ok(()) => {},
               Err(reason) => {
                  app::warn(&format!("auto-delete: {reason}"));
                  screen::toast("One of your messages could not be auto-deleted");
               },
            }
         },
         Hook::Watch => {
            while WATCH_ROUND.get() == id && BUTTON.is_shown() {
               learn_label(screen::here().channel).await;
               refresh_button(false);
               screen::moved(WATCH_EVERY_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if matches!(tag, Hook::MessageCreate) {
         on_message(payload);
      }
   }

   async fn touched(tag: Hook, event: view::Touch, place: Spot) {
      if !matches!(tag, Hook::Composer) || !matches!(event, view::Touch::Pressed) {
         return;
      }
      let Some(channel) = place.channel.or_else(|| screen::here().channel) else {
         screen::toast("Open a chat first");
         return;
      };
      set_channel(channel, !is_active(channel)).await;
   }

   fn row_fits(tag: Hook, _target: On, id: u64) -> bool {
      is_active(id) == (tag == Hook::MenuOff)
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      set_channel(id, tag == Hook::MenuOn).await;
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         PLACE_BUTTON => place_button(flag(PLACE_BUTTON, true)),
         SHOW_MENU => show_menu(flag(SHOW_MENU, true)),
         DELAY => refresh_button(true),
         _ => {},
      }
   }

   async fn pressed(key: String) {
      match key.as_str() {
         LIST_CHANNELS => list_channels().await,
         CANCEL_PENDING => {
            let count = cancel_pending();
            screen::toast(&format!("{count} pending deletes cancelled"));
         },
         TURN_OFF_ALL => {
            ACTIVE.with_borrow_mut(BTreeSet::clear);
            save_channels();
            let count = cancel_pending();
            refresh_button(true);
            app::note(&format!("cancelled {count} pending deletes"));
            screen::toast("All channels disabled and pending deletes cancelled");
         },
         _ => {},
      }
   }
}
