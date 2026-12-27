mod blocklist;

use std::cell::RefCell;

use blocklist::Blocklist;
use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
      get,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

const MOST_REFILLS: usize = 5;
const REFILL_SIZE: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Live,
   History,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "blockedWords",
      title = "Blocked words",
      description = "One word or phrase per line. Commas separate them too, except when they are regular expressions",
      default = "",
      multiline
   )]
   blocked_words:        String,
   #[setting(
      key = "useRegex",
      title = "Treat entries as regular expressions",
      description = "Each line is one pattern and matches anywhere in a message, also inside words",
      default = false
   )]
   use_regex:            bool,
   #[setting(key = "caseSensitive", title = "Case sensitive", default = false)]
   case_sensitive:       bool,
   #[setting(key = "checkEmbeds", title = "Also check embeds", default = true)]
   check_embeds:         bool,
   #[setting(
      key = "notifyInvalidRegex",
      title = "Warn on invalid regular expressions",
      description = "Tells you when a pattern has a mistake and is skipped",
      default = true
   )]
   notify_invalid_regex: bool,
}

#[derive(Default)]
struct State {
   blocklist:     Blocklist,
   subscriptions: Vec<Subscription>,
   interceptor:   Option<Interceptor>,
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

   fn edge(&self, messages: &[Value]) -> Option<u64> {
      let ids = messages.iter().filter_map(|message| id_in(message));
      if self.newer { ids.max() } else { ids.min() }
   }

   fn path(&self, channel: u64, edge: u64) -> String {
      let side = if self.newer { "after" } else { "before" };
      format!("/channels/{channel}/messages?{side}={edge}&limit={REFILL_SIZE}")
   }

   fn extend(&self, kept: &mut Vec<Value>, mut visible: Vec<Value>) {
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

fn id_in(object: &Value) -> Option<u64> {
   let id = object.get("id")?;
   id.unsigned().or_else(|| id.text()?.parse().ok())
}

fn is_mine(message: &Value) -> bool {
   let author = message.get("author").as_ref().and_then(id_in);
   author.is_some() && author == current_user()
}

fn is_blocked(message: &Value) -> bool {
   STATE.with_borrow(|state| state.blocklist.hides(message)) && !is_mine(message)
}

fn apply(options: &Options) {
   let (blocklist, broken) = Blocklist::from_options(options);
   STATE.with_borrow_mut(|state| state.blocklist = blocklist);
   for (line, reason) in &broken {
      write(Level::Warn, &format!("block-keywords: the pattern in line {line} is skipped: {reason}"));
   }
   if options.notify_invalid_regex && !broken.is_empty() {
      let what = if broken.len() == 1 { "1 pattern has" } else { "Some patterns have" };
      toast(&format!("Block Keywords: {what} a mistake and won't hide anything"));
   }
}

async fn load(path: String) -> Option<Vec<Value>> {
   match get(path).await {
      Ok(response) if response.status == 200 => Value::parse(&response.body).map(|list| list.items()),
      Ok(response) => {
         write(Level::Warn, &format!("block-keywords: loading more messages answered {}", response.status));
         None
      },
      Err(err) => {
         write(Level::Warn, &format!("block-keywords: loading more messages failed: {}", err.name()));
         None
      },
   }
}

async fn refill(channel: u64, window: &Window, edge: u64, kept: &mut Vec<Value>) {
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
   settings: Options,
   grants: [rewrite, discord_write],
   description: "Keeps messages with words you don't want to read out of your chats",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
   restart: true,
)]
impl Plugin for BlockKeywords {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let subscriptions = vec![
         intercept(Hook::Live.into(), Event::MessageCreate.name(), everywhere)?,
         intercept(Hook::Live.into(), Event::MessageUpdate.name(), everywhere)?,
      ];
      let interceptor = intercept_responses(Hook::History.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      STATE.with_borrow_mut(|state| {
         state.subscriptions = subscriptions;
         state.interceptor = Some(interceptor);
      });
      apply(&Options::load());
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      if is_blocked(&payload.json()) {
         Verdict::Drop
      } else {
         Verdict::Keep
      }
   }

   async fn discord_rewrite_response(_tag: Hook, request: Request, status: u16, body: &Body) -> Option<Response> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.blocklist.is_empty()) {
         return None;
      }
      let loaded = body.json()?.items();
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
      Some(Response {
         status,
         body: kept.to_json(),
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
