use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event as UiEvent,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      Held as Step,
      defer,
      delays,
      now,
      sleep,
   },
   http::{
      Method,
      Request,
      fetch,
   },
   json::Value as Json,
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      define,
   },
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
   },
};
use velacord_sdk::Event;

mod arrivals;
mod kit;
mod page;
mod verdict;

use verdict::{
   Answer,
   Cause,
   Findings,
   Held,
   LATE_MESSAGE_MS,
   causes,
   middle,
   seconds,
};

const DISCORD: &str = "https://discord.com/api/v9/gateway";
const STATUS: &str = "https://discordstatus.com/api/v2/summary.json";
const TRIES: usize = 3;
const RECENT_MS: u64 = 10 * 60_000;
const TICK_MS: u32 = 15_000;

const HOOK_MESSAGE: u32 = 1;
const TICK: u32 = 2;
const COMMAND: u32 = 3;
const CHECK: u32 = 4;
const PAGE_ROOT: u32 = 10;

const GREEN: u32 = 0x57_F287;
const YELLOW: u32 = 0xF0_B232;
const RED: u32 = 0xED_4245;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Default)]
struct State {
   message: Option<Subscription>,
   command: Option<Command>,
   last:    Option<Findings>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static CHECKING: Cell<bool> = const { Cell::new(false) };
}

async fn ask(url: &str) -> (Answer, Option<Vec<u8>>) {
   let started = now();
   let answer = fetch(Request {
      method:  Method::Get,
      url:     url.to_owned(),
      headers: Vec::new(),
      body:    None,
   })
   .await;
   let took = now().saturating_sub(started);
   match answer {
      Ok(response) if response.status == 200 => (Answer::Took(took), Some(response.body)),
      Ok(response) => {
         write(Level::Info, &format!("{url} answered with HTTP {}", response.status));
         (Answer::Failed, None)
      },
      Err(err) => {
         write(Level::Info, &format!("{url} didn't answer: {err:?}"));
         (Answer::Failed, None)
      },
   }
}

async fn ask_often(url: &str) -> (Answer, Option<Vec<u8>>) {
   let mut answers = Vec::new();
   let mut body = None;
   for _ in 0..TRIES {
      let (answer, text) = ask(url).await;
      answers.push(answer);
      body = text.or(body);
      if answer == Answer::Failed {
         break;
      }
   }
   (middle(answers), body)
}

fn reported_trouble(body: &[u8]) -> Option<String> {
   let json = Json::parse(&String::from_utf8_lossy(body))?;
   json
      .get("incidents")?
      .items()
      .iter()
      .filter(|incident| {
         incident
            .get("impact")
            .and_then(|impact| impact.text())
            .is_some_and(|impact| impact != "none")
      })
      .find_map(|incident| incident.get("name")?.text())
}

fn slowest_plugin(from: u64) -> Option<Held> {
   delays()
      .into_iter()
      .filter(|delay| delay.at >= from)
      .max_by_key(|delay| delay.ms)
      .map(|delay| {
         Held {
            plugin:  delay.plugin,
            ms:      delay.ms,
            sending: delay.held == Step::Sending,
         }
      })
}

fn late_messages(from: u64) -> usize {
   arrivals::since(from)
      .unwrap_or_default()
      .into_iter()
      .filter(|late| *late >= LATE_MESSAGE_MS)
      .count()
}

async fn check() {
   if CHECKING.replace(true) {
      return;
   }
   page::fill(build());
   let (discord, _) = ask_often(DISCORD).await;
   let (internet, status) = ask_often(STATUS).await;
   let from = now().saturating_sub(RECENT_MS);
   let findings = Findings {
      discord,
      internet,
      trouble: status.as_deref().and_then(reported_trouble),
      late: late_messages(from),
      held: slowest_plugin(from),
   };
   STATE.with_borrow_mut(|state| state.last = Some(findings));
   CHECKING.set(false);
   page::fill(build());
}

fn explain(cause: Cause, findings: &Findings) -> (u32, &'static str, String) {
   match cause {
      Cause::Internet => (
         RED,
         "It's your internet",
         "Discord and another website both answer slowly or not at all.\n\
          Check your Wi-Fi or hotspot, or stop big downloads."
            .to_owned(),
      ),
      Cause::Discord => (
         RED,
         "It's Discord",
         findings.trouble.as_ref().map_or_else(
            || {
               "Discord answers slowly or not at all, but your internet works.\n\
                You can only wait until it gets better."
                  .to_owned()
            },
            |trouble| format!("Discord reports a problem: {trouble}\nYou can only wait until it's fixed."),
         ),
      ),
      Cause::Plugin => {
         let held = findings.held.as_ref();
         let name = held.map_or("A plugin", |held| held.plugin.as_str());
         let step = if held.is_some_and(|held| held.sending) {
            "a message you sent"
         } else {
            "a chat while it loaded"
         };
         let took = seconds(held.map_or(0, |held| u64::from(held.ms)));
         (
            YELLOW,
            "It's a Velacord plugin",
            format!("{name} held up {step} for {took}.\nTurn it off for a while and see if it gets better."),
         )
      },
      Cause::Connection => (
         YELLOW,
         "Your connection to Discord drops out",
         "Some messages reached you late, but Discord and your internet answer fine right now.\n\
          This often happens when the connection breaks for a short time. Try another Wi-Fi or a cable."
            .to_owned(),
      ),
      Cause::Nothing => (
         GREEN,
         "Everything looks fine",
         "Nothing is slow right now.\nCheck again at the moment it lags.".to_owned(),
      ),
   }
}

