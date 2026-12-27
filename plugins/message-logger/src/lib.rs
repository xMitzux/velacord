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

use exports::velacord::plugin::rewrite_handler::Verdict;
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
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request as DiscordRequest,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::{
      Body,
      Message,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   storage,
   types::{
      Icon,
      Snowflake,
   },
   ui::{
      Action,
      Choice,
      Decorator,
      MessageAction,
      Piece,
      Rendered,
      add_message_action,
      choose,
      decorate,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Decoration,
   Event,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, velacord_sdk::Choice)]
enum Look {
   #[choice(value = "background", label = "Color the background")]
   Background,
   #[choice(value = "text", label = "Color only the text")]
   Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, velacord_sdk::Choice)]
enum Spot {
   #[choice(value = "below", label = "Below the message")]
   Below,
   #[choice(value = "above", label = "Above the message")]
   Above,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "openStyle",
      title = "Style and preview",
      description = "Change how deleted and edited messages look and see it right away. You can also \
                     right-click such a message and pick Message Logger Style"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   open_style:           (),
   #[setting(
      key = "keepDeleted",
      title = "Keep deleted messages",
      description = "Deleted messages stay in the chat and are marked as deleted",
      default = true
   )]
   keep_deleted:         bool,
   #[setting(
      key = "deletedLook",
      title = "Deleted message style",
      description = "Color the whole message like before, or only its text",
      default = Look::Background
   )]
   deleted_look:         Look,
   #[setting(
      key = "deletedColor",
      title = "Color of deleted messages",
      description = "A color code like #f23f43",
      default = "#f23f43"
   )]
   deleted_color:        String,
   #[setting(
      key = "deletedTime",
      title = "Show when it was deleted",
      description = "A line with the time under the deleted message. Without text, like a picture, it always shows if you color only the text",
      default = true
   )]
   deleted_time:         bool,
   #[setting(
      key = "keepEdits",
      title = "Show earlier versions in the chat",
      description = "Right-click the message and pick Edit History to see each version on its own",
      default = true
   )]
   keep_edits:           bool,
   #[setting(
      key = "earlierPlace",
      title = "Where earlier versions show",
      description = "Below the message like before, or above it, so the newest version is at the bottom",
      default = Spot::Below
   )]
   earlier_place:        Spot,
   #[setting(
      key = "editedColor",
      title = "Color of earlier versions",
      description = "A color code like #4e9bf5. Empty keeps them gray",
      default = ""
   )]
   edited_color:         String,
   #[setting(
      key = "keepAttachments",
      title = "Keep removed attachments",
      description = "When an edit takes a file off a message, you still see it",
      default = true
   )]
   keep_attachments:     bool,
   #[setting(
      key = "ignoreBots",
      title = "Ignore bots",
      description = "Nothing from bots is kept",
      default = true
   )]
   ignore_bots:          bool,
   #[setting(
      key = "ignoreSelf",
      title = "Ignore my messages",
      description = "Your own edits and deletions are not kept",
      default = false
   )]
   ignore_self:          bool,
   #[setting(
      key = "ignoreUsers",
      title = "Ignored users",
      description = "Messages from these people are not kept",
      default = "",
      ids = "users"
   )]
   ignore_users:         String,
   #[setting(
      key = "ignoreChannels",
      title = "Ignored channels",
      description = "Messages in these channels are not kept",
      default = "",
      ids = "channels"
   )]
   ignore_channels:      String,
   #[setting(
      key = "ignoreGuilds",
      title = "Ignored servers",
      description = "Messages in these servers are not kept",
      default = "",
      ids = "servers"
   )]
   ignore_guilds:        String,
   #[setting(
      key = "keepAcrossRestarts",
      title = "Keep history across restarts",
      description = "Deleted messages and earlier versions are saved on this PC. If you turn it off, \
                     everything saved is deleted",
      default = false
   )]
   keep_across_restarts: bool,
   #[setting(
      key = "daysToKeep",
      title = "Days to keep saved history",
      description = "Older entries are not saved anymore. With 0 only newer ones take their place",
      default = 30.0
   )]
   days_to_keep:         f64,
   #[setting(
      key = "ghostPings",
      title = "Ghost ping alerts",
      description = "Notify you when someone deletes a message that mentioned you",
      default = true
   )]
   ghost_pings:          bool,
   #[setting(
      key = "openLogs",
      title = "Open message logs",
      description = "See every deleted message, edit and ghost ping in one place. You can also type \
                     /messagelogs"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   open_logs:            (),
   #[setting(
      key = "clearSaved",
      title = "Clear saved history",
      description = "Delete the deleted messages and edits saved on this device."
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
   static INTERCEPTORS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
   static SUBSCRIPTIONS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static HISTORY: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static DELETED: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static DELETED_TEXT: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static MENU: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
   static HOST_MARKUP: Flag<bool> = const { Flag::new(false) };
   static SHOWN_ABOVE: Flag<bool> = const { Flag::new(false) };
}

