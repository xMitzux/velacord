use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   past,
   rest,
};

const MAX_LINKS: usize = 3;
const MAX_HOSTS: usize = 2000;
const MAX_LINKED: usize = 2000;
const MAX_CHARS: usize = 300;
const MAX_LINES: usize = 4;
const RETRY_MS: u64 = 15_000;
const HOSTS: [&str; 6] = [
   "discord.com",
   "discordapp.com",
   "ptb.discord.com",
   "canary.discord.com",
   "ptb.discordapp.com",
   "canary.discordapp.com",
];

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Preview,
   Changed,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Link {
   guild:   Option<u64>,
   channel: u64,
   message: u64,
}

#[derive(Clone)]
struct Preview {
   author: String,
   text:   String,
}

enum Linked {
   Pending,
   RetryAt(u64),
   Missing,
   Found(Preview),
}

#[derive(Default)]
struct State {
   hosts:        HashMap<u64, Vec<Link>>,
   host_order:   VecDeque<u64>,
   asked:        HashSet<u64>,
   linked:       HashMap<u64, Linked>,
   linked_order: VecDeque<u64>,
   markup:       bool,
}

impl State {
   fn remember_host(&mut self, id: u64, links: Vec<Link>) {
      if self.hosts.insert(id, links).is_none() {
         self.host_order.push_back(id);
      }
      while self.host_order.len() > MAX_HOSTS {
         if let Some(old) = self.host_order.pop_front() {
            self.hosts.remove(&old);
            self.asked.remove(&old);
         }
      }
   }

   fn remember_linked(&mut self, id: u64, linked: Linked) {
      if self.linked.insert(id, linked).is_none() {
         self.linked_order.push_back(id);
      }
      while self.linked_order.len() > MAX_LINKED {
         if let Some(old) = self.linked_order.pop_front() {
            self.linked.remove(&old);
         }
      }
   }

