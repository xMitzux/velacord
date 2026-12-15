mod clock;
mod kit;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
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
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Choice as SettingChoice,
      Kind,
      Select as SettingSelect,
      Spec,
      SwitchSpec,
      Value as SettingValue,
      define,
      get,
   },
   storage,
   stores::{
      Cell,
      find_message,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      Image,
      Mounted,
      Node,
      Piece,
      Rendered,
      Space,
      TextStyle,
      choose,
      copy,
      current_place,
      decorate,
      mount,
      notify,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Event as GatewayEvent,
   Slot,
};

const CONTACTS_KEY: &str = "contacts";
const CONTACT_LIMIT: usize = 200;
const REPLY_SAMPLES: usize = 50;
const CALL_DAY_LIMIT: usize = 120;
const MONTH_DAYS: i64 = 30;
const LIST_LIMIT: usize = 5;
const WATCH_EVERY_MS: u32 = 1000;
const MAX_WARNINGS: usize = 2000;
const OPAQUE: u32 = 0xFF00_0000;
const AMBER: u32 = 0xF0_B232;
const SAVE_DELAY_MS: u32 = 5000;
const RECENT_MS: u64 = 14 * DAY_MS;
const DAY_MS: u64 = 86_400_000;
const HOUR_MS: u64 = 3_600_000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;

const HOOK_MESSAGE: u32 = 1;
const HOOK_VOICE: u32 = 2;
const HOOK_CALL: u32 = 3;
const HOOK_GUILD: u32 = 4;
const HOOK_SUPPLEMENTAL: u32 = 5;
const HOOK_SAVE: u32 = 6;
const HOOK_WATCH: u32 = 7;
const HOOK_WARN: u32 = 8;
const CHAT_BUTTON: u32 = 10;
const PAGE_ROOT: u32 = 20;
const BACK: u32 = 21;
const WARN_LINE: u32 = 30;
const ROWS: u32 = 1000;

const STATS_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path d="M4 5h16v10a2 2 0 0 1-2 2H9l-5 4V5z" stroke="#000" stroke-width="1.8" stroke-linejoin="round"/><path d="M8 13v-3M12 13V8M16 13v-2" stroke="#000" stroke-width="1.8" stroke-linecap="round"/></svg>"##;

const EVERYDAY_SITES: [&str; 13] = [
   "tenor.com",
   "giphy.com",
   "youtube.com",
   "youtu.be",
   "open.spotify.com",
   "twitch.tv",
   "x.com",
   "twitter.com",
   "reddit.com",
   "instagram.com",
   "tiktok.com",
   "cdn.discordapp.com",
   "media.discordapp.net",
];

const MEDIA_ENDINGS: [&str; 16] = [
   ".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp", ".mp4", ".mov", ".webm", ".mkv",
   ".mp3", ".wav", ".ogg", ".m4a", ".flac",
];

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayCount {
   day:   i64,
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Contact {
   channel:          u64,
   user:             u64,
   name:             String,
   mine:             u64,
   theirs:           u64,
   started_by_me:    u64,
   started_by_them:  u64,
   my_replies:       Vec<u64>,
   their_replies:    Vec<u64>,
   my_last_reply:    u64,
   their_last_reply: u64,
   last_mine:        bool,
   first_at:         u64,
   last_at:          u64,
   shared:           u64,
   call_ms:          u64,
   call_days:        Vec<i64>,
   days:             Vec<DayCount>,
   #[json(default)]
   avatar:           String,
   #[json(default)]
   active_days:      u64,
}

#[derive(Clone)]
struct Options {
   track_voice: bool,
   gap_ms:      u64,
   ignored:     HashSet<u64>,
   warn:        bool,
   silence:     u64,
}

#[derive(Clone, Copy)]
enum Risk {
   Link,
   File,
}

struct Page {
   _mounted: Mounted,
   body:     Node,
   content:  Option<Node>,
   people:   Vec<u64>,
   showing:  Option<u64>,
   pinned:   Option<u64>,
}

struct ChatButton {
   node:     Node,
   _mounted: Mounted,
   label:    String,
}

struct Held {
   _hooks:    Vec<Subscription>,
   decorator: Option<Decorator>,
}

#[derive(Default)]
struct Warnings {
   found: HashMap<u64, Option<String>>,
   order: Vec<u64>,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static CONTACTS: RefCell<Option<Vec<Contact>>> = const { RefCell::new(None) };
   static KINDS: RefCell<HashMap<u64, Option<i64>>> = RefCell::default();
   static VOICE: RefCell<HashMap<u64, (u64, u64)>> = RefCell::default();
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<ChatButton>> = const { RefCell::new(None) };
   static WATCHING: Flag<bool> = const { Flag::new(false) };
   static WARNINGS: RefCell<Warnings> = RefCell::default();
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn switch(key: &str, default: bool) -> bool {
   match get(key) {
      SettingValue::Switch(on) => on,
      _ => default,
   }
}

fn words(key: &str) -> String {
   match get(key) {
      SettingValue::Text(text) => text,
      _ => String::new(),
   }
}

fn load_options() -> Options {
   Options {
      track_voice: switch("trackVoice", true),
      gap_ms:      words("conversationGap").parse::<u64>().unwrap_or(24) * HOUR_MS,
      ignored:     words("ignoredUsers")
         .split(|letter: char| letter == ',' || letter.is_whitespace())
         .filter_map(|part| part.trim().parse().ok())
         .collect(),
      warn:        switch("silenceWarning", true),
      silence:     words("silenceDays").parse().unwrap_or(60),
   }
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|options| options.get_or_insert_with(load_options).clone())
}

fn picker(key: &str, title: &str, description: &str, choices: &[(&str, &str)], default: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Select(SettingSelect {
         options: choices
            .iter()
            .map(|&(value, label)| {
               SettingChoice {
                  value: value.to_owned(),
                  label: label.to_owned(),
               }
            })
            .collect(),
         default: default.to_owned(),
      }),
   }
}