const MARKUP: &str = "message-content-markup";
const PRIORITY: i32 = 1;

fn redraw(decorator: &'static LocalKey<RefCell<Option<Decorator>>>, id: impl Into<Option<u64>>) {
   decorator.with_borrow(|decorator| {
      if let Some(decorator) = decorator.as_ref() {
         decorator.invalidate(id.into());
      }
   });
}

fn redraw_all() {
   for decorator in [&HISTORY, &DELETED, &DELETED_TEXT] {
      redraw(decorator, None);
   }
}

fn place_history(wanted: Spot) -> Result<(), velacord::plugin::ui::UiError> {
   let above = (wanted == Spot::Above)
      .then(|| {
         decorate(Hook::History.into(), Decoration::MessageContentAbove.name(), PRIORITY)
            .inspect_err(|err| write(Level::Info, &format!("nothing can go above a message: {}", err.name())))
            .ok()
      })
      .flatten();
   SHOWN_ABOVE.set(above.is_some());
   let history = match above {
      Some(above) => above,
      None => {
         let below = if HOST_MARKUP.get() { MARKUP } else { Decoration::MessageContent.name() };
         decorate(Hook::History.into(), below, PRIORITY)?
      },
   };
   HISTORY.set(Some(history));
   Ok(())
}

fn move_history(wanted: Spot) {
   if let Err(err) = place_history(wanted) {
      write(Level::Warn, &format!("could not move the earlier versions: {}", err.name()));
      toast("Couldn't move the earlier versions");
   }
}

fn excluded_entry(options: &Options, entry: &Entry, account: Option<u64>) -> bool {
   (options.ignore_self && (account.is_none() || entry.author == account))
      || excluded(options, entry.author, entry.channel, entry.guild, entry.bot)
}

fn lists(ids: &str, wanted: Option<u64>) -> bool {
   wanted.is_some_and(|wanted| {
      ids.split(|sign: char| sign == ',' || sign.is_whitespace())
         .any(|id| id.parse() == Ok(wanted))
   })
}

fn excluded(
   options: &Options,
   author: Option<u64>,
   channel: Option<u64>,
   guild: Option<u64>,
   bot: Option<bool>,
) -> bool {
   (options.ignore_bots && bot == Some(true))
      || lists(&options.ignore_users, author)
      || lists(&options.ignore_channels, channel)
      || lists(&options.ignore_guilds, guild)
      || extras::menu_ignored(author, channel, guild)
}

fn read_account() {
   if let Some(user) = current_user() {
      show_account(user);
   }
}

