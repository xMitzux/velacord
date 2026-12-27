mod draft;
mod form;

use std::{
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
   bindings::{
      exports::velacord::plugin::discord_write_handler::RequestVerdict,
      velacord::plugin::{
         discord::{
            self,
            Endpoint,
            FavoriteGif,
            Method,
            RequestError,
            Response,
            Route,
         },
         discord_write::{
            self,
            UploadRequest,
            Write,
            WriteMethod,
         },
      },
   },
   calls::{
      Registry,
      Target,
      lend,
      owner,
   },
   endpoint,
   entities::Lease,
   links::remember,
   lock,
   next_id,
   session::off_thread,
};
use crate::{
   delays::{
      self,
      Step,
   },
   discord::{
      Authorization,
      DiscordError,
      RequestAction,
   },
   favorites::FavoritesError,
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

struct Watch {
   endpoint: Endpoint,
   writes:   bool,
}

static WATCHES: Registry<Watch> = Registry::new();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
   Requests,
   Responses,
}

pub struct Interceptor {
   id:   u64,
   side: Side,
}

impl Drop for Interceptor {
   fn drop(&mut self) {
      WATCHES.remove(self.id);
      match self.side {
         Side::Requests => crate::discord::remove_request_hook(self.id),
         Side::Responses => crate::discord::remove_response_hook(self.id),
      }
   }
}

impl Guest {
   fn watch(
      &mut self,
      tag: u32,
      route: Route,
      side: Side,
      writes: bool,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      let id = next_id();
      let name = &self.plugin.name;
      let method = route
         .method
         .and_then(|method| METHODS.iter().find(|(known, _)| *known == method));
      let filter = endpoint::filter(method.map(|(_, name)| *name), &route.endpoint);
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
         log::info!("[{name}] no endpoint {:?} in this build", route.endpoint);
      }
      let endpoint = route.endpoint;
      WATCHES.add(id, self.target(tag), Watch { endpoint, writes });
      Ok(self.table.push(Interceptor { id, side })?)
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
   let watches = WATCHES.entries();
   let mine = watches.iter().filter(|watch| matched.contains(&watch.id));
   let here = mine.filter(|watch| endpoint::is(&watch.what.endpoint, path));
   here
      .map(|watch| (watch.target.clone(), watch.what.writes))
      .collect()
}

#[must_use]
pub fn intercept_request(matched: &[u64], method: &str, path: &str, body: &[u8]) -> RequestAction {
   let Some(method) = shown_method(method, path) else {
      return RequestAction::Pass;
   };
   let mut current = Arc::new(body.to_vec());
   let mut changed = false;
   for (target, _) in watching(matched, path) {
      let Some((session, tag)) = target.reach() else {
         continue;
      };
      let plugin = &session.shared;
      lock(&plugin.answer).take();
      let page = Page::of(&current);
      let lease = Lease::writing(&page.doc);
      let view = page.view(&lease, &current);
      let request = endpoint::request(method, path);
      let started = Instant::now();
      let verdict = session.blocking(async |accessor, exports| {
         match &exports.discord_write {
            Some(handler) => {
               lend(accessor, view, |view| {
                  handler.call_on_request(accessor, tag, request, view)
               })
               .await
            },
            None => Ok(RequestVerdict::Keep),
         }
      });
      delays::note(Step::Sending, &plugin.name, started.elapsed());
      lease.end();
      let new = match verdict {
         Some(RequestVerdict::Drop) => {
            let answer = lock(&plugin.answer).take();
            return answer.map_or(RequestAction::Drop, |(status, body)| {
               RequestAction::Respond { status, body }
            });
         },
         Some(RequestVerdict::Replace(text)) => Some(text),
         Some(RequestVerdict::Keep) if page.doc.edited() => {
            Some(page.doc.read(ToString::to_string))
         },
         Some(RequestVerdict::Keep) | None => None,
      };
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
      current = Arc::new(new.into_bytes());
      changed = true;
   }
   if changed {
      RequestAction::Replace(Arc::unwrap_or_clone(current))
   } else {
      RequestAction::Pass
   }
}

