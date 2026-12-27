use std::sync::{
   Arc,
   Mutex,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use crate::{
   permissions::{
      Permission,
      Permissions,
   },
   shared::held,
};

#[derive(Clone, Default)]
pub struct RequestFilter {
   pub method:        Option<String>,
   pub path_prefix:   Option<String>,
   pub path_suffix:   Option<String>,
   pub path_includes: Option<String>,
}

impl RequestFilter {
   #[must_use]
   pub fn matches(&self, method: &str, path: &str) -> bool {
      let place = path.split(['?', '#']).next().unwrap_or(path);
      let fits = |wanted: &Option<String>, test: fn(&str, &str) -> bool, found: &str| {
         wanted.as_deref().is_none_or(|wanted| test(found, wanted))
      };
      fits(&self.method, str::eq_ignore_ascii_case, method)
         && fits(
            &self.path_prefix,
            |place, start| place.starts_with(start),
            place,
         )
         && fits(&self.path_suffix, |place, end| place.ends_with(end), place)
         && fits(&self.path_includes, |path, part| path.contains(part), path)
   }
}

struct Hook {
   id:          u64,
   filter:      RequestFilter,
   permissions: Arc<Permissions>,
   needs:       Permission,
}

pub(super) struct Hooks {
   list: Mutex<Vec<Hook>>,
   used: AtomicBool,
}

pub(super) static REQUESTS: Hooks = Hooks::new();
pub(super) static RESPONSES: Hooks = Hooks::new();

impl Hooks {
   const fn new() -> Self {
      Self {
         list: Mutex::new(Vec::new()),
         used: AtomicBool::new(false),
      }
   }

   fn change(&self, change: impl FnOnce(&mut Vec<Hook>)) {
      let mut list = held(&self.list);
      change(&mut list);
      self.used.store(!list.is_empty(), Ordering::Relaxed);
   }

   pub(super) fn matching(&self, method: &str, path: &str) -> Vec<u64> {
      if !self.used.load(Ordering::Relaxed) {
         return Vec::new();
      }
      let list = held(&self.list);
      let matching = list
         .iter()
         .filter(|hook| hook.filter.matches(method, path) && hook.permissions.allows(hook.needs));
      matching.map(|hook| hook.id).collect()
   }
}

pub fn add_request_hook(id: u64, filter: RequestFilter, permissions: Arc<Permissions>) {
   let hook = Hook {
      id,
      filter,
      permissions,
      needs: Permission::DiscordWrite,
   };
   REQUESTS.change(|list| list.push(hook));
}

pub fn add_response_hook(
   id: u64,
   filter: RequestFilter,
   permissions: Arc<Permissions>,
   needs: Permission,
) {
   let hook = Hook {
      id,
      filter,
      permissions,
      needs,
   };
   RESPONSES.change(|list| list.push(hook));
}

pub fn remove_request_hook(id: u64) {
   REQUESTS.change(|list| list.retain(|hook| hook.id != id));
}

pub fn remove_response_hook(id: u64) {
   RESPONSES.change(|list| list.retain(|hook| hook.id != id));
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_filter_checks_only_what_it_names() {
      let some = |text: &str| Some(text.to_owned());
      let all = RequestFilter::default();
      assert!(all.matches("PUT", "/anything"));
      let badges = RequestFilter {
         method: some("get"),
         path_prefix: some("/users/"),
         path_suffix: some("/badges"),
         ..all.clone()
      };
      assert!(badges.matches("GET", "/users/@me/badges?hidden=true#top"));
      assert!(!badges.matches("POST", "/users/@me/badges"));
      assert!(!badges.matches("GET", "/users/@me/profile?x=/badges"));
      assert!(!badges.matches("GET", "/guilds/1/badges"));
      let query = RequestFilter {
         path_includes: some("limit=50"),
         ..all
      };
      assert!(query.matches("GET", "/channels/1/messages?limit=50"));
      assert!(!query.matches("GET", "/channels/1/messages"));
   }

   #[test]
   fn a_hook_needs_its_permission() {
      let hooks = Hooks::new();
      let hook = |id: u64, permission: Permission| {
         Hook {
            id,
            filter: RequestFilter::default(),
            permissions: Arc::new(Permissions([permission].into())),
            needs: Permission::DiscordRead,
         }
      };
      assert!(hooks.matching("GET", "/").is_empty());
      hooks.change(|list| {
         list.push(hook(1, Permission::DiscordRead));
         list.push(hook(2, Permission::DiscordWrite));
         list.push(hook(3, Permission::Hooks));
      });
      assert_eq!(hooks.matching("GET", "/"), [1, 3]);
      hooks.change(|list| list.retain(|hook| hook.id == 2));
      assert!(hooks.matching("GET", "/").is_empty());
      assert!(hooks.used.load(Ordering::Relaxed));
      hooks.change(Vec::clear);
      assert!(!hooks.used.load(Ordering::Relaxed));
   }
}
