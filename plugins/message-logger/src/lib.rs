mod cache;
mod copies;
mod events;
mod extras;
mod lines;
mod look;
mod markup;
mod memory;
mod names;
mod page;
mod saved;
mod versions;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::BTreeSet,
   thread::LocalKey,
};

use memory::{
   Entry,
   State,
   has_history,
};
use names::{
   InGuild,
   NAMES,
};
use saved::{
   Row,
   Saved,
};
use velacord_sdk::{
   Icon,
   Id,
   Message,
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
   },
   events::{
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Menu,
      On,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Route,
   },
   screen,
   store,
   view::Touch,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, velacord_sdk::Offers)]
enum Look {
   #[offer(value = "background", label = "Color the background")]
   Background,
   #[offer(value = "text", label = "Color only the text")]
   Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, velacord_sdk::Offers)]
enum Spot {
   #[offer(value = "below", label = "Below the message")]
   Below,
   #[offer(value = "above", label = "Above the message")]
   Above,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "openStyle",
      title = "Style and preview",
      about = "Change how deleted and edited messages look and see it right away. You can also right-click such a message and pick Message Logger Style"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   open_style:           (),
   #[option(
      key = "keepDeleted",
      title = "Keep deleted messages",
      about = "Deleted messages stay in the chat and are marked as deleted",
      usual = true
   )]
   keep_deleted:         bool,
   #[option(
      key = "deletedLook",
      title = "Deleted message style",
      about = "Color the whole message like before, or only its text",
      usual = Look::Background
   )]
   deleted_look:         Look,
   #[option(
      key = "deletedColor",
      title = "Color of deleted messages",
      about = "A color code like #f23f43",
      usual = "#f23f43"
   )]
   deleted_color:        String,
   #[option(
      key = "deletedTime",
      title = "Show when it was deleted",
      about = "A line with the time under the deleted message. Without text, like a picture, it always shows if you color only the text",
      usual = true
   )]
   deleted_time:         bool,
   #[option(
      key = "keepEdits",
      title = "Show earlier versions in the chat",
      about = "Right-click the message and pick Edit History to see each version on its own",
      usual = true
   )]
   keep_edits:           bool,
   #[option(
      key = "earlierPlace",
      title = "Where earlier versions show",
      about = "Below the message like before, or above it, so the newest version is at the bottom",
      usual = Spot::Below
   )]
   earlier_place:        Spot,
   #[option(
      key = "editedColor",
      title = "Color of earlier versions",
      about = "A color code like #4e9bf5. Empty keeps them gray",
      usual = ""
   )]
   edited_color:         String,
   #[option(
      key = "keepAttachments",
      title = "Keep removed attachments",
      about = "When an edit takes a file off a message, you still see it",
      usual = true
   )]
   keep_attachments:     bool,
   #[option(
      key = "ignoreBots",
      title = "Ignore bots",
      about = "Nothing from bots is kept",
      usual = true
   )]
   ignore_bots:          bool,
   #[option(
      key = "ignoreSelf",
      title = "Ignore my messages",
      about = "Your own edits and deletions are not kept",
      usual = false
   )]
   ignore_self:          bool,
   #[option(
      key = "ignoreUsers",
      title = "Ignored users",
      about = "Messages from these people are not kept",
      usual = "",
      ids = "people"
   )]
   ignore_users:         String,
   #[option(
      key = "ignoreChannels",
      title = "Ignored channels",
      about = "Messages in these channels are not kept",
      usual = "",
      ids = "channels"
   )]
   ignore_channels:      String,
   #[option(
      key = "ignoreGuilds",
      title = "Ignored servers",
      about = "Messages in these servers are not kept",
      usual = "",
      ids = "servers"
   )]
   ignore_guilds:        String,
   #[option(
      key = "keepAcrossRestarts",
      title = "Keep history across restarts",
      about = "Deleted messages and earlier versions are saved on this PC. If you turn it off, everything saved is deleted",
      usual = false
   )]
   keep_across_restarts: bool,
   #[option(
      key = "daysToKeep",
      title = "Days to keep saved history",
      about = "Older entries are not saved anymore. With 0 only newer ones take their place",
      usual = 30.0
   )]
   days_to_keep:         f64,
   #[option(
      key = "ghostPings",
      title = "Ghost ping alerts",
      about = "Notify you when someone deletes a message that mentioned you",
      usual = true
   )]
   ghost_pings:          bool,
   #[option(
      key = "openLogs",
      title = "Open message logs",
      about = "See every deleted message, edit and ghost ping in one place. You can also type /messagelogs"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   open_logs:            (),
   #[option(
      key = "clearSaved",
      title = "Clear saved history",
      about = "Delete the deleted messages and edits saved on this device."
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   clear_saved:          (),
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   History,
   Deleted,
   Create,
   Update,
   Delete,
   Bulk,
   Ready,
   MessagesGet,
   DeleteConfirm,
   Restore,
   Names,
   RemoveDeleted,
   ClearLogs,
   Fill,
   GhostPing,
   LogsRoot,
   LogsFilter,
   LogsSearch,
   LogsCopy,
   LogsClear,
   LogsCommand,
   UserMenu,
   ChannelMenu,
   GuildMenu,
   Channels,
   Dms,
   DeletedText,
   EditHistory,
   VersionsRoot,
   VersionsTab,
   VersionsCopy,
   VersionsInChat,
   ReadSaved,
   StyleMenu,
   LookRoot,
   LookBackground,
   LookText,
   LookTime,
   LookInChat,
   LookBelow,
   LookAbove,
   LookDeletedColor,
   LookDeletedCode,
   LookEditedColor,
   LookEditedCode,
   LookReset,
}

