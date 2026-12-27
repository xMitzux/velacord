use crate::{
   discord::RequestFilter,
   remote::percent_decode,
   wasm::bindings::velacord::plugin::discord::{
      Endpoint,
      Method,
      Request,
   },
};

const ROUTES: [(&str, &str); 15] = [
   ("messages", "channels/:channel/messages"),
   ("search", "channels/:channel/messages/search"),
   ("search", "channels/:channel/messages/search/tabs"),
   ("search", "guilds/:guild/messages/search"),
   ("search", "guilds/:guild/messages/search/tabs"),
   ("search", "users/@me/messages/search/tabs"),
   ("pins", "channels/:channel/pins"),
   ("pins", "channels/:channel/messages/pins"),
   ("message", "channels/:channel/messages/:message"),
   (
      "reaction",
      "channels/:channel/messages/:message/reactions/:emoji/@me",
   ),
   ("attachments", "channels/:channel/attachments"),
   ("typing", "channels/:channel/typing"),
   ("profile", "users/:user/profile"),
   ("badges", "users/:user/badges"),
   ("relationships", "users/:me/relationships"),
];

struct Reach {
   starts:   &'static str,
   ends:     Option<&'static str>,
   includes: Option<&'static str>,
}

fn reach(name: &str) -> Option<Reach> {
   let (starts, ends) = match name {
      "messages" => ("/channels/", Some("/messages")),
      "attachments" => ("/channels/", Some("/attachments")),
      "typing" => ("/channels/", Some("/typing")),
      "reaction" => ("/channels/", Some("/@me")),
      "message" | "pins" => ("/channels/", None),
      "profile" => ("/users/", Some("/profile")),
      "badges" => ("/users/", Some("/badges")),
      "relationships" => ("/users/@me/relationships", None),
      "search" => ("/", None),
      _ => return None,
   };
   Some(Reach {
      starts,
      ends,
      includes: (name == "search").then_some("/messages/search"),
   })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Place {
   name:    &'static str,
   channel: Option<u64>,
   guild:   Option<u64>,
   message: Option<u64>,
   user:    Option<u64>,
}

impl Place {
   fn at(
      name: &'static str,
      shape: &str,
      path: &str,
      me: &impl Fn() -> Option<u64>,
   ) -> Option<Self> {
      let mut place = Self {
         name,
         ..Self::default()
      };
      let mut given = path.split('/');
      for wanted in shape.split('/') {
         let part = given.next()?;
         match wanted {
            ":channel" => place.channel = part.parse().ok(),
            ":guild" => place.guild = part.parse().ok(),
            ":message" => place.message = part.parse().ok(),
            ":user" | ":me" if part == "@me" => place.user = me(),
            ":user" => place.user = part.parse().ok(),
            ":emoji" => {},
            _ if wanted == part => {},
            _ => return None,
         }
      }
      given.next().is_none().then_some(place)
   }

   fn find(path: &str, me: impl Fn() -> Option<u64>) -> Option<Self> {
      let path = path.trim_start_matches('/');
      ROUTES
         .iter()
         .find_map(|(name, shape)| Self::at(name, shape, path, &me))
   }
}

fn myself() -> Option<u64> {
   crate::store::current_user(&crate::state()?.files_dir())
}

fn asked(query: &str) -> Vec<(String, String)> {
   let pairs = query.split('&').filter(|pair| !pair.is_empty());
   pairs
      .map(|pair| {
         let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
         (percent_decode(name), percent_decode(value))
      })
      .collect()
}

pub(crate) fn request(method: Method, path: &str) -> Request {
   let (address, query) = path.split_once('?').unwrap_or((path, ""));
   let found = Place::find(address, myself);
   let endpoint = found.as_ref().map(|place| place.name.to_owned());
   let place = found.unwrap_or_default();
   Request {
      method,
      endpoint,
      path: path.to_owned(),
      query: asked(query),
      channel: place.channel,
      guild: place.guild,
      message: place.message,
      user: place.user,
   }
}

pub(crate) fn is(endpoint: &Endpoint, path: &str) -> bool {
   let address = path.find(['?', '#']).map_or(path, |end| &path[..end]);
   match endpoint {
      Endpoint::Named(name) => {
         Place::find(address, || None).is_some_and(|place| place.name == name)
      },
      Endpoint::Path(pattern) => {
         let ends = pattern
            .suffix
            .as_ref()
            .is_none_or(|suffix| address.ends_with(suffix.as_str()));
         ends && address.starts_with(&pattern.prefix)
      },
   }
}

pub(crate) fn filter(method: Option<&str>, endpoint: &Endpoint) -> Option<RequestFilter> {
   let mut filter = RequestFilter {
      method:        method.map(str::to_owned),
      path_prefix:   None,
      path_suffix:   None,
      path_includes: None,
   };
   match endpoint {
      Endpoint::Named(name) => {
         let reach = reach(name)?;
         filter.path_prefix = Some(reach.starts.to_owned());
         filter.path_suffix = reach.ends.map(str::to_owned);
         filter.path_includes = reach.includes.map(str::to_owned);
      },
      Endpoint::Path(pattern) => {
         filter.path_prefix = Some(pattern.prefix.clone());
         filter.path_suffix.clone_from(&pattern.suffix);
      },
   }
   Some(filter)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn found(path: &str) -> Place {
      Place::find(path, || Some(99)).unwrap_or_default()
   }

   #[test]
   fn a_path_names_its_endpoint_and_its_ids() {
      let message = found("/channels/1/messages/2");
      assert_eq!(
         (message.name, message.channel, message.message),
         ("message", Some(1), Some(2))
      );
      let reaction = found("/channels/1/messages/2/reactions/%F0%9F/@me");
      assert_eq!((reaction.name, reaction.message), ("reaction", Some(2)));
      assert_eq!(found("/channels/1/messages/pins").name, "pins");
      assert_eq!(found("/channels/1/messages/search/tabs").name, "search");
      assert_eq!(found("/guilds/3/messages/search").guild, Some(3));
      assert_eq!(found("/channels/1/messages/2/ack"), Place::default());
   }

   #[test]
   fn your_own_account_is_filled_in_for_me() {
      assert_eq!(found("/users/@me/profile").user, Some(99));
      assert_eq!(found("/users/5/badges").user, Some(5));
      assert_eq!(found("/users/@me/relationships").user, Some(99));
      assert_eq!(found("/users/5/relationships"), Place::default());
      assert_eq!(found("/users/@me/messages/search/tabs").user, None);
   }

   #[test]
   fn every_named_endpoint_is_reached_by_its_own_filter() {
      let path = |shape: &str| format!("/{}", shape.replace(":me", "@me").replace(':', "1"));
      for (name, shape) in ROUTES {
         let reach = reach(name).unwrap();
         let path = path(shape);
         assert!(path.starts_with(reach.starts), "{path}");
         assert!(reach.ends.is_none_or(|end| path.ends_with(end)), "{path}");
         assert!(
            reach.includes.is_none_or(|part| path.contains(part)),
            "{path}"
         );
      }
      assert!(reach("nothing").is_none());
   }

   #[test]
   fn questions_in_the_address_are_decoded() {
      let pairs = asked("content=a%20b&&limit=25&flag");
      let pairs = pairs
         .iter()
         .map(|(name, value)| (name.as_str(), value.as_str()))
         .collect::<Vec<_>>();
      assert_eq!(pairs, [("content", "a b"), ("limit", "25"), ("flag", "")]);
   }
}