fn show_account(user: u64) {
   if STATE.with_borrow(|state| state.account == Some(user)) {
      return;
   }
   let options = Options::load();
   STATE.with_borrow_mut(|state| state.show(user, &Saved(&options)));
   defer(Hook::ReadSaved.into(), 0);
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
   let cleared = storage::set(&saved::key(account), "[]");
   if let Err(err) = &cleared {
      write(Level::Warn, &format!("clearing the saved history: {}", err.name()));
      toast("Couldn't clear the saved history");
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
   let logged_there = |channel: Option<u64>| channel.is_some_and(|channel| channels.contains(&channel));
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
   for key in storage::keys() {
      if !key.starts_with(saved::PREFIX) || current.as_ref() == Some(&key) {
         continue;
      }
      let Some(mut rows) = storage::get(&key).and_then(|text| Vec::<Row>::parse(&text)) else {
         continue;
      };
      let before = rows.len();
      rows.retain(|row| !logged_there(row.channel));
      if rows.len() == before {
         continue;
      }
      if let Err(err) = storage::set(&key, &rows.to_json()) {
         write(Level::Warn, &format!("clearing a channel: {err}"));
      }
   }
}

async fn confirm(title: &str, body: &str) -> bool {
   let options = vec![
      Choice {
         label:  "Clear".to_owned(),
         icon:   None,
         danger: true,
      },
      Choice {
         label:  "Cancel".to_owned(),
         icon:   None,
         danger: false,
      },
   ];
   choose(Some(title.to_owned()), Some(body.to_owned()), options).await == Some(0)
}

async fn confirm_clear() -> bool {
   let body = "Forgets every deleted message and edit history Message Logger kept, saved ones included";
   if !confirm("Clear Message Logs?", body).await {
      return false;
   }
   let cleared = clear_saved();
   if cleared {
      toast("Message logs cleared");
   }
   cleared
}

fn add_menu_row(tag: Hook, label: &str, icon: &str, danger: bool) -> Option<Action> {
   add_message_action(tag.into(), &MessageAction {
      row:         Choice {
         label: label.to_owned(),
         icon: Some(Icon::Mana(icon.to_owned())),
         danger,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   })
   .inspect_err(|err| write(Level::Warn, &format!("message menu is unavailable ({err:?})")))
   .ok()
}

fn drawn(text: String, color: Option<u32>, tint: Option<u32>) -> Rendered {
   Rendered {
      pieces: vec![Piece {
         text,
         color,
         icons: Vec::new(),
      }],
      tint,
   }
}

const fn only_tint(tint: u32) -> Rendered {
   Rendered {
      pieces: Vec::new(),
      tint:   Some(tint),
   }
}

fn draw_earlier(id: u64, entry: &Entry, options: &Options) -> Option<Rendered> {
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
      if texts.into_iter().any(|change| names.misses(entry.guild, &change.text)) {
         defer(Hook::Names.into(), id);
      }
      let names = InGuild {
         names,
         guild: entry.guild,
      };
      lines::earlier_plain(&entry.changes, &names, extras::clock(), extras::time_of_day)
   });
   Some(drawn(text, color, None))
}

fn draw_deleted_text(entry: &Entry, options: &Options) -> Option<Rendered> {
   entry.deleted_at?;
   (look::look(options) == Look::Text).then(|| only_tint(look::deleted_color(options)))
}

