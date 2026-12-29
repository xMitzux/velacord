use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app,
   rest,
};

use crate::{
   HISTORY,
   STATE,
   cache,
   extras,
   markup,
   markup::{
      Known,
      Mention,
   },
   memory::Entry,
   redraw,
};

const NAMES_LIMIT: usize = 4096;
const MOST_REQUESTS: usize = 3;

type Asked = (Option<u64>, Mention);

#[derive(Default)]
pub struct Names {
   found: HashMap<Asked, String>,
   asked: HashSet<Asked>,
}

impl Names {
   fn keep(&mut self, server: Option<u64>, mention: Mention, name: String) {
      self.found.insert((place(server, mention), mention), name);
   }

   fn ask(&mut self, server: Option<u64>, mentions: Vec<Mention>) -> Vec<Mention> {
      if self.asked.len().max(self.found.len()) + mentions.len() > NAMES_LIMIT {
         *self = Self::default();
      }
      mentions
         .into_iter()
         .filter(|mention| self.asked.insert((server, *mention)))
         .collect()
   }

   pub fn misses(&self, server: Option<u64>, text: &str) -> bool {
      markup::mentions(text)
         .into_iter()
         .any(|mention| !self.asked.contains(&(server, mention)))
   }
}

const fn place(server: Option<u64>, mention: Mention) -> Option<u64> {
   match mention {
      Mention::Person(_) => server,
      Mention::Channel(_) | Mention::Role(_) => None,
   }
}

pub struct InGuild<'names> {
   pub names: &'names Names,
   pub guild: Option<u64>,
}

impl Known for InGuild<'_> {
   fn name(&self, mention: Mention) -> Option<&str> {
      self
         .names
         .found
         .get(&(place(self.guild, mention), mention))
         .map(String::as_str)
   }
}

thread_local! {
   pub static NAMES: RefCell<Names> = RefCell::default();
}

fn keep(server: Option<u64>, mention: Mention, name: String) {
   NAMES.with_borrow_mut(|names| names.keep(server, mention, name));
}

fn text_of(value: &Tree, field: &str) -> Option<String> {
   value
      .field(field)?
      .as_text()
      .filter(|text| !text.is_empty())
}

fn people_in(copy: &str) -> Vec<(u64, String)> {
   let Some(copy) = Tree::parse(copy) else {
      return Vec::new();
   };
   let mentioned = copy.list("mentions");
   copy
      .at("author")
      .iter()
      .chain(&mentioned)
      .filter_map(|person| {
         let name = text_of(person, "global_name").or_else(|| text_of(person, "username"))?;
         Some((person.id("id")?, name))
      })
      .collect()
}

async fn server_of(id: u64, entry: &Entry) -> Option<u64> {
   if entry.guild.is_some() {
      return entry.guild;
   }
   let server = cache::home_of(entry.channel?).await.server();
   if server.is_some() {
      STATE.with_borrow_mut(|state| {
         if let Some(known) = state
            .seen
            .get_mut(&id)
            .filter(|known| known.channel == entry.channel)
         {
            known.guild = known.guild.or(server);
         }
      });
   }
   server
}

pub async fn resolve_names(id: u64) {
   let Some(entry) = STATE.with_borrow(|state| state.seen.get(&id).cloned()) else {
      return;
   };
   let mentions = entry
      .changes
      .iter()
      .filter(|change| !change.removed)
      .map(|change| change.text.as_str())
      .chain([entry.content.as_str()])
      .flat_map(markup::mentions)
      .collect::<Vec<_>>();
   if mentions.is_empty() {
      return;
   }
   let server = server_of(id, &entry).await;
   let wanted = NAMES.with_borrow_mut(|names| names.ask(server, mentions));
   if wanted.is_empty() {
      return;
   }
   let (mut people, mut channels, mut wants_roles) = (Vec::new(), Vec::new(), false);
   for mention in wanted {
      match mention {
         Mention::Person(person) => people.push(person),
         Mention::Channel(channel) => channels.push(channel),
         Mention::Role(_) => wants_roles = true,
      }
   }
   name_people(server, &people, entry.message.as_deref()).await;
   name_channels(&channels).await;
   if let Some(server) = server.filter(|_| wants_roles) {
      for (role, name) in cache::roles(server).await {
         keep(None, Mention::Role(role), name);
      }
   }
   redraw(&HISTORY, id);
}

async fn name_people(server: Option<u64>, people: &[u64], copy: Option<&str>) {
   let mut found = copy
      .map(people_in)
      .unwrap_or_default()
      .into_iter()
      .collect::<HashMap<_, _>>();
   found.extend(extras::user_names(people).await);
   if let Some(server) = server {
      found.extend(cache::nicknames(server, people).await);
   }
   for person in people {
      if let Some(name) = found.remove(person) {
         keep(server, Mention::Person(*person), name);
      }
   }
}

async fn name_channels(channels: &[u64]) {
   let known = extras::channel_names(channels).await;
   let mut unknown = channels.iter().copied().collect::<BTreeSet<_>>();
   for (channel, name) in known {
      unknown.remove(&channel);
      keep(None, Mention::Channel(channel), name);
   }
   for channel in unknown.into_iter().take(MOST_REQUESTS) {
      match rest::get(format!("/channels/{channel}")).await {
         Ok(answer) if answer.status == 200 => {
            if let Some(name) = answer
               .body
               .tree()
               .and_then(|channel| text_of(&channel, "name"))
            {
               keep(None, Mention::Channel(channel), name);
            }
         },
         Ok(answer) => app::note(&format!("a channel name answered {}", answer.status)),
         Err(err) => app::note(&format!("a channel name could not be loaded: {err:?}")),
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_mention_is_asked_for_once_in_every_server() {
      let mut names = Names::default();
      let ada = Mention::Person(1);
      assert!(names.misses(Some(5), "hi <@1>"));
      assert_eq!(names.ask(Some(5), vec![ada, ada]), [ada]);
      assert!(!names.misses(Some(5), "hi <@1>"));
      assert!(names.misses(Some(6), "hi <@1>") && names.misses(None, "hi <@1>"));
      assert!(!names.misses(None, "hi"));
   }

   #[test]
   fn people_can_have_another_name_in_every_server() {
      let mut names = Names::default();
      names.keep(Some(5), Mention::Person(1), "Ada in five".to_owned());
      names.keep(None, Mention::Channel(2), "general".to_owned());
      let there = |guild| {
         InGuild {
            names: &names,
            guild,
         }
      };
      assert_eq!(there(Some(5)).name(Mention::Person(1)), Some("Ada in five"));
      assert_eq!(there(Some(6)).name(Mention::Person(1)), None);
      assert_eq!(there(Some(6)).name(Mention::Channel(2)), Some("general"));
   }

   #[test]
   fn too_many_names_start_again() {
      let mut names = Names::default();
      for id in 0..4096 {
         names.ask(None, vec![Mention::Person(id)]);
      }
      assert_eq!(names.asked.len(), NAMES_LIMIT);
      assert_eq!(names.ask(None, vec![Mention::Person(9999)]).len(), 1);
      assert_eq!(names.asked.len(), 1);
   }
}
