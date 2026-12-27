use crate::{
   lists::Kind,
   velacord::plugin::discord::{
      Method,
      Request,
   },
};

const COUNTS_FOR_MS: u64 = 20_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
   Person(u64),
   Server(u64),
   Group(u64),
}

impl Target {
   pub const fn new(kind: Kind, id: u64) -> Self {
      match kind {
         Kind::Friend | Kind::Request => Self::Person(id),
         Kind::Server => Self::Server(id),
         Kind::Group => Self::Group(id),
      }
   }

   pub fn of(request: &Request) -> Option<Self> {
      let path = request.path.split('?').next()?;
      let parts = path.trim_matches('/').split('/').collect::<Vec<_>>();
      match (request.method, parts.as_slice()) {
         (Method::Delete | Method::Put, ["users", "@me", "relationships", id]) => {
            id.parse().ok().map(Self::Person)
         },
         (Method::Delete, ["users", "@me", "guilds", id] | ["guilds", id])
         | (Method::Post, ["guilds", id, "delete"]) => id.parse().ok().map(Self::Server),
         (Method::Delete, ["channels", id]) => id.parse().ok().map(Self::Group),
         _ => None,
      }
   }
}

struct Deed<T> {
   target: Target,
   at:     u64,
   held:   Vec<T>,
}

pub struct Deeds<T>(Vec<Deed<T>>);

impl<T> Deeds<T> {
   pub const fn new() -> Self {
      Self(Vec::new())
   }

   pub fn add(&mut self, target: Target, now: u64) {
      self
         .0
         .retain(|deed| now.saturating_sub(deed.at) <= COUNTS_FOR_MS);
      self.0.push(Deed {
         target,
         at: now,
         held: Vec::new(),
      });
   }

   pub fn hold(&mut self, target: Target, now: u64, loss: T) -> Option<T> {
      let deed = self.0.iter_mut().rev().find(|deed| {
         deed.target == target && now.saturating_sub(deed.at) <= COUNTS_FOR_MS
      });
      let Some(deed) = deed else {
         return Some(loss);
      };
      deed.held.push(loss);
      None
   }

   pub fn refused(&mut self, target: Target) -> Vec<T> {
      self
         .0
         .iter()
         .rposition(|deed| deed.target == target)
         .map(|place| self.0.remove(place).held)
         .unwrap_or_default()
   }
}