   fn wants(&self, link: &Link, at: u64) -> bool {
      match self.linked.get(&link.message) {
         None => true,
         Some(Linked::RetryAt(when)) => at >= *when,
         Some(_) => false,
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

fn snowflake(text: &str) -> Option<u64> {
   (!text.is_empty() && text.len() <= 20 && text.bytes().all(|byte| byte.is_ascii_digit()))
      .then(|| text.parse().ok())
      .flatten()
}

fn leading_digits(text: &str) -> &str {
   let end = text
      .find(|c: char| !c.is_ascii_digit())
      .unwrap_or(text.len());
   &text[..end]
}

fn find_links(content: &str, own: u64) -> Vec<Link> {
   let mut links = Vec::new();
   let mut seen = HashSet::new();
   for (at, _) in content.match_indices("/channels/") {
      let before = &content[..at];
      let Some(scheme) = before.rfind("https://").max(before.rfind("http://")) else {
         continue;
      };
      let host_start = before[scheme..].find("//").map(|slash| scheme + slash + 2);
      let Some(host) = host_start.and_then(|start| before.get(start..)) else {
         continue;
      };
      if !HOSTS.contains(&host) {
         continue;
      }
      if content[..scheme].ends_with('<') {
         continue;
      }
      let rest = &content[at + "/channels/".len()..];
      let mut parts = rest.splitn(3, '/');
      let (Some(guild), Some(channel), Some(message)) = (parts.next(), parts.next(), parts.next())
      else {
         continue;
      };
      let guild = if guild == "@me" {
         None
      } else {
         match snowflake(guild) {
            Some(id) => Some(id),
            None => continue,
         }
      };
      let (Some(channel), Some(message)) = (snowflake(channel), snowflake(leading_digits(message)))
      else {
         continue;
      };
      let link = Link {
         guild,
         channel,
         message,
      };
      if message != own && seen.insert(message) {
         links.push(link);
      }
      if links.len() >= MAX_LINKS {
         break;
      }
   }
   links
}

fn author_name(author: Option<Tree>) -> String {
   author
      .and_then(|author| {
         author
            .text("global_name")
            .or_else(|| author.text("username"))
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn shorten(text: &str) -> String {
   let lines = text
      .lines()
      .filter(|line| !line.trim().is_empty())
      .take(MAX_LINES)
      .collect::<Vec<_>>();
   let joined = lines.join("\n");
   if joined.chars().count() <= MAX_CHARS
      && text.lines().filter(|line| !line.trim().is_empty()).count() <= MAX_LINES
   {
      return joined;
   }
   let cut = joined.chars().take(MAX_CHARS).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn preview_from(json: &Tree) -> Preview {
   let content = json.text("content").unwrap_or_default();
   let attachments = json
      .at("attachments")
      .map(|list| list.items().len())
      .unwrap_or(0);
   let embeds = json
      .at("embeds")
      .map(|list| list.items().len())
      .unwrap_or(0);
   let stickers = json
      .at("sticker_items")
      .map(|list| list.items().len())
      .unwrap_or(0);
   let mut text = shorten(&content);
   let extra = match (attachments, embeds, stickers) {
      (0, 0, 0) => None,
      (1, _, _) => Some("1 attachment".to_owned()),
      (count, _, _) if count > 1 => Some(format!("{count} attachments")),
      (_, _, count) if count > 0 => Some("a sticker".to_owned()),
      _ => Some("an embed".to_owned()),
   };
   if let Some(extra) = extra {
      if text.is_empty() {
         text = format!("({extra})");
      } else {
         text.push_str(&format!(" ({extra})"));
      }
   }
   Preview {
      author: author_name(json.at("author")),
      text,
   }
}

enum Fetched {
   Found(Preview),
   Missing,
   Retry,
}

async fn fetch_linked(link: Link) -> Fetched {
   if let Some(message) = past::message(link.message).await {
      return Fetched::Found(preview_from(&message));
   }
   let path = format!(
      "/channels/{}/messages?limit=1&around={}",
      link.channel, link.message
   );
   let response = match rest::get(path).await {
      Ok(response) => response,
      Err(Trouble::NotReady | Trouble::Offline) => return Fetched::Retry,
      Err(_) => return Fetched::Missing,
   };
   match response.status {
      200 => {
         let found = response.body.tree().and_then(|list| {
            list
               .items()
               .into_iter()
               .find(|message| message.id("id") == Some(link.message))
         });
         found.map_or(Fetched::Missing, |message| {
            Fetched::Found(preview_from(&message))
         })
      },
      429 | 500..=599 => Fetched::Retry,
      _ => Fetched::Missing,
   }
}

fn line(link: &Link, preview: &Preview, markup: bool) -> String {
   if markup {
      let place = link
         .guild
         .map_or_else(String::new, |_| format!(" in <#{}>", link.channel));
      let body = preview
         .text
         .replace("```", "'''")
         .lines()
         .map(|line| format!("> {line}"))
         .collect::<Vec<_>>()
         .join("\n");
      format!("> **{}**{place}\n{body}", preview.author)
   } else {
      format!("↪ {}: {}", preview.author, preview.text.replace('\n', " "))
   }
}

fn invalidate(id: u64) {
   DECORATOR.with_borrow(|decorator| {
      if let Some(decorator) = decorator {
         decorator.refresh(Some(id));
      }
   });
}

async fn resolve(id: u64) {
   let known = STATE.with_borrow(|state| state.hosts.contains_key(&id));
   if !known {
      let links = match past::message(id).await {
         Some(message) => find_links(&message.content().unwrap_or_default(), id),
         None => Vec::new(),
      };
      STATE.with_borrow_mut(|state| state.remember_host(id, links));
   }
   let at = app::clock();
   let wanted = STATE.with_borrow_mut(|state| {
      let links = state.hosts.get(&id).cloned().unwrap_or_default();
      let wanted = links
         .into_iter()
         .filter(|link| state.wants(link, at))
         .collect::<Vec<_>>();
      for link in &wanted {
         state.remember_linked(link.message, Linked::Pending);
      }
      wanted
   });
   let mut changed = false;
   for link in wanted {
      let outcome = match fetch_linked(link).await {
         Fetched::Found(preview) => {
            changed = true;
            Linked::Found(preview)
         },
         Fetched::Missing => Linked::Missing,
         Fetched::Retry => Linked::RetryAt(app::clock() + RETRY_MS),
      };
      STATE.with_borrow_mut(|state| state.remember_linked(link.message, outcome));
   }
   if changed {
      invalidate(id);
   }
}

struct MessageLinkEmbeds;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shows a short preview under messages that link to another Discord message",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageLinkEmbeds {
   async fn start() -> Result<(), String> {
      let (decorator, markup) = match marks::add(Hook::Preview, Place::MessageContentMarkup, 0) {
         Ok(decorator) => (decorator, true),
         Err(_) => {
            (
               marks::add(Hook::Preview, Place::MessageContent, 0)
                  .map_err(|err| err.name().to_owned())?,
               false,
            )
         },
      };
      STATE.with_borrow_mut(|state| state.markup = markup);
      DECORATOR.set(Some(decorator));
      let all = || Only::ALL;
      let hooks = [Event::MessageCreate.name(), Event::MessageUpdate.name()]
         .into_iter()
         .filter_map(|event| events::listen(Hook::Changed, event, all()).ok())
         .collect();
      HOOKS.set(hooks);
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let at = app::clock();
      let (lines, ask) = STATE.with_borrow_mut(|state| {
         let Some(links) = state.hosts.get(&id) else {
            let ask = state.asked.insert(id);
            return (Vec::new(), ask);
         };
         let mut ask = false;
         let mut lines = Vec::new();
         for link in links {
            match state.linked.get(&link.message) {
               Some(Linked::Found(preview)) => lines.push(line(link, preview, state.markup)),
               Some(Linked::RetryAt(when)) => ask |= at >= *when,
               Some(Linked::Pending | Linked::Missing) => {},
               None => ask = true,
            }
         }
         (lines, ask)
      });
      if ask {
         app::later(Hook::Preview, id);
      }
      if lines.is_empty() {
         return None;
      }
      Some(Drawing {
         pieces: vec![Piece {
            text:    lines.join("\n"),
            color:   None,
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: Hook, id: u64) {
      resolve(id).await;
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let (Some(id), Some(content)) = (payload.id("id"), payload.content()) else {
         return;
      };
      let links = find_links(&content, id);
      let changed = STATE.with_borrow_mut(|state| {
         let before = state.hosts.get(&id).cloned();
         let changed = match &before {
            Some(before) => *before != links,
            None => !links.is_empty(),
         };
         state.remember_host(id, links);
         changed
      });
      if changed {
         resolve(id).await;
         invalidate(id);
      }
   }
}
