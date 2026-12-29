use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Tree,
   Verdict,
   app,
   data::Kind,
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
};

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
   seen:    HashSet<String>,
   allowed: Vec<(String, u64)>,
   pending: Vec<String>,
   hooks:   Vec<rest::Watch>,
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

fn collect(value: &Tree) {
   match value.sort() {
      Kind::List => {
         for item in value.items() {
            collect(&item);
         }
      },
      Kind::Object => {
         if let Some(url) = value.text("url")
            && url.starts_with("http")
         {
            remember(&url);
         }
         for (_, child) in value.entries() {
            if matches!(child.sort(), Kind::List | Kind::Object) {
               collect(&child);
            }
         }
      },
      _ => {},
   }
}

fn picked(body: &Tree) -> Option<String> {
   let json = body.at("")?;
   if json.at("sticker_ids").is_some()
      || json.at("message_reference").is_some()
      || json
         .at("attachments")
         .is_some_and(|list| !list.items().is_empty())
   {
      return None;
   }
   let content = json.text("content")?;
   let url = content.trim();
   if url.is_empty() || url.contains(char::is_whitespace) {
      return None;
   }
   let at = app::clock();
   let allowed = STATE.with_borrow_mut(|state| {
      state
         .allowed
         .retain(|(_, when)| at.saturating_sub(*when) < ALLOW_MS);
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
   STATE
      .with_borrow(|state| state.seen.contains(url))
      .then(|| url.to_owned())
}

async fn load_favorites() {
   if let Ok(list) = rest::saved_gifs().await {
      for gif in list {
         remember(&gif.url);
      }
   }
}

struct GifPaste;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Makes picking a GIF in the GIF picker put its link into the message box instead of sending it right away",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GifPaste {
   async fn start() -> Result<(), String> {
      let send = rest::hold_requests(
         Hook::Send,
         &Route::to(Endpoint::Messages).only(Method::Post),
      );
      let gifs = rest::hold_answers(
         Hook::Gifs,
         &Route::to(Target::Path("/gifs/".to_owned())).only(Method::Get),
      );
      STATE.with_borrow_mut(|state| state.hooks = vec![send, gifs]);
      load_favorites().await;
      Ok(())
   }

   fn asked(_tag: Hook, _request: Request, body: &Tree) -> Verdict {
      let Some(url) = picked(body) else {
         return Verdict::Keep;
      };
      STATE.with_borrow_mut(|state| state.pending.push(url));
      app::later(Hook::Send, 0);
      Verdict::Drop
   }

   async fn later(_tag: Hook, _id: u64) {
      let pending = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
      for url in pending {
         let text = format!("{url} ");
         let mut placed = false;
         for _ in 0..TRIES {
            app::sleep(TRY_GAP).await;
            if screen::write(&text).is_ok() {
               placed = true;
               break;
            }
         }
         if placed {
            STATE.with_borrow_mut(|state| state.allowed.push((url, app::clock())));
         } else {
            screen::copy(&url);
            screen::toast(
               "Couldn't put the GIF link in the message box, so it's on your clipboard",
            );
         }
      }
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if (200..300).contains(&status)
         && let Some(json) = body.at("")
      {
         collect(&json);
      }
      None
   }
}
