use std::collections::HashSet;

use velacord_sdk::Event;

use crate::{
   DELETED,
   DELETED_TEXT,
   HISTORY,
   Hook,
   Options,
   STATE,
   cache::{
      self,
      Home,
   },
   copies,
   excluded,
   excluded_entry,
   extras,
   memory::{
      Change,
      Entry,
      File,
      has_history,
   },
   read_account,
   redraw,
   save,
   velacord::plugin::{
      entities::{
         Message,
         MessageFlags,
      },
      gateway::Payload,
      host::{
         current_user,
         defer,
         now,
         running_on,
         sleep,
      },
      json::Value,
      log::{
         Level,
         write,
      },
      rewrite::enqueue,
      types::Platform,
   },
   versions::written_at,
};

const RESTORE_WAIT_MS: u32 = 300;

struct Told {
   id:      u64,
   channel: Option<u64>,
   guild:   Option<u64>,
   author:  Option<u64>,
   bot:     Option<bool>,
   content: Option<String>,
   files:   Vec<File>,
}

impl Told {
   fn read(message: &Message) -> Option<Self> {
      if message.flags().contains(MessageFlags::EPHEMERAL) {
         return None;
      }
      let author = message.author();
      Some(Self {
         id:      message.id()?,
         channel: message.channel(),
         guild:   message.guild(),
         author:  author.as_ref().and_then(|author| author.id()),
         bot:     author.map(|author| author.bot()),
         content: message.content(),
         files:   message
            .attachments()
            .iter()
            .filter_map(|file| {
               Some(File {
                  id:       file.id()?,
                  filename: file.filename().unwrap_or_default(),
                  gone:     None,
               })
            })
            .collect(),
      })
   }

   fn fill_from(&mut self, known: &Entry) {
      self.channel = self.channel.or(known.channel);
      self.guild = self.guild.or(known.guild);
      self.author = self.author.or(known.author);
      if self.bot != Some(true) {
         self.bot = if known.bot == Some(true) { known.bot } else { self.bot.or(known.bot) };
      }
   }

   fn is_skipped(&self, options: &Options, account: Option<u64>) -> bool {
      let mine = account.is_none() || self.author.is_none() || self.author == account;
      (options.ignore_self && mine) || excluded(options, self.author, self.channel, self.guild, self.bot)
   }
}

fn known(id: u64) -> Option<Entry> {
   STATE.with_borrow(|state| state.seen.get(&id).cloned())
}

fn account() -> Option<u64> {
   STATE.with_borrow(|state| state.account)
}

fn keep(id: u64, entry: Entry) {
   STATE.with_borrow_mut(|state| {
      state.make_room(id);
      state.seen.insert(id, entry);
   });
}

pub fn redraw_message(id: u64, edited: bool) {
   redraw(&DELETED, id);
   redraw(&DELETED_TEXT, id);
   if edited {
      redraw(&HISTORY, id);
   }
}

pub fn remember(message: &Message, options: &Options) -> bool {
   let Some(mut told) = Told::read(message) else {
      return false;
   };
   let id = told.id;
   let before = known(id);
   if let Some(before) = &before {
      told.fill_from(before);
   }
   if told.is_skipped(options, account()) {
      return false;
   }
   let json = message.json();
   let copy = copies::of(&json, None);
   let before = before.unwrap_or_default();
   if let Some(old) = &before.message
      && !copy.as_ref().is_some_and(|copy| copies::is_newer(id, copy, old))
   {
      return false;
   }
   let files = if copies::hides_media(&json) && !before.files.is_empty() { before.files } else { told.files };
   let entry = Entry {
      content: told.content.unwrap_or(before.content),
      files,
      changes: before.changes,
      deleted_at: before.deleted_at,
      channel: told.channel,
      guild: told.guild,
      author: told.author,
      bot: told.bot,
      message: copy.or(before.message),
   };
   let logged = has_history(&entry);
   keep(id, entry);
   logged
}

fn missing_files(before: &[File], there: &[File]) -> Vec<File> {
   before
      .iter()
      .filter(|file| there.iter().all(|other| other.id != file.id))
      .cloned()
      .collect()
}

