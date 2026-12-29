mod cache;
mod clock;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   app,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
};

use crate::{
   cache::{
      cell_text,
      first_row,
   },
   clock::{
      date,
      span,
   },
};

const MUTED: u32 = 0xFF94_9BA4;
const FRESH_MS: u64 = 10 * 60_000;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "joined",
      title = "When you joined",
      about = "Show how long ago you joined the server",
      usual = true
   )]
   joined:   bool,
   #[option(
      key = "boosts",
      title = "Boost level",
      about = "Show the server's boost level and boost count",
      usual = true
   )]
   boosts:   bool,
   #[option(
      key = "nickname",
      title = "Your nickname there",
      about = "Show the nickname you use in that server",
      usual = false
   )]
   nickname: bool,
}

#[derive(Clone)]
struct Details {
   line: Option<String>,
   at:   u64,
}

thread_local! {
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static KNOWN: RefCell<HashMap<u64, Details>> = RefCell::new(HashMap::new());
   static LOOKING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

async fn details(guild: u64) -> Option<String> {
   let options = options();
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.joined_at_ms'), \
       json_extract(CAST(v AS TEXT), '$.properties.premium_tier'), \
       json_extract(CAST(v AS TEXT), '$.properties.premium_subscription_count') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   let mut parts = Vec::new();
   if options.joined
      && let Some(joined) = cell_text(row.first())
         .and_then(|at| at.parse::<u64>().ok())
         .filter(|at| *at > 0)
   {
      let gone = app::clock().saturating_sub(joined);
      if gone < 86_400_000 {
         parts.push("Joined today".to_owned());
      } else {
         parts.push(format!("Joined {} ago ({})", span(gone), date(joined)));
      }
   }
   if options.boosts {
      let tier = cell_text(row.get(1))
         .and_then(|tier| tier.parse::<u64>().ok())
         .unwrap_or(0);
      let count = cell_text(row.get(2))
         .and_then(|count| count.parse::<u64>().ok())
         .unwrap_or(0);
      match (tier, count) {
         (0, 0) => {},
         (0, count) => parts.push(format!("{count} boosts")),
         (tier, count) => parts.push(format!("Boost level {tier} · {count} boosts")),
      }
   }
   if options.nickname
      && let Some(me) = app::me()
   {
      let row = first_row(
         "SELECT json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k = ? LIMIT 1",
         vec![format!("{guild:020}:{me:020}")],
      )
      .await;
      if let Some(nick) = cell_text(row.first()) {
         parts.push(format!("You are {nick} here"));
      }
   }
   (!parts.is_empty()).then(|| parts.join(" · "))
}

struct ServerTooltipDetails;

#[velacord_sdk::plugin(
   options: Options,
   description: "Adds when you joined a server, its boost level and your nickname there to the server's tooltip in the server list",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerTooltipDetails {
   async fn start() -> Result<(), String> {
      let decorator = marks::add(0u32, Place::ServerTooltip, 1).map_err(|_| {
         "This Discord version has no room in server tooltips for plugins".to_owned()
      })?;
      DECORATOR.set(Some(decorator));
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let known = KNOWN.with_borrow(|known| known.get(&id).cloned());
      let stale = known
         .as_ref()
         .is_none_or(|known| app::clock().saturating_sub(known.at) > FRESH_MS);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         app::later(0u32, id);
      }
      let line = known?.line?;
      Some(Drawing {
         pieces: vec![Piece {
            text:    line,
            color:   Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: u32, id: u64) {
      let line = details(id).await;
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      KNOWN.with_borrow_mut(|known| {
         known.insert(id, Details {
            line,
            at: app::clock(),
         });
      });
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(Some(id));
         }
      });
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
      KNOWN.with_borrow_mut(HashMap::clear);
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(None);
         }
      });
   }
}
