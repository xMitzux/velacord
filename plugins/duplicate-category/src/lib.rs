use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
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
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      choose,
      toast,
   },
};
use velacord_sdk::Event;

const CATEGORY: u64 = 4;
const PAUSE_MS: u32 = 600;
const COPIED_FIELDS: [&str; 12] = [
   "name",
   "type",
   "topic",
   "nsfw",
   "bitrate",
   "user_limit",
   "rate_limit_per_user",
   "permission_overwrites",
   "rtc_region",
   "video_quality_mode",
   "default_auto_archive_duration",
   "default_thread_rate_limit_per_user",
];

#[derive(Default)]
struct State {
   categories: HashMap<u64, u64>,
   learned:    bool,
   busy:       bool,
   _action:    Option<Action>,
   _hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

async fn learn_categories() -> Result<(), String> {
   let rows = sql(
      "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') = 4".to_owned(),
      Vec::new(),
   )
   .await?;
   let categories = rows
      .rows
      .iter()
      .filter_map(|row| {
         let key = text_of(row.first())?;
         let (guild, channel) = key.split_once(':')?;
         Some((channel.parse().ok()?, guild.parse().ok()?))
      })
      .collect();
   STATE.with_borrow_mut(|state| state.categories = categories);
   Ok(())
}

fn learn_channel(payload: &Payload, removed: bool) {
   let json = payload.json();
   let Some(channel) = json.get("id").as_ref().and_then(id_of) else {
      return;
   };
   let kind = json.get("type").and_then(|kind| kind.unsigned());
   let guild = json.get("guild_id").as_ref().and_then(id_of).or_else(|| payload.guild());
   STATE.with_borrow_mut(|state| {
      if removed || kind != Some(CATEGORY) {
         state.categories.remove(&channel);
      } else if let Some(guild) = guild {
         state.categories.insert(channel, guild);
      }
   });
}

fn copy_of(source: &Value, parent: Option<u64>) -> Option<String> {
   let copy = Value::parse("{}")?;
   for field in COPIED_FIELDS {
      if let Some(value) = source.get(field) {
         copy.set(field, &value.to_text());
      }
   }
   if let Some(parent) = parent {
      copy.set("parent_id", &format!("\"{parent}\""));
   }
   Some(copy.to_text())
}

async fn create(guild: u64, body: String) -> Result<u64, u16> {
   let request = Write {
      method: WriteMethod::Post,
      path:   format!("/guilds/{guild}/channels"),
      body:   Some(body),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => {
         Value::parse(&response.body)
            .and_then(|created| created.get("id").as_ref().and_then(id_of))
            .ok_or(0)
      },
      Ok(response) => Err(response.status),
      Err(err) => {
         write(Level::Warn, &format!("duplicate-category: {err:?}"));
         Err(0)
      },
   }
}

async fn duplicate(guild: u64, category: u64) -> Result<String, String> {
   let response = get(format!("/guilds/{guild}/channels"))
      .await
      .map_err(|_| "Couldn't reach Discord. Please try again.".to_owned())?;
   if response.status != 200 {
      return Err("Couldn't load the channels of this server".to_owned());
   }
   let channels = Value::parse(&response.body)
      .map(|list| list.items())
      .ok_or("Couldn't read the channels of this server")?;
   let source = channels
      .iter()
      .find(|channel| channel.get("id").as_ref().and_then(id_of) == Some(category))
      .ok_or("This category no longer exists")?;
   let mut children = channels
      .iter()
      .filter(|channel| channel.get("parent_id").as_ref().and_then(id_of) == Some(category))
      .collect::<Vec<_>>();
   children.sort_by_key(|channel| channel.get("position").and_then(|position| position.integer()).unwrap_or(0));
   let body = copy_of(source, None).ok_or("Couldn't copy this category")?;
   let copied = match create(guild, body).await {
      Ok(id) => id,
      Err(403) => return Err("You need the Manage Channels permission for this".to_owned()),
      Err(_) => return Err("Couldn't create the copy. Please try again.".to_owned()),
   };
   let mut failed = 0;
   for child in &children {
      sleep(PAUSE_MS).await;
      let Some(body) = copy_of(child, Some(copied)) else {
         failed += 1;
         continue;
      };
      if create(guild, body).await.is_err() {
         failed += 1;
      }
   }
   let made = children.len() - failed;
   Ok(match (made, failed) {
      (_, 0) if children.is_empty() => "Category copied".to_owned(),
      (1, 0) => "Category copied with 1 channel".to_owned(),
      (count, 0) => format!("Category copied with {count} channels"),
      (_, 1) => "Category copied, but 1 channel couldn't be copied".to_owned(),
      (_, count) => format!("Category copied, but {count} channels couldn't be copied"),
   })
}

struct DuplicateCategory;

#[velacord_sdk::plugin(
   grants: [gateway, discord_write],
   description: "Adds a row to a category's menu that makes a copy of it with all its channels and permissions",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for DuplicateCategory {
   async fn init() -> Result<(), String> {
      let action = add_menu_action(0, MenuTarget::Channel, &MenuAction {
         row:         Choice {
            label:  "Duplicate category".to_owned(),
            icon:   Some(Icon::Mana("Copy".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (tag, event) in [(1, Event::ChannelCreate), (1, Event::ChannelUpdate), (2, Event::ChannelDelete)] {
         match subscribe(tag, event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("duplicate-category: {} is not tracked: {err:?}", event.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state._action = Some(action);
         state._hooks = hooks;
      });
      match learn_categories().await {
         Ok(()) => STATE.with_borrow_mut(|state| state.learned = true),
         Err(err) => write(Level::Info, &format!("duplicate-category: {err}")),
      }
      Ok(())
   }

   fn menu_action_visible(_tag: u32, _target: MenuTarget, id: u64) -> bool {
      let (known, learned) = STATE.with_borrow_mut(|state| {
         let learned = std::mem::replace(&mut state.learned, true);
         (state.categories.contains_key(&id), learned)
      });
      if !learned {
         defer(0, 0);
      }
      known
   }

   async fn deferred(_tag: u32, _id: u64) {
      if let Err(err) = learn_categories().await {
         write(Level::Info, &format!("duplicate-category: {err}"));
         STATE.with_borrow_mut(|state| state.learned = false);
      }
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      learn_channel(payload, tag == 2);
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      let Some(guild) = STATE.with_borrow(|state| state.categories.get(&id).copied()) else {
         toast("This only works on categories");
         return;
      };
      let picked = choose(
         Some("Duplicate this category?".to_owned()),
         Some("A copy with the same channels and permissions is added at the bottom of the channel list.".to_owned()),
         vec![
            Choice {
               label:  "Duplicate".to_owned(),
               icon:   None,
               danger: false,
            },
            Choice {
               label:  "Cancel".to_owned(),
               icon:   None,
               danger: false,
            },
         ],
      )
      .await;
      if picked != Some(0) {
         toast("Nothing was copied");
         return;
      }
      if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.busy, true)) {
         toast("A category is already being copied. Please wait.");
         return;
      }
      toast("Copying the category");
      let result = duplicate(guild, id).await;
      STATE.with_borrow_mut(|state| state.busy = false);
      match result {
         Ok(done) => toast(&done),
         Err(problem) => toast(&problem),
      }
   }
}
