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
   Spot,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   past::Cell,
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
      date,
      snowflake_ms,
      span,
   },
};

const PAGE_ROOT: u32 = 10;
const OPEN: u32 = 1000;
const QUIET_DAYS: u64 = 90;
const DAY_MS: u64 = 86_400_000;
const ORANGE: u32 = 0xF0_8A32;
const GREY: u32 = 0x9499_A0;

struct Server {
   guild:   u64,
   name:    String,
   members: u64,
   joined:  Option<u64>,
   read:    Option<u64>,
   channel: Option<u64>,
   muted:   bool,
}

struct Page {
   _mounted: Shown,
   _root:    Node,
   targets:  Vec<(u64, u64)>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn id_cell(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Whole(number) => u64::try_from(*number).ok(),
      other => cell_text(Some(other))?.trim().parse().ok(),
   }
}

async fn last_reads() -> HashMap<u64, (u64, u64)> {
   rows(
      "SELECT substr(c.k, 1, 20) AS g, \
       MAX(CAST(json_extract(CAST(r.v AS TEXT), '$.ack_message_id') AS INTEGER)), substr(c.k, 22) \
       FROM read_states r JOIN channels c ON substr(c.k, 22) = r.k \
       WHERE substr(c.k, 1, 20) <> '00000000000000000000' GROUP BY g",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| {
      Some((
         id_cell(row.first())?,
         (id_cell(row.get(1))?, id_cell(row.get(2))?),
      ))
   })
   .filter(|(_, (ack, _))| *ack > 0)
   .collect()
}

async fn muted() -> HashSet<u64> {
   rows(
      "SELECT k FROM user_guild_settings WHERE json_extract(CAST(v AS TEXT), '$.muted') = 1",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| id_cell(row.first()))
   .collect()
}

async fn gather() -> Vec<Server> {
   let reads = last_reads().await;
   let muted = muted().await;
   let mut servers: Vec<Server> = rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.member_count'), \
       json_extract(CAST(v AS TEXT), '$.joined_at_ms') FROM guilds",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| {
      let guild = id_cell(row.first())?;
      let read = reads.get(&guild).copied();
      Some(Server {
         guild,
         name: cell_text(row.get(1)).unwrap_or_else(|| "A server".to_owned()),
         members: id_cell(row.get(2)).unwrap_or(0),
         joined: id_cell(row.get(3)).filter(|at| *at > 0),
         read: read.map(|(ack, _)| snowflake_ms(ack)),
         channel: read.map(|(_, channel)| channel),
         muted: muted.contains(&guild),
      })
   })
   .collect();
   servers.sort_by_key(|server| (server.read.unwrap_or(0), server.joined.unwrap_or(0)));
   servers
}

fn quiet_line(server: &Server, at: u64) -> String {
   match server.read {
      Some(read) => {
         format!(
            "Last read something {} ago, on {}",
            span(at.saturating_sub(read)),
            date(read)
         )
      },
      None => "Nothing read here on this device".to_owned(),
   }
}

fn show(servers: &[Server]) {
   PAGE.set(None);
   let at = app::clock();
   let quiet = servers
      .iter()
      .filter(|server| {
         server
            .read
            .is_none_or(|read| at.saturating_sub(read) > QUIET_DAYS * DAY_MS)
      })
      .count();
   let mut targets = Vec::new();
   let page = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let stats = build::row(0, Gap::Small)?;
      build::add(
         &stats,
         build::stat("Servers", &servers.len().to_string(), None, None),
      );
      build::add(
         &stats,
         build::stat(
            "Quiet for 3 months",
            &quiet.to_string(),
            Some("Or never read"),
            Some(ORANGE),
         ),
      );
      build::add(
         &stats,
         build::stat(
            "Muted",
            &servers
               .iter()
               .filter(|server| server.muted)
               .count()
               .to_string(),
            None,
            Some(GREY),
         ),
      );
      root.put(&stats, None);
      build::add(
         &root,
         build::text(
            "Servers you haven't looked at in the longest time come first. Leave the ones you don't need from their menu.",
            Lettering::Quiet,
         ),
      );
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Small)?;
      for server in servers {
         let stale = server
            .read
            .is_none_or(|read| at.saturating_sub(read) > QUIET_DAYS * DAY_MS);
         let card = build::card(Some(&server.name), stale.then_some(ORANGE))?;
         build::add(
            &card,
            build::text(&quiet_line(server, at), Lettering::Normal),
         );
         let mut facts = Vec::new();
         if let Some(joined) = server.joined {
            facts.push(format!("joined {}", date(joined)));
         }
         if server.members > 0 {
            facts.push(wording::count(server.members as usize, "member", "members"));
         }
         if server.muted {
            facts.push("muted".to_owned());
         }
         if !facts.is_empty() {
            build::add(&card, build::text(&facts.join(" · "), Lettering::Quiet));
         }
         if let Some(channel) = server.channel {
            let index = u32::try_from(targets.len()).ok()?;
            targets.push((server.guild, channel));
            build::add(
               &card,
               build::button(OPEN + index, "Open this server", ButtonLook::Second),
            );
         }
         list.put(&card, None);
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_page("Server cleanup", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
         targets:  std::mem::take(&mut targets),
      })
   })();
   match page {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the server list"),
   }
}

struct ServerCleanup;

#[velacord_sdk::plugin(
   description: "Adds /servercleanup, which lists your servers by when you last read anything there, so you can spot the ones you no longer use",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for ServerCleanup {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "servercleanup",
         "Find servers you haven't looked at in a long time",
         None,
         &Form::Fields(Vec::new()),
      )
      .map_err(|err| format!("no /servercleanup: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _invocation: Call) -> commands::Answer {
      let servers = gather().await;
      if servers.is_empty() {
         screen::toast("Your servers aren't loaded yet. Try again in a moment");
      } else {
         show(&servers);
      }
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
               screen::toast("Couldn't open that server");
            }
         },
         _ => {},
      }
   }
}