fn names_of_new(missing: &[File]) -> Option<String> {
   let names = missing
      .iter()
      .filter(|file| !file.is_gone())
      .map(|file| file.filename.as_str())
      .collect::<Vec<_>>();
   (!names.is_empty()).then(|| names.join(", "))
}

fn put_back(message: &Value, missing: &[File], copy: Option<&str>) {
   if missing.is_empty() {
      return;
   }
   let ids = missing.iter().map(|file| file.id).collect::<Vec<_>>();
   let files = copy.map(|copy| copies::files_in(copy, &ids)).unwrap_or_default();
   if files.is_empty() || !copies::add_files(message, &files) {
      write(Level::Warn, "a removed file could not be put back into its message");
   }
}

pub fn edited(message: &Message) {
   read_account();
   let Some(mut told) = Told::read(message) else {
      return;
   };
   let (Some(_), Some(content)) = (told.channel, told.content.take()) else {
      return;
   };
   let id = told.id;
   let before = known(id);
   if let Some(before) = &before {
      told.fill_from(before);
   }
   let options = Options::load();
   if told.is_skipped(&options, account()) {
      return;
   }
   let was_known = before.is_some();
   let mut entry = before.unwrap_or_default();
   let old_copy = entry.message.take();
   let old_text = std::mem::replace(&mut entry.content, content);
   let changes_before = entry.changes.len();
   let mut added = false;
   if entry.is_known() || old_copy.is_some() {
      let at = now();
      if old_text != entry.content {
         entry.note(Change {
            text: old_text,
            removed: false,
            at,
            since: old_copy.as_deref().and_then(|copy| written_at(id, copy)),
         });
         added = true;
      }
      if !copies::hides_media(&message.json()) {
         let missing = missing_files(&entry.files, &told.files);
         entry.files = told.files;
         if options.keep_attachments {
            put_back(&message.json(), &missing, old_copy.as_deref());
            if let Some(names) = names_of_new(&missing) {
               entry.note(Change {
                  text: names,
                  removed: true,
                  at,
                  since: None,
               });
               added = true;
            }
            entry.files.extend(missing.into_iter().map(|file| {
               File {
                  gone: Some(true),
                  ..file
               }
            }));
         }
      }
   } else {
      entry.files = told.files;
   }
   let has_changes = changes_before > 0 || added;
   entry.message = copies::of(&message.json(), old_copy.as_deref()).or(old_copy);
   entry.channel = told.channel;
   entry.guild = told.guild;
   entry.author = told.author;
   entry.bot = told.bot;
   keep(id, entry);
   if was_known && has_changes {
      redraw(&HISTORY, id);
   }
   if added {
      save();
   }
}

fn mark(id: u64, channel: Option<u64>, guild: Option<u64>, options: &Options) -> bool {
   extras::watch_delete(id);
   if !options.keep_deleted {
      return false;
   }
   let mut entry = known(id).unwrap_or_default();
   entry.channel = channel.or(entry.channel);
   entry.guild = guild.or(entry.guild);
   if excluded_entry(options, &entry, account()) {
      return false;
   }
   entry.deleted_at = entry.deleted_at.or_else(|| Some(now()));
   if entry.message.is_none() || entry.author.is_none() {
      defer(Hook::Fill.into(), id);
   }
   let edited = !entry.changes.is_empty();
   keep(id, entry);
   redraw_message(id, edited);
   true
}

pub fn deleted(payload: &Payload) -> bool {
   read_account();
   let Some(id) = payload.id() else {
      return false;
   };
   let kept = mark(id, payload.channel(), payload.guild(), &Options::load());
   if kept {
      save();
   }
   kept
}

pub fn deleted_many(payload: &Payload) -> bool {
   read_account();
   let json = payload.json();
   let Some(ids) = json.get("ids").map(|ids| ids.items()) else {
      return false;
   };
   let options = Options::load();
   let (channel, guild) = (payload.channel(), payload.guild());
   let others = ids
      .iter()
      .filter(|id| !id.unsigned().is_some_and(|id| mark(id, channel, guild, &options)))
      .map(Value::to_text)
      .collect::<Vec<_>>();
   if others.len() == ids.len() {
      return false;
   }
   save();
   if others.is_empty() {
      return true;
   }
   if !json.set("ids", &format!("[{}]", others.join(","))) {
      write(Level::Warn, "deleted messages could not be taken out of the event, they are only in the logs");
   }
   false
}