const CACHE_WAIT_MS: u64 = 2_000;

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static INTERCEPTORS: RefCell<Vec<rest::Watch>> = const { RefCell::new(Vec::new()) };
   static SUBSCRIPTIONS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static HISTORY: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static DELETED: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static DELETED_TEXT: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static MENU: RefCell<Vec<menus::Entry>> = const { RefCell::new(Vec::new()) };
   static HOST_MARKUP: Flag<bool> = const { Flag::new(false) };
   static SHOWN_ABOVE: Flag<bool> = const { Flag::new(false) };
}

const MARKUP: &str = "message-content-markup";
const PRIORITY: i32 = 1;

fn redraw(decorator: &'static LocalKey<RefCell<Option<Marker>>>, id: impl Into<Option<u64>>) {
   decorator.with_borrow(|decorator| {
      if let Some(decorator) = decorator.as_ref() {
         decorator.refresh(id.into());
      }
   });
}

fn redraw_all() {
   for decorator in [&HISTORY, &DELETED, &DELETED_TEXT] {
      redraw(decorator, None);
   }
}

fn place_history(wanted: Spot) -> Result<(), Trouble> {
   let above = (wanted == Spot::Above)
      .then(|| {
         marks::add(Hook::History, Place::MessageContentAbove, PRIORITY)
            .inspect_err(|err| {
               app::note(&format!("nothing can go above a message: {}", err.name()))
            })
            .ok()
      })
      .flatten();
   SHOWN_ABOVE.set(above.is_some());
   let history = match above {
      Some(above) => above,
      None => {
         let below = if HOST_MARKUP.get() {
            MARKUP
         } else {
            Place::MessageContent.name()
         };
         marks::add(Hook::History, below, PRIORITY)?
      },
   };
   HISTORY.set(Some(history));
   Ok(())
}

fn move_history(wanted: Spot) {
   if let Err(err) = place_history(wanted) {
      app::warn(&format!(
         "could not move the earlier versions: {}",
         err.name()
      ));
      screen::toast("Couldn't move the earlier versions");
   }
}

fn excluded_entry(options: &Options, entry: &Entry, account: Option<u64>) -> bool {
   (options.ignore_self && (account.is_none() || entry.author == account))
      || excluded(options, entry.bot, entry.author, entry.channel, entry.guild)
}

fn lists(ids: &str, wanted: Option<u64>) -> bool {
   wanted.is_some_and(|wanted| {
      ids.split(|sign: char| sign == ',' || sign.is_whitespace())
         .any(|id| id.parse() == Ok(wanted))
   })
}

