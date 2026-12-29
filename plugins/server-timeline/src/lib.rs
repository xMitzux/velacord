mod shared;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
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
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Touch,
   },
};

use crate::shared::{
   GREY,
   LIST_CAP,
   VIOLET,
   YELLOW,
   cell_text,
   created_on,
   date,
   month_of,
   more_line,
   rows,
   span_words,
};

const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 10;
const ORDER: u32 = 11;
const ROWS: u32 = 1000;
const NEWEST: &str = "newest";
const OLDEST: &str = "oldest";

#[derive(Clone)]
struct Server {
   id:     u64,
   name:   String,
   owned:  bool,
   joined: Option<u64>,
}

struct Page {
   _mounted:     Shown,
   holder:       Node,
   list:         Option<Node>,
   servers:      Vec<Server>,
   oldest_first: bool,
   shown:        Vec<u64>,
}

thread_local! {
   static REGISTERED: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

async fn my_servers(me: u64) -> Vec<Server> {
   let found = rows(
      "SELECT g.k, json_extract(CAST(g.v AS TEXT), '$.properties.name'), \
       json_extract(CAST(g.v AS TEXT), '$.name'), json_extract(CAST(g.v AS TEXT), '$.properties.owner_id'), \
       json_extract(CAST(g.v AS TEXT), '$.owner_id'), json_extract(CAST(m.v AS TEXT), '$.joined_at'), \
       json_extract(CAST(g.v AS TEXT), '$.joined_at'), json_extract(CAST(g.v AS TEXT), '$.properties.joined_at') \
       FROM guilds g LEFT JOIN members m ON m.k = g.k || ':' || ?",
      vec![format!("{me:020}")],
   )
   .await;
   found
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?
            .parse::<u64>()
            .ok()
            .filter(|id| *id != 0)?;
         let name = cell_text(row.get(1))
            .or_else(|| cell_text(row.get(2)))
            .unwrap_or_else(|| format!("Server {id}"));
         let owner = cell_text(row.get(3)).or_else(|| cell_text(row.get(4)));
         let joined = [row.get(5), row.get(6), row.get(7)]
            .into_iter()
            .filter_map(cell_text)
            .find_map(|text| shared::iso_ms(&text));
         Some(Server {
            id,
            name,
            owned: owner.is_some_and(|owner| owner == me.to_string()),
            joined,
         })
      })
      .collect()
}

fn server_node(server: &Server, index: u32) -> Option<Node> {
   let entry = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&server.name, Lettering::Label));
   if server.owned {
      build::add(&head, build::badge("You own this", YELLOW));
   }
   build::add(
      &head,
      build::button(ROWS + index, "Copy ID", ButtonLook::Bare),
   );
   entry.put(&head, None);
   let stay = match server.joined {
      Some(joined) => {
         format!(
            "Joined {} · there for {}",
            date(joined),
            span_words(app::clock().saturating_sub(joined))
         )
      },
      None => "Join date not known yet".to_owned(),
   };
   build::add(&entry, build::text(&stay, Lettering::Normal));
   build::add(
      &entry,
      build::text(
         &format!("Server created {}", created_on(server.id)),
         Lettering::Quiet,
      ),
   );
   build::add(&entry, build::line());
   Some(entry)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = build::column(0, Gap::Small)?;
   let mut ordered = page.servers.clone();
   ordered.sort_by_key(|server| {
      let unknown = server.joined.is_none();
      let joined = server.joined.unwrap_or(0);
      let key = if page.oldest_first {
         i128::from(joined)
      } else {
         -i128::from(joined)
      };
      (unknown, key, server.id)
   });
   page.shown.clear();
   for (index, server) in (0u32..).zip(ordered.iter().take(LIST_CAP)) {
      page.shown.push(server.id);
      build::add(&list, server_node(server, index));
   }
   if ordered.len() > LIST_CAP {
      build::add(
         &list,
         build::text(&more_line(ordered.len() - LIST_CAP), Lettering::Quiet),
      );
   }
   Some(list)
}