fn define_settings() {
   let switch_spec = |key: &str, title: &str, description: &str, default: bool| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: Some(description.to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default,
            holds: None,
         }),
      }
   };
   let button_spec = |key: &str, title: &str, description: &str| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: Some(description.to_owned()),
         kind:        Kind::Button(None),
      }
   };
   define(&[
      switch_spec(
         "trackVoice",
         "Track voice",
         "Record voice activity so the plugin can show call streaks and total time spent in calls with each person.",
         true,
      ),
      picker(
         "conversationGap",
         "Conversation gap",
         "How long a silence has to be before the next message counts as a new conversation instead of a reply. Anything past this point is excluded from the average response time and counted as someone starting a new conversation.",
         &[
            ("2", "2 hours"),
            ("4", "4 hours"),
            ("8", "8 hours"),
            ("24", "1 day"),
            ("72", "3 days"),
            ("168", "7 days"),
         ],
         "24",
      ),
      Spec {
         key:         "ignoredUsers".to_owned(),
         title:       "Excluded users".to_owned(),
         description: Some(
            "Discord user IDs the plugin should ignore completely. Separate multiple IDs with commas."
               .to_owned(),
         ),
         kind:        Kind::Text(String::new()),
      },
      switch_spec(
         "silenceWarning",
         "Hacked friend warning",
         "Warn when someone you haven't written with in a long time suddenly sends a link or file. \
          Hacked accounts message old contacts exactly like this.",
         true,
      ),
      picker(
         "silenceDays",
         "Silence days",
         "How many days without messages count as a long silence for that warning.",
         &[
            ("30", "30 days"),
            ("60", "60 days"),
            ("90", "90 days"),
            ("180", "180 days"),
            ("365", "1 year"),
         ],
         "60",
      ),
      button_spec("open", "Open DM Stats", "Open the dashboard with your top contacts this month."),
      button_spec("export", "Export data (JSON)", "Copy everything DM Stats collected as JSON."),
      button_spec("wipe", "Wipe all data", "Delete all locally collected DM Stats data."),
   ]);
}

fn sent_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

