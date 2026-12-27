use std::collections::BTreeSet;

use crate::velacord::plugin::{
   discord::{
      Request,
      get,
   },
   json::Value,
   log::{
      Level,
      write,
   },
};

const USUAL_PAGE: usize = 50;
const BIG_PAGE: usize = 100;
const MOST_EXTRA_PAGES: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
   Older,
   Newer,
}

struct Line {
   id:     u64,
   hidden: bool,
   text:   String,
}

fn lines(messages: &Value, hidden: &BTreeSet<u64>) -> Vec<Line> {
   messages
      .items()
      .iter()
      .filter_map(|message| {
         let author = message.get("author").and_then(|author| author.get("id")?.unsigned());
         Some(Line {
            id:     message.get("id")?.unsigned()?,
            hidden: author.is_some_and(|author| hidden.contains(&author)),
            text:   message.to_text(),
         })
      })
      .collect()
}

fn asked(request: &Request, name: &str) -> Option<u64> {
   request
      .query
      .iter()
      .find(|(key, _)| key == name)
      .and_then(|(_, value)| value.parse().ok())
}

async fn page(channel: u64, way: Way, from: u64, hidden: &BTreeSet<u64>) -> Option<Vec<Line>> {
   let side = match way {
      Way::Older => "before",
      Way::Newer => "after",
   };
   let path = format!("/channels/{channel}/messages?limit={BIG_PAGE}&{side}={from}");
   let messages = match get(path).await {
      Ok(response) if response.status == 200 => Value::parse(&response.body),
      Ok(response) => {
         write(
            Level::Warn,
            &format!("more messages didn't load, status {}", response.status),
         );
         None
      },
      Err(err) => {
         write(Level::Warn, &format!("more messages didn't load: {}", err.name()));
         None
      },
   };
   messages.map(|messages| lines(&messages, hidden))
}

async fn more(
   channel: u64,
   way: Way,
   start: u64,
   missing: usize,
   hidden: &BTreeSet<u64>,
) -> Vec<Line> {
   let mut found = Vec::new();
   let mut from = start;
   for _ in 0..MOST_EXTRA_PAGES {
      if found.len() >= missing {
         break;
      }
      let Some(mut next) = page(channel, way, from, hidden).await else {
         break;
      };
      if way == Way::Newer {
         next.reverse();
      }
      let last_page = next.len() < BIG_PAGE;
      let Some(end) = next.last() else {
         break;
      };
      from = end.id;
      found.extend(next.into_iter().filter(|line| !line.hidden));
      if last_page {
         break;
      }
   }
   found.truncate(missing);
   found
}

pub fn authors(messages: &Value) -> Vec<(u64, u64)> {
   messages
      .items()
      .iter()
      .filter_map(|message| {
         let author = message.get("author")?.get("id")?.unsigned()?;
         Some((message.get("id")?.unsigned()?, author))
      })
      .collect()
}

pub async fn without(
   request: &Request,
   messages: &Value,
   hidden: &BTreeSet<u64>,
) -> Option<String> {
   let all = lines(messages, hidden);
   if !all.iter().any(|line| line.hidden) {
      return None;
   }
   let newest = all.first()?.id;
   let oldest = all.last()?.id;
   let limit = asked(request, "limit")
      .and_then(|limit| usize::try_from(limit).ok())
      .unwrap_or(USUAL_PAGE);
   let full = all.len() >= limit;
   let gone = all.iter().filter(|line| line.hidden).count();
   let (missing_older, missing_newer) = if !full || asked(request, "around").is_some() {
      (0, 0)
   } else if asked(request, "after").is_some() {
      (0, gone)
   } else {
      (gone, 0)
   };
   let mut kept = Vec::with_capacity(all.len());
   if let Some(channel) = request.channel {
      kept = more(channel, Way::Newer, newest, missing_newer, hidden).await;
      kept.reverse();
      kept.extend(all.into_iter().filter(|line| !line.hidden));
      kept.extend(more(channel, Way::Older, oldest, missing_older, hidden).await);
   } else {
      kept.extend(all.into_iter().filter(|line| !line.hidden));
   }
   let texts = kept
      .into_iter()
      .map(|line| line.text)
      .collect::<Vec<_>>();
   Some(format!("[{}]", texts.join(",")))
}