pub async fn fill(id: u64, channel: Option<u64>) -> bool {
   let owner = account();
   if known(id).is_some_and(|entry| entry.message.is_some()) {
      return true;
   }
   let Some(found) = cache::message(id, channel).await else {
      return false;
   };
   let (Some(copy), Some(about)) = (copies::of(&found, None), copies::about(&found.to_text())) else {
      return false;
   };
   let channel = channel
      .or_else(|| known(id)?.channel)
      .or_else(|| found.get("channel_id")?.unsigned());
   let guild = match (known(id).and_then(|entry| entry.guild), channel) {
      (Some(guild), _) => Some(guild),
      (None, Some(channel)) => cache::home_of(channel).await.server(),
      (None, None) => None,
   };
   if account() != owner {
      return false;
   }
   let before = known(id);
   if before.as_ref().is_some_and(|entry| entry.message.is_some()) {
      return true;
   }
   let files = found.get(copies::FILES).map(|files| files.items()).unwrap_or_default();
   let entry = Entry {
      content: found.get("content").and_then(|text| text.text()).unwrap_or_default(),
      files: files
         .iter()
         .filter_map(|file| {
            Some(File {
               id:       file.get("id")?.unsigned()?,
               filename: file.get("filename")?.text()?,
               gone:     None,
            })
         })
         .collect(),
      channel,
      guild,
      author: Some(about.author),
      bot: Some(about.bot),
      message: Some(copy),
      ..before.clone().unwrap_or_default()
   };
   if before.is_none() && excluded_entry(&Options::load(), &entry, owner) {
      return false;
   }
   keep(id, entry);
   true
}

pub async fn look_up(id: u64) {
   let channel = known(id).and_then(|entry| entry.channel);
   let owner = account();
   let found = fill(id, channel).await;
   if account() == owner {
      settle(id, found);
   }
}

fn settle(id: u64, found: bool) {
   let Some(entry) = known(id).filter(|entry| entry.deleted_at.is_some()) else {
      return;
   };
   let options = Options::load();
   let phone = matches!(running_on(), Platform::Android | Platform::Ios);
   if excluded_entry(&options, &entry, account()) || (!found && (phone || options.ignore_self)) {
      forget(id);
   } else {
      redraw_message(id, !entry.changes.is_empty());
   }
   save();
}

pub async fn confirm_delete(channel: u64, id: u64, status: u16) {
   read_account();
   let options = Options::load();
   if !options.keep_deleted {
      return;
   }
   let owner = account();
   let was_marked = known(id).is_some_and(|entry| entry.deleted_at.is_some());
   if !(200..300).contains(&status) {
      if status != 404 && was_marked {
         take_back(id);
      }
      return;
   }
   let found = fill(id, Some(channel)).await;
   if account() != owner {
      return;
   }
   if !found {
      if was_marked {
         settle(id, false);
      }
      return;
   }
   let Some(entry) = known(id).filter(|entry| entry.channel == Some(channel)) else {
      return;
   };
   if entry.guild.is_none() {
      let home = cache::home_of(channel).await;
      let skips_servers = !options.ignore_guilds.trim().is_empty() || extras::ignores_servers();
      if account() != owner || (home == Home::Unknown && skips_servers) {
         return;
      }
      STATE.with_borrow_mut(|state| {
         if let Some(entry) = state.seen.get_mut(&id) {
            entry.guild = home.server();
         }
      });
   }
   let options = Options::load();
   let Some(mut entry) = known(id).filter(|_| options.keep_deleted) else {
      return;
   };
   if excluded_entry(&options, &entry, owner) {
      if entry.deleted_at.is_some() {
         forget(id);
         save();
      }
      return;
   }
   entry.deleted_at = entry.deleted_at.or_else(|| Some(now()));
   let edited = !entry.changes.is_empty();
   keep(id, entry);
   redraw_message(id, edited);
   save();
   defer(Hook::Restore.into(), id);
}

fn take_back(id: u64) {
   let edited = STATE.with_borrow_mut(|state| {
      let entry = state.seen.get_mut(&id)?;
      entry.deleted_at = None;
      Some(!entry.changes.is_empty())
   });
   redraw_message(id, edited.unwrap_or(false));
   save();
}

