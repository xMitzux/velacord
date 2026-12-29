use velacord_sdk::ToJson as _;
mod blocklist;

use std::cell::RefCell;

use blocklist::Blocklist;
use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const MOST_REFILLS: usize = 5;
const REFILL_SIZE: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Live,
   History,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "blockedWords",
      title = "Blocked words",
      about = "One word or phrase per line. Commas separate them too, except when they are regular expressions",
      usual = "",
      lines
   )]
   blocked_words:        String,
   #[option(
      key = "useRegex",
      title = "Treat entries as regular expressions",
      about = "Each line is one pattern and matches anywhere in a message, also inside words",
      usual = false
   )]
   use_regex:            bool,
   #[option(key = "caseSensitive", title = "Case sensitive", usual = false)]
   case_sensitive:       bool,
   #[option(key = "checkEmbeds", title = "Also check embeds", usual = true)]
   check_embeds:         bool,
   #[option(
      key = "notifyInvalidRegex",
      title = "Warn on invalid regular expressions",
      about = "Tells you when a pattern has a mistake and is skipped",
      usual = true
   )]
   notify_invalid_regex: bool,
}

#[derive(Default)]
struct State {
   blocklist:     Blocklist,
   subscriptions: Vec<Listener>,
   interceptor:   Option<rest::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

struct Window {
   limit: usize,
   newer: bool,
}

impl Window {
   fn of(query: &[(String, String)]) -> Option<Self> {
      let value = |name: &str| {
         query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
      };
      Some(Self {
         limit: value("limit")?.parse().ok()?,
         newer: value("after").is_some(),
      })
   }

   fn edge(&self, messages: &[Tree]) -> Option<u64> {
      let ids = messages.iter().filter_map(|message| id_in(message));
      if self.newer { ids.max() } else { ids.min() }
   }

   fn path(&self, channel: u64, edge: u64) -> String {
      let side = if self.newer { "after" } else { "before" };
      format!("/channels/{channel}/messages?{side}={edge}&limit={REFILL_SIZE}")
   }

   fn extend(&self, kept: &mut Vec<Tree>, mut visible: Vec<Tree>) {
      let missing = self.limit.saturating_sub(kept.len());
      let spare = visible.len().saturating_sub(missing);
      if self.newer {
         visible.drain(..spare);
         kept.splice(0..0, visible);
      } else {
         visible.truncate(missing);
         kept.extend(visible);
      }
   }
}

fn id_in(object: &Tree) -> Option<u64> {
   let id = object.at("id")?;
   id.as_id().or_else(|| id.as_text()?.parse().ok())
}

fn is_mine(message: &Tree) -> bool {
   let author = message.at("author").as_ref().and_then(id_in);
   author.is_some() && author == app::me()
}

fn is_blocked(message: &Tree) -> bool {
   STATE.with_borrow(|state| state.blocklist.hides(message)) && !is_mine(message)
}

fn apply(options: &Options) {
   let (blocklist, broken) = Blocklist::from_options(options);
   STATE.with_borrow_mut(|state| state.blocklist = blocklist);
   for (line, reason) in &broken {
      app::warn(&format!(
         "block-keywords: the pattern in line {line} is skipped: {reason}"
      ));
   }
   if options.notify_invalid_regex && !broken.is_empty() {
      let what = if broken.len() == 1 {
         "1 pattern has"
      } else {
         "Some patterns have"
      };
      screen::toast(&format!(
         "Block Keywords: {what} a mistake and won't hide anything"
      ));
   }
}

async fn load(path: String) -> Option<Vec<Tree>> {
   match rest::get(path).await {
      Ok(response) if response.status == 200 => response.body.tree().map(|list| list.items()),
      Ok(response) => {
         app::warn(&format!(
            "block-keywords: loading more messages answered {}",
            response.status
         ));
         None
      },
      Err(err) => {
         app::warn(&format!(
            "block-keywords: loading more messages failed: {}",
            err.name()
         ));
         None
      },
   }
}

async fn refill(channel: u64, window: &Window, edge: u64, kept: &mut Vec<Tree>) {
   let mut next = Some(edge);
   for _ in 0..MOST_REFILLS {
      let Some(from) = next.filter(|_| kept.len() < window.limit) else {
         return;
      };
      let Some(more) = load(window.path(channel, from)).await else {
         return;
      };
      let reached_end = more.len() < REFILL_SIZE;
      next = window.edge(&more).filter(|_| !reached_end);
      let visible = more
         .into_iter()
         .filter(|message| !is_blocked(message))
         .collect();
      window.extend(kept, visible);
   }
}

struct BlockKeywords;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Keeps messages with words you don't want to read out of your chats",
   version: "1.0.5",
   author: "Velacord",
   enabled: false,
   restart: true,
)]
impl Plugin for BlockKeywords {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      let subscriptions = vec![
         events::listen_first(Hook::Live, Event::MessageCreate, everywhere)?,
         events::listen_first(Hook::Live, Event::MessageUpdate, everywhere)?,
      ];
      let interceptor = rest::hold_answers(
         Hook::History,
         &Route::to(Endpoint::Messages).only(Method::Get),
      );
      STATE.with_borrow_mut(|state| {
         state.subscriptions = subscriptions;
         state.interceptor = Some(interceptor);
      });
      apply(&Options::load());
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if is_blocked(payload) { false } else { true }
   }

   async fn held(_tag: Hook, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.blocklist.is_empty()) {
         return None;
      }
      let loaded = body.at("")?.items();
      let count = loaded.len();
      let full_page = Window::of(&request.query)
         .filter(|window| count >= window.limit)
         .and_then(|window| Some((window.edge(&loaded)?, window)));
      let mut kept = loaded
         .into_iter()
         .filter(|message| !is_blocked(message))
         .collect::<Vec<_>>();
      if kept.len() == count {
         return None;
      }
      if let (Some(channel), Some((edge, window))) = (request.channel, &full_page) {
         refill(channel, window, *edge, &mut kept).await;
      }
      Some((status, kept.to_json()))
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
