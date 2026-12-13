use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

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
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::find_message,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const KEPT: usize = 4096;
const ORANGE: u32 = 0xFFF0_B232;
const RED: u32 = 0xFFF2_3F43;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "threshold",
      title = "Mark from how many mentions",
      description = "A message is marked once it pings at least this many people and roles together",
      default = 5.0
   )]
   threshold: f64,
   #[setting(
      key = "everyone",
      title = "Also mark @everyone and @here",
      description = "Mark messages that really pinged everyone, even with few other mentions",
      default = true
   )]
   everyone: bool,
   #[setting(
      key = "own",
      title = "Mark my own messages",
      description = "Also mark messages you sent",
      default = false
   )]
   own: bool,
}

#[derive(Clone, Copy)]
struct Rules {
   threshold: usize,
   everyone:  bool,
   own:       bool,
}

impl Rules {
   fn from(options: &Options) -> Self {
      let threshold = if options.threshold.is_finite() && options.threshold >= 1.0 {
         options.threshold.round().min(1000.0) as usize
      } else {
         1
      };
      Self {
         threshold,
         everyone: options.everyone,
         own: options.own,
      }
   }
}

#[derive(Clone)]
struct Mark {
   text:  String,
   color: u32,
}

#[derive(Default)]
struct State {
   marks:     HashMap<u64, Option<Mark>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   decorator: Option<Decorator>,
   updates:   Option<Subscription>,
   rules:     Option<Rules>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn rules() -> Rules {
   STATE.with_borrow_mut(|state| *state.rules.get_or_insert_with(|| Rules::from(&Options::load())))
}

enum Ping {
   Everyone,
   Here,
}

fn mentions(content: &str) -> (usize, usize) {
   let mut people = HashSet::new();
   let mut roles = HashSet::new();
   let mut rest = content;
   while let Some(open) = rest.find("<@") {
      rest = &rest[open + 2..];
      let (is_role, body) = match rest.strip_prefix('&') {
         Some(body) => (true, body),
         None => (false, rest.strip_prefix('!').unwrap_or(rest)),
      };
      let digits = body.chars().take_while(char::is_ascii_digit).count();
      if digits == 0 || !body[digits..].starts_with('>') {
         continue;
      }
      let Ok(id) = body[..digits].parse::<u64>() else {
         continue;
      };
      if is_role {
         roles.insert(id);
      } else {
         people.insert(id);
      }
   }
   (people.len(), roles.len())
}

fn everyone_ping(json: &Value, content: &str) -> Option<Ping> {
   if json.get("mention_everyone").and_then(|flag| flag.boolean()) != Some(true) {
      return None;
   }
   if content.contains("@here") && !content.contains("@everyone") {
      Some(Ping::Here)
   } else {
      Some(Ping::Everyone)
   }
}

fn counted(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

fn judge(content: &str, json: &Value, author: Option<u64>, rules: Rules) -> Option<Mark> {
   if !rules.own && author.is_some() && author == current_user() {
      return None;
   }
   let (people, roles) = mentions(content);
   let mass = people + roles >= rules.threshold;
   let ping = rules.everyone.then(|| everyone_ping(json, content)).flatten();
   let mut parts = Vec::new();
   if people > 0 {
      parts.push(counted(people, "person", "people"));
   }
   if roles > 0 {
      parts.push(counted(roles, "role", "roles"));
   }
   match (ping, mass) {
      (Some(ping), _) => {
         let head = match ping {
            Ping::Everyone => "Pings everyone",
            Ping::Here => "Pings everyone online",
         };
         let text = if mass {
            format!("{head}, plus {}", parts.join(", "))
         } else {
            head.to_owned()
         };
         Some(Mark { text, color: RED })
      },
      (None, true) => Some(Mark {
         text:  format!("Mass mention: {}", parts.join(", ")),
         color: ORANGE,
      }),
      (None, false) => None,
   }
}

fn remember(id: u64, mark: Option<Mark>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      if state.marks.insert(id, mark).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.marks.remove(&old);
         }
      }
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.invalidate(Some(id));
      }
   });
}

struct MassMentionMarker;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Marks messages that ping a lot of people, roles or everyone at once, so mass pings stand out",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MassMentionMarker {
   async fn init() -> Result<(), String> {
      let decorator = decorate(0, Decoration::MessageHeader.name(), 0)
         .or_else(|_| decorate(0, Decoration::MessageContent.name(), 0))
         .map_err(|_| "This Discord version has no room on messages for plugins".to_owned())?;
      let updates = subscribe(0, Event::MessageUpdate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .inspect_err(|err| write(Level::Info, &format!("mass-mention-marker: no edit updates: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.updates = updates;
         state.rules = Some(Rules::from(&Options::load()));
      });
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let (Some(id), Some(content)) = (payload.id(), payload.content()) else {
         return;
      };
      let json = payload.json();
      remember(id, judge(&content, &json, payload.author(), rules()));
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let known = STATE.with_borrow(|state| state.marks.get(&id).cloned());
      let Some(mark) = known else {
         if STATE.with_borrow_mut(|state| state.pending.insert(id)) {
            defer(0, id);
         }
         return None;
      };
      let mark = mark?;
      Some(Rendered {
         pieces: vec![Piece {
            text:  mark.text,
            color: Some(mark.color),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let Some(message) = find_message(id).await else {
         remember(id, None);
         return;
      };
      let author = message.author().and_then(|author| author.id());
      let content = message.content().unwrap_or_default();
      let json = message.json();
      remember(id, judge(&content, &json, author, rules()));
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.rules = Some(Rules::from(&options));
         state.marks.clear();
         state.order.clear();
         state.pending.clear();
         if let Some(decorator) = state.decorator.as_ref() {
            decorator.invalidate(None);
         }
      });
      toast("Saved");
   }
}