pub async fn restore(id: u64) {
   let owner = account();
   sleep(RESTORE_WAIT_MS).await;
   let options = Options::load();
   let entry = known(id).filter(|entry| {
      options.keep_deleted
         && account() == owner
         && current_user() == owner
         && entry.deleted_at.is_some()
         && !excluded_entry(&options, entry, owner)
   });
   let Some(copy) = entry.and_then(|entry| Value::parse(&entry.message?)) else {
      return;
   };
   copy.set("nonce", "null");
   if let Err(err) = enqueue(Event::MessageCreate.name(), &copy.to_text()) {
      write(Level::Warn, &format!("a deleted message could not be shown again: {}", err.name()));
   }
}

fn delete_event(id: u64, entry: &Entry) -> Option<String> {
   let guild = entry.guild.map(|guild| format!(",\"guild_id\":\"{guild}\"")).unwrap_or_default();
   Some(format!("{{\"id\":\"{id}\",\"channel_id\":\"{}\"{guild}}}", entry.channel?))
}

pub fn forget(id: u64) -> bool {
   let Some(entry) = known(id).filter(has_history) else {
      return false;
   };
   let edited = !entry.changes.is_empty();
   if entry.deleted_at.is_none() {
      STATE.with_borrow_mut(|state| {
         if let Some(entry) = state.seen.get_mut(&id) {
            entry.changes.clear();
         }
      });
      redraw(&HISTORY, id);
      return true;
   }
   STATE.with_borrow_mut(|state| state.seen.remove(&id));
   let gone = delete_event(id, &entry).is_some_and(|event| {
      enqueue(Event::MessageDelete.name(), &event)
         .inspect_err(|err| write(Level::Info, &format!("a deleted message stays until the chat loads again: {}", err.name())))
         .is_ok()
   });
   if !gone {
      redraw_message(id, edited);
   }
   true
}

pub fn logged() -> HashSet<u64> {
   STATE.with_borrow(|state| {
      state
         .seen
         .iter()
         .filter(|(_, entry)| has_history(entry))
         .map(|(id, _)| *id)
         .collect()
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   fn file(id: u64, gone: bool) -> File {
      File {
         id,
         filename: format!("{id}.png"),
         gone: gone.then_some(true),
      }
   }

   #[test]
   fn a_removed_file_is_named_only_once() {
      let missing = missing_files(&[file(1, false), file(2, false), file(3, false)], &[file(2, false)]);
      assert_eq!(names_of_new(&missing).as_deref(), Some("1.png, 3.png"));
      let again = missing_files(&[file(2, false), file(1, true), file(3, true)], &[file(2, false)]);
      assert_eq!((again.len(), names_of_new(&again)), (2, None));
      let one_more = missing_files(&[file(2, false), file(1, true)], &[]);
      assert_eq!(names_of_new(&one_more).as_deref(), Some("2.png"));
   }

   #[test]
   fn the_delete_event_needs_a_channel() {
      let mut entry = Entry::default();
      assert_eq!(delete_event(1, &entry), None);
      entry.channel = Some(2);
      assert_eq!(delete_event(1, &entry).as_deref(), Some(r#"{"id":"1","channel_id":"2"}"#));
      entry.guild = Some(3);
      assert_eq!(delete_event(1, &entry).as_deref(), Some(r#"{"id":"1","channel_id":"2","guild_id":"3"}"#));
   }

   #[test]
   fn what_an_update_leaves_out_is_taken_from_before() {
      let mut told = Told {
         id:      1,
         channel: Some(2),
         guild:   None,
         author:  None,
         bot:     None,
         content: None,
         files:   Vec::new(),
      };
      told.fill_from(&Entry {
         channel: Some(9),
         guild: Some(3),
         author: Some(4),
         bot: Some(true),
         ..Entry::default()
      });
      assert_eq!((told.channel, told.guild, told.author, told.bot), (Some(2), Some(3), Some(4), Some(true)));
      told.bot = Some(false);
      told.fill_from(&Entry {
         bot: Some(true),
         ..Entry::default()
      });
      assert_eq!(told.bot, Some(true));
   }
}
