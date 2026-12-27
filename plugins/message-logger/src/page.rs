use std::cmp::Reverse;

use crate::{
   Options,
   STATE,
   events,
   excluded_entry,
   read_saved,
   save,
   velacord::plugin::{
      discord::{
         Request,
         Response,
      },
      entities::Body,
      json::{
         Kind,
         Value,
      },
   },
};

const USUAL_LIMIT: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Range {
   newer_than: Option<u64>,
   older_than: Option<u64>,
}

impl Range {
   fn of(query: &[(String, String)], page: &[u64]) -> Self {
      let number = |wanted: &str| {
         query
            .iter()
            .find(|(name, _)| name == wanted)
            .and_then(|(_, value)| value.parse::<u64>().ok())
      };
      let limit = number("limit").and_then(|limit| usize::try_from(limit).ok()).unwrap_or(USUAL_LIMIT);
      let is_full = page.len() >= limit;
      let oldest = page.iter().min().copied();
      let newest = page.iter().max().copied();
      if number("around").is_some() {
         return Self {
            newer_than: oldest,
            older_than: newest,
         };
      }
      if let Some(after) = number("after") {
         return Self {
            newer_than: Some(after),
            older_than: newest.filter(|_| is_full),
         };
      }
      Self {
         newer_than: oldest.filter(|_| is_full),
         older_than: number("before"),
      }
   }

   fn holds(self, id: u64) -> bool {
      self.newer_than.is_none_or(|newer_than| id > newer_than)
         && self.older_than.is_none_or(|older_than| id < older_than)
   }
}

fn deleted_in(channel: u64, range: Range, page: &[u64], options: &Options) -> Vec<(u64, String)> {
   STATE.with_borrow(|state| {
      state
         .seen
         .iter()
         .filter(|(id, entry)| {
            entry.deleted_at.is_some()
               && entry.channel == Some(channel)
               && range.holds(**id)
               && !page.contains(id)
               && !excluded_entry(options, entry, state.account)
         })
         .filter_map(|(id, entry)| Some((*id, entry.message.clone()?)))
         .collect()
   })
}

fn channel_in(path: &str) -> Option<u64> {
   path.strip_prefix("/channels/")?.split('/').next()?.parse().ok()
}

pub fn loaded(request: &Request, status: u16, body: &Body) -> Option<Response> {
   if !(200..300).contains(&status) {
      return None;
   }
   let page = body.json().filter(|page| page.kind() == Kind::Array)?;
   read_saved();
   let options = Options::load();
   let messages = body.messages();
   let mut logged = false;
   for message in &messages {
      logged |= events::remember(message, &options);
   }
   if logged {
      save();
   }
   if !options.keep_deleted {
      return None;
   }
   let channel = request.channel.or_else(|| channel_in(&request.path))?;
   let items = page.items();
   let ids = items
      .iter()
      .map(|item| {
         item.get("content")?.text()?;
         item.get("id")?.unsigned()
      })
      .collect::<Option<Vec<_>>>()?;
   let deleted = deleted_in(channel, Range::of(&request.query, &ids), &ids, &options);
   if deleted.is_empty() {
      return None;
   }
   let mut all = ids.into_iter().zip(items.iter().map(Value::to_text)).chain(deleted).collect::<Vec<_>>();
   all.sort_by_key(|(id, _)| Reverse(*id));
   let texts = all.into_iter().map(|(_, text)| text).collect::<Vec<_>>();
   Some(Response {
      status,
      body: format!("[{}]", texts.join(",")),
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   fn held(query: &[(&str, u64)], page: &[u64]) -> Vec<u64> {
      let query = query
         .iter()
         .map(|(name, value)| ((*name).to_owned(), value.to_string()))
         .collect::<Vec<_>>();
      let range = Range::of(&query, page);
      [5, 15, 25, 35, 45].into_iter().filter(|id| range.holds(*id)).collect()
   }

   #[test]
   fn the_newest_page_reaches_down_to_its_oldest_message() {
      assert_eq!(held(&[("limit", 3)], &[40, 30, 20]), [25, 35, 45]);
      assert_eq!(held(&[("limit", 4)], &[40, 30, 20]), [5, 15, 25, 35, 45]);
      assert_eq!(held(&[], &[40, 30, 20]), [5, 15, 25, 35, 45]);
      assert_eq!(held(&[], &(10..60).collect::<Vec<_>>()), [15, 25, 35, 45]);
      assert_eq!(held(&[], &[]), [5, 15, 25, 35, 45]);
   }

   #[test]
   fn pages_next_to_each_other_share_no_message() {
      let newest = held(&[("limit", 2)], &[40, 30]);
      let middle = held(&[("limit", 2), ("before", 30)], &[20, 10]);
      let last = held(&[("limit", 2), ("before", 10)], &[]);
      assert_eq!((newest, middle, last), (vec![35, 45], vec![15, 25], vec![5]));

      let up = held(&[("limit", 2), ("after", 10)], &[20, 30]);
      let top = held(&[("limit", 2), ("after", 30)], &[40]);
      assert_eq!((up, top), (vec![15, 25], vec![35, 45]));
   }

   #[test]
   fn a_page_around_a_message_stays_between_its_ends() {
      assert_eq!(held(&[("around", 30)], &[20, 30, 40]), [25, 35]);
      assert_eq!(held(&[("around", 30)], &[]), [5, 15, 25, 35, 45]);
   }

   #[test]
   fn the_channel_is_read_from_the_path() {
      assert_eq!(channel_in("/channels/12/messages"), Some(12));
      assert_eq!(channel_in("/guilds/12/messages"), None);
   }
}
