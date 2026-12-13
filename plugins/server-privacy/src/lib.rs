mod kit;
mod names;
mod proto;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::get,
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      Mounted,
      Node,
      Select,
      SelectEntry,
      Space,
      TextStyle,
      open_page,
      toast,
   },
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
   page:    Option<(Mounted, Node, Node, Node)>,
   busy:    bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

async fn settings_proto() -> Option<Vec<u8>> {
   let response = get("/users/@me/settings-proto/1".to_owned())
      .await
      .inspect_err(|err| write(Level::Warn, &format!("{PLUGIN}: settings: {err:?}")))
      .ok()?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("{PLUGIN}: settings HTTP {}", response.status));
      return None;
   }
   let text = Value::parse(&response.body)?.get("settings")?.text()?;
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
         let members = names::cell_text(row.get(3)).and_then(|count| count.parse().ok()).unwrap_or(0);
         Some(Server {
            name,
            members,
            dms: !no_dms.contains(&id),
            activity: !no_activity.contains(&id),
            joining: !no_joining.contains(&id),
         })
      })
      .collect::<Vec<_>>();
   found.sort_by(|left, right| right.members.cmp(&left.members).then_with(|| left.name.cmp(&right.name)));
   found
}

fn flag(row: &Node, open: bool, on: &str, off: &str) {
   kit::add(row, kit::badge(if open { on } else { off }, if open { AMBER } else { GREEN }));
}

fn listing(servers: &[Server], filter: Filter) -> Option<Node> {
   let card = kit::card(None, None)?;
   let mut shown = 0;
   for server in servers.iter().filter(|server| filter.keeps(server)) {
      let row = kit::row(0, Space::Sm)?;
      let words = kit::column(0, Space::Xs)?;
      kit::add(&words, kit::text(&server.name, TextStyle::Body));
      if server.members > 0 {
         kit::add(&words, kit::text(&kit::count(server.members as usize, "member", "members"), TextStyle::Muted));
      }
      row.insert(&words, None);
      flag(&row, server.dms, "DMs allowed", "DMs off");
      flag(&row, server.activity, "Sees your activity", "Activity hidden");
      flag(&row, server.joining, "Can join your activity", "No joining");
      card.insert(&row, None);
      shown += 1;
   }
   if shown == 0 {
      kit::add(&card, kit::text("No servers match this filter", TextStyle::Muted));
   }
   Some(card)
}

fn build(servers: &[Server]) -> Option<(Node, Node, Node)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let dms = servers.iter().filter(|server| server.dms).count();
   let activity = servers.iter().filter(|server| server.activity).count();
   let reach: u64 = servers.iter().filter(|server| server.dms).map(|server| server.members).sum();
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Servers", &servers.len().to_string(), None, None));
   kit::add(&stats, kit::stat("Allow DMs from members", &dms.to_string(), None, None));
   kit::add(&stats, kit::stat("See your activity", &activity.to_string(), None, None));
   if reach > 0 {
      kit::add(
         &stats,
         kit::stat("People who can DM you", &format!("up to {reach}"), Some("Members of those servers, counted twice if shared"), None),
      );
   }
   column.insert(&stats, None);
   kit::add(
      &column,
      kit::text(
         "Change these in each server's menu under Privacy settings. Yellow means open, green means closed.",
         TextStyle::Muted,
      ),
   );
   let filter = Node::create_segmented(FILTER, &Select {
      entries:  vec![
         SelectEntry {
            value: "all".to_owned(),
            label: "All".to_owned(),
         },
         SelectEntry {
            value: "dms".to_owned(),
            label: "DMs allowed".to_owned(),
         },
         SelectEntry {
            value: "activity".to_owned(),
            label: "See your activity".to_owned(),
         },
         SelectEntry {
            value: "large".to_owned(),
            label: "1,000+ members".to_owned(),
         },
      ],
      selected: Some("all".to_owned()),
   })
   .ok();
   kit::add(&column, filter);
   let list = listing(servers, Filter::All)?;
   column.insert(&list, None);
   body.insert(&column, None);
   root.insert(&body, None);
   Some((root, column, list))
}

async fn show() {
   if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.busy, true)) {
      toast("Still checking, one moment");
      return;
   }
   let settings = settings_proto().await;
   STATE.with_borrow_mut(|state| state.busy = false);
   let Some(settings) = settings else {
      toast("Discord didn't share your privacy settings right now. Try again in a moment");
      return;
   };
   let privacy = proto::message(&settings, PRIVACY).unwrap_or(&[]);
   let found = servers(privacy).await;
   if found.is_empty() {
      toast("No servers are loaded yet. Try again in a moment");
      return;
   }
   STATE.with_borrow_mut(|state| state.page = None);
   let Some((root, column, list)) = build(&found) else {
      toast("The server privacy page could not be opened");
      return;
   };
   match open_page("Server privacy", &root) {
      Ok(mounted) => STATE.with_borrow_mut(|state| {
         state.servers = found;
         state.page = Some((mounted, root, column, list));
      }),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("The server privacy page could not be opened");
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
      column.remove(old);
      column.insert(&list, None);
      *old = list;
   });
}

struct ServerPrivacy;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a /serverprivacy command that lists every server with whether its members can message you, see your activity or join it",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for ServerPrivacy {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "serverprivacy", "See which servers can message you or see your activity", None)
         .map_err(|err| format!("no /serverprivacy command: {}", err.name()))?;
      STATE.with_borrow_mut(|state| state.command = Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      show().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (FILTER, Event::Input(value) | Event::Submit(value)) => refilter(&value),
         _ => {},
      }
   }
}
