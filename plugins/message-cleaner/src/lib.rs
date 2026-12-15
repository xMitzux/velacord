use std::cell::{
   Cell,
   RefCell,
};

use velacord::plugin::{
   commands::{
      Branch,
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      Subcommand,
      declare_command,
   },
   discord,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      Choice,
      choose,
      notify,
      toast,
   },
};

const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;
const MOST: i64 = 500;
const HISTORY_PAGES: usize = 60;
const PROGRESS_EVERY: u32 = 25;
const SEARCH_GAP_MS: u32 = 1_500;
const MOST_TRIES: u32 = 5;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "pauseSeconds",
      title = "Pause between deletes (seconds)",
      description = "Longer pauses are slower but safer. At least 0.5",
      default = 1.5
   )]
   pause_seconds: f64,
   #[setting(
      key = "skipPinned",
      title = "Keep pinned messages",
      description = "Pinned messages of yours are left alone",
      default = true
   )]
   skip_pinned:   bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Cleanup,
   Run,
}

#[derive(Clone)]
struct Job {
   channel:  u64,
   guild:    Option<u64>,
   me:       u64,
   count:    u32,
   before:   Option<u64>,
   contains: Option<String>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PENDING: RefCell<Option<Job>> = const { RefCell::new(None) };
   static RUNNING: Cell<bool> = const { Cell::new(false) };
   static STOPPING: Cell<bool> = const { Cell::new(false) };
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
}

fn with_options<T>(read: impl FnOnce(&Options) -> T) -> T {
   OPTIONS.with_borrow_mut(|cached| read(cached.get_or_insert_with(Options::load)))
}

fn pause_ms() -> u32 {
   let seconds = with_options(|options| options.pause_seconds);
   let seconds = if seconds.is_finite() { seconds.clamp(0.5, 60.0) } else { 1.5 };
   (seconds * 1000.0).round() as u32
}

fn snowflake_at(ms: u64) -> u64 {
   ms.saturating_sub(DISCORD_EPOCH) << 22
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned())
}

fn encode(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 3);
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

struct Found {
   id:      u64,
   content: String,
   pinned:  bool,
}

fn found_from(message: &Value) -> Option<Found> {
   Some(Found {
      id:      id_of(message.get("id"))?,
      content: message.get("content").and_then(|text| text.text()).unwrap_or_default(),
      pinned:  message.get("pinned").and_then(|flag| flag.boolean()).unwrap_or(false),
   })
}

fn wanted(job: &Job, found: &Found, author: Option<u64>) -> bool {
   if author.is_some_and(|author| author != job.me) {
      return false;
   }
   if job.before.is_some_and(|before| found.id >= before) {
      return false;
   }
   if found.pinned && with_options(|options| options.skip_pinned) {
      return false;
   }
   match &job.contains {
      Some(needle) => found.content.to_lowercase().contains(&needle.to_lowercase()),
      None => true,
   }
}

fn retry_ms(body: &str) -> u32 {
   let seconds = Value::parse(body)
      .and_then(|body| body.get("retry_after"))
      .and_then(|value| value.number())
      .unwrap_or(2.0);
   let seconds = if seconds.is_finite() { seconds.clamp(0.5, 120.0) } else { 2.0 };
   (seconds * 1000.0).round() as u32 + 250
}

enum Page {
   Hits(Vec<Found>),
   Unavailable,
}

async fn search_page(job: &Job, below: Option<u64>) -> Page {
   let mut path = match job.guild {
      Some(guild) => {
         format!(
            "/guilds/{guild}/messages/search?author_id={}&channel_id={}&include_nsfw=true",
            job.me, job.channel
         )
      },
      None => format!("/channels/{}/messages/search?author_id={}", job.channel, job.me),
   };
   if let Some(below) = below.or(job.before) {
      path.push_str(&format!("&max_id={below}"));
   }
   if let Some(needle) = &job.contains {
      path.push_str(&format!("&content={}", encode(needle)));
   }
   for _ in 0..MOST_TRIES {
      let Ok(response) = discord::get(path.clone()).await else {
         return Page::Unavailable;
      };
      match response.status {
         200 => {
            let Some(body) = Value::parse(&response.body) else {
               return Page::Unavailable;
            };
            let hits = body
               .get("messages")
               .map(|list| list.items())
               .unwrap_or_default()
               .into_iter()
               .filter_map(|hit| hit.items().into_iter().next())
               .filter_map(|message| {
                  let author = message.get("author").and_then(|author| id_of(author.get("id")));
                  let found = found_from(&message)?;
                  Some((found, author))
               })
               .filter(|(found, author)| wanted(job, found, *author))
               .map(|(found, _)| found)
               .collect();
            return Page::Hits(hits);
         },
         202 | 429 => sleep(retry_ms(&response.body)).await,
         _ => return Page::Unavailable,
      }
   }
   Page::Unavailable
}