fn with_contacts<R>(work: impl FnOnce(&mut Vec<Contact>) -> R) -> R {
   CONTACTS.with_borrow_mut(|contacts| {
      let list = contacts.get_or_insert_with(|| {
         storage::get(CONTACTS_KEY)
            .and_then(|text| Vec::<Contact>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn contact_by_user(user: u64) -> Option<Contact> {
   with_contacts(|contacts| contacts.iter().find(|contact| contact.user == user).cloned())
}

fn contact_by_channel(channel: u64) -> Option<Contact> {
   with_contacts(|contacts| {
      contacts
         .iter()
         .find(|contact| contact.channel == channel)
         .cloned()
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   sleep(SAVE_DELAY_MS).await;
   SAVING.set(false);
   save_now();
}

fn save_now() {
   let json = with_contacts(|contacts| {
      contacts.sort_by(|left, right| right.last_at.cmp(&left.last_at));
      contacts.truncate(CONTACT_LIMIT);
      contacts.to_json()
   });
   if let Err(err) = storage::set(CONTACTS_KEY, &json) {
      write(Level::Warn, &format!("saving DM stats: {}", err.name()));
      toast("Couldn't save DM stats");
   }
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn query_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn channel_kind(channel: u64) -> Option<i64> {
   if let Some(known) = KINDS.with_borrow(|kinds| kinds.get(&channel).copied()) {
      return known;
   }
   let row = query_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.type') FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let kind = cell_text(row.first()).and_then(|kind| kind.parse().ok());
   if kind.is_some() {
      KINDS.with_borrow_mut(|kinds| kinds.insert(channel, kind));
   }
   kind
}

async fn partner_of(channel: u64, me: u64) -> Option<u64> {
   let row = query_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids[0]'), \
       json_extract(CAST(v AS TEXT), '$.recipients[0].id'), \
       json_extract(CAST(v AS TEXT), '$.recipients[0]'), \
       json_extract(CAST(v AS TEXT), '$.recipient_ids[1]'), \
       json_extract(CAST(v AS TEXT), '$.recipients[1].id') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   row.iter()
      .filter_map(|cell| cell_text(Some(cell))?.parse::<u64>().ok())
      .find(|&id| id != me)
}

async fn user_name(user: u64) -> Option<String> {
   let row = query_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

async fn earlier_message_at(channel: u64, id: u64) -> Option<u64> {
   let row = query_row(
      "SELECT k FROM messages WHERE k > ? AND k < ? ORDER BY k DESC LIMIT 1",
      vec![format!("{channel:020}:"), format!("{channel:020}:{id:020}")],
   )
   .await;
   let key = cell_text(row.first())?;
   let earlier = key.split_once(':')?.1.parse::<u64>().ok()?;
   Some(sent_at(earlier))
}

fn everyday(url: &str) -> bool {
   let Some(rest) = url.split_once("://").map(|(_, rest)| rest) else {
      return true;
   };
   let (host, path) = rest
      .split_once('/')
      .map_or((rest, ""), |(host, path)| (host, path));
   let host = host
      .rsplit('@')
      .next()
      .unwrap_or(host)
      .split(':')
      .next()
      .unwrap_or(host)
      .to_lowercase();
   let host = host.strip_prefix("www.").unwrap_or(&host);
   if (host == "discord.com" || host.ends_with(".discord.com")) && path.starts_with("channels/") {
      return true;
   }
   EVERYDAY_SITES
      .iter()
      .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

fn is_media(attachment: &Value) -> bool {
   if let Some(kind) = attachment.get("content_type").and_then(|kind| kind.text()) {
      return ["image/", "video/", "audio/"]
         .iter()
         .any(|prefix| kind.starts_with(prefix));
   }
   let name = attachment
      .get("filename")
      .and_then(|name| name.text())
      .unwrap_or_default()
      .to_lowercase();
   MEDIA_ENDINGS.iter().any(|ending| name.ends_with(ending))
}

fn risk_in(json: &Value) -> Option<Risk> {
   let attachments = json
      .get("attachments")
      .map(|list| list.items())
      .unwrap_or_default();
   if attachments.iter().any(|attachment| !is_media(attachment)) {
      return Some(Risk::File);
   }
   let content = json
      .get("content")
      .and_then(|content| content.text())
      .unwrap_or_default();
   content
      .split(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '(' | ')'))
      .filter(|word| word.starts_with("http://") || word.starts_with("https://"))
      .any(|url| !everyday(url))
      .then_some(Risk::Link)
}

fn gap_words(days: u64) -> String {
   if days >= 730 {
      format!("{} years", days / 365)
   } else if days >= 365 {
      "over a year".to_owned()
   } else if days >= 60 {
      format!("{} months", days * 100 / 3044)
   } else {
      format!("{days} days")
   }
}

fn push_sample(list: &mut Vec<u64>, gap: u64) {
   list.push(gap);
   if list.len() > REPLY_SAMPLES {
      let extra = list.len() - REPLY_SAMPLES;
      list.drain(..extra);
   }
}

fn count(contact: &mut Contact, mine: bool, at: u64, shared: bool, gap_ms: u64) {
   if contact.first_at == 0 || at < contact.first_at {
      contact.first_at = at;
   }
   if contact.last_at == 0 {
      if mine {
         contact.started_by_me += 1;
      } else {
         contact.started_by_them += 1;
      }
   } else if at >= contact.last_at {
      let gap = at - contact.last_at;
      if gap > gap_ms {
         if mine {
            contact.started_by_me += 1;
         } else {
            contact.started_by_them += 1;
         }
      } else if mine != contact.last_mine {
         if mine {
            push_sample(&mut contact.my_replies, gap);
            contact.my_last_reply = gap;
         } else {
            push_sample(&mut contact.their_replies, gap);
            contact.their_last_reply = gap;
         }
      }
   }
   if at >= contact.last_at {
      contact.last_at = at;
      contact.last_mine = mine;
   }
   if mine {
      contact.mine += 1;
   } else {
      contact.theirs += 1;
   }
   if shared {
      contact.shared += 1;
   }
   let today = clock::day(at);
   match contact.days.iter_mut().find(|entry| entry.day == today) {
      Some(entry) => entry.count += 1,
      None => {
         contact.days.push(DayCount {
            day:   today,
            count: 1,
         });
         contact.active_days = contact.active_days.max(contact.days.len() as u64 - 1) + 1;
      },
   }
   contact
      .days
      .retain(|entry| entry.day > today - MONTH_DAYS);
}

async fn on_message(json: &Value) {
   if json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
      return;
   }
   let (Some(id), Some(channel)) = (
      json.get("id").and_then(|id| id.unsigned()),
      json.get("channel_id").and_then(|id| id.unsigned()),
   ) else {
      return;
   };
   let kind = match json.get("channel_type").and_then(|kind| kind.integer()) {
      Some(kind) => Some(kind),
      None => channel_kind(channel).await,
   };
   if kind != Some(1) {
      return;
   }
   let Some(me) = current_user() else {
      return;
   };
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(author_id) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let mine = author_id == me;
   let known = contact_by_channel(channel);
   let (partner, name) = if mine {
      match &known {
         Some(contact) => (contact.user, contact.name.clone()),
         None => {
            let Some(partner) = partner_of(channel, me).await else {
               return;
            };
            let name = user_name(partner)
               .await
               .unwrap_or_else(|| "Unknown user".to_owned());
            (partner, name)
         },
      }
   } else {
      let name = ["global_name", "username"]
         .into_iter()
         .find_map(|key| {
            author
               .get(key)
               .and_then(|name| name.text())
               .filter(|name| !name.is_empty())
         })
         .unwrap_or_else(|| "Unknown user".to_owned());
      (author_id, name)
   };
   let options = options();
   if options.ignored.contains(&partner) {
      return;
   }
   let at = sent_at(id);
   if !mine && options.warn && now().saturating_sub(at) < RECENT_MS
      && let Some(risk) = risk_in(json)
   {
      let stored = known.as_ref().map(|contact| contact.last_at).filter(|&at| at > 0);
      let cached = earlier_message_at(channel, id).await;
      let before = stored.into_iter().chain(cached).filter(|&before| before < at).max();
      if let Some(before) = before {
         let days = (at - before) / DAY_MS;
         if days >= options.silence {
            let (title, body) = warning_text(&name, days, risk);
            if !show_warning(id, format!("{title} {body}")) {
               notify(&title, Some(&body), false);
            }
         }
      }
   }
   let shared = json
      .get("attachments")
      .is_some_and(|list| !list.items().is_empty())
      || json
         .get("embeds")
         .is_some_and(|list| !list.items().is_empty());
   with_contacts(|contacts| {
      let at_index = match contacts.iter().position(|contact| contact.channel == channel) {
         Some(found) => found,
         None => {
            contacts.push(Contact {
               channel,
               user: partner,
               name: name.clone(),
               ..Contact::default()
            });
            contacts.len() - 1
         },
      };
      let contact = &mut contacts[at_index];
      if !mine {
         contact.name.clone_from(&name);
         if let Some(hash) = author.get("avatar").and_then(|hash| hash.text()) {
            contact.avatar = hash;
         }
      }
      count(contact, mine, at, shared, options.gap_ms);
   });
   save_soon();
   refresh_page();
}

fn add_call_time(partner: u64, ms: u64) {
   if ms == 0 {
      return;
   }
   let today = clock::day(now());
   with_contacts(|contacts| {
      for contact in contacts.iter_mut().filter(|contact| contact.user == partner) {
         contact.call_ms += ms;
         if !contact.call_days.contains(&today) {
            contact.call_days.push(today);
            if contact.call_days.len() > CALL_DAY_LIMIT {
               contact.call_days.remove(0);
            }
         }
      }
   });
   save_soon();
}

fn partners() -> HashSet<u64> {
   with_contacts(|contacts| contacts.iter().map(|contact| contact.user).collect())
}

fn track_voice(user: u64, channel: Option<u64>) {
   let Some(me) = current_user() else {
      return;
   };
   let at = now();
   let before = VOICE.with_borrow(|voice| voice.get(&user).copied());
   if before.map(|(old, _)| old) == channel {
      return;
   }
   if let Some((old_channel, since)) = before {
      let known = partners();
      let overlaps = VOICE.with_borrow(|voice| {
         if user == me {
            voice
               .iter()
               .filter(|(other, (other_channel, _))| {
                  **other != me && *other_channel == old_channel && known.contains(*other)
               })
               .map(|(other, (_, other_since))| (*other, at.saturating_sub(since.max(*other_since))))
               .collect::<Vec<_>>()
         } else if known.contains(&user) {
            voice
               .get(&me)
               .filter(|(my_channel, _)| *my_channel == old_channel)
               .map(|(_, my_since)| vec![(user, at.saturating_sub(since.max(*my_since)))])
               .unwrap_or_default()
         } else {
            Vec::new()
         }
      });
      for (partner, ms) in overlaps {
         add_call_time(partner, ms);
      }
   }
   VOICE.with_borrow_mut(|voice| {
      match channel {
         Some(channel) => voice.insert(user, (channel, at)),
         None => voice.remove(&user),
      };
   });
}

fn read_voice(json: &Value) {
   match json.kind() {
      JsonKind::Array => {
         for item in json.items() {
            read_voice(&item);
         }
      },
      JsonKind::Object => {
         if let Some(user) = json.get("user_id").and_then(|id| id.unsigned()) {
            track_voice(user, json.get("channel_id").and_then(|id| id.unsigned()));
         }
         for key in ["voice_states", "guilds"] {
            if let Some(inner) = json.get(key) {
               read_voice(&inner);
            }
         }
      },
      _ => {},
   }
}

fn median(values: &[u64]) -> u64 {
   if values.is_empty() {
      return 0;
   }
   let mut sorted = values.to_vec();
   sorted.sort_unstable();
   let middle = sorted.len() / 2;
   if sorted.len() % 2 == 1 {
      sorted[middle]
   } else {
      u64::midpoint(sorted[middle - 1], sorted[middle])
   }
}

fn streaks(days: &[i64]) -> (u64, u64) {
   let mut sorted = days.to_vec();
   sorted.sort_unstable();
   sorted.dedup();
   let Some(&last) = sorted.last() else {
      return (0, 0);
   };
   let (mut longest, mut run) = (1u64, 1u64);
   for pair in sorted.windows(2) {
      if pair[1] - pair[0] == 1 {
         run += 1;
         longest = longest.max(run);
      } else {
         run = 1;
      }
   }
   let today = clock::day(now());
   if last < today - 1 {
      return (longest, 0);
   }
   let mut current = 1u64;
   for pair in sorted.windows(2).rev() {
      if pair[1] - pair[0] == 1 {
         current += 1;
      } else {
         break;
      }
   }
   (longest, current)
}

fn month_messages(contact: &Contact) -> u64 {
   let today = clock::day(now());
   contact
      .days
      .iter()
      .filter(|entry| entry.day > today - MONTH_DAYS)
      .map(|entry| entry.count)
      .sum()
}

fn warning_text(name: &str, days: u64, risk: Risk) -> (String, String) {
   let thing = match risk {
      Risk::Link => "a link",
      Risk::File => "a file",
   };
   (
      format!(
         "\u{26a0}\u{fe0f} First message from {name} in {}, and it contains {thing}.",
         gap_words(days)
      ),
      format!(
         "Hacked accounts message old contacts exactly like this. Check with {name} another way \
          (phone, in person) before you click or download anything."
      ),
   )
}

fn remember_warning(id: u64, text: Option<String>) {
   WARNINGS.with_borrow_mut(|warnings| {
      if warnings.found.get(&id).is_some_and(Option::is_some) && text.is_none() {
         return;
      }
      if warnings.found.insert(id, text).is_none() {
         warnings.order.push(id);
      }
      if warnings.order.len() > MAX_WARNINGS {
         let extra = warnings.order.len() - MAX_WARNINGS;
         for old in warnings.order.drain(..extra) {
            warnings.found.remove(&old);
         }
      }
   });
}

fn show_warning(id: u64, text: String) -> bool {
   let decorated = HELD.with_borrow(|held| {
      held.as_ref().is_some_and(|held| held.decorator.is_some())
   });
   if decorated {
      remember_warning(id, Some(text));
      HELD.with_borrow(|held| {
         if let Some(decorator) = held.as_ref().and_then(|held| held.decorator.as_ref()) {
            decorator.invalidate(Some(id));
         }
      });
   }
   decorated
}

async fn look_up_warning(id: u64) {
   let options = options();
   let Some(message) = find_message(id).await else {
      return;
   };
   let json = message.json();
   if !options.warn || json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
      return;
   }
   let (Some(channel), Some(author)) = (
      json.get("channel_id").and_then(|id| id.unsigned()),
      json.get("author"),
   ) else {
      return;
   };
   let Some(author_id) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if Some(author_id) == current_user() || options.ignored.contains(&author_id) {
      return;
   }
   let at = sent_at(id);
   if now().saturating_sub(at) >= RECENT_MS || channel_kind(channel).await != Some(1) {
      return;
   }
   let Some(risk) = risk_in(&json) else {
      return;
   };
   let stored = contact_by_channel(channel).map(|contact| contact.last_at);
   let cached = earlier_message_at(channel, id).await;
   let Some(before) = stored.into_iter().chain(cached).filter(|&before| before < at).max() else {
      return;
   };
   let days = (at - before) / DAY_MS;
   if days < options.silence {
      return;
   }
   let name = ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.get(key).and_then(|name| name.text()).filter(|name| !name.is_empty()))
      .unwrap_or_else(|| "Unknown".to_owned());
   let (title, body) = warning_text(&name, days, risk);
   show_warning(id, format!("{title} {body}"));
}

fn rendered_warning(id: u64) -> Option<Rendered> {
   let known = WARNINGS.with_borrow(|warnings| warnings.found.get(&id).cloned());
   let text = match known {
      Some(text) => text?,
      None => {
         remember_warning(id, None);
         defer(HOOK_WARN, id);
         return None;
      },
   };
   Some(Rendered {
      pieces: vec![Piece {
         text,
         color: Some(OPAQUE | AMBER),
         icons: Vec::new(),
      }],
      tint:   None,
   })
}

const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn round_div(value: u64, by: u64) -> u64 {
   (value + by / 2) / by
}

fn fmt_short(ms: u64) -> String {
   if ms == 0 {
      "\u{2014}".to_owned()
   } else if ms < 60_000 {
      format!("{}s", round_div(ms, 1000))
   } else if ms < HOUR_MS {
      format!("{}m", round_div(ms, 60_000))
   } else if ms < DAY_MS {
      format!("{}h", round_div(ms, HOUR_MS))
   } else {
      format!("{}d", round_div(ms, DAY_MS))
   }
}

fn fmt_ms(ms: u64) -> String {
   if ms == 0 {
      return "\u{2014}".to_owned();
   }
   if ms < 1000 {
      return format!("{ms}ms");
   }
   if ms < 60_000 {
      return format!("{}s", round_div(ms, 1000));
   }
   if ms < HOUR_MS {
      let minutes = ms / 60_000;
      let seconds = round_div(ms % 60_000, 1000);
      return if seconds > 0 {
         format!("{minutes}m {seconds}s")
      } else {
         format!("{minutes}m")
      };
   }
   let hours = ms / HOUR_MS;
   let minutes = round_div(ms % HOUR_MS, 60_000);
   if minutes > 0 {
      format!("{hours}h {minutes}m")
   } else {
      format!("{hours}h")
   }
}

fn fmt_minutes(minutes: u64) -> String {
   if minutes < 60 {
      return format!("{minutes}m");
   }
   let rest = minutes % 60;
   if rest > 0 {
      format!("{}h {rest}m", minutes / 60)
   } else {
      format!("{}h", minutes / 60)
   }
}

fn fmt_date(at: u64) -> String {
   if at == 0 {
      return "\u{2014}".to_owned();
   }
   let (year, month, day) = clock::civil(clock::day(at));
   format!("{day:02} {} {year}", MONTHS[month])
}

fn thousands(value: u64) -> String {
   let digits = value.to_string();
   let mut out = String::new();
   for (index, digit) in digits.chars().enumerate() {
      if index > 0 && (digits.len() - index) % 3 == 0 {
         out.push(',');
      }
      out.push(digit);
   }
   out
}

fn average(samples: &[u64]) -> u64 {
   if samples.is_empty() {
      0
   } else {
      samples.iter().sum::<u64>() / samples.len() as u64
   }
}

fn days_word(count: u64) -> String {
   if count == 1 {
      "1 day".to_owned()
   } else {
      format!("{count} days")
   }
}

fn avatar_url(contact: &Contact, size: u32) -> String {
   if contact.avatar.is_empty() {
      format!("https://cdn.discordapp.com/embed/avatars/{}.png", (contact.user >> 22) % 6)
   } else {
      let ext = if contact.avatar.starts_with("a_") { "gif" } else { "png" };
      format!(
         "https://cdn.discordapp.com/avatars/{}/{}.{ext}?size={size}",
         contact.user, contact.avatar
      )
   }
}

fn avatar(contact: &Contact, size: u32) -> Option<Node> {
   Node::create(0, &Component::Image(Image {
      url:    avatar_url(contact, size * 2),
      width:  size,
      height: size,
   }))
   .ok()
}

fn interactions(contact: &Contact) -> u64 {
   month_messages(contact) + round_div(contact.call_ms / 60_000, 5)
}

fn ranked() -> Vec<Contact> {
   let mut list = with_contacts(|contacts| contacts.clone());
   list.retain(|contact| month_messages(contact) > 0);
   list.sort_by_key(|contact| std::cmp::Reverse((interactions(contact), contact.last_at)));
   list.truncate(LIST_LIMIT);
   list
}

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;

fn section(title: &str, accent: u32) -> Option<(Node, Node)> {
   let card = kit::card(Some(title), Some(accent))?;
   let tiles = kit::row(0, Space::Sm)?;
   card.insert(&tiles, None);
   Some((card, tiles))
}

fn times(count: u64) -> String {
   if count == 1 { "1 time".to_owned() } else { format!("{count} times") }
}

fn tile(tiles: &Node, label: &str, value: &str, hint: Option<&str>, accent: u32) {
   kit::add(tiles, kit::stat(label, value, hint, Some(accent)));
}

fn person_node(contact: &Contact, can_go_back: bool) -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let name = contact.name.as_str();
   if can_go_back {
      let bar = kit::row(0, Space::Sm)?;
      kit::add(&bar, kit::button(BACK, "\u{2190} Back", ButtonStyle::Ghost));
      column.insert(&bar, None);
   }
   let header = Node::create(0, &Component::Row(velacord::plugin::ui::Stack {
      gap:   Space::Md,
      align: velacord::plugin::ui::Align::Center,
      wrap:  false,
   }))
   .ok()?;
   kit::add(&header, avatar(contact, 48));
   let identity = kit::column(0, Space::Xs)?;
   kit::add(&identity, kit::text(name, TextStyle::Heading));
   let total = contact.mine + contact.theirs;
   kit::add(
      &identity,
      kit::text(
         &format!("{} messages \u{b7} since {}", thousands(total), fmt_date(contact.first_at)),
         TextStyle::Muted,
      ),
   );
   header.insert(&identity, None);
   column.insert(&header, None);

   let (messages, tiles) = section("Messages", VIOLET)?;
   tile(&tiles, "You sent", &thousands(contact.mine), None, VIOLET);
   tile(&tiles, &format!("{name} sent"), &thousands(contact.theirs), None, VIOLET);
   let active = contact.active_days.max(contact.days.len() as u64);
   tile(&tiles, "Active days", &days_word(active), Some(&format!("{} in total", thousands(total))), VIOLET);
   column.insert(&messages, None);

   let my_avg = average(&contact.my_replies);
   let their_avg = average(&contact.their_replies);
   let median_hint = |samples: &[u64]| {
      let middle = median(samples);
      (middle > 0).then(|| format!("median {}", fmt_ms(middle)))
   };
   let (replies, tiles) = section("Response Time", BLUE)?;
   tile(&tiles, "You reply in", &fmt_ms(my_avg), median_hint(&contact.my_replies).as_deref(), BLUE);
   tile(
      &tiles,
      &format!("{name} replies in"),
      &fmt_ms(their_avg),
      median_hint(&contact.their_replies).as_deref(),
      BLUE,
   );
   let sample = contact.my_replies.len() + contact.their_replies.len();
   if sample > 0 {
      let faster = if my_avg > 0 && their_avg > 0 && my_avg < their_avg {
         "You're faster on average".to_owned()
      } else {
         format!("{name} is faster on average")
      };
      kit::add(
         &replies,
         kit::text(&format!("{faster} \u{b7} based on {sample} direct replies"), TextStyle::Muted),
      );
   }
   column.insert(&replies, None);

   let (talks, tiles) = section("Conversations", GREEN)?;
   let started = contact.started_by_me + contact.started_by_them;
   if started == 0 {
      kit::add(&talks, kit::text("Not enough data yet", TextStyle::Muted));
   } else {
      let mine = round_div(contact.started_by_me * 100, started);
      tile(&tiles, "Started by you", &format!("{mine}%"), Some(&times(contact.started_by_me)), GREEN);
      tile(
         &tiles,
         &format!("Started by {name}"),
         &format!("{}%", 100 - mine),
         Some(&times(contact.started_by_them)),
         GREEN,
      );
   }
   column.insert(&talks, None);

   if !contact.call_days.is_empty() {
      let (longest, current) = streaks(&contact.call_days);
      let (calls, tiles) = section("Voice Calls", AMBER)?;
      tile(&tiles, "Voice time", &fmt_minutes(contact.call_ms / 60_000), None, AMBER);
      tile(&tiles, "Days in call", &days_word(contact.call_days.len() as u64), None, AMBER);
      let hint = (current > 0).then(|| format!("current {}", days_word(current)));
      tile(&tiles, "Longest streak", &days_word(longest), hint.as_deref(), AMBER);
      column.insert(&calls, None);
   }
   Some(column)
}

fn empty_node(title: &str, hint: &str, can_go_back: bool) -> Option<Node> {
   let column = kit::column(0, Space::Sm)?;
   if can_go_back {
      let bar = kit::row(0, Space::Sm)?;
      kit::add(&bar, kit::button(BACK, "\u{2190} Back", ButtonStyle::Ghost));
      column.insert(&bar, None);
   }
   kit::add(&column, kit::text(title, TextStyle::Heading));
   kit::add(&column, kit::text(hint, TextStyle::Muted));
   Some(column)
}

fn picker_node(page: &mut Page) -> Option<Node> {
   let people = ranked();
   page.people = people.iter().map(|contact| contact.user).collect();
   if people.is_empty() {
      return empty_node(
         "No DM activity yet",
         "Send some DMs and check back \u{2014} the plugin only collects data going forward.",
         false,
      );
   }
   let column = kit::column(0, Space::Md)?;
   let header = kit::column(0, Space::Xs)?;
   kit::add(&header, kit::text("Top contacts this month", TextStyle::Heading));
   kit::add(
      &header,
      kit::text(
         "Click someone to see their stats. Open the dashboard from inside a DM to jump straight to that person.",
         TextStyle::Muted,
      ),
   );
   column.insert(&header, None);
   for (index, contact) in (0u32..).zip(&people) {
      let card = kit::card(None, None)?;
      let line = kit::row(0, Space::Md)?;
      kit::add(&line, kit::text(&format!("#{}", index + 1), TextStyle::Label));
      kit::add(&line, avatar(contact, 40));
      let words = kit::column(0, Space::Xs)?;
      kit::add(&words, kit::text(&contact.name, TextStyle::Heading));
      let mut summary = format!("{} messages", thousands(month_messages(contact)));
      let voice = contact.call_ms / 60_000;
      if voice > 0 {
         summary.push_str(&format!(" \u{b7} {voice}m voice"));
      }
      kit::add(&words, kit::text(&summary, TextStyle::Muted));
      line.insert(&words, None);
      kit::add(
         &line,
         kit::button(ROWS + index, "View stats \u{2192}", ButtonStyle::Secondary),
      );
      card.insert(&line, None);
      column.insert(&card, None);
   }
   Some(column)
}

fn refresh_page() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let can_go_back = page.pinned.is_none();
      let fresh = match page.showing {
         Some(user) => {
            match contact_by_user(user) {
               Some(contact) => person_node(&contact, can_go_back),
               None => {
                  empty_node(
                     "No DM data for this user yet",
                     "Send some messages and check back later \u{2014} the plugin only collects data going forward.",
                     can_go_back,
                  )
               },
            }
         },
         None => picker_node(page),
      };
      let Some(fresh) = fresh else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.remove(&old);
      }
      page.body.insert(&fresh, None);
      page.content = Some(fresh);
   });
}

fn show(user: Option<u64>) {
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.showing = user;
      }
   });
   refresh_page();
}

