use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord_write::command,
   host::{
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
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

thread_local! {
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

async fn count(name: &str, args: &str) -> Option<usize> {
   let raw = command(name.to_owned(), args.to_owned())
      .await
      .inspect_err(|err| write(Level::Warn, &format!("server-list-indicators: {err}")))
      .ok()?;
   Some(Value::parse(&raw)?.items().len())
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
      let label = if tag == FRIENDS {
         count("list_relationships", r#"{"filter":"online"}"#)
            .await
            .map_or_else(|| "? on".to_owned(), |n| format!("{n} on"))
      } else {
         count("list_guilds", "{}")
            .await
            .map_or_else(|| "? srv".to_owned(), |n| format!("{n} srv"))
      };
      NODES.with_borrow(|nodes| {
         if let Some((_, node, _)) = nodes.iter().find(|(known, ..)| *known == tag)
            && let Err(err) = node.update(&button(label))
         {
            write(Level::Warn, &format!("server-list-indicators: {err}"));
         }
      });
   }
}

struct ServerListIndicators;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [discord_write],
   settings: Options,
   description: "Shows how many friends are online and how many servers you are in, under Home in the desktop server list",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerListIndicators {
   async fn init() -> Result<(), String> {
      sync_pills();
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      loop {
         refresh().await;
         sleep(30_000).await;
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
