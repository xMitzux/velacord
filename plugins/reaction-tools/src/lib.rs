mod kit;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::Message,
   host::sleep,
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      Icon,
      Action,
      Choice,
      Dialog,
      DialogSize,
      MessageAction,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_message_action,
      copy,
      open_dialog,
      toast,
   },
};

const ACTION: u32 = 1;
const DIALOG_ROOT: u32 = 10;
const WHO: u32 = 0;
const SAME: u32 = 1;
const REMOVE: u32 = 2;
const COPY: u32 = 3;
const GAP_MS: u32 = 350;
const MOST_PEOPLE: usize = 100;
const MOST_REACTIONS: usize = 20;

#[derive(Clone)]
struct Reaction {
   key:   String,
   shown: String,
   image: Option<String>,
   count: u64,
   mine:  bool,
   burst: bool,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
}

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn encode(text: &str) -> String {
   let mut path = String::new();
   for letter in text.chars() {
      if letter.is_ascii_alphanumeric() || "-_.~:".contains(letter) {
         path.push(letter);
      } else {
         path.extend(letter.to_string().bytes().map(|byte| format!("%{byte:02X}")));
      }
   }
   path
}

fn reactions_in(json: &Value) -> Vec<Reaction> {
   json.get("reactions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|reaction| {
         let emoji = reaction.get("emoji")?;
         let name = emoji.get("name").and_then(|name| name.text()).unwrap_or_default();
         let id = emoji
            .get("id")
            .and_then(|id| id.text().and_then(|text| text.parse::<u64>().ok()).or_else(|| id.unsigned()));
         let animated = emoji.get("animated").and_then(|flag| flag.boolean()).unwrap_or(false);
         let (key, shown, image) = match id {
            Some(id) => {
               let ending = if animated { "gif" } else { "webp" };
               (
                  format!("{name}:{id}"),
                  format!(":{name}:"),
                  Some(format!("https://cdn.discordapp.com/emojis/{id}.{ending}?size=48")),
               )
            },
            None if !name.is_empty() => (name.clone(), name.clone(), None),
            None => return None,
         };
         Some(Reaction {
            key,
            shown,
            image,
            count: reaction.get("count").and_then(|count| count.unsigned()).unwrap_or(0),
            mine: reaction.get("me").and_then(|me| me.boolean()).unwrap_or(false),
            burst: reaction.get("me_burst").and_then(|me| me.boolean()).unwrap_or(false),
         })
      })
      .take(MOST_REACTIONS)
      .collect()
}

async fn fresh_reactions(message: &Message) -> Result<Vec<Reaction>, String> {
   let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
      return Err("This message can't be read".to_owned());
   };
   let path = format!("/channels/{channel}/messages?around={id}&limit=3");
   let response = get(path).await.map_err(|err| {
      write(Level::Warn, &format!("reaction-tools: reading the message: {err:?}"));
      "Discord could not be reached. Try again later.".to_owned()
   })?;
   if response.status != 200 {
      write(Level::Warn, &format!("reaction-tools: reading the message answered {}", response.status));
      return Err("Couldn't load the reactions right now".to_owned());
   }
   let list = Value::parse(&response.body).map(|list| list.items()).unwrap_or_default();
   let found = list.iter().find(|item| {
      item.get("id")
         .and_then(|value| value.text())
         .is_some_and(|text| text == id.to_string())
   });
   Ok(found.map(reactions_in).unwrap_or_else(|| reactions_in(&message.json())))
}

fn name_of(user: &Value) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| user.get(key).and_then(|name| name.text()).filter(|name| !name.trim().is_empty()))
      .unwrap_or_else(|| "Someone".to_owned())
}

async fn people(channel: u64, id: u64, reaction: &Reaction) -> Vec<String> {
   let path = format!(
      "/channels/{channel}/messages/{id}/reactions/{}?limit={MOST_PEOPLE}",
      encode(&reaction.key)
   );
   match get(path).await {
      Ok(response) if response.status == 200 => {
         Value::parse(&response.body)
            .map(|list| list.items().iter().map(name_of).collect())
            .unwrap_or_default()
      },
      Ok(response) => {
         write(Level::Warn, &format!("reaction-tools: who reacted answered {}", response.status));
         Vec::new()
      },
      Err(err) => {
         write(Level::Warn, &format!("reaction-tools: who reacted: {err:?}"));
         Vec::new()
      },
   }
}