#[must_use]
pub fn intercept_response(
   matched: &[u64],
   method: &str,
   path: &str,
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

fn request_error(err: &DiscordError) -> RequestError {
   match err {
      DiscordError::NoSession => RequestError::NoSessionYet,
      DiscordError::Path { .. } => RequestError::BadPath,
      _ => RequestError::Network,
   }
}

async fn ask(
   plugin: &Arc<Shared>,
   method: &'static str,
   path: String,
   content: Option<(String, Vec<u8>)>,
) -> Result<Response, RequestError> {
   if !path.starts_with('/') {
      return Err(RequestError::BadPath);
   }
   let (kind, body) = content.unzip();
   let headers = kind
      .map(|kind| ("Content-Type".to_owned(), kind))
      .into_iter()
      .collect();
   let asked = off_thread(plugin, move || {
      let platform = crate::platform().ok_or(RequestError::NoSessionYet)?;
      let answer = platform.discord(method, &path, headers, body.unwrap_or_default());
      answer.map_err(|err| request_error(&err))
   });
   let answer = asked.await.unwrap_or(Err(RequestError::Network))?;
   let body = String::from_utf8_lossy(&answer.body).into_owned();
   if method == "GET" && matches!(answer.status, 200..300) {
      remember(&Links::scan(&body));
   }
   Ok(Response {
      status: u16::try_from(answer.status).unwrap_or_default(),
      body,
   })
}

impl discord::Host for Guest {
   fn observe(&mut self, tag: u32, route: Route) -> wasmtime::Result<Resource<Interceptor>> {
      self.watch(tag, route, Side::Responses, false)
   }
}

impl discord::HostInterceptor for Guest {
   fn drop(&mut self, interceptor: Resource<Interceptor>) -> wasmtime::Result<()> {
      self.table.delete(interceptor)?;
      Ok(())
   }
}

impl<T: Send> discord::HostWithStore<T> for HasSelf<Guest> {
   async fn get(accessor: &Accessor<T, Self>, path: String) -> Result<Response, RequestError> {
      ask(&owner(accessor), "GET", path, None).await
   }

   async fn favorite_gifs(
      accessor: &Accessor<T, Self>,
   ) -> Result<Vec<FavoriteGif>, discord::FavoritesError> {
      let gifs = off_thread(&owner(accessor), crate::favorites::favorite_gifs).await;
      let gifs = gifs
         .ok_or(discord::FavoritesError::Network)?
         .map_err(|err| {
            match err {
               FavoritesError::NoSession => discord::FavoritesError::NoSessionYet,
               FavoritesError::Network => discord::FavoritesError::Network,
               FavoritesError::Unreadable => discord::FavoritesError::Unreadable,
            }
         })?;
      let gifs = gifs.into_iter().map(|gif| {
         FavoriteGif {
            width:  gif.width,
            height: gif.height,
            src:    gif.src,
            url:    gif.url,
         }
      });
      Ok(gifs.collect())
   }
}

impl discord_write::Host for Guest {
   fn intercept_requests(
      &mut self,
      tag: u32,
      route: Route,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      self.watch(tag, route, Side::Requests, true)
   }

   fn intercept_responses(
      &mut self,
      tag: u32,
      route: Route,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      self.watch(tag, route, Side::Responses, true)
   }

   fn respond_locally(&mut self, status: u16, body: String) {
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

impl<T: Send> discord_write::HostWithStore<T> for HasSelf<Guest> {
   async fn send(accessor: &Accessor<T, Self>, request: Write) -> Result<Response, RequestError> {
      let method = match request.method {
         WriteMethod::Post => "POST",
         WriteMethod::Put => "PUT",
         WriteMethod::Patch => "PATCH",
         WriteMethod::Delete => "DELETE",
      };
      let json = request
         .body
         .map(|body| ("application/json".to_owned(), body.into_bytes()));
      ask(&owner(accessor), method, request.path, json).await
   }

   async fn upload(
      accessor: &Accessor<T, Self>,
      request: UploadRequest,
   ) -> Result<Response, RequestError> {
      let form = Form::of(&request).ok_or(RequestError::BadPath)?;
      ask(
         &owner(accessor),
         "POST",
         request.path,
         Some((form.kind, form.body)),
      )
      .await
   }

   async fn command(
      accessor: &Accessor<T, Self>,
      name: String,
      args: String,
   ) -> Result<String, String> {
      let plugin = owner(accessor);
      let run = off_thread(&plugin, move || crate::discord::command(&name, &args));
      run.await.ok_or("no thread")?.map_err(|err| err.to_string())
   }

   async fn authorize(
      accessor: &Accessor<T, Self>,
      client_id: u64,
      redirect_uri: String,
      scopes: Vec<String>,
   ) -> Result<String, String> {
      let request = Authorization {
         client_id: client_id.to_string(),
         response_type: "code".to_owned(),
         redirect_uri,
         scopes,
      };
      let plugin = owner(accessor);
      let run = off_thread(&plugin, move || crate::discord::authorize(&request));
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
}
