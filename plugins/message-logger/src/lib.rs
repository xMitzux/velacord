mod extras;
mod look;
mod markup;
mod versions;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   discord::{
      Endpoint,
      Method,
      Pattern,
      Request as DiscordRequest,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::{
      Body,
      Message,
      MessageFlags,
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
      now,
      running_on,
      sleep,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
      set_raw_json,
   },
   settings::{
      Kind,
      Select,
      Spec,
      SwitchSpec,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Platform,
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
   MEDIA_HIDDEN,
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
      description = "Leave attachments an edit took off the message in place",
      default = true
   )]
   keep_attachments:     bool,
   #[setting(
      key = "ignoreBots",
      title = "Ignore bots",
      description = "Skip messages sent by bots",
      default = true
   )]
   ignore_bots:          bool,
   #[setting(
      key = "ignoreSelf",
      title = "Ignore my messages",
      description = "Skip edits and deletes of messages you sent",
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
      description = "Save deleted messages and edit history on this device. Turning it off erases \
                     what was saved",
      default = false
   )]
   keep_across_restarts: bool,
   #[setting(
      key = "daysToKeep",
      title = "Days to keep saved history",
      description = "0 keeps it until newer history pushes it out",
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

const LIMIT: usize = 8192;
const CHANGES_LIMIT: usize = 50;
const RESTORE_DELAY_MS: u32 = 300;
const CACHE_WAIT_MS: u64 = 2_000;
const SAVED: &str = "history:";
const SAVED_LIMIT: usize = 512;
const SAVED_CHARS: usize = 1_000_000;
const DAY: u64 = 86_400_000;

#[derive(Clone, Debug, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct AttachmentData {
   id:       u64,
   filename: String,
}

#[derive(Clone, Debug, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Change {
   text:    String,
   removed: bool,
   at:      u64,
   #[json(default)]
   since:   Option<u64>,
}

#[derive(Clone, Debug, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   #[json(default)]
   content:     String,
   #[json(default)]
   attachments: Vec<AttachmentData>,
   #[json(default)]
   changes:     Vec<Change>,
   deleted_at:  Option<u64>,
   channel:     Option<u64>,
   guild:       Option<u64>,
   author:      Option<u64>,
   #[json(default)]
   bot:         Option<bool>,
   message:     Option<String>,
}

#[derive(Clone, Debug, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct SavedRow {
   id:          u64,
   content:     String,
   attachments: Vec<AttachmentData>,
   changes:     Vec<Change>,
   deleted_at:  Option<u64>,
   channel:     Option<u64>,
   guild:       Option<u64>,
   author:      Option<u64>,
   #[json(default)]
   bot:         Option<bool>,
   message:     Option<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::new());
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static INTERCEPTORS: RefCell<Vec<velacord::plugin::discord::Interceptor>> = const { RefCell::new(Vec::new()) };
   static HISTORY: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static DELETED: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static DELETED_TEXT: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static MENU: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
   static NAMES: RefCell<Names> = RefCell::new(Names::default());
   static HOST_MARKUP: Flag<bool> = const { Flag::new(false) };
   static SHOWN_ABOVE: Flag<bool> = const { Flag::new(false) };
}

const MARKUP: &str = "message-content-markup";
const PRIORITY: i32 = 1;

#[derive(Default)]
struct Names {
   users:    HashMap<u64, String>,
   nicks:    HashMap<(u64, u64), String>,
   channels: HashMap<u64, String>,
   roles:    HashMap<u64, String>,
   asked:    HashSet<(u64, markup::Mention)>,
}

const NAMES_LIMIT: usize = 4096;

impl Names {
   fn len(&self) -> usize {
      self.users.len() + self.nicks.len() + self.channels.len() + self.roles.len()
   }
}

struct InGuild<'a> {
   names: &'a Names,
   guild: Option<u64>,
}

impl markup::Names for InGuild<'_> {
   fn user(&self, id: u64) -> Option<&str> {
      self
         .guild
         .and_then(|guild| self.names.nicks.get(&(guild, id)))
         .or_else(|| self.names.users.get(&id))
         .map(String::as_str)
   }

   fn channel(&self, id: u64) -> Option<&str> {
      self.names.channels.get(&id).map(String::as_str)
   }

   fn role(&self, id: u64) -> Option<&str> {
      self.names.roles.get(&id).map(String::as_str)
   }
}

struct State {
   seen:    HashMap<u64, Entry>,
   account: Option<u64>,
}

impl State {
   fn slot(&mut self, id: u64) -> &mut Entry {
      if !self.seen.contains_key(&id) && self.seen.len() >= LIMIT {
         self.evict();
      }
      self.seen.entry(id).or_default()
   }

   fn evict(&mut self) {
      let mut ids = self
         .seen
         .iter()
         .map(|(id, entry)| (has_history(entry), *id))
         .collect::<Vec<_>>();
      ids.sort_unstable();
      for (_, id) in ids.into_iter().take(LIMIT / 8) {
         self.seen.remove(&id);
      }
   }

   fn new() -> State {
      State {
         seen:    HashMap::new(),
         account: None,
      }
   }
}

fn excluded_id(list: &str, id: Option<u64>) -> bool {
   id.is_some_and(|id| {
      let id = id.to_string();
      list.split(|c: char| c == ',' || c.is_ascii_whitespace())
         .any(|value| value == id)
   })
}

fn desktop() -> bool {
   matches!(
      running_on(),
      Platform::Windows | Platform::Linux | Platform::Macos
   )
}

fn excluded(
   options: &Options,
   author: Option<u64>,
   channel: Option<u64>,
   guild: Option<u64>,
   bot: Option<bool>,
) -> bool {
   (options.ignore_bots && bot == Some(true))
      || excluded_id(&options.ignore_users, author)
      || excluded_id(&options.ignore_channels, channel)
      || excluded_id(&options.ignore_guilds, guild)
      || extras::menu_ignored(author, channel, guild)
}

