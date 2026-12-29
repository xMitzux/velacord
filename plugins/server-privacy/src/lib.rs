mod names;
mod proto;
use std::cell::RefCell;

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
   rest,
   screen::{
      self,
      Shown,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Touch,
   },
   wording,
};

const PLUGIN: &str = "server-privacy";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const FILTER: u32 = 3;
const PRIVACY: u64 = 8;
const GREEN: u32 = 0xFF57_F287;
const AMBER: u32 = 0xFFF0_B232;

#[derive(Clone)]
struct Server {
   name:     String,
   members:  u64,
   dms:      bool,
   activity: bool,
   joining:  bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
   All,
   Dms,
   Activity,
   Large,
}

impl Filter {
   fn parse(value: &str) -> Self {
      match value {
         "dms" => Self::Dms,
         "activity" => Self::Activity,
         "large" => Self::Large,
         _ => Self::All,
      }
   }

   fn keeps(self, server: &Server) -> bool {
      match self {
         Self::All => true,
         Self::Dms => server.dms,
         Self::Activity => server.activity,
         Self::Large => server.members >= 1000,
      }
   }
}

#[derive(Default)]
struct State {
   command: Option<Command>,
   servers: Vec<Server>,
   page:    Option<(Shown, Node, Node, Node)>,
   busy:    bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

async fn settings_proto() -> Option<Vec<u8>> {
   let response = rest::get("/users/@me/settings-proto/1".to_owned())
      .await
      .inspect_err(|err| app::warn(&format!("{PLUGIN}: settings: {err:?}")))
      .ok()?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!("{PLUGIN}: settings HTTP {}", response.status));
      return None;
   }
   let text = response.body.tree()?.text("settings")?;
   proto::decode_base64(&text)
}

async fn servers(privacy: &[u8]) -> Vec<Server> {
   let no_dms = proto::id_list(privacy, 3);
   let no_activity = proto::id_list(privacy, 13);
   let no_joining = proto::id_list(privacy, 15);
   let rows = names::rows(
      PLUGIN,
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.name'), \
       json_extract(CAST(v AS TEXT), '$.member_count') FROM guilds",
      Vec::new(),
   )
   .await;
   let mut found = rows
      .iter()
      .filter_map(|row| {
         let id: u64 = names::cell_text(row.first())?.parse().ok()?;
         let name = names::cell_text(row.get(1)).or_else(|| names::cell_text(row.get(2)))?;
         let members = names::cell_text(row.get(3))
            .and_then(|count| count.parse().ok())
            .unwrap_or(0);
         Some(Server {
            name,
            members,
            dms: !no_dms.contains(&id),
            activity: !no_activity.contains(&id),
            joining: !no_joining.contains(&id),
         })
      })
      .collect::<Vec<_>>();
   found.sort_by(|left, right| {
      right
         .members
         .cmp(&left.members)
         .then_with(|| left.name.cmp(&right.name))
   });
   found
}

fn flag(row: &Node, open: bool, on: &str, off: &str) {
   build::add(
      row,
      build::badge(
         if open { on } else { off },
         if open { AMBER } else { GREEN },
      ),
   );
}

fn listing(servers: &[Server], filter: Filter) -> Option<Node> {
   let card = build::card(None, None)?;
   let mut shown = 0;
   for server in servers.iter().filter(|server| filter.keeps(server)) {
      let row = build::row(0, Gap::Small)?;
      let words = build::column(0, Gap::Tiny)?;
      build::add(&words, build::text(&server.name, Lettering::Normal));
      if server.members > 0 {
         build::add(
            &words,
            build::text(
               &wording::count(server.members as usize, "member", "members"),
               Lettering::Quiet,
            ),
         );
      }
      row.put(&words, None);
      flag(&row, server.dms, "DMs allowed", "DMs off");
      flag(
         &row,
         server.activity,
         "Sees your activity",
         "Activity hidden",
      );
      flag(&row, server.joining, "Can join your activity", "No joining");
      card.put(&row, None);
      shown += 1;
   }
   if shown == 0 {
      build::add(
         &card,
         build::text("No servers match this filter", Lettering::Quiet),
      );
   }
   Some(card)
}

fn build(servers: &[Server]) -> Option<(Node, Node, Node)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let dms = servers.iter().filter(|server| server.dms).count();
   let activity = servers.iter().filter(|server| server.activity).count();
   let reach: u64 = servers
      .iter()
      .filter(|server| server.dms)
      .map(|server| server.members)
      .sum();
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Servers", &servers.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Allow DMs from members", &dms.to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("See your activity", &activity.to_string(), None, None),
   );
   if reach > 0 {
      build::add(
         &stats,
         build::stat(
            "People who can DM you",
            &format!("up to {reach}"),
            Some("Members of those servers, counted twice if shared"),
            None,
         ),
      );
   }
   column.put(&stats, None);
   build::add(
      &column,
      build::text(
         "Change these in each server's menu under Privacy settings. Yellow means open, green means closed.",
         Lettering::Quiet,
      ),
   );
   let filter = Node::new(
      FILTER,
      &Part::Segments(Pick {
         offers: vec![
            Offer {
               value: "all".to_owned(),
               label: "All".to_owned(),
            },
            Offer {
               value: "dms".to_owned(),
               label: "DMs allowed".to_owned(),
            },
            Offer {
               value: "activity".to_owned(),
               label: "See your activity".to_owned(),
            },
            Offer {
               value: "large".to_owned(),
               label: "1,000+ members".to_owned(),
            },
         ],
         chosen: Some("all".to_owned()),
      }),
   )
   .ok();
   build::add(&column, filter);
   let list = listing(servers, Filter::All)?;
   column.put(&list, None);
   body.put(&column, None);
   root.put(&body, None);
   Some((root, column, list))
}

async fn show() {
   if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.busy, true)) {
      screen::toast("Still checking, one moment");
      return;
   }
   let settings = settings_proto().await;
   STATE.with_borrow_mut(|state| state.busy = false);
   let Some(settings) = settings else {
      screen::toast("Discord didn't share your privacy settings right now. Try again in a moment");
      return;
   };
   let privacy = proto::message(&settings, PRIVACY).unwrap_or(&[]);
   let found = servers(privacy).await;
   if found.is_empty() {
      screen::toast("No servers are loaded yet. Try again in a moment");
      return;
   }
   STATE.with_borrow_mut(|state| state.page = None);
   let Some((root, column, list)) = build(&found) else {
      screen::toast("The server privacy page could not be opened");
      return;
   };
   match screen::open_page("Server privacy", &root) {
      Ok(mounted) => {
         STATE.with_borrow_mut(|state| {
            state.servers = found;
            state.page = Some((mounted, root, column, list));
         })
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("The server privacy page could not be opened");
      },
   }
}

fn refilter(value: &str) {
   let filter = Filter::parse(value);
   STATE.with_borrow_mut(|state| {
      let Some(list) = listing(&state.servers, filter) else {
         return;
      };
      let Some((_, _, column, old)) = state.page.as_mut() else {
         return;
      };
      column.take(old);
      column.put(&list, None);
      *old = list;
   });
}

struct ServerPrivacy;

#[velacord_sdk::plugin(
   description: "Adds a /serverprivacy command that lists every server with whether its members can message you, see your activity or join it",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ServerPrivacy {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "serverprivacy",
         "See which servers can message you or see your activity",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /serverprivacy command: {}", err.name()))?;
      STATE.with_borrow_mut(|state| state.command = Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      show().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (FILTER, Touch::Typed(value) | Touch::Entered(value)) => refilter(&value),
         _ => {},
      }
   }
}
