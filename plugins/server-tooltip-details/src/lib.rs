use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   app,
   clock,
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
   past,
};

const MUTED: u32 = 0xFF94_9BA4;
const FRESH_FOR: u64 = 10 * 60_000;

velacord_sdk::options! {
   joined = switch(on),
      "When you joined",
      "Show how long ago you joined the server";

   boosts = switch(on),
      "Boost level",
      "Show the server's boost level and boost count";

   nickname = switch(off),
      "Your nickname there",
      "Show the nickname you use in that server";
}

#[derive(Clone)]
struct Details {
   line: Option<String>,
   at:   u64,
}

velacord_sdk::memory! {
   DECORATOR: Option<Marker>;
   OPTIONS: Option<Options>;
   KNOWN: HashMap<u64, Details>;
   LOOKING: HashSet<u64>;
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

async fn details(guild: u64) -> Option<String> {
   let options = options();
   let row = past::first("SELECT json_extract(CAST(v AS TEXT), '$.joined_at_ms'), \
       json_extract(CAST(v AS TEXT), '$.properties.premium_tier'), \
       json_extract(CAST(v AS TEXT), '$.properties.premium_subscription_count') FROM guilds WHERE k = ? LIMIT 1", vec![format!("{guild:020}")])
   .await;
   let mut parts = Vec::new();
   if options.joined
      && let Some(joined) = row.number::<u64>(0).filter(|at| *at > 0)
   {
      let gone = app::clock().saturating_sub(joined);
      if gone < 86_400_000 {
         parts.push("Joined today".to_owned());
      } else {
         parts.push(format!(
            "Joined {} ago ({})",
            clock::words(gone),
            clock::long_date(joined)
         ));
      }
   }
   if options.boosts {
      let tier = row.number::<u64>(1).unwrap_or(0);
      let count = row.number::<u64>(2).unwrap_or(0);
      match (tier, count) {
         (0, 0) => {},
         (0, count) => parts.push(format!("{count} boosts")),
         (tier, count) => parts.push(format!("Boost level {tier} · {count} boosts")),
      }
   }
   if options.nickname
      && let Some(me) = app::me()
   {
      let row = past::first(
         "SELECT json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k = ? LIMIT 1",
         vec![format!("{guild:020}:{me:020}")],
      )
      .await;
      if let Some(nick) = row.text(0) {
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
         .is_none_or(|known| app::clock().saturating_sub(known.at) > FRESH_FOR);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         app::later(0u32, id);
      }
      let line = known?.line?;
      Some(Drawing::words(line, MUTED))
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
