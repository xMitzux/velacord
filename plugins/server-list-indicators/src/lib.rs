use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      mount,
   },
};
use velacord_sdk::Slot;

#[derive(Clone, Copy, velacord_sdk::Choice)]
enum Mode {
   #[choice(value = "friends", label = "Online friends")]
   Friends,
   #[choice(value = "servers", label = "Servers")]
   Servers,
   #[choice(value = "both", label = "Online friends and servers")]
   Both,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "mode",
      title = "Show in server list",
      description = "Which counts show under Home. Click a count to refresh it",
      default = Mode::Friends
   )]
   mode: Mode,
}

const FRIENDS: u32 = 1;
const SERVERS: u32 = 2;
const FRIEND: i64 = 1;
const EVENTS: [&str; 6] = [
   "READY",
   "READY_SUPPLEMENTAL",
   "PRESENCES_REPLACE",
   "PRESENCE_UPDATE",
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_REMOVE",
];

#[derive(Default)]
struct Known {
   friends: Option<HashSet<u64>>,
   online:  HashSet<u64>,
   seeded:  bool,
}

thread_local! {
   static KNOWN: RefCell<Known> = RefCell::default();
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static NODES: RefCell<Vec<(u32, Node, Mounted)>> = const { RefCell::new(Vec::new()) };
}

fn button(label: String) -> Component {
   Component::Button(Button {
      label,
      icon: None,
      style: ButtonStyle::Secondary,
      active: false,
      disabled: false,
   })
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn number_in(cell: Option<&Cell>) -> Option<i64> {
   match cell? {
      Cell::Integer(number) => Some(*number),
      Cell::Text(text) => text.parse().ok(),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok()?.parse().ok(),
      _ => None,
   }
}

async fn rows(query: &str) -> Option<Vec<Vec<Cell>>> {
   sql(query.to_owned(), Vec::new())
      .await
      .inspect_err(|err| write(Level::Warn, &format!("server-list-indicators: {err}")))
      .ok()
      .map(|found| found.rows)
}

async fn load_friends() {
   if KNOWN.with_borrow(|known| known.friends.is_some()) {
      return;
   }
   let Some(found) = rows("SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships").await else {
      return;
   };
   let friends = found
      .iter()
      .filter(|row| number_in(row.get(1)) == Some(FRIEND))
      .filter_map(|row| u64::try_from(number_in(row.first())?).ok())
      .collect();
   KNOWN.with_borrow_mut(|known| {
      known.friends.get_or_insert(friends);
   });
}

fn read_presence(known: &mut Known, presence: &Value) {
   let user = id_of(presence.get("user_id")).or_else(|| id_of(presence.get("user")?.get("id")));
   let (Some(user), Some(status)) = (user, presence.get("status").and_then(|status| status.text())) else {
      return;
   };
   if matches!(status.as_str(), "offline" | "invisible") {
      known.online.remove(&user);
   } else {
      known.online.insert(user);
   }
}

fn read_event(known: &mut Known, event: &str, json: &Value) {
   let is_friend = |relation: &Value| relation.get("type").and_then(|kind| kind.integer()) == Some(FRIEND);
   match event {
      "READY" => {
         known.online.clear();
         if let Some(list) = json.get("relationships") {
            let friends = list.items().into_iter().filter(is_friend).filter_map(|one| id_of(one.get("id")));
            known.friends = Some(friends.collect());
         }
      },
      "READY_SUPPLEMENTAL" => {
         let friends = json.get("merged_presences").and_then(|merged| merged.get("friends"));
         for presence in friends.map(|list| list.items()).unwrap_or_default() {
            read_presence(known, &presence);
         }
         known.seeded = true;
      },
      "PRESENCES_REPLACE" => {
         for presence in json.items() {
            read_presence(known, &presence);
         }
         known.seeded = true;
      },
      "PRESENCE_UPDATE" => read_presence(known, json),
      "RELATIONSHIP_ADD" if is_friend(json) => {
         if let (Some(friends), Some(user)) = (&mut known.friends, id_of(json.get("id"))) {
            friends.insert(user);
         }
      },
      "RELATIONSHIP_REMOVE" => {
         if let (Some(friends), Some(user)) = (&mut known.friends, id_of(json.get("id"))) {
            friends.remove(&user);
         }
      },
      _ => {},
   }
}

fn friends_online() -> Option<usize> {
   KNOWN.with_borrow(|known| {
      let friends = known.friends.as_ref().filter(|_| known.seeded)?;
      Some(friends.intersection(&known.online).count())
   })
}

async fn servers() -> Option<i64> {
   number_in(rows("SELECT COUNT(*) FROM guilds").await?.first()?.first())
}

fn show(tag: u32, label: String) {
   NODES.with_borrow(|nodes| {
      if let Some((_, node, _)) = nodes.iter().find(|(known, ..)| *known == tag)
         && let Err(err) = node.update(&button(label))
      {
         write(Level::Warn, &format!("server-list-indicators: {err}"));
      }
   });
}

fn show_friends() {
   show(FRIENDS, friends_online().map_or_else(|| "? on".to_owned(), |n| format!("{n} on")));
}

fn wanted() -> Vec<u32> {
   match Options::load().mode {
      Mode::Friends => vec![FRIENDS],
      Mode::Servers => vec![SERVERS],
      Mode::Both => vec![FRIENDS, SERVERS],
   }
}

fn sync_pills() {
   let wanted = wanted();
   let shown = NODES.with_borrow(|nodes| nodes.iter().map(|(tag, ..)| *tag).collect::<Vec<_>>());
   if shown == wanted {
      return;
   }
   NODES.with_borrow_mut(Vec::clear);
   for tag in wanted {
      let label = if tag == FRIENDS { "\u{2026} on" } else { "\u{2026} srv" };
      let made = Node::create(tag, &button(label.to_owned()))
         .and_then(|node| Ok((mount(Slot::ServerList.name(), &node)?, node)));
      match made {
         Ok((mounted, node)) => NODES.with_borrow_mut(|nodes| nodes.push((tag, node, mounted))),
         Err(err) => {
            write(
               Level::Info,
               &format!("server-list-indicators: no server list button: {}", err.name()),
            );
         },
      }
   }
}

async fn refresh() {
   sync_pills();
   for tag in wanted() {
      if tag == FRIENDS {
         load_friends().await;
         show_friends();
      } else {
         show(SERVERS, servers().await.map_or_else(|| "? srv".to_owned(), |n| format!("{n} srv")));
      }
   }
}

struct ServerListIndicators;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   settings: Options,
   description: "Shows how many friends are online and how many servers you are in, under Home in the desktop server list",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerListIndicators {
   async fn init() -> Result<(), String> {
      sync_pills();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = EVENTS
         .into_iter()
         .filter_map(|event| {
            subscribe(0, event, all)
               .inspect_err(|err| write(Level::Info, &format!("server-list-indicators: no {event}: {err:?}")))
               .ok()
         })
         .collect();
      HOOKS.set(hooks);
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      loop {
         refresh().await;
         sleep(30_000).await;
      }
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let before = friends_online();
      KNOWN.with_borrow_mut(|known| read_event(known, &payload.event(), &payload.json()));
      if friends_online() != before {
         show_friends();
      }
   }

   async fn ui_event(_tag: u32, event: Event, _place: Place) {
      if matches!(event, Event::Press) {
         refresh().await;
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      refresh().await;
   }
}