fn draw_deleted(entry: &Entry, options: &Options) -> Option<Rendered> {
   let at = entry.deleted_at?;
   let color = look::deleted_color(options);
   let style = look::look(options);
   let tint = (style == Look::Background).then_some(color);
   if !look::shows_time(options.deleted_time, style, !entry.content.trim().is_empty()) {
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
   grants: [rewrite, discord_write],
   description: "Keeps deleted messages and every version of edited ones, warns you about ghost pings and lists everything on a logs page",
   version: "0.8.0",
   author: "Velacord",
   warning: "Keeps deleted and edited messages of other people while Discord runs. They are only saved on this PC if you turn on Keep history across restarts",
   enabled: false,
   tags: Hook,
   settings: Options,
)]
impl Plugin for MessageLogger {
   async fn init() -> Result<(), String> {
      if !Options::load().keep_across_restarts {
         saved::erase(None);
      }
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let subscriptions = vec![
         intercept(Hook::Create.into(), Event::MessageCreate.name(), all)?,
         intercept(Hook::Update.into(), Event::MessageUpdate.name(), all)?,
         intercept(Hook::Delete.into(), Event::MessageDelete.name(), all)?,
         intercept(Hook::Bulk.into(), Event::MessageDeleteBulk.name(), all)?,
         subscribe(Hook::Ready.into(), Event::Ready.name(), all)?,
         subscribe(Hook::Channels.into(), Event::ChannelCreate.name(), all)?,
      ];
      SUBSCRIPTIONS.set(subscriptions);
      let answers = [
         (Hook::MessagesGet, Method::Get, Api::Messages),
         (Hook::DeleteConfirm, Method::Delete, Api::Message),
      ]
      .map(|(hook, method, api)| {
         intercept_responses(hook.into(), &Route {
            method:   Some(method),
            endpoint: api.into(),
         })
      });
      INTERCEPTORS.set(answers.into());
      let deleted = match decorate(Hook::Deleted.into(), MARKUP, PRIORITY) {
         Ok(deleted) => {
            HOST_MARKUP.set(true);
            deleted
         },
         Err(_) => {
            HOST_MARKUP.set(false);
            decorate(Hook::Deleted.into(), Decoration::MessageContent.name(), PRIORITY)?
         },
      };
      DELETED.set(Some(deleted));
      place_history(Options::load().earlier_place)?;
      let deleted_text = decorate(Hook::DeletedText.into(), Decoration::MessageText.name(), PRIORITY)
         .inspect_err(|err| write(Level::Info, &format!("no text color for deleted messages: {}", err.name())))
         .ok();
      DELETED_TEXT.set(deleted_text);
      let menu = [
         add_menu_row(Hook::EditHistory, "Edit History", "Clock", false),
         add_menu_row(Hook::StyleMenu, "Message Logger Style", "PaintPalette", false),
         add_menu_row(Hook::RemoveDeleted, "Remove Deleted Message", "Trash", true),
         add_menu_row(Hook::ClearLogs, "Clear Message Logs", "Trash", true),
      ];
      MENU.set(menu.into_iter().flatten().collect());

      extras::start();
      read_saved();
      defer(Hook::Dms.into(), 0);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Ready => {
            read_saved();
            defer(Hook::Dms.into(), CACHE_WAIT_MS);
         },
         Hook::Channels if payload.json().get("guild_id").is_none() => defer(Hook::Dms.into(), CACHE_WAIT_MS),
         _ => {},
      }
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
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
      if kept { Verdict::Drop } else { Verdict::Keep }
   }

   async fn discord_rewrite_response(
      tag: Hook,
      request: DiscordRequest,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if tag == Hook::MessagesGet {
         return page::loaded(&request, status, body);
      }
      if let (Hook::DeleteConfirm, Some(channel), Some(id)) = (tag, request.channel, request.message) {
         events::confirm_delete(channel, id, status).await;
      }
      None
   }

   fn render(tag: Hook, id: Snowflake) -> Option<Rendered> {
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

   async fn deferred(tag: Hook, id: u64) {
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

   async fn account_switched(user: u64) {
      show_account(user);
   }

   async fn stopping() {
      read_saved();
      save();
   }

   async fn setting_changed(key: OptionsKey, _settings: Options) {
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
         OptionsKey::IgnoreSelf
         | OptionsKey::IgnoreBots
         | OptionsKey::IgnoreUsers
         | OptionsKey::IgnoreChannels
         | OptionsKey::IgnoreGuilds
         | OptionsKey::KeepEdits
         | OptionsKey::DeletedLook
         | OptionsKey::DeletedColor
         | OptionsKey::DeletedTime
         | OptionsKey::EditedColor => redraw_all(),
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      if key == "clearSaved" {
         if clear_saved() {
            toast("Saved history cleared");
         }
      } else if key == "openLogs" {
         extras::open_logs().await;
      } else if key == "openStyle" {
         look::open();
      }
   }

   async fn ui_event(
      tag: Hook,
      event: exports::velacord::plugin::ui_handler::Event,
      _place: velacord::plugin::types::Place,
   ) {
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

   async fn command(
      _tag: Hook,
      _args: String,
      _place: velacord::plugin::types::Place,
   ) -> velacord::plugin::commands::Outcome {
      extras::open_logs().await;
      velacord::plugin::commands::Outcome::None
   }

   fn menu_children(
      _tag: Hook,
      target: velacord::plugin::ui::MenuTarget,
      id: u64,
   ) -> Vec<Choice> {
      extras::menu_children(target, id)
   }

   async fn menu_action(
      _tag: Hook,
      child: Option<u32>,
      target: velacord::plugin::ui::MenuTarget,
      id: u64,
   ) {
      extras::menu_action(child, target, id).await;
   }

   fn action_visible(tag: Hook, message: &Message) -> bool {
      let shown: fn(&Entry) -> bool = match tag {
         Hook::EditHistory => |entry| !entry.changes.is_empty(),
         Hook::RemoveDeleted => |entry| entry.deleted_at.is_some(),
         Hook::ClearLogs | Hook::StyleMenu => has_history,
         _ => return false,
      };
      read_account();
      let options = Options::load();
      message.id().is_some_and(|id| {
         STATE.with_borrow(|state| {
            state
               .seen
               .get(&id)
               .is_some_and(|entry| shown(entry) && !excluded_entry(&options, entry, state.account))
         })
      })
   }

   async fn message_action(tag: Hook, _child: Option<u32>, message: &Message) {
      match tag {
         Hook::EditHistory => {
            if let Some(id) = message.id() {
               versions::open(id).await;
            }
         },
         Hook::StyleMenu => look::open(),
         Hook::RemoveDeleted => {
            if let Some(id) = message.id() {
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
      let skips = |options: &Options, author, channel, guild, bot| excluded(options, author, channel, guild, bot);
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
