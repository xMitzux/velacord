use crate::{
   Id,
   Tree,
   app,
   data::Kind,
   rest,
};

const PAGE: usize = 100;
const HITS: usize = 25;
const TRIES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missed {
   NoAccess,
   Offline,
   NotReady,
}

impl Missed {
   #[must_use]
   pub const fn sentence(self) -> &'static str {
      match self {
         Self::NoAccess => "Discord didn't let you read the messages here",
         Self::Offline => "Couldn't reach Discord. Try again in a moment",
         Self::NotReady => {
            "Discord is still preparing search for this place. Try again in a minute"
         },
      }
   }
}

async fn ask(path: &str, pause: u32, tries: &mut u8) -> Result<Tree, Missed> {
   loop {
      let answer = rest::get(path.to_owned()).await.map_err(|trouble| {
         app::warn(&format!("reading messages: {}", trouble.name()));
         Missed::Offline
      })?;
      match answer.status {
         202 | 429 if *tries > 0 => {
            *tries -= 1;
            app::sleep(pause).await;
         },
         202 => return Err(Missed::NotReady),
         200..300 => return answer.body.tree().ok_or(Missed::Offline),
         status => {
            app::warn(&format!("reading messages: Discord answered {status}"));
            return Err(match status {
               401 | 403 | 404 => Missed::NoAccess,
               _ => Missed::Offline,
            });
         },
      }
   }
}

struct Pages {
   found: Vec<Tree>,
   tries: u8,
}

impl Pages {
   const fn new() -> Self {
      Self {
         found: Vec::new(),
         tries: TRIES,
      }
   }

   async fn next(&mut self, path: &str, pause: u32) -> Result<Option<Tree>, Missed> {
      match ask(path, pause, &mut self.tries).await {
         Ok(page) => Ok(Some(page)),
         Err(_) if !self.found.is_empty() => Ok(None),
         Err(missed) => Err(missed),
      }
   }
}

async fn walk(
   channel: Id,
   way: &str,
   mut from: Option<Id>,
   most: usize,
) -> Result<Vec<Tree>, Missed> {
   let mut pages = Pages::new();
   while pages.found.len() < most {
      let size = PAGE.min(most - pages.found.len());
      let anchor = from.map_or_else(String::new, |id| format!("&{way}={id}"));
      let path = format!("/channels/{channel}/messages?limit={size}{anchor}");
      let Some(page) = pages.next(&path, 1500).await? else {
         break;
      };
      let messages = page.items();
      let ids = messages.iter().filter_map(|message| message.id("id"));
      from = if way == "after" { ids.max() } else { ids.min() };
      let is_last = messages.len() < size || from.is_none();
      pages.found.extend(messages);
      if is_last {
         break;
      }
      app::sleep(300).await;
   }
   Ok(pages.found)
}

pub async fn recent(channel: Id, most: usize) -> Result<Vec<Tree>, Missed> {
   walk(channel, "before", None, most).await
}

pub async fn before(channel: Id, message: Id, most: usize) -> Result<Vec<Tree>, Missed> {
   let found = walk(channel, "before", Some(message), most).await?;
   Ok(oldest_first(found))
}

pub async fn after(channel: Id, message: Id, most: usize) -> Result<Vec<Tree>, Missed> {
   let found = walk(channel, "after", Some(message), most).await?;
   Ok(oldest_first(found))
}

pub async fn search(
   guild: Option<Id>,
   channel: Id,
   query: &str,
   most: usize,
) -> Result<Vec<Tree>, Missed> {
   let place = guild.map_or_else(
      || format!("channels/{channel}"),
      |guild| format!("guilds/{guild}"),
   );
   let mut pages = Pages::new();
   for number in 0..most {
      if number > 0 {
         app::sleep(1000).await;
      }
      let start = number * HITS;
      let path = format!("/{place}/messages/search?{query}&offset={start}");
      let Some(page) = pages.next(&path, 2000).await? else {
         break;
      };
      let groups = page.list("messages");
      let is_last =
         groups.is_empty() || page.id("total_results").unwrap_or(0) <= (start + HITS) as u64;
      pages.found.extend(groups.into_iter().filter_map(|group| {
         match group.sort() {
            Kind::List => group.items().into_iter().next(),
            _ => Some(group),
         }
      }));
      if is_last {
         break;
      }
   }
   Ok(pages.found)
}

fn oldest_first(mut messages: Vec<Tree>) -> Vec<Tree> {
   messages.sort_by_cached_key(|message| message.id("id"));
   messages
}
