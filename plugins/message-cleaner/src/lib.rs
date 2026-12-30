use velacord_sdk::{
   Spot,
   Tree,
   app,
   clock,
   coding,
   commands,
   commands::{
      Branch,
      Call,
      Field,
      Given,
      Slash,
      Takes,
      step,
   },
   menus::Choice,
   rest,
   rest::Method,
   screen,
   screen::Note,
};

const ONE_DAY: u64 = 86_400_000;
const MOST: i64 = 500;
const HISTORY_PAGES: usize = 60;
const PROGRESS_EVERY: u32 = 25;
const BETWEEN_SEARCHES: u32 = 1_500;
const MOST_TRIES: u32 = 5;

velacord_sdk::options! {
   pause_seconds = number(1.5),
      "Pause between deletes (seconds)",
      "Longer pauses are slower but safer. At least 0.5";

   skip_pinned = switch(on),
      "Keep pinned messages",
      "Pinned messages of yours are left alone";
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

velacord_sdk::memory! {
   PENDING: Option<Job>;
   RUNNING: Cell<bool>;
   STOPPING: Cell<bool>;
   OPTIONS: Option<Options>;
}

fn with_options<T>(read: impl FnOnce(&Options) -> T) -> T {
   OPTIONS.with_borrow_mut(|cached| read(cached.get_or_insert_with(Options::load)))
}

fn pause_ms() -> u32 {
   let seconds = with_options(|options| options.pause_seconds);
   let seconds = if seconds.is_finite() {
      seconds.clamp(0.5, 60.0)
   } else {
      1.5
   };
   (seconds * 1000.0).round() as u32
}

struct Found {
   id:      u64,
   content: String,
   pinned:  bool,
}

fn found_from(message: &Tree) -> Option<Found> {
   Some(Found {
      id:      message.id("id")?,
      content: message.text("content").unwrap_or_default(),
      pinned:  message.truth("pinned").unwrap_or(false),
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
      Some(needle) => {
         found
            .content
            .to_lowercase()
            .contains(&needle.to_lowercase())
      },
      None => true,
   }
}

fn next_try(body: &str) -> u32 {
   let seconds = Tree::parse(body)
      .and_then(|body| body.at("retry_after"))
      .and_then(|value| value.as_number())
      .unwrap_or(2.0);
   let seconds = if seconds.is_finite() {
      seconds.clamp(0.5, 120.0)
   } else {
      2.0
   };
   (seconds * 1000.0).round() as u32 + 250
}

enum Page {
   Hits(Vec<Found>),
   Unavailable,
}

async fn page_of_search(job: &Job, below: Option<u64>) -> Page {
   let mut path = match job.guild {
      Some(guild) => {
         format!(
            "/guilds/{guild}/messages/search?author_id={}&channel_id={}&include_nsfw=true",
            job.me, job.channel
         )
      },
      None => {
         format!(
            "/channels/{}/messages/search?author_id={}",
            job.channel, job.me
         )
      },
   };
   if let Some(below) = below.or(job.before) {
      path.push_str(&format!("&max_id={below}"));
   }
   if let Some(needle) = &job.contains {
      path.push_str(&format!("&content={}", coding::percent(needle)));
   }
   for _ in 0..MOST_TRIES {
      let Ok(response) = rest::get(path.clone()).await else {
         return Page::Unavailable;
      };
      match response.status {
         200 => {
            let Some(body) = response.body.tree() else {
               return Page::Unavailable;
            };
            let hits = body
               .list("messages")
               .into_iter()
               .filter_map(|hit| hit.items().into_iter().next())
               .filter_map(|message| {
                  let author = message.author();
                  let found = found_from(&message)?;
                  Some((found, author))
               })
               .filter(|(found, author)| wanted(job, found, *author))
               .map(|(found, _)| found)
               .collect();
            return Page::Hits(hits);
         },
         202 | 429 => app::sleep(next_try(&response.body.text())).await,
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
      let response = rest::get(path.clone()).await.ok()?;
      match response.status {
         200 => {
            let list = response.body.tree()?.items();
            let oldest = list.iter().filter_map(|message| message.id("id")).min();
            let hits = list
               .iter()
               .filter_map(|message| {
                  let author = message.author();
                  let found = found_from(message)?;
                  wanted(job, &found, author).then_some(found)
               })
               .collect();
            return Some((hits, oldest));
         },
         429 => app::sleep(next_try(&response.body.text())).await,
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
   let path = format!("/channels/{channel}/messages/{id}");
   for _ in 0..MOST_TRIES {
      let sent = rest::send(Method::Delete, path.clone(), None);
      let problem = match sent.await {
         Ok(answer) => {
            match answer.status {
               200..300 => return Deleted::Yes,
               404 => return Deleted::Gone,
               429 => {
                  app::sleep(next_try(&answer.body.text())).await;
                  continue;
               },
               status => format!("answered HTTP {status}"),
            }
         },
         Err(err) => format!("failed: {err:?}"),
      };
      app::warn(&format!("message-cleaner: delete {problem}"));
      break;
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
               screen::toast(&format!(
                  "Deleted {} of up to {} messages",
                  tally.deleted, job.count
               ));
            }
         },
         Deleted::Gone => {},
         Deleted::Failed => tally.failed += 1,
      }
      app::sleep(pause_ms()).await;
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
      match page_of_search(&job, below).await {
         Page::Hits(hits) => {
            searched = true;
            if hits.is_empty() {
               break;
            }
            below = hits.iter().map(|hit| hit.id).min();
            delete_all(&job, hits, &mut tally).await;
            app::sleep(BETWEEN_SEARCHES).await;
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
      screen::notify(&Note::new(
         "Cleanup stopped",
         &format!("Deleted {count} of yours before stopping.{failed}"),
      ));
   } else if tally.deleted == 0 && tally.failed == 0 {
      screen::toast("Found no messages of yours to delete here");
   } else {
      screen::notify(&Note::new(
         "Cleanup finished",
         &format!("Deleted {count} of yours in this chat.{failed}"),
      ));
   }
}

fn shape() -> Vec<Branch> {
   vec![
      step(
         "start",
         "Deletes your own messages in this chat, newest first",
         [
            Field::new(
               Takes::Whole,
               "count",
               "How many of your messages to delete, up to 500",
            )
            .needed()
            .within(1.0, 500.0),
            Field::new(
               Takes::Whole,
               "older-than-days",
               "Only messages older than this many days",
            )
            .within(0.0, 10_000.0),
            Field::text("contains", "Only messages that contain this text").up_to(200),
         ],
      ),
      step("stop", "Stops a cleanup that is running", Vec::new()),
   ]
}

fn choice(label: &str, danger: bool) -> Choice {
   Choice::new(label).risky_if(danger)
}

async fn start(invocation: Call, place: Spot) -> commands::Answer {
   if RUNNING.get() {
      screen::toast("A cleanup is already running. Use /cleanup stop to end it");
      return commands::Answer::Nothing;
   }
   let Some(channel) = place.channel else {
      screen::toast("Open a chat first");
      return commands::Answer::Nothing;
   };
   let Some(me) = app::me() else {
      screen::toast("Your account isn't ready yet. Try again in a moment");
      return commands::Answer::Nothing;
   };
   let mut count = 0i64;
   let mut days = None;
   let mut contains = None;
   for argument in invocation.given {
      match (argument.0.as_str(), argument.1) {
         ("count", Given::Whole(value)) => count = value,
         ("older-than-days", Given::Whole(value)) => days = Some(value.max(0) as u64),
         ("contains", Given::Text(text)) if !text.trim().is_empty() => {
            contains = Some(text.trim().to_owned())
         },
         _ => {},
      }
   }
   let count = count.clamp(1, MOST) as u32;
   let before = days
      .filter(|days| *days > 0)
      .map(|days| clock::first_id(app::clock().saturating_sub(days * ONE_DAY)));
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
   let picked = screen::ask(
      Some(format!("Delete up to {count} of your messages here?")),
      Some(format!(
         "Your own messages in this chat are deleted one by one, newest first{filter}. This can't be undone."
      )),
      vec![choice("Delete them", true), choice("Cancel", false)],
   )
   .await;
   if picked != Some(0) {
      screen::toast("Cleanup canceled");
      return commands::Answer::Nothing;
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
   app::later(Hook::Run, channel);
   screen::toast("Cleaning up: looking for your messages");
   commands::Answer::Nothing
}

struct MessageCleaner;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Deletes your own messages in a chat in bulk with /cleanup, with a count, an age and a text filter",
   warning: "Permanently deletes your own messages in the chat where you run /cleanup. Deleted messages can't be brought back",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageCleaner {
   async fn start() -> Result<(), String> {
      Slash::new("cleanup", "Deletes your own messages in this chat in bulk")
         .splits(shape())
         .needed(Hook::Cleanup)?;
      Ok(())
   }

   async fn run(_tag: Hook, invocation: Call) -> commands::Answer {
      let place = invocation.spot;
      if invocation.path.iter().any(|part| part == "stop") {
         if RUNNING.get() {
            STOPPING.set(true);
            screen::toast("Stopping the cleanup");
         } else {
            screen::toast("No cleanup is running");
         }
         return commands::Answer::Nothing;
      }
      start(invocation, place).await
   }

   async fn later(tag: Hook, _id: u64) {
      if tag != Hook::Run {
         return;
      }
      let Some(job) = PENDING.take() else {
         RUNNING.set(false);
         return;
      };
      run(job).await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
      screen::toast("Saved");
   }
}
