use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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
   _mounted: screen::Shown,
   _root:    Node,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn encode(text: &str) -> String {
   let mut path = String::new();
   for letter in text.chars() {
      if letter.is_ascii_alphanumeric() || "-_.~:".contains(letter) {
         path.push(letter);
      } else {
         path.extend(
            letter
               .to_string()
               .bytes()
               .map(|byte| format!("%{byte:02X}")),
         );
      }
   }
   path
}

fn reactions_in(json: &Tree) -> Vec<Reaction> {
   json
      .list("reactions")
      .iter()
      .filter_map(|reaction| {
         let emoji = reaction.at("emoji")?;
         let name = emoji.text("name").unwrap_or_default();
         let id = emoji.at("id").and_then(|id| {
            id.as_text()
               .and_then(|text| text.parse::<u64>().ok())
               .or_else(|| id.as_id())
         });
         let animated = emoji.truth("animated").unwrap_or(false);
         let (key, shown, image) = match id {
            Some(id) => {
               let ending = if animated { "gif" } else { "webp" };
               (
                  format!("{name}:{id}"),
                  format!(":{name}:"),
                  Some(format!(
                     "https://cdn.discordapp.com/emojis/{id}.{ending}?size=48"
                  )),
               )
            },
            None if !name.is_empty() => (name.clone(), name.clone(), None),
            None => return None,
         };
         Some(Reaction {
            key,
            shown,
            image,
            count: reaction.id("count").unwrap_or(0),
            mine: reaction.truth("me").unwrap_or(false),
            burst: reaction.truth("me_burst").unwrap_or(false),
         })
      })
      .take(MOST_REACTIONS)
      .collect()
}

async fn fresh_reactions(message: &Message) -> Result<Vec<Reaction>, String> {
   let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
      return Err("This message can't be read".to_owned());
   };
   let path = format!("/channels/{channel}/messages?around={id}&limit=3");
   let response = rest::get(path).await.map_err(|err| {
      app::warn(&format!("reaction-tools: reading the message: {err:?}"));
      "Discord could not be reached. Try again later.".to_owned()
   })?;
   if response.status != 200 {
      app::warn(&format!(
         "reaction-tools: reading the message answered {}",
         response.status
      ));
      return Err("Couldn't load the reactions right now".to_owned());
   }
   let list = response
      .body
      .tree()
      .map(|list| list.items())
      .unwrap_or_default();
   let found = list
      .iter()
      .find(|item| item.text("id").is_some_and(|text| text == id.to_string()));
   Ok(found
      .map(reactions_in)
      .unwrap_or_else(|| reactions_in(message)))
}

fn name_of(user: &Tree) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         user
            .field(key)
            .and_then(|name| name.as_text())
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

async fn people(channel: u64, id: u64, reaction: &Reaction) -> Vec<String> {
   let path = format!(
      "/channels/{channel}/messages/{id}/reactions/{}?limit={MOST_PEOPLE}",
      encode(&reaction.key)
   );
   match rest::get(path).await {
      Ok(response) if response.status == 200 => {
         response
            .body
            .tree()
            .map(|list| list.items().iter().map(name_of).collect())
            .unwrap_or_default()
      },
      Ok(response) => {
         app::warn(&format!(
            "reaction-tools: who reacted answered {}",
            response.status
         ));
         Vec::new()
      },
      Err(err) => {
         app::warn(&format!("reaction-tools: who reacted: {err:?}"));
         Vec::new()
      },
   }
}