fn redraw_all() {
   for decorator in [&HISTORY, &DELETED, &DELETED_TEXT] {
      decorator.with_borrow(|decorator| {
         if let Some(decorator) = decorator.as_ref() {
            decorator.invalidate(None);
         }
      });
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

fn ignored(options: &Options, message: &Message) -> bool {
   let author = message.author();
   message.flags().contains(MessageFlags::EPHEMERAL)
      || excluded(
         options,
         author.as_ref().and_then(|author| author.id()),
         message.channel(),
         message.guild(),
         Some(author.is_some_and(|author| author.bot())),
      )
}

fn own(options: &Options, author: Option<u64>, account: Option<u64>) -> bool {
   options.ignore_self
      && !matches!((author, account), (Some(author), Some(account)) if author != account)
}

async fn channel_guild(channel: u64) -> Option<Option<u64>> {
   let rows = sql(
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{channel:020}")],
   )
   .await
   .inspect_err(|err| write(Level::Warn, &format!("reading channel {channel}: {err:?}")))
   .ok()?;
   let Cell::Text(key) = rows.rows.first()?.first()? else {
      return None;
   };
   let (guild, _) = key.split_once(':')?;
   let guild = guild.parse().ok()?;
   Some((guild != 0).then_some(guild))
}

const UNUSED_FIELDS: [&str; 10] = [
   "member",
   "reactions",
   "interaction",
   "interaction_metadata",
   "components",
   "resolved",
   "thread",
   "application",
   "activity",
   "call",
];

const UNUSED_AUTHOR_FIELDS: [&str; 5] = [
   "avatar_decoration_data",
   "collectibles",
   "clan",
   "primary_guild",
   "display_name_styles",
];

fn slim_json(message: &Message, previous: Option<&str>) -> Option<String> {
   use velacord::plugin::json::Value;

   let json = message.json();
   let media_hidden = json.get(MEDIA_HIDDEN).is_some();
   let copy = if let Some(copy) = previous.and_then(Value::parse) {
      for (key, value) in json.entries() {
         if media_hidden && ["attachments", "embeds", MEDIA_HIDDEN].contains(&key.as_str()) {
            continue;
         }
         copy.set(&key, &value.to_text());
      }
      copy
   } else {
      Value::parse(&json.to_text())?
   };
   copy.get("timestamp")?.text()?;
   copy.get("author")?.get("id")?.unsigned()?;
   let unused = UNUSED_FIELDS
      .iter()
      .chain(&UNUSED_AUTHOR_FIELDS)
      .map(|&key| key.to_owned())
      .collect::<Vec<_>>();
   copy.remove_deep(&unused, None);
   Some(copy.to_text())
}

fn edited_timestamp(snapshot: &str) -> Option<String> {
   let ts = velacord::plugin::json::Value::parse(snapshot)?
      .get("edited_timestamp")?
      .text()?;
   if let Some(base) = ts.strip_suffix('Z') {
      Some(format!("{base}+00:00"))
   } else {
      Some(ts)
   }
}

fn remember(message: &Message) -> bool {
   let (Some(id), Some(content), Some(snapshot)) =
      (message.id(), message.content(), slim_json(message, None))
   else {
      return false;
   };
   let user = message.author();
   let author = user.as_ref().and_then(|author| author.id());
   let options = Options::load();
   STATE.with_borrow_mut(|state| {
      if own(&options, author, state.account) {
         return false;
      }
      let entry = state.slot(id);
      if let Some(existing) = entry.message.as_deref()
         && (existing == snapshot || edited_timestamp(existing) > edited_timestamp(&snapshot))
      {
         return false;
      }
      entry.content = content;
      entry.attachments = message
         .attachments()
         .iter()
         .filter_map(|attachment| {
            Some(AttachmentData {
               id:       attachment.id()?,
               filename: attachment.filename().unwrap_or_default(),
            })
         })
         .collect();
      entry.channel = message.channel().or(entry.channel);
      entry.guild = message.guild().or(entry.guild);
      entry.author = author.or(entry.author);
      if let Some(user) = user {
         entry.bot = Some(user.bot());
      }
      entry.message = Some(snapshot);
      has_history(entry)
   })
}

fn last_at(entry: &Entry) -> u64 {
   let mut at = entry.deleted_at.unwrap_or(0);
   for change in &entry.changes {
      at = at.max(change.at);
   }
   at
}

fn has_history(entry: &Entry) -> bool {
   entry.deleted_at.is_some() || !entry.changes.is_empty()
}

fn save() {
   read_account();
   let Some(account) = STATE.with_borrow(|state| state.account) else {
      return;
   };
   let options = Options::load();
   if !options.keep_across_restarts {
      return;
   }
   let oldest_kept = cutoff(&options);
   let mut rows = STATE.with_borrow(|state| {
      let mut rows = state
         .seen
         .iter()
         .filter(|(_, entry)| {
            has_history(entry) && last_at(entry) >= oldest_kept && !excluded_entry(&options, entry, state.account)
         })
         .map(|(id, entry)| {
            SavedRow {
               id:          id.to_owned(),
               content:     entry.content.clone(),
               attachments: entry.attachments.clone(),
               changes:     entry.changes.clone(),
               deleted_at:  entry.deleted_at,
               channel:     entry.channel,
               guild:       entry.guild,
               author:      entry.author,
               bot:         entry.bot,
               message:     entry.message.clone(),
            }
         })
         .collect::<Vec<_>>();
      rows.sort_by_key(last_at_row);
      if rows.len() > SAVED_LIMIT {
         rows = rows.split_off(rows.len() - SAVED_LIMIT);
      }
      rows
   });
   while !rows.is_empty() && rows.to_json().len() > SAVED_CHARS {
      let drop = rows.len().div_ceil(8);
      rows.drain(..drop);
   }
   let key = format!("{SAVED}{account}");
   if rows.is_empty() {
      storage::delete(&key);
      return;
   }
   if let Err(err) = storage::set(&key, &rows.to_json()) {
      write(Level::Warn, &format!("saving history: {err}"));
   }
}

fn last_at_row(row: &SavedRow) -> u64 {
   let mut at = row.deleted_at.unwrap_or(0);
   for change in &row.changes {
      at = at.max(change.at);
   }
   at
}

fn erase() {
   for key in storage::keys() {
      if key.starts_with(SAVED) {
         storage::delete(&key);
      }
   }
}

fn cutoff(options: &Options) -> u64 {
   let days = if options.days_to_keep.is_finite() {
      options.days_to_keep.max(0.0).floor() as u64
   } else {
      30
   };
   if days > 0 {
      now().saturating_sub(days * DAY)
   } else {
      0
   }
}

fn bind(id: Option<u64>) {
   let Some(id) = id else {
      return;
   };
   if STATE.with_borrow_mut(|state| state.account.replace(id)) == Some(id) {
      return;
   }
   let options = Options::load();
   if !options.keep_across_restarts {
      return;
   }
   let key = format!("{SAVED}{id}");
   let Some(text) = storage::get(&key) else {
      return;
   };
   let Some(rows) = Vec::<SavedRow>::parse(&text) else {
      return;
   };
   let oldest_kept = cutoff(&options);
   STATE.with_borrow_mut(|state| {
      for row in rows {
         if state.seen.contains_key(&row.id) || last_at_row(&row) < oldest_kept {
            continue;
         }
         if !row.changes.iter().all(|change| change.at > 0) {
            continue;
         }
         let snapshot = row.message.as_deref().and_then(velacord::plugin::json::Value::parse);
         let bot = row.bot.or_else(|| {
            let author = snapshot.as_ref()?.get("author")?;
            author.get("id")?.unsigned()?;
            Some(author.get("bot").and_then(|flag| flag.boolean()).unwrap_or(false))
         });
         if excluded(&options, row.author, row.channel, row.guild, bot) {
            continue;
         }
         let message = row.message.filter(|_| {
            snapshot.is_some_and(|value| {
               value.get("id").and_then(|id| id.unsigned()) == Some(row.id)
                  && value.get("timestamp").and_then(|value| value.text()).is_some()
                  && value.get("author").and_then(|author| author.get("id"))
                     .and_then(|id| id.unsigned()) == row.author
                  && row.author.is_some()
            })
         });
         state.seen.insert(row.id, Entry {
            content: row.content,
            attachments: row.attachments,
            changes: row.changes,
            deleted_at: row.deleted_at,
            channel: row.channel,
            guild: row.guild,
            author: row.author,
            bot,
            message,
         });
      }
   });
}

fn read_account() {
   bind(current_user());
}

fn ensure_account() {
   if STATE.with_borrow(|state| state.account.is_none()) {
      read_account();
   }
}

fn clock(at: u64) -> String {
   let secs = at / 1000;
   let hour = (secs / 3600) % 24;
   let minute = (secs / 60) % 60;
   format!("{hour:02}:{minute:02}")
}

fn escape(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   for c in text.chars() {
      if "\\*_~|`<>[]#-:@".contains(c) {
         out.push('\\');
      }
      out.push(c);
   }
   out
}

fn after(text: &str, note: &str) -> String {
   let last = text.lines().last().unwrap_or_default().trim();
   if last.starts_with('#') || last.starts_with("-# ") || last.ends_with("```") {
      format!("{text}\n{note}")
   } else {
      format!("{text} · {note}")
   }
}

fn history_markup(entry: &Entry) -> String {
   entry
      .changes
      .iter()
      .map(|change| {
         let at = change.at / 1000;
         if change.removed {
            format!("Removed {} · <t:{at}:t>", escape(&change.text))
         } else if change.text.trim().is_empty() {
            format!("(empty) · edited <t:{at}:t>")
         } else {
            after(&change.text, &format!("edited <t:{at}:t>"))
         }
      })
      .collect::<Vec<_>>()
      .join("\n")
}

fn history_text(entry: &Entry, names: &impl markup::Names) -> String {
   let at = now();
   entry
      .changes
      .iter()
      .map(|change| {
         if change.removed {
            format!("Removed {} · {}", change.text, clock(change.at))
         } else {
            let text = markup::plain(&change.text, names, at);
            format!(
               "{} · edited {}",
               if text.trim().is_empty() {
                  "(empty)"
               } else {
                  &text
               },
               clock(change.at)
            )
         }
      })
      .collect::<Vec<_>>()
      .join("\n")
}

fn mark_deleted(id: u64, channel: Option<u64>, guild: Option<u64>) -> bool {
   let options = Options::load();
   let marked = STATE.with_borrow_mut(|state| {
      let (author, bot, channel, guild, copy) = match state.seen.get(&id) {
         Some(entry) => {
            (
               entry.author,
               entry.bot,
               channel.or(entry.channel),
               guild.or(entry.guild),
               entry.message.is_some() && entry.author.is_some(),
            )
         },
         None => (None, None, channel, guild, false),
      };
      let skipped = if copy {
         own(&options, author, state.account) || excluded(&options, author, channel, guild, bot)
      } else {
         excluded(&options, None, channel, guild, None)
      };
      if skipped {
         return None;
      }
      let entry = state.slot(id);
      entry.channel = channel;
      entry.guild = guild;
      entry.deleted_at.get_or_insert_with(now);
      Some((!entry.changes.is_empty(), copy))
   });
   let Some((history, copy)) = marked else {
      return false;
   };
   for decorator in [&DELETED, &DELETED_TEXT] {
      decorator.with_borrow(|decorator| {
         if let Some(decorator) = decorator.as_ref() {
            decorator.invalidate(Some(id));
         }
      });
   }
   if history {
      HISTORY.with_borrow(|decorator| {
         if let Some(decorator) = decorator.as_ref() {
            decorator.invalidate(Some(id));
         }
      });
   }
   if !copy {
      defer(Hook::Fill.into(), id);
   }
   true
}

async fn cached(id: u64, channel: Option<u64>) -> Option<Entry> {
   let mut lookups = Vec::new();
   if let Some(channel) = channel {
      lookups.push((
         "SELECT CAST(v AS TEXT) FROM messages WHERE k = ? LIMIT 1",
         format!("{channel:020}:{id:020}"),
      ));
   }
   lookups.push((
      "SELECT CAST(v AS TEXT) FROM messages WHERE k LIKE ? LIMIT 1",
      format!("%{id:020}"),
   ));
   for (query, key) in lookups {
      let rows = sql(query.to_owned(), vec![key])
         .await
         .inspect_err(|err| write(Level::Warn, &format!("reading message {id}: {err:?}")))
         .ok()?;
      if let Some(entry) = rows
         .rows
         .first()
         .and_then(|row| cell_text(row.first()))
         .and_then(|text| entry_from_json(id, &text))
      {
         return Some(entry);
      }
   }
   None
}

fn entry_from_json(id: u64, text: &str) -> Option<Entry> {
   let copy = velacord::plugin::json::Value::parse(text)?;
   if copy.get("id")?.unsigned()? != id {
      return None;
   }
   copy.get("timestamp")?.text()?;
   let author = copy.get("author")?;
   let attachments = copy
      .get("attachments")
      .map(|attachments| attachments.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|attachment| {
         Some(AttachmentData {
            id:       attachment.get("id")?.unsigned()?,
            filename: attachment
               .get("filename")
               .and_then(|name| name.text())
               .unwrap_or_default(),
         })
      })
      .collect();
   let unused = UNUSED_FIELDS
      .iter()
      .chain(&UNUSED_AUTHOR_FIELDS)
      .map(|&key| key.to_owned())
      .collect::<Vec<_>>();
   let entry = Entry {
      content: copy
         .get("content")
         .and_then(|content| content.text())
         .unwrap_or_default(),
      attachments,
      changes: Vec::new(),
      deleted_at: None,
      channel: copy.get("channel_id").and_then(|id| id.unsigned()),
      guild: copy.get("guild_id").and_then(|id| id.unsigned()),
      author: Some(author.get("id")?.unsigned()?),
      bot: Some(
         author
            .get("bot")
            .and_then(|bot| bot.boolean())
            .unwrap_or(false),
      ),
      message: None,
   };
   copy.remove_deep(&unused, None);
   Some(Entry {
      message: Some(copy.to_text()),
      ..entry
   })
}

async fn fill(id: u64, channel: Option<u64>) -> bool {
   if STATE.with_borrow(|state| {
      state
         .seen
         .get(&id)
         .is_some_and(|entry| entry.message.is_some())
   }) {
      return true;
   }
   let Some(found) = cached(id, channel).await else {
      return false;
   };
   STATE.with_borrow_mut(|state| {
      let entry = state.slot(id);
      if entry.message.is_some() {
         return;
      }
      entry.content = found.content;
      entry.attachments = found.attachments;
      entry.channel = entry.channel.or(found.channel);
      entry.guild = entry.guild.or(found.guild);
      entry.author = found.author;
      entry.bot = found.bot;
      entry.message = found.message;
   });
   true
}

async fn fill_deleted(id: u64) {
   let Some(channel) = STATE.with_borrow(|state| {
      state
         .seen
         .get(&id)
         .filter(|entry| entry.deleted_at.is_some())
         .map(|entry| entry.channel)
   }) else {
      return;
   };
   let filled = fill(id, channel).await;
   let options = Options::load();
   let kept = STATE.with_borrow(|state| {
      state.seen.get(&id).is_some_and(|entry| {
         entry.deleted_at.is_some() && !excluded_entry(&options, entry, state.account)
      })
   });
   if !kept || (!filled && (!desktop() || options.ignore_self)) {
      forget(id);
   } else {
      redraw(id);
   }
   save();
}

fn unmark_deleted(id: u64) {
   let unmarked = STATE.with_borrow_mut(|state| {
      state
         .seen
         .get_mut(&id)
         .is_some_and(|entry| entry.deleted_at.take().is_some())
   });
   if !unmarked {
      return;
   }
   redraw(id);
   save();
}

fn redraw(id: u64) {
   for decorator in [&HISTORY, &DELETED, &DELETED_TEXT] {
      decorator.with_borrow(|decorator| {
         if let Some(decorator) = decorator.as_ref() {
            decorator.invalidate(Some(id));
         }
      });
   }
}

fn take_down(id: u64, channel: Option<u64>, guild: Option<u64>) -> bool {
   let Some(channel) = channel else {
      return false;
   };
   let guild = guild.map_or_else(String::new, |guild| format!(r#","guild_id":"{guild}""#));
   let delete = format!(r#"{{"id":"{id}","channel_id":"{channel}"{guild}}}"#);
   let queued = enqueue(Event::MessageDelete.name(), &delete).is_ok();
   if !queued {
      write(Level::Warn, "Could not take down a kept message");
   }
   queued
}

enum Forgotten {
   Nothing,
   Live,
   Deleted {
      channel: Option<u64>,
      guild:   Option<u64>,
   },
}

fn forget(id: u64) -> Forgotten {
   let forgotten = STATE.with_borrow_mut(|state| {
      let Some(entry) = state.seen.get_mut(&id).filter(|entry| has_history(entry)) else {
         return Forgotten::Nothing;
      };
      if entry.deleted_at.is_none() {
         entry.changes.clear();
         return Forgotten::Live;
      }
      let (channel, guild) = (entry.channel, entry.guild);
      state.seen.remove(&id);
      Forgotten::Deleted { channel, guild }
   });
   match forgotten {
      Forgotten::Nothing => {},
      Forgotten::Live => redraw(id),
      Forgotten::Deleted { channel, guild } => {
         if !take_down(id, channel, guild) {
            redraw(id);
         }
      },
   }
   forgotten
}

fn remove(id: u64) {
   if !matches!(forget(id), Forgotten::Nothing) {
      save();
   }
}

fn clear_saved() {
   let ids = STATE.with_borrow(|state| {
      state
         .seen
         .iter()
         .filter(|(_, entry)| has_history(entry))
         .map(|(id, _)| *id)
         .collect::<Vec<_>>()
   });
   for id in ids {
      forget(id);
   }
   let current = STATE
      .with_borrow(|state| state.account)
      .map(|account| format!("{SAVED}{account}"));
   for key in storage::keys() {
      if key.starts_with(SAVED) && current.as_ref() != Some(&key) {
         storage::delete(&key);
      }
   }
   if let Some(key) = current
      && let Err(err) = storage::set(&key, "[]")
   {
      write(Level::Warn, &format!("clearing history: {err}"));
      toast("Couldn't clear the saved history");
   }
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
      forget(id);
   }
   save();
   let current = STATE
      .with_borrow(|state| state.account)
      .map(|account| format!("{SAVED}{account}"));
   for key in storage::keys() {
      if !key.starts_with(SAVED) || current.as_ref() == Some(&key) {
         continue;
      }
      let Some(mut rows) = storage::get(&key).and_then(|text| Vec::<SavedRow>::parse(&text)) else {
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
   clear_saved();
   toast("Message logs cleared");
   true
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

fn query_pairs(request: &DiscordRequest) -> Vec<(String, String)> {
   request.query.clone()
}

fn deleted_in(
   channel_id: u64,
   page: &[velacord::plugin::json::Value],
   query: &[(String, String)],
) -> Vec<velacord::plugin::json::Value> {
   let options = Options::load();
   if !options.keep_deleted {
      return Vec::new();
   }
   let limit = query
      .iter()
      .find(|(key, _)| key == "limit")
      .and_then(|(_, value)| value.parse::<usize>().ok())
      .unwrap_or(50);
   let full = page.len() >= limit;
   let span = page
      .iter()
      .filter_map(|message| message.get("id").and_then(|id| id.unsigned()))
      .collect::<Vec<_>>();
   let oldest = span.iter().copied().min();
   let newest = span.iter().copied().max();
   let before = query
      .iter()
      .find(|(key, _)| key == "before")
      .map(|(_, value)| value.clone());
   let after = query
      .iter()
      .find(|(key, _)| key == "after")
      .map(|(_, value)| value.clone());
   let around = query
      .iter()
      .find(|(key, _)| key == "around")
      .map(|(_, value)| value.clone());
   let mut low = if full { oldest } else { None };
   let mut high: Option<u64> = None;
   if let Some(after) = after {
      if let Ok(after) = after.parse::<u64>() {
         low = Some(after);
         high = if full { newest } else { None };
      }
   } else if let Some(before) = before {
      if let Ok(before) = before.parse::<u64>() {
         high = Some(before);
      }
   } else if around.is_some() {
      low = oldest;
      high = newest;
   }
   let shown = page
      .iter()
      .filter_map(|message| message.get("id").and_then(|id| id.unsigned()))
      .collect::<HashSet<_>>();
   STATE.with_borrow(|state| {
      state
         .seen
         .iter()
         .filter(|(id, entry)| {
            if entry.deleted_at.is_none() {
               return false;
            }
            if entry.channel != Some(channel_id) || excluded_entry(&options, entry, state.account) {
               return false;
            }
            if shown.contains(id) {
               return false;
            }
            let at = **id;
            low.is_none_or(|low| at > low) && high.is_none_or(|high| at < high)
         })
         .filter_map(|(_, entry)| {
            entry
               .message
               .clone()
               .and_then(|text| velacord::plugin::json::Value::parse(&text))
         })
         .collect()
   })
}

fn newest_first(
   a: &velacord::plugin::json::Value,
   b: &velacord::plugin::json::Value,
) -> std::cmp::Ordering {
   let a_id = a.get("id").and_then(|id| id.unsigned()).unwrap_or(0);
   let b_id = b.get("id").and_then(|id| id.unsigned()).unwrap_or(0);
   b_id.cmp(&a_id)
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
      let options = Options::load();
      if !options.keep_across_restarts {
         erase();
      }

      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Create.into(), Event::MessageCreate.name(), all)?,
         intercept(Hook::Update.into(), Event::MessageUpdate.name(), all)?,
         intercept(Hook::Delete.into(), Event::MessageDelete.name(), all)?,
         intercept(Hook::Bulk.into(), Event::MessageDeleteBulk.name(), all)?,
         subscribe(Hook::Ready.into(), Event::Ready.name(), all)?,
         subscribe(Hook::Channels.into(), Event::ChannelCreate.name(), all)?,
      ];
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

      let messages_get = intercept_responses(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      let delete_confirm = intercept_responses(Hook::DeleteConfirm.into(), &Route {
         method:   Some(Method::Delete),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/channels/".to_owned(),
            suffix: None,
         }),
      });
      INTERCEPTORS.set(vec![messages_get, delete_confirm]);
      HOOKS.set(hooks);

      define_settings();
      extras::start();
      read_account();
      defer(Hook::Dms.into(), 0);
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> exports::velacord::plugin::rewrite_handler::Verdict {
      use exports::velacord::plugin::rewrite_handler::Verdict;
      ensure_account();
      match tag {
         Hook::Create => {
            let Some(message) = payload.message() else {
               return Verdict::Keep;
            };
            if !ignored(&Options::load(), &message) {
               remember(&message);
            }
            Verdict::Keep
         },
         Hook::Update => {
            let Some(message) = payload.message() else {
               return Verdict::Keep;
            };
            let Some(id) = message.id() else {
               return Verdict::Keep;
            };
            let Some(channel) = message.channel() else {
               return Verdict::Keep;
            };
            let Some(content) = message.content() else {
               return Verdict::Keep;
            };
            let options = Options::load();
            if ignored(&options, &message) {
               return Verdict::Keep;
            }
            let author = message.author().and_then(|author| author.id());
            let Some((old, author)) = STATE.with_borrow(|state| {
               let old = state.seen.get(&id);
               let author = author.or_else(|| old.and_then(|entry| entry.author));
               (!own(&options, author, state.account)).then(|| (old.cloned(), author))
            }) else {
               return Verdict::Keep;
            };
            if old.as_ref().is_some_and(|entry| {
               excluded(&options, entry.author, entry.channel, entry.guild, entry.bot)
            }) {
               return Verdict::Keep;
            }
            let at = now();
            let mut removed = Vec::new();
            let media_hidden = payload.json().get(MEDIA_HIDDEN).is_some();
            if let Some(old) = &old
               && !media_hidden
            {
               let kept = message
                  .attachments()
                  .iter()
                  .filter_map(|attachment| attachment.id())
                  .collect::<HashSet<_>>();
               for attachment in &old.attachments {
                  if !kept.contains(&attachment.id) {
                     removed.push(attachment.clone());
                  }
               }
            }
            let mut changes = old
               .as_ref()
               .map(|entry| entry.changes.clone())
               .unwrap_or_default();
            let known = changes.len();
            if let Some(old) = &old
               && old.content != content
            {
               changes.push(Change {
                  text: old.content.clone(),
                  removed: false,
                  at,
                  since: old
                     .message
                     .as_deref()
                     .and_then(|snapshot| versions::written_at(id, snapshot)),
               });
            }
            let keep_attachments = Options::load().keep_attachments;
            if !removed.is_empty() && keep_attachments {
               let original = old
                  .as_ref()
                  .and_then(|entry| entry.message.as_deref())
                  .and_then(velacord::plugin::json::Value::parse)
                  .and_then(|value| value.get("attachments"))
                  .map(|value| value.items())
                  .unwrap_or_default();
               let value = payload.json();
               let mut attachments = value
                  .get("attachments")
                  .map(|value| value.items())
                  .unwrap_or_default();
               attachments.extend(original.into_iter().filter(|attachment| {
                  attachment
                     .get("id")
                     .and_then(|id| id.unsigned())
                     .is_some_and(|id| removed.iter().any(|gone| gone.id == id))
               }));
               value.set("attachments", &attachments.to_json());
               let _ = set_raw_json(payload, &value.to_text());
               changes.push(Change {
                  text: removed
                     .iter()
                     .map(|attachment| attachment.filename.clone())
                     .collect::<Vec<_>>()
                     .join(", "),
                  removed: true,
                  at,
                  since: None,
               });
            }
            let changed = changes.len() != known;
            if changes.len() > CHANGES_LIMIT {
               changes.drain(..changes.len() - CHANGES_LIMIT);
            }
            STATE.with_borrow_mut(|state| {
               let entry = state.slot(id);
               entry.content = content;
               if !media_hidden {
                  entry.attachments = message
                     .attachments()
                     .iter()
                     .filter_map(|attachment| {
                        Some(AttachmentData {
                           id:       attachment.id()?,
                           filename: attachment.filename().unwrap_or_default(),
                        })
                     })
                     .collect();
               }
               entry.channel = Some(channel);
               entry.guild = message.guild().or(entry.guild);
               entry.author = author;
               if let Some(author) = message.author() {
                  entry.bot = Some(entry.bot.unwrap_or(false) || author.bot());
               }
               entry.message = slim_json(&message, entry.message.as_deref());
               entry.changes = changes.clone();
            });
            if old.is_some() {
               HISTORY.with_borrow(|decorator| {
                  if let Some(decorator) = decorator.as_ref() {
                     decorator.invalidate(Some(id));
                  }
               });
            }
            if changed {
               save();
            }
            Verdict::Keep
         },
         Hook::Delete => {
            let Some(id) = payload.id() else {
               return Verdict::Keep;
            };
            extras::watch_delete(id);
            if !Options::load().keep_deleted {
               return Verdict::Keep;
            }
            if mark_deleted(id, payload.channel(), payload.guild()) {
               save();
               Verdict::Drop
            } else {
               Verdict::Keep
            }
         },
         Hook::Bulk => {
            let bulk = payload.json();
            for id in bulk
               .get("ids")
               .map(|ids| ids.items())
               .unwrap_or_default()
               .iter()
               .filter_map(|id| id.unsigned())
            {
               extras::watch_delete(id);
            }
            if !Options::load().keep_deleted {
               return Verdict::Keep;
            }
            let ids = bulk
               .get("ids")
               .map(|ids| ids.items())
               .unwrap_or_default()
               .iter()
               .filter_map(|id| id.unsigned())
               .collect::<Vec<_>>();
            let channel = bulk.get("channel_id").and_then(|id| id.unsigned());
            let guild = bulk.get("guild_id").and_then(|id| id.unsigned());
            let mut remaining = Vec::new();
            let mut marked = 0;
            for id in ids {
               if mark_deleted(id, channel, guild) {
                  marked += 1;
               } else {
                  remaining.push(id);
               }
            }
            if marked > 0 {
               save();
            }
            if remaining.is_empty() {
               return Verdict::Drop;
            }
            if marked > 0 {
               bulk.set("ids", &remaining.to_json());
               let _ = set_raw_json(payload, &bulk.to_text());
            }
            Verdict::Keep
         },
         _ => Verdict::Keep,
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Ready => {
            read_account();
            defer(Hook::Dms.into(), CACHE_WAIT_MS);
         },
         Hook::Channels if payload.json().get("guild_id").is_none() => defer(Hook::Dms.into(), CACHE_WAIT_MS),
         _ => {},
      }
   }

   fn render(tag: Hook, id: Snowflake) -> Option<Rendered> {
      bind(current_user());
      let options = Options::load();
      let entry = STATE.with_borrow(|state| {
         state
            .seen
            .get(&id)
            .filter(|entry| !excluded_entry(&options, entry, state.account))
            .cloned()
      })?;
      match tag {
         Hook::History => {
            if !options.keep_edits || entry.changes.is_empty() {
               return None;
            }
            let color = if entry.deleted_at.is_some() {
               Some(look::deleted_color(&options))
            } else {
               look::edited_color(&options)
            };
            if HOST_MARKUP.get() {
               return Some(Rendered {
                  pieces: vec![Piece {
                     text: history_markup(&entry),
                     color,
                     icons: Vec::new(),
                  }],
                  tint: None,
               });
            }
            let guild = entry.guild;
            let (text, missing) = NAMES.with_borrow_mut(|names| {
               let mut missing = false;
               for mention in history_mentions(&entry) {
                  missing |= names.asked.insert((guild.unwrap_or(0), mention));
               }
               (history_text(&entry, &InGuild { names, guild }), missing)
            });
            if missing {
               defer(Hook::Names.into(), id);
            }
            Some(Rendered {
               pieces: vec![Piece {
                  text,
                  color,
                  icons: Vec::new(),
               }],
               tint:   None,
            })
         },
         Hook::DeletedText => {
            entry.deleted_at?;
            (look::look(&options) == Look::Text).then(|| {
               Rendered {
                  pieces: Vec::new(),
                  tint:   Some(look::deleted_color(&options)),
               }
            })
         },
         Hook::Deleted => {
            let at = entry.deleted_at?;
            let color = look::deleted_color(&options);
            let style = look::look(&options);
            let tint = (style == Look::Background).then_some(color);
            if !look::shows_time(options.deleted_time, style, !entry.content.trim().is_empty()) {
               return tint.map(|tint| {
                  Rendered {
                     pieces: Vec::new(),
                     tint:   Some(tint),
                  }
               });
            }
            Some(Rendered {
               pieces: vec![Piece {
                  text:  if HOST_MARKUP.get() {
                     format!("Deleted · <t:{}:t>", at / 1000)
                  } else {
                     format!("Deleted · {}", clock(at))
                  },
                  color: Some(color),
                  icons: Vec::new(),
               }],
               tint,
            })
         },
         _ => None,
      }
   }

   async fn discord_rewrite_response(
      tag: Hook,
      request: DiscordRequest,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      ensure_account();
      match tag {
         Hook::MessagesGet => {
            if !(200..300).contains(&status) {
               return None;
            }
            let text = body.text()?;
            let list = velacord::plugin::json::Value::parse(&text)?;
            if list.kind() != velacord::plugin::json::Kind::Array {
               return None;
            }
            let options = Options::load();
            let mut refreshed = false;
            for message in body.messages() {
               if !ignored(&options, &message) {
                  refreshed |= remember(&message);
               }
            }
            if refreshed {
               save();
            }
            let page = list.items();
            if page.iter().any(|item| {
               item.get("id").and_then(|id| id.unsigned()).is_none()
                  || item.get("content").and_then(|content| content.text()).is_none()
            }) {
               return None;
            }
            let channel_id = request.channel.or_else(|| {
               request
                  .path
                  .split('?')
                  .next()
                  .and_then(|path| path.split('/').nth(2))
                  .and_then(|text| text.parse::<u64>().ok())
            })?;
            let kept = deleted_in(channel_id, &page, &query_pairs(&request));
            if kept.is_empty() {
               return None;
            }
            let mut merged = page;
            merged.extend(kept);
            merged.sort_by(newest_first);
            Some(Response {
               status,
               body: merged.to_json(),
            })
         },
         Hook::DeleteConfirm => {
            let options = Options::load();
            if !options.keep_deleted {
               return None;
            }
            let path = request.path.split('?').next().unwrap_or("");
            let parts = path.split('/').collect::<Vec<_>>();
            let channel_id = parts.get(2).and_then(|text| text.parse::<u64>().ok())?;
            let message_id = parts.get(4).and_then(|text| text.parse::<u64>().ok())?;
            if parts.len() != 5 || parts.get(3) != Some(&"messages") {
               return None;
            }
            if !(200..300).contains(&status) {
               if status != 404 {
                  unmark_deleted(message_id);
               }
               return None;
            }
            let kept = STATE.with_borrow(|state| {
               state
                  .seen
                  .get(&message_id)
                  .is_some_and(|entry| entry.deleted_at.is_some())
            });
            if !fill(message_id, Some(channel_id)).await {
               if kept {
                  fill_deleted(message_id).await;
               }
               return None;
            }
            let message = STATE.with_borrow(|state| state.seen.get(&message_id).cloned())?;
            if message.channel != Some(channel_id) {
               return None;
            }
            let guild = if message.guild.is_none() && !options.ignore_guilds.trim().is_empty() {
               let account = STATE.with_borrow(|state| state.account);
               let guild = channel_guild(channel_id).await?;
               read_account();
               if !STATE.with_borrow(|state| state.account == account) {
                  return None;
               }
               guild
            } else {
               message.guild
            };
            if !Options::load().keep_deleted || !mark_deleted(message_id, Some(channel_id), guild) {
               if kept {
                  remove(message_id);
               }
               return None;
            }
            save();
            if kept {
               return None;
            }
            defer(Hook::Restore.into(), message_id);
            None
         },
         _ => None,
      }
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag == Hook::GhostPing {
         extras::ghost_ping(id).await;
         return;
      }
      if tag == Hook::Names {
         resolve_names(id).await;
         return;
      }
      if tag == Hook::Dms {
         extras::load_dms(id).await;
         return;
      }
      if tag == Hook::Fill {
         fill_deleted(id).await;
         return;
      }
      if !matches!(tag, Hook::Restore) {
         return;
      }
      sleep(RESTORE_DELAY_MS).await;
      let options = Options::load();
      if !options.keep_deleted {
         return;
      }
      let Some(restored) = STATE
         .with_borrow(|state| {
            let entry = state.seen.get(&id).filter(|entry| entry.deleted_at.is_some())?;
            (!excluded_entry(&options, entry, state.account))
               .then(|| entry.message.clone())
               .flatten()
         })
         .and_then(|message| velacord::plugin::json::Value::parse(&message))
      else {
         return;
      };
      restored.set("nonce", "null");
      if enqueue(Event::MessageCreate.name(), &restored.to_text()).is_err() {
         write(Level::Warn, "Could not restore a deleted message");
      }
   }

   async fn setting_changed(key: OptionsKey, _settings: Options) {
      match key {
         OptionsKey::KeepAcrossRestarts => {
            if Options::load().keep_across_restarts {
               save();
            } else {
               erase();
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
         clear_saved();
         toast("Saved history cleared");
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
      let Some(id) = message.id() else {
         return false;
      };
      let shown: fn(&Entry) -> bool = match tag {
         Hook::EditHistory => |entry| !entry.changes.is_empty(),
         Hook::RemoveDeleted => |entry| entry.deleted_at.is_some(),
         Hook::ClearLogs | Hook::StyleMenu => has_history,
         _ => return false,
      };
      ensure_account();
      let options = Options::load();
      STATE.with_borrow(|state| {
         state
            .seen
            .get(&id)
            .is_some_and(|entry| shown(entry) && !excluded_entry(&options, entry, state.account))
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

fn history_mentions(entry: &Entry) -> HashSet<markup::Mention> {
   entry
      .changes
      .iter()
      .filter(|change| !change.removed)
      .flat_map(|change| markup::mentions(&change.text))
      .collect()
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn rows(query: String, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query, args).await {
      Ok(rows) => rows.rows,
      Err(err) => {
         write(Level::Warn, &format!("reading names: {err:?}"));
         Vec::new()
      },
   }
}

fn names_in(snapshot: &velacord::plugin::json::Value, found: &mut Names) {
   let mut users = snapshot
      .get("mentions")
      .map(|mentions| mentions.items())
      .unwrap_or_default();
   users.extend(snapshot.get("author"));
   for user in users {
      let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
         continue;
      };
      let name = |key: &str| {
         user
            .get(key)
            .and_then(|value| value.text())
            .filter(|text| !text.is_empty())
      };
      if let Some(name) = name("global_name").or_else(|| name("username")) {
         found.users.insert(id, name);
      }
   }
}

const CHANNEL_REQUESTS: usize = 3;

async fn resolve_names(id: u64) {
   let Some((guild, channel, mentions, snapshot)) = STATE.with_borrow(|state| {
      let entry = state.seen.get(&id)?;
      Some((
         entry.guild,
         entry.channel,
         history_mentions(entry),
         entry.message.clone(),
      ))
   }) else {
      return;
   };
   let guild = match (guild, channel) {
      (Some(guild), _) => Some(guild),
      (None, Some(channel)) => {
         let guild = channel_guild(channel).await.flatten();
         STATE.with_borrow_mut(|state| {
            if let Some(entry) = state.seen.get_mut(&id) {
               entry.guild = entry.guild.or(guild);
            }
         });
         guild
      },
      (None, None) => None,
   };
   let mut found = Names::default();
   if let Some(snapshot) = snapshot
      .as_deref()
      .and_then(velacord::plugin::json::Value::parse)
   {
      names_in(&snapshot, &mut found);
   }
   let users = mentions
      .iter()
      .filter_map(|mention| {
         match mention {
            markup::Mention::User(user) => Some(*user),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   if !users.is_empty() {
      let marks = vec!["?"; users.len()].join(",");
      let query = format!(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
          '$.username') FROM users WHERE k IN ({marks})"
      );
      for row in rows(
         query,
         users.iter().map(|user| format!("{user:020}")).collect(),
      )
      .await
      {
         if let Some(user) = cell_text(row.first()).and_then(|key| key.parse::<u64>().ok())
            && let Some(name) = cell_text(row.get(1)).or_else(|| cell_text(row.get(2)))
         {
            found.users.insert(user, name);
         }
      }
      if let Some(guild) = guild {
         let query = format!(
            "SELECT k, json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k IN ({marks})"
         );
         let keys = users
            .iter()
            .map(|user| format!("{guild:020}:{user:020}"))
            .collect();
         for row in rows(query, keys).await {
            if let Some(user) =
               cell_text(row.first()).and_then(|key| key.split_once(':')?.1.parse::<u64>().ok())
               && let Some(nick) = cell_text(row.get(1))
            {
               found.nicks.insert((guild, user), nick);
            }
         }
      }
   }
   if let Some(guild) = guild
      && mentions
         .iter()
         .any(|mention| matches!(mention, markup::Mention::Role(_)))
   {
      let query = "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1";
      let roles = rows(query.to_owned(), vec![format!("{guild:020}")])
         .await
         .first()
         .and_then(|row| cell_text(row.first()))
         .and_then(|text| velacord::plugin::json::Value::parse(&text));
      let roles = roles.map_or_else(Vec::new, |roles| {
         match roles.kind() {
            velacord::plugin::json::Kind::Object => {
               roles.entries().into_iter().map(|(_, role)| role).collect()
            },
            _ => roles.items(),
         }
      });
      for role in roles {
         if let Some(role_id) = role.get("id").and_then(|id| id.unsigned())
            && let Some(name) = role.get("name").and_then(|name| name.text())
         {
            found.roles.insert(role_id, name);
         }
      }
   }
   let mut requests = 0;
   for mention in &mentions {
      let markup::Mention::Channel(channel) = *mention else {
         continue;
      };
      let query =
         "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1";
      let cached = rows(query.to_owned(), vec![format!("%:{channel:020}")])
         .await
         .first()
         .and_then(|row| cell_text(row.first()));
      let name = match cached {
         Some(name) => Some(name),
         None if requests < CHANNEL_REQUESTS => {
            requests += 1;
            velacord::plugin::discord::get(format!("/channels/{channel}"))
               .await
               .ok()
               .filter(|response| response.status == 200)
               .and_then(|response| velacord::plugin::json::Value::parse(&response.body))
               .and_then(|value| value.get("name")?.text())
               .filter(|name| !name.is_empty())
         },
         None => None,
      };
      if let Some(name) = name {
         found.channels.insert(channel, name);
      }
   }
   NAMES.with_borrow_mut(|names| {
      if names.len() + found.len() > NAMES_LIMIT {
         *names = Names::default();
      }
      names.users.extend(found.users);
      names.nicks.extend(found.nicks);
      names.channels.extend(found.channels);
      names.roles.extend(found.roles);
   });
   HISTORY.with_borrow(|decorator| {
      if let Some(decorator) = decorator.as_ref() {
         decorator.invalidate(Some(id));
      }
   });
}

fn define_settings() {
   velacord::plugin::settings::define(&[
      Spec {
         key:         "openStyle".to_owned(),
         title:       "Style and preview".to_owned(),
         description: Some(
            "Change how deleted and edited messages look and see it right away. You can also \
             right-click such a message and pick Message Logger Style"
               .to_owned(),
         ),
         kind:        Kind::Button(None),
      },
      Spec {
         key:         "keepDeleted".to_owned(),
         title:       "Keep deleted messages".to_owned(),
         description: Some("Deleted messages stay in the chat and are marked as deleted".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
      Spec {
         key:         "deletedLook".to_owned(),
         title:       "Deleted message style".to_owned(),
         description: Some("Color the whole message like before, or only its text".to_owned()),
         kind:        Kind::Select(Select {
            options: Look::choices(),
            default: Look::Background.as_str().to_owned(),
         }),
      },
      Spec {
         key:         "deletedColor".to_owned(),
         title:       "Color of deleted messages".to_owned(),
         description: Some("A color code like #f23f43".to_owned()),
         kind:        Kind::Text(look::RED_CODE.to_owned()),
      },
      Spec {
         key:         "deletedTime".to_owned(),
         title:       "Show when it was deleted".to_owned(),
         description: Some(
            "A line with the time under the deleted message. Without text, like a picture, it always \
             shows if you color only the text"
               .to_owned(),
         ),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
      Spec {
         key:         "keepEdits".to_owned(),
         title:       "Show earlier versions in the chat".to_owned(),
         description: Some(
            "Right-click the message and pick Edit History to see each version on its own".to_owned(),
         ),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
      Spec {
         key:         "earlierPlace".to_owned(),
         title:       "Where earlier versions show".to_owned(),
         description: Some(
            "Below the message like before, or above it, so the newest version is at the bottom".to_owned(),
         ),
         kind:        Kind::Select(Select {
            options: Spot::choices(),
            default: Spot::Below.as_str().to_owned(),
         }),
      },
      Spec {
         key:         "editedColor".to_owned(),
         title:       "Color of earlier versions".to_owned(),
         description: Some("A color code like #4e9bf5. Empty keeps them gray".to_owned()),
         kind:        Kind::Text(String::new()),
      },
      Spec {
         key:         "keepAttachments".to_owned(),
         title:       "Keep removed attachments".to_owned(),
         description: Some("Leave attachments an edit took off the message in place".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
      Spec {
         key:         "ignoreBots".to_owned(),
         title:       "Ignore bots".to_owned(),
         description: Some("Skip messages sent by bots".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
      Spec {
         key:         "ignoreSelf".to_owned(),
         title:       "Ignore my messages".to_owned(),
         description: Some("Skip edits and deletes of messages you sent".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: false,
            holds:   None,
         }),
      },
      Spec {
         key:         "ignoreUsers".to_owned(),
         title:       "Ignored users".to_owned(),
         description: Some("User IDs separated by commas or spaces".to_owned()),
         kind:        Kind::Text(String::new()),
      },
      Spec {
         key:         "ignoreChannels".to_owned(),
         title:       "Ignored channels".to_owned(),
         description: Some("Channel IDs separated by commas or spaces".to_owned()),
         kind:        Kind::Text(String::new()),
      },
      Spec {
         key:         "ignoreGuilds".to_owned(),
         title:       "Ignored servers".to_owned(),
         description: Some("Server IDs separated by commas or spaces".to_owned()),
         kind:        Kind::Text(String::new()),
      },
      Spec {
         key:         "keepAcrossRestarts".to_owned(),
         title:       "Keep history across restarts".to_owned(),
         description: Some(
            "Save deleted messages and edit history on this device. Turning it off erases what \
             was saved"
               .to_owned(),
         ),
         kind:        Kind::Switch(SwitchSpec {
            default: false,
            holds:   None,
         }),
      },
      Spec {
         key:         "daysToKeep".to_owned(),
         title:       "Days to keep saved history".to_owned(),
         description: Some("0 keeps it until newer history pushes it out".to_owned()),
         kind:        Kind::Number(30.0),
      },
      Spec {
         key:         "ghostPings".to_owned(),
         title:       "Ghost ping alerts".to_owned(),
         description: Some("Notify you when someone deletes a message that mentioned you".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
      Spec {
         key:         "openLogs".to_owned(),
         title:       "Open message logs".to_owned(),
         description: Some("See every deleted message, edit and ghost ping in one place. You can also type /messagelogs".to_owned()),
         kind:        Kind::Button(None),
      },
      Spec {
         key:         "clearSaved".to_owned(),
         title:       "Clear saved history".to_owned(),
         description: Some("Delete the deleted messages and edits saved on this device.".to_owned()),
         kind:        Kind::Button(None),
      },
   ]);
}