fn answer_tile(label: &str, hint: &str, answer: Option<Answer>) -> Option<Node> {
   let (value, color) = match answer {
      None => ("\u{2014}".to_owned(), BLUE),
      Some(Answer::Failed) => ("No answer".to_owned(), RED),
      Some(Answer::Took(ms)) if Answer::Took(ms).slow() => (seconds(ms), YELLOW),
      Some(Answer::Took(ms)) => (seconds(ms), GREEN),
   };
   kit::stat(label, &value, Some(hint), Some(color))
}

fn arrival_tile(from: u64) -> Option<Node> {
   let hint = "slowest in 10 minutes";
   match arrivals::since(from).and_then(|late| late.into_iter().max()) {
      None => kit::stat("Messages to you", "\u{2014}", Some("not enough messages yet"), Some(BLUE)),
      Some(late) if late >= LATE_MESSAGE_MS => {
         kit::stat("Messages to you", &seconds(late), Some(hint), Some(YELLOW))
      },
      Some(late) => kit::stat("Messages to you", &seconds(late), Some(hint), Some(GREEN)),
   }
}

fn plugin_tile(from: u64) -> Option<Node> {
   match slowest_plugin(from) {
      None => kit::stat("Velacord plugins", "No delay", Some("in 10 minutes"), Some(GREEN)),
      Some(held) => {
         let color = if held.ms >= verdict::SLOW_PLUGIN_MS {
            YELLOW
         } else {
            GREEN
         };
         kit::stat(
            "Velacord plugins",
            &seconds(u64::from(held.ms)),
            Some(&format!("longest: {}", held.plugin)),
            Some(color),
         )
      },
   }
}

fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let from = now().saturating_sub(RECENT_MS);
   let findings = STATE.with_borrow(|state| state.last.clone());
   let checking = CHECKING.get();
   if checking {
      let card = kit::card(Some("Checking"), Some(BLUE))?;
      kit::add(&card, kit::text("This takes a few seconds.", TextStyle::Body));
      column.insert(&card, None);
   } else if let Some(findings) = &findings {
      for cause in causes(findings) {
         let (color, title, text) = explain(cause, findings);
         let card = kit::card(Some(title), Some(color))?;
         for line in text.lines() {
            kit::add(&card, kit::text(line, TextStyle::Body));
         }
         column.insert(&card, None);
      }
   } else {
      let card = kit::card(Some("Is Discord slow right now?"), Some(BLUE))?;
      kit::add(
         &card,
         kit::text("Press the button and see where the lag comes from.", TextStyle::Body),
      );
      column.insert(&card, None);
   }
   let tiles = kit::row(0, Space::Sm)?;
   let shown = findings.as_ref().filter(|_| !checking);
   kit::add(&tiles, answer_tile("Discord", "time to answer", shown.map(|found| found.discord)));
   kit::add(&tiles, answer_tile("Internet", "time to answer", shown.map(|found| found.internet)));
   kit::add(&tiles, arrival_tile(from));
   kit::add(&tiles, plugin_tile(from));
   column.insert(&tiles, None);
   if !checking {
      let label = if findings.is_some() { "Check again" } else { "Check now" };
      kit::add(&column, kit::button(CHECK, label, ButtonStyle::Primary));
   }
   kit::add(
      &column,
      kit::text(
         "The check opens discord.com and discordstatus.com, without your account.",
         TextStyle::Muted,
      ),
   );
   kit::add(
      &column,
      kit::text("Nothing is saved. The times are gone when you close Discord.", TextStyle::Muted),
   );
   Some(column)
}

fn open() {
   if page::open("Lag check", PAGE_ROOT) {
      page::fill(build());
   }
}

struct LagCheck;

#[velacord_sdk::plugin(
   grants: [gateway, http],
   description: "Shows if lag comes from Discord, your internet or a Velacord plugin. Open it with /lag",
   warning: "When you press Check now, it opens discord.com and discordstatus.com without your account. Both see your IP address, like with every website. Nothing is saved",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for LagCheck {
   async fn init() -> Result<(), String> {
      define(&[Spec {
         key:         "open".to_owned(),
         title:       "Open the lag check".to_owned(),
         description: Some("Shows where the lag comes from".to_owned()),
         kind:        Kind::Button(None),
      }]);
      let message = subscribe(HOOK_MESSAGE, Event::MessageCreate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .inspect_err(|err| write(Level::Info, &format!("new messages are not timed: {err:?}")))
      .ok();
      let command = register(COMMAND, "lag", "See where the lag comes from", None)
         .inspect_err(|err| write(Level::Info, &format!("no /lag: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.message = message;
         state.command = command;
      });
      defer(TICK, 0);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      if let Some(message) = payload.id() {
         arrivals::arrived(message, now());
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         TICK => {
            loop {
               arrivals::awake(now());
               sleep(TICK_MS).await;
            }
         },
         CHECK => check().await,
         _ => {},
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn ui_event(tag: u32, event: UiEvent, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, UiEvent::Dismissed) => page::close(),
         (CHECK, UiEvent::Press) => defer(CHECK, 0),
         _ => {},
      }
   }
}
