use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
   },
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   past,
   rest,
   rest::Method,
   screen,
};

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
}

velacord_sdk::memory! {
   STATE: State;
}

async fn learn_categories() -> Result<(), String> {
   let query = "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') = 4";
   let found = past::ask(query, Vec::new()).await?.rows;
   let categories = found.iter().filter_map(|row| {
      let (guild, category) = row
         .any_text(0)?
         .split_once(':')
         .map(|(guild, id)| (guild.parse(), id.parse()))?;
      Some((category.ok()?, guild.ok()?))
   });
   STATE.with_borrow_mut(|state| state.categories = categories.collect());
   Ok(())
}

fn learn_channel(payload: &Heard, removed: bool) {
   let json = payload;
   let Some(channel) = json.id("id") else {
      return;
   };
   let kind = json.id("type");
   let guild = json.guild().or_else(|| payload.guild());
   STATE.with_borrow_mut(|state| {
      if removed || kind != Some(CATEGORY) {
         state.categories.remove(&channel);
      } else if let Some(guild) = guild {
         state.categories.insert(channel, guild);
      }
   });
}

fn copy_of(source: &Tree, parent: Option<u64>) -> Option<String> {
   let copy = Tree::parse("{}")?;
   for field in COPIED_FIELDS {
      if let Some(value) = source.field(field) {
         copy.change(field, &value.json(false));
      }
   }
   if let Some(parent) = parent {
      copy.change("parent_id", &format!("\"{parent}\""));
   }
   Some(copy.json(false))
}

async fn create(guild: u64, body: String) -> Result<u64, u16> {
   match rest::send(
      Method::Post,
      format!("/guilds/{guild}/channels"),
      Some(body),
   )
   .await
   {
      Ok(response) if (200..300).contains(&response.status) => {
         response
            .body
            .tree()
            .and_then(|created| created.id("id"))
            .ok_or(0)
      },
      Ok(response) => Err(response.status),
      Err(err) => {
         app::warn(&format!("duplicate-category: {err:?}"));
         Err(0)
      },
   }
}

async fn duplicate(guild: u64, category: u64) -> Result<String, String> {
   let response = rest::get(format!("/guilds/{guild}/channels"))
      .await
      .map_err(|_| "Couldn't reach Discord. Please try again.".to_owned())?;
   if response.status != 200 {
      return Err("Couldn't load the channels of this server".to_owned());
   }
   let channels = response
      .body
      .tree()
      .map(|list| list.items())
      .ok_or("Couldn't read the channels of this server")?;
   let source = channels
      .iter()
      .find(|channel| channel.id("id") == Some(category))
      .ok_or("This category no longer exists")?;
   let mut children = channels
      .iter()
      .filter(|channel| channel.id("parent_id") == Some(category))
      .collect::<Vec<_>>();
   children.sort_by_key(|channel| channel.whole("position").unwrap_or(0));
   let body = copy_of(source, None).ok_or("Couldn't copy this category")?;
   let copied = match create(guild, body).await {
      Ok(id) => id,
      Err(403) => return Err("You need the Manage Channels permission for this".to_owned()),
      Err(_) => return Err("Couldn't create the copy. Please try again.".to_owned()),
   };
   let mut failed = 0;
   for child in &children {
      app::sleep(PAUSE_MS).await;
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
   description: "Adds a row to a category's menu that makes a copy of it with all its channels and permissions",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for DuplicateCategory {
   async fn start() -> Result<(), String> {
      menus::add(
         0u32,
         On::Channel,
         &Row::new("Duplicate category", "Copy").asking(),
      )
      .hold()?;
      events::watch([
         (1u32, Event::ChannelCreate),
         (1, Event::ChannelUpdate),
         (2, Event::ChannelDelete),
      ]);
      match learn_categories().await {
         Ok(()) => STATE.with_borrow_mut(|state| state.learned = true),
         Err(err) => app::note(&format!("duplicate-category: {err}")),
      }
      Ok(())
   }

   fn row_fits(_tag: u32, _target: On, id: u64) -> bool {
      let (known, learned) = STATE.with_borrow_mut(|state| {
         let learned = std::mem::replace(&mut state.learned, true);
         (state.categories.contains_key(&id), learned)
      });
      if !learned {
         app::later(0u32, 0);
      }
      known
   }

   async fn later(_tag: u32, _id: u64) {
      if let Err(err) = learn_categories().await {
         app::note(&format!("duplicate-category: {err}"));
         STATE.with_borrow_mut(|state| state.learned = false);
      }
   }

   async fn heard(tag: u32, payload: &Heard) {
      learn_channel(payload, tag == 2);
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      let Some(guild) = STATE.with_borrow(|state| state.categories.get(&id).copied()) else {
         screen::toast("This only works on categories");
         return;
      };
      let picked = screen::ask(
         Some("Duplicate this category?".to_owned()),
         Some("A copy with the same channels and permissions is added at the bottom of the channel list.".to_owned()),
         vec![
            Choice::new("Duplicate"),
            Choice::new("Cancel"),
         ],
      )
      .await;
      if picked != Some(0) {
         screen::toast("Nothing was copied");
         return;
      }
      if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.busy, true)) {
         screen::toast("A category is already being copied. Please wait.");
         return;
      }
      screen::toast("Copying the category");
      let result = duplicate(guild, id).await;
      STATE.with_borrow_mut(|state| state.busy = false);
      match result {
         Ok(done) => screen::toast(&done),
         Err(problem) => screen::toast(&problem),
      }
   }
}