async fn show_who(message: &Message) {
   let reactions = match fresh_reactions(message).await {
      Ok(reactions) => reactions,
      Err(reason) => {
         screen::toast(&reason);
         return;
      },
   };
   if reactions.is_empty() {
      screen::toast("Nobody has reacted to this message");
      return;
   }
   let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
      return;
   };
   screen::toast("Loading who reacted");
   let mut groups = Vec::new();
   for (index, reaction) in reactions.iter().enumerate() {
      if index > 0 {
         app::sleep(GAP_MS).await;
      }
      groups.push((reaction.clone(), people(channel, id, reaction).await));
   }
   SHOWN.set(None);
   let shown = (|| {
      let root = build::column(DIALOG_ROOT, Gap::Medium)?;
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Medium)?;
      for (reaction, names) in &groups {
         let block = build::column(0, Gap::Tiny)?;
         let head = build::row(0, Gap::Small)?;
         if let Some(image) = &reaction.image {
            build::add(&head, build::picture(image, 22, 22));
         }
         build::add(
            &head,
            build::text(
               &format!("{}  {}", reaction.shown, reaction.count),
               Lettering::Label,
            ),
         );
         block.put(&head, None);
         let line = if names.is_empty() {
            "Discord didn't share the names for this one".to_owned()
         } else if (names.len() as u64) < reaction.count {
            format!(
               "{} and {} more",
               names.join(", "),
               reaction.count - names.len() as u64
            )
         } else {
            names.join(", ")
         };
         build::add(&block, build::text(&line, Lettering::Normal));
         list.put(&block, None);
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_dialog(
         &Dialog {
            title:    "Who reacted".to_owned(),
            subtitle: Some(wording::count(reactions.len(), "reaction", "reactions")),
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
      None => screen::toast("Couldn't open the list of reactions"),
   }
}

async fn change(message: &Message, add: bool) {
   let reactions = match fresh_reactions(message).await {
      Ok(reactions) => reactions,
      Err(reason) => {
         screen::toast(&reason);
         return;
      },
   };
   let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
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
      screen::toast(if add {
         "You already have all of these reactions"
      } else {
         "You haven't reacted to this message"
      });
      return;
   }
   let mut done = 0;
   for (index, reaction) in wanted.iter().enumerate() {
      if index > 0 {
         app::sleep(GAP_MS).await;
      }
      match rest::send(
         if add { Method::Put } else { Method::Delete },
         format!("/channels/{channel}/messages/{id}/reactions/{reaction}/@me"),
         None,
      )
      .await
      {
         Ok(response) if (200..300).contains(&response.status) => done += 1,
         Ok(response) => {
            app::warn(&format!(
               "reaction-tools: reaction answered {}",
               response.status
            ));
            if response.status == 429 {
               app::sleep(2000).await;
            }
         },
         Err(err) => app::warn(&format!("reaction-tools: reaction: {err:?}")),
      }
   }
   let total = wanted.len();
   let text = match (add, done == total) {
      (true, true) => format!("Added {}", wording::count(done, "reaction", "reactions")),
      (false, true) => format!("Removed {}", wording::count(done, "reaction", "reactions")),
      (_, false) if done == 0 => {
         "Discord didn't accept the reactions. You may not be allowed to react here".to_owned()
      },
      (true, false) => format!("Added {done} of {total} reactions"),
      (false, false) => format!("Removed {done} of {total} reactions"),
   };
   screen::toast(&text);
}

async fn copy_reactions(message: &Message) {
   match fresh_reactions(message).await {
      Ok(reactions) if !reactions.is_empty() => {
         let text = reactions
            .iter()
            .map(|reaction| format!("{} {}", reaction.shown, reaction.count))
            .collect::<Vec<_>>()
            .join(" · ");
         screen::copy(&text);
         screen::toast("Reactions copied");
      },
      Ok(_) => screen::toast("Nobody has reacted to this message"),
      Err(reason) => screen::toast(&reason),
   }
}

fn child(label: &str, icon: &str, danger: bool) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: Some(Icon::Named(icon.to_owned())),
      danger,
   }
}

struct ReactionTools;

#[velacord_sdk::plugin(
   description: "Adds a Reactions row to messages that shows who reacted, copies the reactions, adds the same ones or removes all of yours",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReactionTools {
   async fn start() -> Result<(), String> {
      let action = menus::add(ACTION, Menu::Message, &Row {
         face:       child("Reactions", "Reaction", false),
         order:      0,
         asks_first: true,
         children:   vec![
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

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message
         .at("reactions")
         .is_none_or(|list| !list.items().is_empty())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      match child {
         Some(WHO) | None => show_who(message).await,
         Some(SAME) => change(message, true).await,
         Some(REMOVE) => change(message, false).await,
         Some(COPY) => copy_reactions(message).await,
         Some(_) => {},
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == DIALOG_ROOT && matches!(event, Touch::Closed) {
         SHOWN.set(None);
      }
   }
}
