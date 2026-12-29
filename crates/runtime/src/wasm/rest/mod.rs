mod draft;
mod endpoint;
mod form;

use std::{
   borrow::Cow,
   sync::Arc,
   time::Instant,
};

use draft::{
   Draft,
   Page,
   links_in,
};
use form::Form;
use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use super::{
   Guest,
   Shared,
   bindings::velacord::api::{
      base::Verdict,
      data::Packed,
      rest::{
         self,
         Answer,
         HostBody,
         HostWatch,
         Method,
         Route,
         SavedGif,
      },
      rest_edit::{
         self,
         Parcel,
      },
   },
   calls::{
      Registry,
      Target,
      hand_over,
      owner,
   },
   data::Entity,
   links::remember,
   lock,
   next_id,
   session::aside,
   trouble::{
      Trouble,
      platform,
   },
};
use crate::{
   delays::{
      self,
      Step,
   },
   discord::{
      AppConsent,
      RequestVerdict,
   },
   permissions::{
      Links,
      Permission,
   },
};

const METHODS: [(Method, &str); 5] = [
   (Method::Get, "GET"),
   (Method::Post, "POST"),
   (Method::Put, "PUT"),
   (Method::Patch, "PATCH"),
   (Method::Delete, "DELETE"),
];

const NEVER_SHOWN: [&str; 2] = ["/auth/", "/oauth2/"];

struct Wish {
   target: rest::Target,
   writes: bool,
}

static WISHES: Registry<Wish> = Registry::new();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
   Requests,
   Responses,
}

pub struct Watch {
   id:   u64,
   side: Side,
}

impl Drop for Watch {
   fn drop(&mut self) {
      WISHES.remove(self.id);
      match self.side {
         Side::Requests => crate::discord::remove_request_hook(self.id),
         Side::Responses => crate::discord::remove_response_hook(self.id),
      }
   }
}

impl Guest {
   fn hold_route(
      &mut self,
      tag: u32,
      route: Route,
      side: Side,
      writes: bool,
   ) -> wasmtime::Result<Resource<Watch>> {
      let id = next_id();
      let name = &self.plugin.name;
      let method = route
         .method
         .and_then(|method| METHODS.iter().find(|(known, _)| *known == method));
      let filter = endpoint::filter(method.map(|(_, name)| *name), &route.target);
      if let Some(filter) = filter {
         let permissions = Arc::clone(&self.plugin.permissions);
         match side {
            Side::Requests => {
               crate::discord::add_request_hook(id, filter, permissions);
            },
            Side::Responses => {
               let needs = if writes {
                  Permission::DiscordWrite
               } else {
                  Permission::DiscordRead
               };
               crate::discord::add_response_hook(id, filter, permissions, needs);
            },
         }
      } else {
         log::info!("[{name}] no endpoint {:?} in this build", route.target);
      }
      WISHES.add(id, self.target(tag), Wish {
         target: route.target,
         writes,
      });
      Ok(self.table.push(Watch { id, side })?)
   }
}

fn shown_method(method: &str, path: &str) -> Option<Method> {
   if NEVER_SHOWN.iter().any(|start| path.starts_with(start)) {
      return None;
   }
   let known = METHODS
      .iter()
      .find(|(_, name)| name.eq_ignore_ascii_case(method));
   known.map(|(method, _)| *method)
}

fn watching(matched: &[u64], path: &str) -> Vec<(Target, bool)> {
   let wishes = WISHES.entries();
   let mine = wishes.iter().filter(|wish| matched.contains(&wish.id));
   let here = mine.filter(|wish| endpoint::is(&wish.what.target, path));
   here
      .map(|wish| (wish.target.clone(), wish.what.writes))
      .collect()
}