async fn history_page(job: &Job, before: Option<u64>) -> Option<(Vec<Found>, Option<u64>)> {
   let mut path = format!("/channels/{}/messages?limit=100", job.channel);
   if let Some(before) = before {
      path.push_str(&format!("&before={before}"));
   }
   for _ in 0..MOST_TRIES {
      let response = discord::get(path.clone()).await.ok()?;
      match response.status {
         200 => {
            let list = Value::parse(&response.body)?.items();
            let oldest = list.iter().filter_map(|message| id_of(message.get("id"))).min();
            let hits = list
               .iter()
               .filter_map(|message| {
                  let author = message.get("author").and_then(|author| id_of(author.get("id")));
                  let found = found_from(message)?;
                  wanted(job, &found, author).then_some(found)
               })
               .collect();
            return Some((hits, oldest));
         },
         429 => sleep(retry_ms(&response.body)).await,
         _ => return None,
      }
   }
   None
}

enum Deleted {
   Yes,
   Gone,
   Failed,
}

async fn delete(channel: u64, id: u64) -> Deleted {
   for _ in 0..MOST_TRIES {
      let request = Write {
         method: WriteMethod::Delete,
         path:   format!("/channels/{channel}/messages/{id}"),
         body:   None,
      };
      match send(request).await {
         Ok(response) if (200..300).contains(&response.status) => return Deleted::Yes,
         Ok(response) if response.status == 404 => return Deleted::Gone,
         Ok(response) if response.status == 429 => sleep(retry_ms(&response.body)).await,
         Ok(response) => {
            write(Level::Warn, &format!("message-cleaner: delete answered HTTP {}", response.status));
            return Deleted::Failed;
         },
         Err(err) => {
            write(Level::Warn, &format!("message-cleaner: delete failed: {err:?}"));
            return Deleted::Failed;
         },
      }
   }
   Deleted::Failed
}

struct Tally {
   deleted: u32,
   failed:  u32,
}

impl Tally {
   fn done(&self, job: &Job) -> bool {
      self.deleted >= job.count || STOPPING.get()
   }
}

async fn delete_all(job: &Job, found: Vec<Found>, tally: &mut Tally) {
   for message in found {
      if tally.done(job) {
         return;
      }
      match delete(job.channel, message.id).await {
         Deleted::Yes => {
            tally.deleted += 1;
            if tally.deleted % PROGRESS_EVERY == 0 && tally.deleted < job.count {
               toast(&format!("Deleted {} of up to {} messages", tally.deleted, job.count));
            }
         },
         Deleted::Gone => {},
         Deleted::Failed => tally.failed += 1,
      }
      sleep(pause_ms()).await;
   }
}

async fn run(job: Job) {
   let mut tally = Tally {
      deleted: 0,
      failed:  0,
   };
   let mut below = None;
   let mut searched = false;
   loop {
      if tally.done(&job) {
         break;
      }
      match search_page(&job, below).await {
         Page::Hits(hits) => {
            searched = true;
            if hits.is_empty() {
               break;
            }
            below = hits.iter().map(|hit| hit.id).min();
            delete_all(&job, hits, &mut tally).await;
            sleep(SEARCH_GAP_MS).await;
         },
         Page::Unavailable => break,
      }
   }
   if !searched {
      let mut before = None;
      for _ in 0..HISTORY_PAGES {
         if tally.done(&job) {
            break;
         }
         let Some((hits, oldest)) = history_page(&job, before).await else {
            break;
         };
         delete_all(&job, hits, &mut tally).await;
         match oldest {
            Some(oldest) => before = Some(oldest),
            None => break,
         }
      }
   }
   let stopped = STOPPING.replace(false);
   RUNNING.set(false);
   let count = match tally.deleted {
      1 => "1 message".to_owned(),
      count => format!("{count} messages"),
   };
   let failed = match tally.failed {
      0 => String::new(),
      1 => " 1 message could not be deleted.".to_owned(),
      failed => format!(" {failed} messages could not be deleted."),
   };
   if stopped {
      notify("Cleanup stopped", Some(&format!("Deleted {count} of yours before stopping.{failed}")), false);
   } else if tally.deleted == 0 && tally.failed == 0 {
      toast("Found no messages of yours to delete here");
   } else {
      notify("Cleanup finished", Some(&format!("Deleted {count} of yours in this chat.{failed}")), false);
   }
}

