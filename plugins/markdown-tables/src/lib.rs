mod table;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   Verdict,
   app,
   data::Kind,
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

use crate::table::{
   Pair,
   render_tables,
   undraw,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Look {
   #[offer(value = "lines", label = "Drawn lines")]
   Lines,
   #[offer(value = "plain", label = "Plain characters")]
   Plain,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "look",
      title = "Table borders",
      about = "Drawn lines look neater, plain characters are easier to copy",
      usual = Look::Lines
   )]
   look: Look,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   History,
   Edited,
}

#[derive(Default)]
struct State {
   hooks:        Vec<Listener>,
   interceptors: Vec<rest::Watch>,
   look:         Option<Look>,
   own:          HashMap<u64, Vec<Pair>>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn look() -> Look {
   STATE.with_borrow_mut(|state| *state.look.get_or_insert_with(|| Options::load().look))
}

fn draw_message(id: Option<u64>, author: Option<u64>, content: &str, look: Look) -> Option<String> {
   let drawn = render_tables(content, look);
   if let Some(id) = id {
      let mine = author.is_some() && author == app::me();
      STATE.with_borrow_mut(|state| {
         if !mine && !state.own.contains_key(&id) {
            return;
         }
         if let Some(drawn) = &drawn {
            state.own.insert(id, drawn.pairs.clone());
         } else if undraw(content, None).is_some() {
            state.own.insert(id, Vec::new());
         } else {
            state.own.remove(&id);
         }
      });
   }
   drawn.map(|drawn| drawn.text)
}

fn json_text(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn rewrite_message(message: &Tree, look: Look) -> bool {
   let Some(content) = message.text("content") else {
      return false;
   };
   let id = message.id("id");
   let author = message.id("author/id");
   let Some(drawn) = draw_message(id, author, &content, look) else {
      return false;
   };
   message.change("content", &json_text(&drawn))
}

struct MarkdownTables;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows tables written with | and --- in messages as neat, lined up tables",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MarkdownTables {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hooks = vec![
         events::listen_first(Hook::Created, Event::MessageCreate, all).map_err(|_| {
            "This Discord version doesn't let plugins change new messages".to_owned()
         })?,
         events::listen_first(Hook::Updated, Event::MessageUpdate, all).map_err(|_| {
            "This Discord version doesn't let plugins change edited messages".to_owned()
         })?,
      ];
      let interceptors = vec![
         rest::hold_answers(
            Hook::History,
            &Route::to(Endpoint::Messages).only(Method::Get),
         ),
         rest::hold_requests(
            Hook::Edited,
            &Route::to(Endpoint::Message).only(Method::Patch),
         ),
      ];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let Some(content) = payload.content() else {
         return true;
      };
      let message = payload.message();
      let id = message.as_ref().and_then(|message| message.id("id"));
      let author = message
         .as_ref()
         .and_then(|message| message.at("author"))
         .and_then(|author| author.id("id"));
      if let Some(drawn) = draw_message(id, author, &content, look()) {
         let _ = payload.put_text("content", &drawn);
      }
      true
   }

   fn asked(_tag: Hook, request: Request, body: &Tree) -> Verdict {
      let Some(json) = body.at("") else {
         return Verdict::Keep;
      };
      let Some(content) = json.text("content") else {
         return Verdict::Keep;
      };
      let source = STATE.with_borrow(|state| {
         let known = request.message.and_then(|id| state.own.get(&id));
         undraw(&content, known.map(Vec::as_slice))
      });
      match source {
         Some(source) if json.change("content", &json_text(&source)) => {
            Verdict::Swap(json.json(false))
         },
         _ => Verdict::Keep,
      }
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) {
         return None;
      }
      if body.sort() == Kind::List {
         let look = look();
         for message in body.items() {
            rewrite_message(&message, look);
         }
      }
      None
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.look = Some(options.look));
      screen::toast("Saved. Tables in messages that load from now on use the new borders");
   }
}