#[must_use]
pub fn intercept_request(matched: &[u64], method: &str, path: &str, body: &[u8]) -> RequestVerdict {
   let Some(method) = shown_method(method, path) else {
      return RequestVerdict::Pass;
   };
   let mut current = Cow::Borrowed(body);
   let mut page = None;
   for (target, _) in watching(matched, path) {
      let Some((session, tag)) = target.reach() else {
         continue;
      };
      let plugin = &session.shared;
      lock(&plugin.answer).take();
      let lease = page.get_or_insert_with(|| Page::of(&current)).lend(true);
      let request = endpoint::request(method, path);
      let started = Instant::now();
      let verdict = session.blocking(async |accessor, exports| {
         match &exports.request {
            Some(handler) => {
               let tree = hand_over(accessor, lease.root())?;
               handler.call_asked(accessor, tag, request, tree).await
            },
            None => Ok(Verdict::Keep),
         }
      });
      delays::note(Step::Sending, &plugin.name, started.elapsed());
      lease.end();
      let edited = lease.document().edited();
      let new = match verdict {
         Some(Verdict::Drop) => {
            let answer = lock(&plugin.answer).take();
            return answer.map_or(RequestVerdict::Drop, |(status, body)| {
               RequestVerdict::Respond { status, body }
            });
         },
         Some(Verdict::Swap(text)) => Some(text),
         Some(Verdict::Keep) if edited => Some(lease.document().read(ToString::to_string)),
         Some(Verdict::Keep) | None => None,
      };
      if edited || new.is_some() {
         page = None;
      }
      let Some(new) = new else {
         continue;
      };
      let stranger = plugin
         .permissions
         .added(&links_in(&current), &Links::scan(&new), |_| false);
      if stranger.is_some() {
         log::warn!(
            "[{}] dropped a request rewrite adding a foreign host",
            plugin.name
         );
         continue;
      }
      current = Cow::Owned(new.into_bytes());
   }
   match current {
      Cow::Owned(body) => RequestVerdict::Replace(body),
      Cow::Borrowed(_) => RequestVerdict::Pass,
   }
}

#[must_use]
pub fn rewrite_response(
   (method, path): (&str, &str),
   matched: &[u64],
   status: i32,
   body: Vec<u8>,
) -> (i32, Vec<u8>) {
   let Some(method) = shown_method(method, path) else {
      return (status, body);
   };
   let mut draft = Draft::new(status, body);
   for (target, writes) in watching(matched, path) {
      let Some((session, tag)) = target.reach() else {
         continue;
      };
      let request = endpoint::request(method, path);
      if writes {
         draft.let_rewrite(&session, tag, request);
      } else {
         draft.show(&session, tag, request);
      }
   }
   draft.finish()
}

pub struct Body(String);

struct Heard {
   status: u16,
   text:   String,
}

fn text_of(bytes: Vec<u8>) -> String {
   String::from_utf8(bytes)
      .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

async fn ask(
   plugin: &Arc<Shared>,
   method: &'static str,
   path: String,
   content: Option<(String, Vec<u8>)>,
) -> Result<Heard, Trouble> {
   if !path.starts_with('/') {
      return Err(Trouble::Invalid);
   }
   let (kind, body) = content.unzip();
   let headers = kind
      .map(|kind| ("Content-Type".to_owned(), kind))
      .into_iter()
      .collect();
   let asked = aside(plugin, move || {
      let platform = platform().map_err(|_| Trouble::NotReady)?;
      let answer = platform.discord(method, &path, headers, body.unwrap_or_default())?;
      let text = text_of(answer.body);
      if method == "GET" && matches!(answer.status, 200..300) {
         remember(&Links::scan(&text));
      }
      Ok(Heard {
         status: u16::try_from(answer.status).unwrap_or_default(),
         text,
      })
   });
   asked.await.unwrap_or(Err(Trouble::Offline))
}

fn answer<T: Send>(
   accessor: &Accessor<T, HasSelf<Guest>>,
   heard: Heard,
) -> Result<Answer, Trouble> {
   let body = accessor.with(|mut access| access.get().keep(Body(heard.text)))?;
   Ok(Answer {
      status: heard.status,
      body,
   })
}

impl rest::Host for Guest {
   fn follow(&mut self, tag: u32, route: Route) -> wasmtime::Result<Resource<Watch>> {
      self.hold_route(tag, route, Side::Responses, false)
   }
}

impl HostWatch for Guest {
   fn drop(&mut self, watch: Resource<Watch>) -> wasmtime::Result<()> {
      self.table.delete(watch)?;
      Ok(())
   }
}

impl HostBody for Guest {
   fn text(&mut self, body: Resource<Body>) -> String {
      let body = self.table.get(&body);
      body.map(|body| body.0.clone()).unwrap_or_default()
   }

   fn tree(&mut self, body: Resource<Body>) -> Option<Resource<Entity>> {
      let json = serde_json::from_str(&self.table.get(&body).ok()?.0).ok()?;
      self.table.push(Entity::owned(json)).ok()
   }

   fn pull(&mut self, body: Resource<Body>, shape: String) -> Option<Packed> {
      let json = serde_json::from_str(&self.table.get(&body).ok()?.0).ok()?;
      self.pull_from(json, &shape)
   }

   fn drop(&mut self, body: Resource<Body>) -> wasmtime::Result<()> {
      self.table.delete(body)?;
      Ok(())
   }
}

impl<T: Send> rest::HostWithStore<T> for HasSelf<Guest> {
   async fn get(accessor: &Accessor<T, Self>, path: String) -> Result<Answer, Trouble> {
      let heard = ask(&owner(accessor), "GET", path, None).await?;
      answer(accessor, heard)
   }

   async fn saved_gifs(accessor: &Accessor<T, Self>) -> Result<Vec<SavedGif>, Trouble> {
      let gifs = aside(&owner(accessor), crate::favorites::favorite_gifs).await;
      let gifs = gifs.ok_or(Trouble::Offline)??.into_iter().map(|gif| {
         SavedGif {
            width:  gif.width,
            height: gif.height,
            src:    gif.src,
            url:    gif.url,
         }
      });
      Ok(gifs.collect())
   }
}

impl rest_edit::Host for Guest {
   fn hold_requests(&mut self, tag: u32, route: Route) -> wasmtime::Result<Resource<Watch>> {
      self.hold_route(tag, route, Side::Requests, true)
   }

   fn hold_answers(&mut self, tag: u32, route: Route) -> wasmtime::Result<Resource<Watch>> {
      self.hold_route(tag, route, Side::Responses, true)
   }

   fn answer_instead(&mut self, status: u16, body: String) {
      let stranger = self
         .plugin
         .permissions
         .foreign(&Links::scan(&body), |_| false);
      if stranger.is_some() {
         log::warn!(
            "[{}] refused a local answer with a foreign link",
            self.plugin.name
         );
      } else {
         *lock(&self.plugin.answer) = Some((status, body.into_bytes()));
      }
   }
}

const fn writing(method: Method) -> Result<&'static str, Trouble> {
   match method {
      Method::Get => Err(Trouble::Invalid),
      Method::Post => Ok("POST"),
      Method::Put => Ok("PUT"),
      Method::Patch => Ok("PATCH"),
      Method::Delete => Ok("DELETE"),
   }
}