fn shape() -> CommandShape {
   CommandShape::Subcommands(vec![
      Branch::Subcommand(Subcommand {
         name:        "start".to_owned(),
         description: "Deletes your own messages in this chat, newest first".to_owned(),
         options:     vec![
            CommandOption {
               name: "count".to_owned(),
               description: "How many of your messages to delete, up to 500".to_owned(),
               kind: OptionKind::Integer,
               required: true,
               min_value: Some(1.0),
               max_value: Some(500.0),
               ..Default::default()
            },
            CommandOption {
               name: "older-than-days".to_owned(),
               description: "Only messages older than this many days".to_owned(),
               kind: OptionKind::Integer,
               required: false,
               min_value: Some(0.0),
               max_value: Some(10_000.0),
               ..Default::default()
            },
            CommandOption {
               name: "contains".to_owned(),
               description: "Only messages that contain this text".to_owned(),
               kind: OptionKind::Text,
               required: false,
               max_length: Some(200),
               ..Default::default()
            },
         ],
      }),
      Branch::Subcommand(Subcommand {
         name:        "stop".to_owned(),
         description: "Stops a cleanup that is running".to_owned(),
         options:     Vec::new(),
      }),
   ])
}

fn choice(label: &str, danger: bool) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: None,
      danger,
   }
}

async fn start(invocation: Invocation, place: Place) -> Outcome {
   if RUNNING.get() {
      toast("A cleanup is already running. Use /cleanup stop to end it");
      return Outcome::None;
   }
   let Some(channel) = place.channel else {
      toast("Open a chat first");
      return Outcome::None;
   };
   let Some(me) = current_user() else {
      toast("Your account isn't ready yet. Try again in a moment");
      return Outcome::None;
   };
   let mut count = 0i64;
   let mut days = None;
   let mut contains = None;
   for argument in invocation.arguments {
      match (argument.name.as_str(), argument.value) {
         ("count", OptionValue::Integer(value)) => count = value,
         ("older-than-days", OptionValue::Integer(value)) => days = Some(value.max(0) as u64),
         ("contains", OptionValue::Text(text)) if !text.trim().is_empty() => contains = Some(text.trim().to_owned()),
         _ => {},
      }
   }
   let count = count.clamp(1, MOST) as u32;
   let before = days.filter(|days| *days > 0).map(|days| snowflake_at(now().saturating_sub(days * DAY_MS)));
   let mut details = Vec::new();
   if let Some(days) = days.filter(|days| *days > 0) {
      details.push(format!("older than {days} days"));
   }
   if let Some(needle) = &contains {
      details.push(format!("containing \"{needle}\""));
   }
   let filter = if details.is_empty() {
      String::new()
   } else {
      format!(", only those {}", details.join(" and "))
   };
   let picked = choose(
      Some(format!("Delete up to {count} of your messages here?")),
      Some(format!(
         "Your own messages in this chat are deleted one by one, newest first{filter}. This can't be undone."
      )),
      vec![choice("Delete them", true), choice("Cancel", false)],
   )
   .await;
   if picked != Some(0) {
      toast("Cleanup canceled");
      return Outcome::None;
   }
   PENDING.set(Some(Job {
      channel,
      guild: place.guild,
      me,
      count,
      before,
      contains,
   }));
   RUNNING.set(true);
   STOPPING.set(false);
   defer(Hook::Run.into(), channel);
   toast("Cleaning up: looking for your messages");
   Outcome::None
}

struct MessageCleaner;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [discord_write],
   description: "Deletes your own messages in a chat in bulk with /cleanup, with a count, an age and a text filter",
   warning: "Permanently deletes your own messages in the chat where you run /cleanup. Deleted messages can't be brought back",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageCleaner {
   async fn init() -> Result<(), String> {
      let command = declare_command(
         Hook::Cleanup.into(),
         "cleanup",
         "Deletes your own messages in this chat in bulk",
         None,
         &shape(),
      )
      .map_err(|_| "Couldn't add the /cleanup command".to_owned())?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: Hook, invocation: Invocation, place: Place) -> Outcome {
      if invocation.path.iter().any(|part| part == "stop") {
         if RUNNING.get() {
            STOPPING.set(true);
            toast("Stopping the cleanup");
         } else {
            toast("No cleanup is running");
         }
         return Outcome::None;
      }
      start(invocation, place).await
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag != Hook::Run {
         return;
      }
      let Some(job) = PENDING.take() else {
         RUNNING.set(false);
         return;
      };
      run(job).await;
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
      toast("Saved");
   }
}
