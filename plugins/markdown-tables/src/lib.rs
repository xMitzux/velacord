mod table;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   rewrite_handler::Verdict,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::{
      intercept_requests,
      intercept_responses,
   },
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::{
      Kind,
      Value,
   },
   rewrite::{
      intercept,
      set_content,
   },
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

use crate::table::{
   Pair,
   render_tables,
   undraw,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Look {
   #[choice(value = "lines", label = "Drawn lines")]
   Lines,
   #[choice(value = "plain", label = "Plain characters")]
   Plain,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "look",
      title = "Table borders",
      description = "Drawn lines look neater, plain characters are easier to copy",
      default = Look::Lines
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
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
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
      let mine = author.is_some() && author == current_user();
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
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         control if u32::from(control) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(control))),
         other => out.push(other),
      }
   }
   out.push('"');
   out
}

fn rewrite_message(message: &Value, look: Look) -> bool {
   let Some(content) = message.get("content").and_then(|content| content.text()) else {
      return false;
   };
   let id = message.get("id").and_then(|id| id.unsigned());
   let author = message
      .get("author")
      .and_then(|author| author.get("id"))
      .and_then(|id| id.unsigned());
   let Some(drawn) = draw_message(id, author, &content, look) else {
      return false;
   };
   message.set("content", &json_text(&drawn))
}

struct MarkdownTables;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   tags: Hook,
   description: "Shows tables written with | and --- in messages as neat, lined up tables",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MarkdownTables {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|_| "This Discord version doesn't let plugins change new messages".to_owned())?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|_| "This Discord version doesn't let plugins change edited messages".to_owned())?,
      ];
      let interceptors = vec![
         intercept_responses(Hook::History.into(), &Route {
            method:   Some(Method::Get),
            endpoint: Api::Messages.into(),
         }),
         intercept_requests(Hook::Edited.into(), &Route {
            method:   Some(Method::Patch),
            endpoint: Api::Message.into(),
         }),
      ];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let Some(content) = payload.content() else {
         return Verdict::Keep;
      };
      let message = payload.message();
      let id = message.as_ref().and_then(|message| message.id());
      let author = message
         .as_ref()
         .and_then(|message| message.author())
         .and_then(|author| author.id());
      if let Some(drawn) = draw_message(id, author, &content, look()) {
         let _ = set_content(payload, &drawn);
      }
      Verdict::Keep
   }

   fn discord_request(_tag: Hook, request: Request, body: &Body) -> RequestVerdict {
      let Some(json) = body.json() else {
         return RequestVerdict::Keep;
      };
      let Some(content) = json.get("content").and_then(|content| content.text()) else {
         return RequestVerdict::Keep;
      };
      let source = STATE.with_borrow(|state| {
         let known = request.message.and_then(|id| state.own.get(&id));
         undraw(&content, known.map(Vec::as_slice))
      });
      match source {
         Some(source) if json.set("content", &json_text(&source)) => RequestVerdict::Replace(json.to_text()),
         _ => RequestVerdict::Keep,
      }
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let list = Value::parse(&body.text()?)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let look = look();
      let items = list.items();
      let mut changed = false;
      for message in &items {
         changed |= rewrite_message(message, look);
      }
      changed.then(|| {
         Response {
            status,
            body: format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(",")),
         }
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.look = Some(options.look));
      toast("Saved. Tables in messages that load from now on use the new borders");
   }
}