fn excluded(
   options: &Options,
   bot: Option<bool>,
   author: Option<u64>,
   channel: Option<u64>,
   guild: Option<u64>,
) -> bool {
   (options.ignore_bots && bot == Some(true))
      || lists(&options.ignore_users, author)
      || lists(&options.ignore_channels, channel)
      || lists(&options.ignore_guilds, guild)
      || extras::menu_ignored(author, channel, guild)
}

fn read_account() {
   if let Some(user) = app::me() {
      show_account(user);
   }
}

fn show_account(user: u64) {
   if STATE.with_borrow(|state| state.account == Some(user)) {
      return;
   }
   let options = Options::load();
   STATE.with_borrow_mut(|state| state.show(user, &Saved(&options)));
   app::later(Hook::ReadSaved, 0);
   redraw_all();
}

fn read_saved() {
   read_account();
   let options = Options::load();
   if STATE.with_borrow_mut(|state| state.read_saved(&Saved(&options))) {
      redraw_all();
   }
}

fn save() {
   read_account();
   let options = Options::load();
   STATE.with_borrow_mut(|state| state.save(&Saved(&options)));
}

fn remove(id: u64) {
   if events::forget(id) {
      save();
   }
}

fn clear_saved() -> bool {
   read_saved();
   for id in events::logged() {
      events::forget(id);
   }
   let account = STATE.with_borrow_mut(|state| {
      state.forget_parked(None);
      state.account
   });
   saved::erase(account);
   let Some(account) = account else {
      return true;
   };
   let cleared = store::write(&saved::key(account), "[]");
   if let Err(err) = &cleared {
      app::warn(&format!("clearing the saved history: {}", err.name()));
      screen::toast("Couldn't clear the saved history");
   }
   cleared.is_ok()
}

fn logged_channel_ids() -> BTreeSet<u64> {
   STATE.with_borrow(|state| {
      state
         .seen
         .values()
         .filter(|entry| has_history(entry))
         .filter_map(|entry| entry.channel)
         .collect()
   })
}

fn clear_channel_logs(channels: &BTreeSet<u64>) {
   read_saved();
   let logged_there =
      |channel: Option<u64>| channel.is_some_and(|channel| channels.contains(&channel));
   let ids = STATE.with_borrow(|state| {
      state
         .seen
         .iter()
         .filter(|(_, entry)| has_history(entry) && logged_there(entry.channel))
         .map(|(id, _)| *id)
         .collect::<Vec<_>>()
   });
   for id in ids {
      events::forget(id);
   }
   STATE.with_borrow_mut(|state| state.forget_parked(Some(channels)));
   save();
   let current = STATE.with_borrow(|state| state.account).map(saved::key);
   for key in store::keys() {
      if !key.starts_with(saved::PREFIX) || current.as_ref() == Some(&key) {
         continue;
      }
      let Some(mut rows) = store::load::<Vec<Row>>(&key) else {
         continue;
      };
      let before = rows.len();
      rows.retain(|row| !logged_there(row.channel));
      if rows.len() == before {
         continue;
      }
      if let Err(err) = store::save(&key, &rows) {
         app::warn(&format!("clearing a channel: {err}"));
      }
   }
}

async fn confirm(title: &str, body: &str) -> bool {
   let options = screen::risky_or_cancel("Clear");
   screen::ask(Some(title.to_owned()), Some(body.to_owned()), options).await == Some(0)
}

async fn confirm_clear() -> bool {
   let body =
      "Forgets every deleted message and edit history Message Logger kept, saved ones included";
   if !confirm("Clear Message Logs?", body).await {
      return false;
   }
   let cleared = clear_saved();
   if cleared {
      screen::toast("Message logs cleared");
   }
   cleared
}

