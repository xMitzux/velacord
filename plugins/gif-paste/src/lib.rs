use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::discord_write_handler::RequestVerdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
      favorite_gifs,
   },
   discord_write::{
      intercept_requests,
      intercept_responses,
   },
   entities::Body,
   host::{
      defer,
      now,
      sleep,
   },
   json::Value,
   ui::{
      copy,
      insert_composer,
      toast,
   },
};
use velacord_sdk::Api;

const ALLOW_MS: u64 = 10 * 60 * 1000;
const MOST_SEEN: usize = 4_000;
const TRIES: usize = 10;
const TRY_GAP: u32 = 100;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Send,
   Gifs,
}

#[derive(Default)]
struct State {
   seen:     HashSet<String>,
   allowed:  Vec<(String, u64)>,
   pending:  Vec<String>,
   hooks:    Vec<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn remember(url: &str) {
   STATE.with_borrow_mut(|state| {
      if state.seen.len() >= MOST_SEEN {
         state.seen.clear();
      }
      state.seen.insert(url.to_owned());
   });
}

fn collect(value: &Value) {
   match value.kind() {
      velacord::plugin::json::Kind::Array => {
         for item in value.items() {
            collect(&item);
         }
      },
      velacord::plugin::json::Kind::Object => {
         if let Some(url) = value.get("url").and_then(|url| url.text())
            && url.starts_with("http")
         {
            remember(&url);
         }
         for (_, child) in value.entries() {
            if matches!(
               child.kind(),
               velacord::plugin::json::Kind::Array | velacord::plugin::json::Kind::Object
            ) {
               collect(&child);
            }
         }
      },
      _ => {},
   }
}

fn picked(body: &Body) -> Option<String> {
   let json = body.json()?;
   if json.get("sticker_ids").is_some()
      || json.get("message_reference").is_some()
      || json.get("attachments").is_some_and(|list| !list.items().is_empty())
   {
      return None;
   }
   let content = json.get("content")?.text()?;
   let url = content.trim();
   if url.is_empty() || url.contains(char::is_whitespace) {
      return None;
   }
   let at = now();
   let allowed = STATE.with_borrow_mut(|state| {
      state.allowed.retain(|(_, when)| at.saturating_sub(*when) < ALLOW_MS);
      match state.allowed.iter().position(|(link, _)| link == url) {
         Some(index) => {
            state.allowed.remove(index);
            true
         },
         None => false,
      }
   });
   if allowed {
      return None;
   }
   STATE.with_borrow(|state| state.seen.contains(url)).then(|| url.to_owned())
}

async fn load_favorites() {
   if let Ok(list) = favorite_gifs().await {
      for gif in list {
         remember(&gif.url);
      }
   }
}

struct GifPaste;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [discord_write],
   description: "Makes picking a GIF in the GIF picker put its link into the message box instead of sending it right away",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GifPaste {
   async fn init() -> Result<(), String> {
      let send = intercept_requests(Hook::Send.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      let gifs = intercept_responses(Hook::Gifs.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/gifs/".to_owned(),
            suffix: None,
         }),
      });
      STATE.with_borrow_mut(|state| state.hooks = vec![send, gifs]);
      load_favorites().await;
      Ok(())
   }

   fn discord_request(_tag: Hook, _request: Request, body: &Body) -> RequestVerdict {
      let Some(url) = picked(body) else {
         return RequestVerdict::Keep;
      };
      STATE.with_borrow_mut(|state| state.pending.push(url));
      defer(Hook::Send.into(), 0);
      RequestVerdict::Drop
   }

   async fn deferred(_tag: Hook, _id: u64) {
      let pending = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
      for url in pending {
         let text = format!("{url} ");
         let mut placed = false;
         for _ in 0..TRIES {
            sleep(TRY_GAP).await;
            if insert_composer(&text).is_ok() {
               placed = true;
               break;
            }
         }
         if placed {
            STATE.with_borrow_mut(|state| state.allowed.push((url, now())));
         } else {
            copy(&url);
            toast("Couldn't put the GIF link in the message box, so it's on your clipboard");
         }
      }
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if (200..300).contains(&status)
         && let Some(json) = body.json()
      {
         collect(&json);
      }
      None
   }
}