async fn dm_partner(channel: Option<u64>) -> Option<u64> {
   let channel = channel?;
   if let Some(contact) = contact_by_channel(channel) {
      return Some(contact.user);
   }
   if channel_kind(channel).await != Some(1) {
      return None;
   }
   partner_of(channel, current_user()?).await
}

async fn open_stats(place: &Place) {
   let partner = dm_partner(place.channel.or_else(|| current_place().channel)).await;
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_dialog(
         &Dialog {
            title:    "DM Stats".to_owned(),
            subtitle: None,
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )
      .ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
         people: Vec::new(),
         showing: partner,
         pinned: partner,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open DM Stats"),
   }
}

async fn wipe_all() {
   let picked = choose(
      Some("Wipe all data?".to_owned()),
      Some("Really wipe all locally collected DMStats data?".to_owned()),
      vec![
         Choice {
            label:  "Wipe".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      return;
   }
   with_contacts(Vec::clear);
   save_now();
   show(None);
   toast("All DM Stats data wiped");
}

fn export() {
   let (count, json) = with_contacts(|contacts| (contacts.len(), contacts.to_json()));
   if count == 0 {
      toast("There is nothing to export yet");
      return;
   }
   copy(&json);
   toast(&format!(
      "Copied DM Stats for {count} {} as JSON",
      if count == 1 { "person" } else { "people" }
   ));
}

fn button_label(contact: Option<&Contact>) -> String {
   let mut parts = vec!["DM Stats".to_owned()];
   if let Some(contact) = contact {
      if contact.their_last_reply > 0 {
         parts.push(format!("their last reply: {}", fmt_short(contact.their_last_reply)));
      }
      let theirs = average(&contact.their_replies);
      if theirs > 0 {
         parts.push(format!("their average: {}", fmt_short(theirs)));
      }
      let mine = average(&contact.my_replies);
      if mine > 0 {
         parts.push(format!("your average: {}", fmt_short(mine)));
      }
   }
   parts.join(" \u{b7} ")
}

fn sync_button(channel: Option<u64>, in_dm: bool) {
   if !in_dm {
      BUTTON.set(None);
      return;
   }
   let label = button_label(channel.and_then(contact_by_channel).as_ref());
   let look = kit::look(&label, ButtonStyle::Icon, Some(Icon::Svg(STATS_ICON.to_owned())));
   let updated = BUTTON.with_borrow_mut(|button| {
      let button = button.as_mut()?;
      if button.label != label {
         let _ = button.node.update(&look);
         button.label = label.clone();
      }
      Some(())
   });
   if updated.is_some() {
      return;
   }
   let made = Node::create(CHAT_BUTTON, &look)
      .and_then(|node| Ok((mount(Slot::ComposerActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(ChatButton {
            node,
            _mounted: mounted,
            label,
         }));
      },
      Err(err) => write(Level::Info, &format!("no chat bar button: {}", err.name())),
   }
}

async fn watch_chat() {
   if WATCHING.replace(true) {
      return;
   }
   loop {
      let place = current_place();
      let channel = place.channel;
      let in_dm = match channel {
         Some(channel) => match channel_kind(channel).await {
            Some(kind) => kind == 1,
            None => place.guild.is_none(),
         },
         None => false,
      };
      sync_button(channel, in_dm);
      sleep(WATCH_EVERY_MS).await;
   }
}

struct DmStats;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Open any direct message and see how long the other person takes to reply, how often each of you starts the conversation, and the days you have spent in voice calls together. Also warns you when someone you haven't written with in a long time suddenly sends a link or file, the typical sign of a hacked account. Everything is collected locally and the contents of your messages are never stored.",
   warning: "Saves names, message counts, reply times and call times for up to 200 people on this PC. Message text is not saved",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DmStats {
   async fn init() -> Result<(), String> {
      define_settings();
      OPTIONS.set(Some(load_options()));
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(
         HOOK_MESSAGE,
         GatewayEvent::MessageCreate.name(),
         all,
      )?];
      for (hook, event) in [
         (HOOK_VOICE, GatewayEvent::VoiceStateUpdate.name()),
         (HOOK_CALL, GatewayEvent::CallCreate.name()),
         (HOOK_GUILD, GatewayEvent::GuildCreate.name()),
         (HOOK_SUPPLEMENTAL, GatewayEvent::ReadySupplemental.name()),
      ] {
         match subscribe(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      let decorator = decorate(WARN_LINE, Decoration::MessageContent.name(), 0)
         .inspect_err(|err| write(Level::Info, &format!("no warning line: {}", err.name())))
         .ok();
      HELD.set(Some(Held {
         _hooks: hooks,
         decorator,
      }));
      defer(HOOK_WATCH, 0);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      if tag == HOOK_MESSAGE {
         on_message(&json).await;
      } else if options().track_voice {
         read_voice(&json);
      }
   }

   async fn deferred(tag: u32, id: u64) {
      match tag {
         HOOK_SAVE => save_later().await,
         HOOK_WATCH => watch_chat().await,
         HOOK_WARN => look_up_warning(id).await,
         _ => {},
      }
   }

   fn render(tag: u32, id: u64) -> Option<Rendered> {
      if tag != WARN_LINE || !options().warn {
         return None;
      }
      rendered_warning(id)
   }

   async fn setting_changed(key: String, _value: SettingValue) {
      OPTIONS.set(Some(load_options()));
      if key == "trackVoice" && !options().track_voice {
         VOICE.with_borrow_mut(HashMap::clear);
      }
      if key == "silenceWarning" || key == "silenceDays" || key == "ignoredUsers" {
         WARNINGS.with_borrow_mut(|warnings| *warnings = Warnings::default());
         HELD.with_borrow(|held| {
            if let Some(decorator) = held.as_ref().and_then(|held| held.decorator.as_ref()) {
               decorator.invalidate(None);
            }
         });
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => open_stats(&current_place()).await,
         "export" => export(),
         "wipe" => wipe_all().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (CHAT_BUTTON, Event::Press) => open_stats(&place).await,
         (BACK, Event::Press) => show(None),
         (tag, Event::Press) if tag >= ROWS => {
            let user = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .people
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .copied()
            });
            if user.is_some() {
               show(user);
            }
         },
         _ => {},
      }
   }
}
