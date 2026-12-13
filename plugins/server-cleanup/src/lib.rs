mod cache;
mod clock;
mod kit;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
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
   host::now,
   navigation::open_channel,
   stores::Cell,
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
   _mounted: Mounted,
   _root:    Node,
   targets:  Vec<(u64, u64)>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn id_cell(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Integer(number) => u64::try_from(*number).ok(),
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
   .filter_map(|row| Some((id_cell(row.first())?, (id_cell(row.get(1))?, id_cell(row.get(2))?))))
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
      Some(read) => format!("Last read something {} ago, on {}", span(at.saturating_sub(read)), date(read)),
      None => "Nothing read here on this device".to_owned(),
   }
}

fn show(servers: &[Server]) {
   PAGE.set(None);
   let at = now();
   let quiet = servers
      .iter()
      .filter(|server| server.read.is_none_or(|read| at.saturating_sub(read) > QUIET_DAYS * DAY_MS))
      .count();
   let mut targets = Vec::new();
   let page = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let stats = kit::row(0, Space::Sm)?;
      kit::add(&stats, kit::stat("Servers", &servers.len().to_string(), None, None));
      kit::add(&stats, kit::stat("Quiet for 3 months", &quiet.to_string(), Some("Or never read"), Some(ORANGE)));
      kit::add(
         &stats,
         kit::stat("Muted", &servers.iter().filter(|server| server.muted).count().to_string(), None, Some(GREY)),
      );
      root.insert(&stats, None);
      kit::add(
         &root,
         kit::text(
            "Servers you haven't looked at in the longest time come first. Leave the ones you don't need from their menu.",
            TextStyle::Muted,
         ),
      );
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Sm)?;
      for server in servers {
         let stale = server.read.is_none_or(|read| at.saturating_sub(read) > QUIET_DAYS * DAY_MS);
         let card = kit::card(Some(&server.name), stale.then_some(ORANGE))?;
         kit::add(&card, kit::text(&quiet_line(server, at), TextStyle::Body));
         let mut facts = Vec::new();
         if let Some(joined) = server.joined {
            facts.push(format!("joined {}", date(joined)));
         }
         if server.members > 0 {
            facts.push(kit::count(server.members as usize, "member", "members"));
         }
         if server.muted {
            facts.push("muted".to_owned());
         }
         if !facts.is_empty() {
            kit::add(&card, kit::text(&facts.join(" · "), TextStyle::Muted));
         }
         if let Some(channel) = server.channel {
            let index = u32::try_from(targets.len()).ok()?;
            targets.push((server.guild, channel));
            kit::add(&card, kit::button(OPEN + index, "Open this server", ButtonStyle::Secondary));
         }
         list.insert(&card, None);
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_page("Server cleanup", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
         targets:  std::mem::take(&mut targets),
      })
   })();
   match page {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the server list"),
   }
}

struct ServerCleanup;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Adds /servercleanup, which lists your servers by when you last read anything there, so you can spot the ones you no longer use",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for ServerCleanup {
   async fn init() -> Result<(), String> {
      let command = declare_command(
         0,
         "servercleanup",
         "Find servers you haven't looked at in a long time",
         None,
         &CommandShape::Options(Vec::new()),
      )
      .map_err(|err| format!("no /servercleanup: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, _invocation: Invocation, _place: Place) -> Outcome {
      let servers = gather().await;
      if servers.is_empty() {
         toast("Your servers aren't loaded yet. Try again in a moment");
      } else {
         show(&servers);
      }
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
               toast("Couldn't open that server");
            }
         },
         _ => {},
      }
   }
}
