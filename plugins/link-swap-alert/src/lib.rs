use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   clock,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   links,
   marks::{
      Drawing,
      Notes,
      Place,
   },
   recent::Recent,
   screen,
   screen::Note,
};

const GRACE_MS: u64 = 120_000;
const MOST_KEPT: usize = 20_000;
const AMBER: u32 = 0xFFF0_A020;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   Header,
}

velacord_sdk::options! {
   notify_dms as "notify_dms" = switch(on),
      "Notify me in DMs",
      "Send a notification when a link is swapped in a direct message or group chat";

   bots = switch(off),
      "Also bots",
      "Watch messages from bots too. They change their messages often, so this is off by default";
}

velacord_sdk::memory! {
   SEEN: Recent<BTreeSet<String>> = Recent::at_least(MOST_KEPT);
   SWAPPED: Notes<()>;
}

fn urls(content: &str) -> BTreeSet<String> {
   links::find(content)
      .into_iter()
      .map(|link| link.url.to_lowercase())
      .collect()
}

fn watched(json: &Tree, bots: bool) -> Option<u64> {
   let author = json.at("author")?;
   let id = author.id("id")?;
   if Some(id) == app::me() {
      return None;
   }
   if !bots
      && (author.truth("bot") == Some(true)
         || json
            .at("webhook_id")
            .is_some_and(|hook| hook.sort() != data::Kind::Nothing))
   {
      return None;
   }
   json.id("id")
}

async fn updated(json: &Tree) {
   let options = Options::load();
   let Some(content) = json.text("content") else {
      return;
   };
   let Some(id) = json.id("id") else {
      return;
   };
   let fresh = urls(&content);
   let before = SEEN.with_borrow_mut(|seen| {
      let before = seen.forget(id);
      seen.keep(id, fresh.clone());
      before
   });
   let Some(before) = before else {
      return;
   };
   if watched(json, options.bots).is_none() {
      return;
   }
   let added = fresh.difference(&before).cloned().collect::<Vec<_>>();
   if added.is_empty() {
      return;
   }
   let posted = clock::made(id);
   if app::clock().saturating_sub(posted) < GRACE_MS {
      return;
   }
   SWAPPED.with_borrow_mut(|notes| notes.set(id, Some(())));
   let private = json
      .at("guild_id")
      .is_none_or(|guild| guild.sort() == data::Kind::Nothing);
   if private && options.notify_dms {
      let name = json
         .at("author")
         .and_then(|author| {
            ["global_name", "username"]
               .into_iter()
               .find_map(|key| author.text(key))
         })
         .unwrap_or_else(|| "Someone".to_owned());
      let host = links::host(&added[0]);
      let minutes = app::clock().saturating_sub(posted) / 60_000;
      screen::notify(&Note::new(
         "A link was swapped",
         &format!(
            "{name} changed a message from {minutes} minutes ago to link to {host}. Look closely before you click"
         ),
      ));
   }
}

struct LinkSwapAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Marks messages whose link was added or changed by an edit after they were posted, a trick to slip a scam link into a message people already trust",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LinkSwapAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen(Hook::Created, Event::MessageCreate, all).hold()?;
      events::listen(Hook::Updated, Event::MessageUpdate, all).hold()?;
      SWAPPED
         .with_borrow_mut(|notes| notes.draws_at(Hook::Header, Place::MessageHeader, 0))
         .offer("the name stays without its mark");
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      SWAPPED
         .with_borrow(|notes| notes.known(id).is_some())
         .then(|| Drawing::words("link changed after posting", AMBER))
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Created => {
            if let (Some(id), Some(content)) = (json.id("id"), json.text("content")) {
               SEEN.with_borrow_mut(|seen| seen.keep(id, urls(&content)));
            }
         },
         Hook::Updated => updated(&json).await,
         Hook::Header => {},
      }
   }
}
