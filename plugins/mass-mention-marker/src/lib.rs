use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   past,
   screen,
};

const ORANGE: u32 = 0xFFF0_B232;
const RED: u32 = 0xFFF2_3F43;

velacord_sdk::options! {
   threshold = number(5.0),
      "Mark from how many mentions",
      "A message is marked once it pings at least this many people and roles together";

   everyone = switch(on),
      "Also mark @everyone and @here",
      "Mark messages that really pinged everyone, even with few other mentions";

   own = switch(off),
      "Mark my own messages",
      "Mark what you sent too";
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

#[derive(Clone, PartialEq)]
struct Mark {
   text:  String,
   color: u32,
}

#[derive(Default)]
struct State {
   marks: Notes<Mark>,
   rules: Option<Rules>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn rules() -> Rules {
   STATE.with_borrow_mut(|state| {
      *state
         .rules
         .get_or_insert_with(|| Rules::from(&Options::load()))
   })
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

fn everyone_ping(json: &Tree, content: &str) -> Option<Ping> {
   if json.truth("mention_everyone") != Some(true) {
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

fn judge(content: &str, json: &Tree, author: Option<u64>, rules: Rules) -> Option<Mark> {
   if !rules.own && author.is_some() && author == app::me() {
      return None;
   }
   let (people, roles) = mentions(content);
   let mass = people + roles >= rules.threshold;
   let ping = rules
      .everyone
      .then(|| everyone_ping(json, content))
      .flatten();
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
      (None, true) => {
         Some(Mark {
            text:  format!("Mass mention: {}", parts.join(", ")),
            color: ORANGE,
         })
      },
      (None, false) => None,
   }
}

fn note(id: u64, mark: Option<Mark>) {
   STATE.with_borrow_mut(|state| state.marks.set(id, mark));
}

struct MassMentionMarker;

#[velacord_sdk::plugin(
   options: Options,
   description: "Marks messages that ping a lot of people, roles or everyone at once, so mass pings stand out",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MassMentionMarker {
   async fn start() -> Result<(), String> {
      events::listen(0u32, Event::MessageUpdate, Only::ALL).offer("no edit updates");
      STATE.with_borrow_mut(|state| {
         state.rules = Some(Rules::from(&Options::load()));
         [Place::MessageHeader, Place::MessageContent]
            .into_iter()
            .any(|place| state.marks.draws_at(0u32, place, 0).is_ok())
            .then_some(())
            .ok_or_else(|| "This Discord version has no room on messages for plugins".to_owned())
      })
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let (Some(id), Some(content)) = (message.id("id"), message.content()) {
         note(id, judge(&content, message, message.author(), rules()));
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let mark = state.marks.of(id, 0u32)?;
         Some(Drawing::words(&mark.text, mark.color))
      })
   }

   async fn later(_tag: u32, id: u64) {
      let mark = past::message(id).await.and_then(|message| {
         let content = message.content().unwrap_or_default();
         judge(&content, &message, message.author(), rules())
      });
      note(id, mark);
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.rules = Some(Rules::from(&options));
         state.marks.start_over();
      });
      screen::toast("Saved");
   }
}