impl<T: Send> rest_edit::HostWithStore<T> for HasSelf<Guest> {
   async fn send(
      accessor: &Accessor<T, Self>,
      method: Method,
      path: String,
      json: Option<String>,
   ) -> Result<Answer, Trouble> {
      let method = writing(method)?;
      let json = json.map(|json| ("application/json".to_owned(), json.into_bytes()));
      let heard = ask(&owner(accessor), method, path, json).await?;
      answer(accessor, heard)
   }

   async fn upload(accessor: &Accessor<T, Self>, parcel: Parcel) -> Result<Answer, Trouble> {
      let form = Form::of(&parcel).ok_or(Trouble::Invalid)?;
      let content = Some((form.kind, form.body));
      let heard = ask(&owner(accessor), "POST", parcel.path, content).await?;
      answer(accessor, heard)
   }

   async fn call(
      accessor: &Accessor<T, Self>,
      name: String,
      input: String,
   ) -> Result<String, String> {
      let plugin = owner(accessor);
      let run = aside(&plugin, move || crate::discord::command(&name, &input));
      run.await.ok_or("no thread")?.map_err(|err| err.to_string())
   }

   async fn authorize(
      accessor: &Accessor<T, Self>,
      app: u64,
      back_to: String,
      scopes: Vec<String>,
   ) -> Result<String, String> {
      let request = AppConsent {
         client_id: app.to_string(),
         answer_type: "code".to_owned(),
         return_to: back_to,
         scopes,
      };
      let plugin = owner(accessor);
      let run = aside(&plugin, move || crate::discord::authorize(&request));
      run.await.ok_or("no thread")?.map_err(|err| err.to_string())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn logins_are_never_shown_to_a_plugin() {
      assert!(shown_method("POST", "/auth/login").is_none());
      assert!(shown_method("GET", "/oauth2/authorize?client_id=1").is_none());
      assert!(shown_method("get", "/users/@me") == Some(Method::Get));
      assert!(shown_method("OPTIONS", "/users/@me").is_none());
   }

   #[test]
   fn reading_is_not_part_of_the_right_to_write() {
      assert_eq!(writing(Method::Get), Err(Trouble::Invalid));
      assert_eq!(writing(Method::Patch), Ok("PATCH"));
   }

   #[test]
   fn an_answer_with_broken_text_is_still_shown() {
      assert_eq!(text_of(b"plain".to_vec()), "plain");
      assert_eq!(text_of(b"\xffplain".to_vec()), "\u{fffd}plain");
   }
}