fn redraw() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(list) = build_list(page) else {
         return;
      };
      if let Some(old) = page.list.take() {
         page.holder.take(&old);
      }
      page.holder.put(&list, None);
      page.list = Some(list);
   });
}

fn order_picker() -> Option<Node> {
   let select = Pick {
      offers: [(NEWEST, "Newest first"), (OLDEST, "Oldest first")]
         .into_iter()
         .map(|(value, label)| {
            Offer {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      chosen: Some(NEWEST.to_owned()),
   };
   Node::new(ORDER, &Part::Segments(select.clone()))
      .or_else(|_| Node::new(ORDER, &Part::Dropdown(select)))
      .ok()
}

fn stats_node(servers: &[Server]) -> Option<Node> {
   let grid = build::row(0, Gap::Small)?;
   build::add(
      &grid,
      build::stat("Servers", &servers.len().to_string(), None, Some(VIOLET)),
   );
   let known = servers
      .iter()
      .filter_map(|server| Some((server.joined?, server)))
      .collect::<Vec<_>>();
   if let Some((joined, server)) = known.iter().min_by_key(|(joined, _)| *joined) {
      build::add(
         &grid,
         build::stat(
            "Oldest membership",
            &span_words(app::clock().saturating_sub(*joined)),
            Some(&server.name),
            None,
         ),
      );
   }
   if let Some((joined, server)) = known.iter().max_by_key(|(joined, _)| *joined) {
      build::add(
         &grid,
         build::stat(
            "Newest membership",
            &date(*joined),
            Some(&server.name),
            None,
         ),
      );
   }
   let this_year = month_of(app::clock()).0;
   let joined_this_year = known
      .iter()
      .filter(|(joined, _)| month_of(*joined).0 == this_year)
      .count();
   build::add(
      &grid,
      build::stat(
         "Joined this year",
         &joined_this_year.to_string(),
         None,
         None,
      ),
   );
   Some(grid)
}

async fn open_timeline() {
   let Some(me) = app::me() else {
      screen::toast("Discord is still starting. Try again in a moment.");
      return;
   };
   let servers = my_servers(me).await;
   if servers.is_empty() {
      screen::toast("Discord hasn't loaded your servers yet");
      return;
   }
   let unknown = servers
      .iter()
      .filter(|server| server.joined.is_none())
      .count();
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      build::add(&root, stats_node(&servers));
      if unknown > 0 {
         build::add(
            &root,
            build::colored(
               &format!(
                  "Discord hasn't told this device when you joined {} yet. Opening them fills it in.",
                  shared::plural(unknown, "server", "servers")
               ),
               Lettering::Quiet,
               GREY,
            ),
         );
      }
      build::add(&root, order_picker());
      let holder = build::scroll()?;
      root.put(&holder, None);
      let mounted = screen::open_page("Your servers by join date", &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         servers,
         oldest_first: false,
         shown: Vec::new(),
      };
      let list = build_list(&mut page)?;
      page.holder.put(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open your server timeline"),
   }
}

struct ServerTimeline;

#[velacord_sdk::plugin(
   description: "Adds a /servertimeline command that lists your servers by the day you joined them",
   version: "1.0.3",
   author: "Velacord",
)]
impl Plugin for ServerTimeline {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "servertimeline",
         "Show your servers by the day you joined them",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /servertimeline: {}", err.name()))?;
      REGISTERED.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_timeline().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (ORDER, Touch::Typed(value)) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page.as_mut() {
                  page.oldest_first = value == OLDEST;
               }
            });
            redraw();
         },
         (tag, Touch::Pressed) if tag >= ROWS => {
            let id = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .shown
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .copied()
            });
            match id {
               Some(id) => {
                  screen::copy(&id.to_string());
                  screen::toast("Server ID copied");
               },
               None => app::log(Level::Debug, "server-timeline: pressed a row that is gone"),
            }
         },
         _ => {},
      }
   }
}
