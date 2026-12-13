mod cache;
mod clock;
mod kit;
mod rest;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      CommandShape,
      Invocation,
      Outcome,
      declare_command,
   },
   discord::get,
   host::{
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      toast,
   },
};

use crate::{
   cache::{
      cell_text,
      rows,
   },
   clock::{
      full,
      iso_ms,
      span,
   },
   rest::{
      snowflake,
      word,
   },
};

const PAGE_ROOT: u32 = 10;
const OPEN: u32 = 1000;
const GAP_MS: u32 = 300;
const MOST_SERVERS: usize = 120;
const MOST_EVENTS: usize = 80;
const GREEN: u32 = 0x23A5_5A;
const BLUE: u32 = 0x5865_F2;

struct Upcoming {
   name:       String,
   server:     String,
   guild:      u64,
   channel:    Option<u64>,
   starts:     u64,
   ends:       Option<u64>,
   live:       bool,
   place:      Option<String>,
   interested: u64,
   about:      Option<String>,
}

struct Page {
   _mounted: Mounted,
   _root:    Node,
   targets:  Vec<(u64, u64)>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static BUSY: Flag<bool> = const { Flag::new(false) };
}

async fn servers() -> Vec<(u64, String)> {
   rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| Some((cell_text(row.first())?.parse().ok()?, cell_text(row.get(1)).unwrap_or_else(|| "A server".to_owned()))))
   .collect()
}

fn read_event(json: &Value, guild: u64, server: &str) -> Option<Upcoming> {
   let status = json.get("status").and_then(|status| status.integer()).unwrap_or(0);
   if status != 1 && status != 2 {
      return None;
   }
   let starts = word(json, "scheduled_start_time").and_then(|at| iso_ms(&at))?;
   Some(Upcoming {
      name: word(json, "name").unwrap_or_else(|| "Unnamed event".to_owned()),
      server: server.to_owned(),
      guild,
      channel: snowflake(json.get("channel_id")),
      starts,
      ends: word(json, "scheduled_end_time").and_then(|at| iso_ms(&at)),
      live: status == 2,
      place: json.get("entity_metadata").and_then(|meta| word(&meta, "location")),
      interested: json.get("user_count").and_then(|count| count.unsigned()).unwrap_or(0),
      about: word(json, "description"),
   })
}

async fn gather() -> (Vec<Upcoming>, usize, usize) {
   let list = servers().await;
   let total = list.len();
   let mut found = Vec::new();
   let mut failed = 0;
   for (index, (guild, server)) in list.iter().take(MOST_SERVERS).enumerate() {
      if index > 0 {
         sleep(GAP_MS).await;
      }
      match get(format!("/guilds/{guild}/scheduled-events?with_user_count=true")).await {
         Ok(response) if response.status == 200 => {
            for event in Value::parse(&response.body).map(|list| list.items()).unwrap_or_default() {
               if let Some(upcoming) = read_event(&event, *guild, server) {
                  found.push(upcoming);
               }
            }
         },
         Ok(response) if response.status == 429 => {
            failed += 1;
            sleep(2000).await;
         },
         Ok(_) => failed += 1,
         Err(err) => {
            write(Level::Debug, &format!("event-overview: {err:?}"));
            failed += 1;
         },
      }
   }
   found.sort_by_key(|event| (!event.live, event.starts));
   found.truncate(MOST_EVENTS);
   (found, total, failed)
}

fn when(event: &Upcoming) -> String {
   let at = now();
   if event.live {
      return match event.ends {
         Some(ends) if ends > at => format!("Happening now, ends in {}", span(ends - at)),
         _ => "Happening now".to_owned(),
      };
   }
   if event.starts > at {
      format!("{} · in {}", full(event.starts), span(event.starts - at))
   } else {
      format!("{} · should start any moment", full(event.starts))
   }
}

fn show(events: &[Upcoming], total: usize, failed: usize) {
   PAGE.set(None);
   let mut targets = Vec::new();
   let page = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let stats = kit::row(0, Space::Sm)?;
      let live = events.iter().filter(|event| event.live).count();
      kit::add(&stats, kit::stat("Upcoming", &events.len().to_string(), None, Some(BLUE)));
      kit::add(&stats, kit::stat("Happening now", &live.to_string(), None, Some(GREEN)));
      kit::add(&stats, kit::stat("Servers checked", &total.min(MOST_SERVERS).to_string(), None, None));
      root.insert(&stats, None);
      if total > MOST_SERVERS || failed > 0 {
         let note = if total > MOST_SERVERS {
            format!("Only the first {MOST_SERVERS} of your {total} servers were checked.")
         } else {
            format!("{} couldn't be checked right now.", kit::count(failed, "server", "servers"))
         };
         kit::add(&root, kit::text(&note, TextStyle::Muted));
      }
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Sm)?;
      if events.is_empty() {
         kit::add(&list, kit::text("None of your servers has an event planned.", TextStyle::Body));
      }
      for event in events {
         let card = kit::card(Some(&event.name), Some(if event.live { GREEN } else { BLUE }))?;
         kit::add(&card, kit::text(&event.server, TextStyle::Label));
         kit::add(&card, kit::text(&when(event), TextStyle::Body));
         if let Some(place) = &event.place {
            kit::add(&card, kit::text(&format!("Where: {place}"), TextStyle::Muted));
         }
         if event.interested > 0 {
            kit::add(&card, kit::text(&kit::count(event.interested as usize, "person interested", "people interested"), TextStyle::Muted));
         }
         if let Some(about) = &event.about {
            kit::add(&card, kit::text(&kit::clip(about, 220), TextStyle::Muted));
         }
         if let Some(channel) = event.channel {
            let index = u32::try_from(targets.len()).ok()?;
            targets.push((event.guild, channel));
            kit::add(&card, kit::button(OPEN + index, "Open the event channel", ButtonStyle::Secondary));
         }
         list.insert(&card, None);
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_page("Events in your servers", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
         targets:  std::mem::take(&mut targets),
      })
   })();
   match page {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the event list"),
   }
}

struct EventOverview;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   description: "Adds /events, which lists the upcoming and live events of all your servers in one place, soonest first",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for EventOverview {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "events", "See upcoming events in all your servers", None, &CommandShape::Options(Vec::new()))
         .map_err(|err| format!("no /events: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, _invocation: Invocation, _place: Place) -> Outcome {
      if BUSY.replace(true) {
         toast("Still checking your servers");
         return Outcome::None;
      }
      toast("Checking your servers for events");
      let (events, total, failed) = gather().await;
      BUSY.set(false);
      show(&events, total, failed);
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (tag, Event::Press) if tag >= OPEN => {
            let target = PAGE.with_borrow(|page| page.as_ref()?.targets.get(usize::try_from(tag - OPEN).ok()?).copied());
            if let Some((guild, channel)) = target
               && open_channel(Some(guild), channel).is_err()
            {
               toast("Couldn't open that channel");
            }
         },
         _ => {},
      }
   }
}