fn add_menu_row(tag: Hook, label: &str, icon: &str, danger: bool) -> Option<menus::Entry> {
   menus::add(tag, Menu::Message, &menus::Row {
      face:       Choice {
         label: label.to_owned(),
         icon: Some(Icon::Named(icon.to_owned())),
         danger,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   })
   .inspect_err(|err| app::warn(&format!("message menu is unavailable ({err:?})")))
   .ok()
}

fn drawn(text: String, color: Option<u32>, tint: Option<u32>) -> Drawing {
   Drawing {
      pieces: vec![Piece {
         text,
         color,
         symbols: Vec::new(),
      }],
      wash:   tint,
   }
}

const fn only_tint(tint: u32) -> Drawing {
   Drawing {
      pieces: Vec::new(),
      wash:   Some(tint),
   }
}

fn draw_earlier(id: u64, entry: &Entry, options: &Options) -> Option<Drawing> {
   if !options.keep_edits || entry.changes.is_empty() {
      return None;
   }
   let color = if entry.deleted_at.is_some() {
      Some(look::deleted_color(options))
   } else {
      look::edited_color(options)
   };
   if HOST_MARKUP.get() {
      return Some(drawn(lines::earlier_marked(&entry.changes), color, None));
   }
   let text = NAMES.with_borrow(|names| {
      let texts = entry.changes.iter().filter(|change| !change.removed);
      if texts
         .into_iter()
         .any(|change| names.misses(entry.guild, &change.text))
      {
         app::later(Hook::Names, id);
      }
      let names = InGuild {
         names,
         guild: entry.guild,
      };
      lines::earlier_plain(&entry.changes, &names, extras::clock(), extras::time_of_day)
   });
   Some(drawn(text, color, None))
}

fn draw_deleted_text(entry: &Entry, options: &Options) -> Option<Drawing> {
   entry.deleted_at?;
   (look::look(options) == Look::Text).then(|| only_tint(look::deleted_color(options)))
}

fn draw_deleted(entry: &Entry, options: &Options) -> Option<Drawing> {
   let at = entry.deleted_at?;
   let color = look::deleted_color(options);
   let style = look::look(options);
   let tint = (style == Look::Background).then_some(color);
   if !look::shows_time(
      options.deleted_time,
      style,
      !entry.content.trim().is_empty(),
   ) {
      return tint.map(only_tint);
   }
   let text = if HOST_MARKUP.get() {
      lines::deleted_marked(at)
   } else {
      format!("Deleted \u{b7} {}", extras::time_of_day(at))
   };
   Some(drawn(text, Some(color), tint))
}

struct MessageLogger;

#[velacord_sdk::plugin(
   description: "Keeps deleted messages and every version of edited ones, warns you about ghost pings and lists everything on a logs page",
   version: "0.8.2",
   author: "Velacord",
   warning: "Keeps deleted and edited messages of other people while Discord runs. They are only saved on this PC if you turn on Keep history across restarts",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for MessageLogger {
   async fn start() -> Result<(), String> {
      if !Options::load().keep_across_restarts {
         saved::erase(None);
      }
      let all = Only::ALL;
      let subscriptions = vec![
         velacord_sdk::events::listen_first(Hook::Create, Event::MessageCreate, all)?,
         velacord_sdk::events::listen_first(Hook::Update, Event::MessageUpdate, all)?,
         velacord_sdk::events::listen_first(Hook::Delete, Event::MessageDelete, all)?,
         velacord_sdk::events::listen_first(Hook::Bulk, Event::MessageDeleteBulk, all)?,
         velacord_sdk::events::listen(Hook::Ready, Event::Ready, all)?,
         velacord_sdk::events::listen(Hook::Channels, Event::ChannelCreate, all)?,
      ];
      SUBSCRIPTIONS.set(subscriptions);
      let answers = [
         (Hook::MessagesGet, Method::Get, Endpoint::Messages),
         (Hook::DeleteConfirm, Method::Delete, Endpoint::Message),
      ]
      .map(|(hook, method, api)| rest::hold_answers(hook, &Route::to(api).only(method)));
      INTERCEPTORS.set(answers.into());
      let deleted = match marks::add(Hook::Deleted, MARKUP, PRIORITY) {
         Ok(deleted) => {
            HOST_MARKUP.set(true);
            deleted
         },
         Err(_) => {
            HOST_MARKUP.set(false);
            marks::add(Hook::Deleted, Place::MessageContent, PRIORITY)?
         },
      };
      DELETED.set(Some(deleted));
      place_history(Options::load().earlier_place)?;
      let deleted_text = marks::add(Hook::DeletedText, Place::MessageText, PRIORITY)
         .inspect_err(|err| {
            app::note(&format!(
               "no text color for deleted messages: {}",
               err.name()
            ))
         })
         .ok();
      DELETED_TEXT.set(deleted_text);
      let menu = [
         add_menu_row(Hook::EditHistory, "Edit History", "Clock", false),
         add_menu_row(
            Hook::StyleMenu,
            "Message Logger Style",
            "PaintPalette",
            false,
         ),
         add_menu_row(Hook::RemoveDeleted, "Remove Deleted Message", "Trash", true),
         add_menu_row(Hook::ClearLogs, "Clear Message Logs", "Trash", true),
      ];
      MENU.set(menu.into_iter().flatten().collect());

      extras::start();
      read_saved();
      app::later(Hook::Dms, 0);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Ready => {
            read_saved();
            app::later(Hook::Dms, CACHE_WAIT_MS);
         },
         Hook::Channels if payload.at("guild_id").is_none() => app::later(Hook::Dms, CACHE_WAIT_MS),
         _ => {},
      }
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      let kept = match tag {
         Hook::Create => {
            read_account();
            if let Some(message) = payload.message() {
               events::remember(&message, &Options::load());
            }
            false
         },
         Hook::Update => {
            if let Some(message) = payload.message() {
               events::edited(&message);
            }
            false
         },
         Hook::Delete => events::deleted(payload),
         Hook::Bulk => events::deleted_many(payload),
         _ => false,
      };
      if kept { false } else { true }
   }

   async fn held(
      tag: Hook,
      request: rest::Request,
      status: u16,
      body: &Tree,
   ) -> Option<(u16, String)> {
      if tag == Hook::MessagesGet {
         return page::loaded(&request, status, body);
      }
      if let (Hook::DeleteConfirm, Some(channel), Some(id)) =
         (tag, request.channel, request.message)
      {
         events::confirm_delete(channel, id, status).await;
      }
      None
   }

   fn draw(tag: Hook, id: Id) -> Option<Drawing> {
      read_account();
      STATE.with_borrow(|state| {
         let entry = state.seen.get(&id).filter(|entry| has_history(entry))?;
         let options = Options::load();
         if excluded_entry(&options, entry, state.account) {
            return None;
         }
         match tag {
            Hook::History => draw_earlier(id, entry, &options),
            Hook::DeletedText => draw_deleted_text(entry, &options),
            Hook::Deleted => draw_deleted(entry, &options),
            _ => None,
         }
      })
   }

   async fn later(tag: Hook, id: u64) {
      match tag {
         Hook::GhostPing => extras::ghost_ping(id).await,
         Hook::Names => names::resolve_names(id).await,
         Hook::Dms => extras::load_dms(id).await,
         Hook::Fill => events::look_up(id).await,
         Hook::Restore => events::restore(id).await,
         Hook::ReadSaved => read_saved(),
         _ => {},
      }
   }

   async fn account(user: u64) {
      show_account(user);
   }

   async fn stop() {
      read_saved();
      save();
   }

   async fn changed(key: OptionsKey, _settings: Options) {
      match key {
         OptionsKey::KeepAcrossRestarts => {
            if Options::load().keep_across_restarts {
               read_saved();
               let options = Options::load();
               STATE.with_borrow_mut(|state| state.save_everyone(&Saved(&options)));
            } else {
               saved::erase(None);
            }
         },
         OptionsKey::DaysToKeep => save(),
         OptionsKey::EarlierPlace => move_history(Options::load().earlier_place),
         OptionsKey::KeepEdits
         | OptionsKey::EditedColor
         | OptionsKey::DeletedColor
         | OptionsKey::DeletedLook
         | OptionsKey::DeletedTime
         | OptionsKey::IgnoreBots
         | OptionsKey::IgnoreSelf
         | OptionsKey::IgnoreChannels
         | OptionsKey::IgnoreGuilds
         | OptionsKey::IgnoreUsers => redraw_all(),
         _ => {},
      }
   }

   async fn pressed(key: String) {
      if key == "clearSaved" {
         if clear_saved() {
            screen::toast("Saved history cleared");
         }
      } else if key == "openLogs" {
         extras::open_logs().await;
      } else if key == "openStyle" {
         look::open();
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: velacord_sdk::Spot) {
      match tag {
         Hook::VersionsRoot | Hook::VersionsTab | Hook::VersionsCopy | Hook::VersionsInChat => {
            versions::ui_event(tag, event);
         },
         Hook::LookRoot
         | Hook::LookBackground
         | Hook::LookText
         | Hook::LookTime
         | Hook::LookInChat
         | Hook::LookBelow
         | Hook::LookAbove
         | Hook::LookDeletedColor
         | Hook::LookDeletedCode
         | Hook::LookEditedColor
         | Hook::LookEditedCode
         | Hook::LookReset => look::ui_event(tag, event),
         _ => extras::ui_event(tag, event).await,
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      extras::open_logs().await;
      commands::Answer::Nothing
   }

   fn row_children(_tag: Hook, target: On, id: u64) -> Vec<Choice> {
      extras::menu_children(target, id)
   }

   async fn row_chosen(_tag: Hook, child: Option<u32>, target: On, id: u64) {
      extras::menu_action(child, target, id).await;
   }

   fn message_fits(tag: Hook, message: &Message) -> bool {
      let shown: fn(&Entry) -> bool = match tag {
         Hook::EditHistory => |entry| !entry.changes.is_empty(),
         Hook::RemoveDeleted => |entry| entry.deleted_at.is_some(),
         Hook::ClearLogs | Hook::StyleMenu => has_history,
         _ => return false,
      };
      read_account();
      let options = Options::load();
      message.id("id").is_some_and(|id| {
         STATE.with_borrow(|state| {
            state
               .seen
               .get(&id)
               .is_some_and(|entry| shown(entry) && !excluded_entry(&options, entry, state.account))
         })
      })
   }

   async fn message_chosen(tag: Hook, _child: Option<u32>, message: &Message) {
      match tag {
         Hook::EditHistory => {
            if let Some(id) = message.id("id") {
               versions::open(id).await;
            }
         },
         Hook::StyleMenu => look::open(),
         Hook::RemoveDeleted => {
            if let Some(id) = message.id("id") {
               remove(id);
            }
         },
         Hook::ClearLogs => {
            confirm_clear().await;
         },
         _ => {},
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn options() -> Options {
      Options {
         open_style:           (),
         keep_deleted:         true,
         deleted_look:         Look::Background,
         deleted_color:        String::new(),
         deleted_time:         true,
         keep_edits:           true,
         earlier_place:        Spot::Below,
         edited_color:         String::new(),
         keep_attachments:     true,
         ignore_bots:          true,
         ignore_self:          false,
         ignore_users:         "11, 12".to_owned(),
         ignore_channels:      "21\n22".to_owned(),
         ignore_guilds:        "31,32  33".to_owned(),
         keep_across_restarts: false,
         days_to_keep:         30.0,
         ghost_pings:          true,
         open_logs:            (),
         clear_saved:          (),
      }
   }

   #[test]
   fn ignored_people_channels_servers_and_bots_are_left_out() {
      let mut options = options();
      let skips = |options: &Options, author, channel, guild, bot| {
         excluded(options, bot, author, channel, guild)
      };
      assert!(skips(&options, Some(12), None, None, None));
      assert!(skips(&options, None, Some(22), None, None));
      assert!(skips(&options, None, None, Some(33), None));
      assert!(skips(&options, None, None, None, Some(true)));
      assert!(!skips(&options, Some(1), Some(2), Some(3), Some(false)));
      assert!(!skips(&options, None, None, None, None));
      options.ignore_bots = false;
      options.ignore_users = String::new();
      assert!(!skips(&options, Some(12), None, None, Some(true)));
   }

   #[test]
   fn my_own_messages_are_left_out_once_they_are_known_to_be_mine() {
      let mut options = options();
      options.ignore_self = true;
      let by = |author| {
         Entry {
            author,
            ..Entry::default()
         }
      };
      assert!(excluded_entry(&options, &by(Some(7)), Some(7)));
      assert!(excluded_entry(&options, &by(Some(8)), None));
      assert!(!excluded_entry(&options, &by(Some(8)), Some(7)));
      assert!(!excluded_entry(&options, &by(None), Some(7)));
      options.ignore_self = false;
      assert!(!excluded_entry(&options, &by(Some(7)), Some(7)));
   }
}
