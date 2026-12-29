mod cache;
mod clock;
mod rest;
use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Spot,
   Tree,
   app::{
      self,
      Level,
   },
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen::{
      self,
      Shown,
   },
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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
   _mounted: Shown,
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
   .filter_map(|row| {
      Some((
         cell_text(row.first())?.parse().ok()?,
         cell_text(row.get(1)).unwrap_or_else(|| "A server".to_owned()),
      ))
   })
   .collect()
}

fn read_event(json: &Tree, guild: u64, server: &str) -> Option<Upcoming> {
   let status = json.whole("status").unwrap_or(0);
   if status != 1 && status != 2 {
      return None;
   }
   let starts = word(json, "scheduled_start_time").and_then(|at| iso_ms(&at))?;
   Some(Upcoming {
      name: word(json, "name").unwrap_or_else(|| "Unnamed event".to_owned()),
      server: server.to_owned(),
      guild,
      channel: snowflake(json.at("channel_id")),
      starts,
      ends: word(json, "scheduled_end_time").and_then(|at| iso_ms(&at)),
      live: status == 2,
      place: json
         .at("entity_metadata")
         .and_then(|meta| word(&meta, "location")),
      interested: json.id("user_count").unwrap_or(0),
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
         app::sleep(GAP_MS).await;
      }
      match velacord_sdk::rest::get(format!(
         "/guilds/{guild}/scheduled-events?with_user_count=true"
      ))
      .await
      {
         Ok(response) if response.status == 200 => {
            for event in response
               .body
               .tree()
               .map(|list| list.items())
               .unwrap_or_default()
            {
               if let Some(upcoming) = read_event(&event, *guild, server) {
                  found.push(upcoming);
               }
            }
         },
         Ok(response) if response.status == 429 => {
            failed += 1;
            app::sleep(2000).await;
         },
         Ok(_) => failed += 1,
         Err(err) => {
            app::log(Level::Debug, &format!("event-overview: {err:?}"));
            failed += 1;
         },
      }
   }
   found.sort_by_key(|event| (!event.live, event.starts));
   found.truncate(MOST_EVENTS);
   (found, total, failed)
}

fn when(event: &Upcoming) -> String {
   let at = app::clock();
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
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let stats = build::row(0, Gap::Small)?;
      let live = events.iter().filter(|event| event.live).count();
      build::add(
         &stats,
         build::stat("Upcoming", &events.len().to_string(), None, Some(BLUE)),
      );
      build::add(
         &stats,
         build::stat("Happening now", &live.to_string(), None, Some(GREEN)),
      );
      build::add(
         &stats,
         build::stat(
            "Servers checked",
            &total.min(MOST_SERVERS).to_string(),
            None,
            None,
         ),
      );
      root.put(&stats, None);
      if total > MOST_SERVERS || failed > 0 {
         let note = if total > MOST_SERVERS {
            format!("Only the first {MOST_SERVERS} of your {total} servers were checked.")
         } else {
            format!(
               "{} couldn't be checked right now.",
               wording::count(failed, "server", "servers")
            )
         };
         build::add(&root, build::text(&note, Lettering::Quiet));
      }
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Small)?;
      if events.is_empty() {
         build::add(
            &list,
            build::text(
               "None of your servers has an event planned.",
               Lettering::Normal,
            ),
         );
      }
      for event in events {
         let card = build::card(
            Some(&event.name),
            Some(if event.live { GREEN } else { BLUE }),
         )?;
         build::add(&card, build::text(&event.server, Lettering::Label));
         build::add(&card, build::text(&when(event), Lettering::Normal));
         if let Some(place) = &event.place {
            build::add(
               &card,
               build::text(&format!("Where: {place}"), Lettering::Quiet),
            );
         }
         if event.interested > 0 {
            build::add(
               &card,
               build::text(
                  &wording::count(
                     event.interested as usize,
                     "person interested",
                     "people interested",
                  ),
                  Lettering::Quiet,
               ),
            );
         }
         if let Some(about) = &event.about {
            build::add(
               &card,
               build::text(&wording::clip(about, 220), Lettering::Quiet),
            );
         }
         if let Some(channel) = event.channel {
            let index = u32::try_from(targets.len()).ok()?;
            targets.push((event.guild, channel));
            build::add(
               &card,
               build::button(OPEN + index, "Open the event channel", ButtonLook::Second),
            );
         }
         list.put(&card, None);
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_page("Events in your servers", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
         targets:  std::mem::take(&mut targets),
      })
   })();
   match page {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the event list"),
   }
}

struct EventOverview;

#[velacord_sdk::plugin(
   description: "Adds /events, which lists the upcoming and live events of all your servers in one place, soonest first",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for EventOverview {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "events",
         "See upcoming events in all your servers",
         None,
         &Form::Fields(Vec::new()),
      )
      .map_err(|err| format!("no /events: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _invocation: Call) -> commands::Answer {
      if BUSY.replace(true) {
         screen::toast("Still checking your servers");
         return commands::Answer::Nothing;
      }
      screen::toast("Checking your servers for events");
      let (events, total, failed) = gather().await;
      BUSY.set(false);
      show(&events, total, failed);
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (tag, Touch::Pressed) if tag >= OPEN => {
            let target = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .targets
                  .get(usize::try_from(tag - OPEN).ok()?)
                  .copied()
            });
            if let Some((guild, channel)) = target
               && travel::to_channel(Some(guild), channel).is_err()
            {
               screen::toast("Couldn't open that channel");
            }
         },
         _ => {},
      }
   }
}