async fn show_who(message: &Message) {
   let reactions = match fresh_reactions(message).await {
      Ok(reactions) => reactions,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   if reactions.is_empty() {
      toast("Nobody has reacted to this message");
      return;
   }
   let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
      return;
   };
   toast("Loading who reacted");
   let mut groups = Vec::new();
   for (index, reaction) in reactions.iter().enumerate() {
      if index > 0 {
         sleep(GAP_MS).await;
      }
      groups.push((reaction.clone(), people(channel, id, reaction).await));
   }
   SHOWN.set(None);
   let shown = (|| {
      let root = kit::column(DIALOG_ROOT, Space::Md)?;
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Md)?;
      for (reaction, names) in &groups {
         let block = kit::column(0, Space::Xs)?;
         let head = kit::row(0, Space::Sm)?;
         if let Some(image) = &reaction.image {
            kit::add(&head, kit::image(image, 22, 22));
         }
         kit::add(&head, kit::text(&format!("{}  {}", reaction.shown, reaction.count), TextStyle::Label));
         block.insert(&head, None);
         let line = if names.is_empty() {
            "Discord didn't share the names for this one".to_owned()
         } else if (names.len() as u64) < reaction.count {
            format!("{} and {} more", names.join(", "), reaction.count - names.len() as u64)
         } else {
            names.join(", ")
         };
         kit::add(&block, kit::text(&line, TextStyle::Body));
         list.insert(&block, None);
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_dialog(
         &Dialog {
            title:    "Who reacted".to_owned(),
            subtitle: Some(kit::count(reactions.len(), "reaction", "reactions")),
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )
      .ok()?;
      Some(Shown {
         _mounted: mounted,
         _root:    root,
      })
   })();
   match shown {
      Some(shown) => SHOWN.set(Some(shown)),
      None => toast("Couldn't open the list of reactions"),
   }
}

async fn change(message: &Message, add: bool) {
   let reactions = match fresh_reactions(message).await {
      Ok(reactions) => reactions,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
      return;
   };
   let mut wanted = Vec::new();
   for reaction in &reactions {
      let key = encode(&reaction.key);
      if add {
         if !reaction.mine && !reaction.burst {
            wanted.push(key);
         }
         continue;
      }
      if reaction.burst {
         wanted.push(format!("{key}/1"));
      }
      if reaction.mine {
         wanted.push(key);
      }
   }
   if wanted.is_empty() {
      toast(if add { "You already have all of these reactions" } else { "You haven't reacted to this message" });
      return;
   }
   let mut done = 0;
   for (index, reaction) in wanted.iter().enumerate() {
      if index > 0 {
         sleep(GAP_MS).await;
      }
      let request = Write {
         method: if add { WriteMethod::Put } else { WriteMethod::Delete },
         path:   format!("/channels/{channel}/messages/{id}/reactions/{reaction}/@me"),
         body:   None,
      };
      match send(request).await {
         Ok(response) if (200..300).contains(&response.status) => done += 1,
         Ok(response) => {
            write(Level::Warn, &format!("reaction-tools: reaction answered {}", response.status));
            if response.status == 429 {
               sleep(2000).await;
            }
         },
         Err(err) => write(Level::Warn, &format!("reaction-tools: reaction: {err:?}")),
      }
   }
   let total = wanted.len();
   let text = match (add, done == total) {
      (true, true) => format!("Added {}", kit::count(done, "reaction", "reactions")),
      (false, true) => format!("Removed {}", kit::count(done, "reaction", "reactions")),
      (_, false) if done == 0 => "Discord didn't accept the reactions. You may not be allowed to react here".to_owned(),
      (true, false) => format!("Added {done} of {total} reactions"),
      (false, false) => format!("Removed {done} of {total} reactions"),
   };
   toast(&text);
}

async fn copy_reactions(message: &Message) {
   match fresh_reactions(message).await {
      Ok(reactions) if !reactions.is_empty() => {
         let text = reactions
            .iter()
            .map(|reaction| format!("{} {}", reaction.shown, reaction.count))
            .collect::<Vec<_>>()
            .join(" · ");
         copy(&text);
         toast("Reactions copied");
      },
      Ok(_) => toast("Nobody has reacted to this message"),
      Err(reason) => toast(&reason),
   }
}

fn child(label: &str, icon: &str, danger: bool) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: Some(Icon::Mana(icon.to_owned())),
      danger,
   }
}

struct ReactionTools;

#[velacord_sdk::plugin(
   grants: [discord_write],
   description: "Adds a Reactions row to messages that shows who reacted, copies the reactions, adds the same ones or removes all of yours",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReactionTools {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ACTION, &MessageAction {
         row:         child("Reactions", "Reaction", false),
         priority:    0,
         conditional: true,
         children:    vec![
            child("See who reacted", "ViewReaction", false),
            child("React with the same emojis", "ReactionPlus", false),
            child("Remove my reactions", "RemoveReaction", true),
            child("Copy reactions", "Copy", false),
         ],
      })
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message
         .json()
         .get("reactions")
         .is_none_or(|list| !list.items().is_empty())
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      match child {
         Some(WHO) | None => show_who(message).await,
         Some(SAME) => change(message, true).await,
         Some(REMOVE) => change(message, false).await,
         Some(COPY) => copy_reactions(message).await,
         Some(_) => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag == DIALOG_ROOT && matches!(event, Event::Dismissed) {
         SHOWN.set(None);
      }
   }
}
