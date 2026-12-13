use std::collections::HashSet;

use super::{
   json::{
      Json,
      quote,
   },
   links::is_official,
};

pub const LIST_URL: &str = "https://phish.sinking.yachts/v2/all";
pub const IDENTITY: &str = "Velacord Shield plugin";
pub const MAX_AGE_MS: u64 = 12 * 60 * 60 * 1000;
pub const CHECK_EVERY_MS: u32 = 60 * 60 * 1000;
pub const MIN_PLAUSIBLE: usize = 1000;

#[derive(Default)]
pub struct ScamList {
   domains:        HashSet<String>,
   pub fetched_at: u64,
}

impl ScamList {
   pub fn new(list: Vec<String>, fetched_at: u64) -> Self {
      Self {
         domains: list.into_iter().filter(|domain| !is_official(domain)).collect(),
         fetched_at,
      }
   }

   pub fn len(&self) -> usize {
      self.domains.len()
   }

   pub fn is_empty(&self) -> bool {
      self.domains.is_empty()
   }

   pub fn is_scam_host(&self, host: &str) -> bool {
      if self.domains.is_empty() {
         return false;
      }
      let mut rest = host;
      while rest.contains('.') {
         if self.domains.contains(rest) {
            return true;
         }
         match rest.find('.') {
            Some(dot) => rest = &rest[dot + 1..],
            None => break,
         }
      }
      false
   }

   pub fn to_json(&self) -> String {
      let mut out = format!("{{\"fetchedAt\":{},\"domains\":[", self.fetched_at);
      for (index, domain) in self.domains.iter().enumerate() {
         if index > 0 {
            out.push(',');
         }
         out.push_str(&quote(domain));
      }
      out.push_str("]}");
      out
   }

   pub fn from_json(text: &str) -> Option<Self> {
      let value = Json::parse(text)?;
      let fetched_at = match value.get("fetchedAt")? {
         Json::Number(number) if *number >= 0.0 => *number as u64,
         _ => return None,
      };
      let domains = value
         .get("domains")?
         .items()
         .iter()
         .filter_map(|item| item.text().map(str::to_owned))
         .collect::<Vec<_>>();
      (!domains.is_empty()).then(|| Self::new(domains, fetched_at))
   }
}

pub fn parse_domain_list(body: &str) -> Option<Vec<String>> {
   let Json::List(items) = Json::parse(body)? else {
      return None;
   };
   Some(
      items
         .iter()
         .filter_map(Json::text)
         .filter(|domain| domain.len() < 254 && domain.contains('.'))
         .map(|domain| domain.trim().to_lowercase())
         .collect(),
   )
}
