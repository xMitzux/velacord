use std::collections::{
   BTreeSet,
   HashMap,
};

use velacord_sdk::{
   FromJson as _,
   Hold,
   Spot,
   ToJson as _,
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Heard,
      Only,
   },
   past,
   rest,
   rest::Method,
   screen,
   screen::{
      Shown,
      Slot,
   },
   store,
   view::{
      Button,
      ButtonLook,
      Node,
      Part,
      Touch,
   },
   wording,
};

velacord_sdk::options! {
   include_muted = switch(on),
      "Muted servers too",
      "Turned off, it leaves muted servers alone";

   blacklisted_guild_ids = line,
      "Servers to skip",
      "Server IDs that Read All leaves alone, separated by commas";
}

velacord_sdk::memory! {
   BUTTON: Option<Shown>;
   BUSY: Cell<bool>;
   VERSION: Cell<u64>;
   HIDDEN: BTreeSet<u64>;
}

const MAX_TRIES: u32 = 6;
const CHUNK: usize = 100;
const GUILD_CHANNEL: u32 = 1;
const ECHO_WAIT_MS: u32 = 250;
const ECHO_TRIES: u32 = 12;
const DISCORD_EPOCH_SHIFT: u32 = 22;
const ONE_DAY: u64 = 86_400_000;
const HIDDEN_KEY: &str = "hidden";
const MAX_HIDDEN: usize = 2000;
const HIDDEN_CHECKS: usize = 25;
const CALM_DOWN: u32 = 2500;

fn look() -> Part {
   Part::from(Button::new("Read all", ButtonLook::Second))
}

fn servers_text(count: usize) -> String {
   match count {
      1 => "1 server".to_owned(),
      _ => format!("{count} servers"),
   }
}

struct Ack {
   channel_id: String,
   message_id: String,
}

#[derive(velacord_sdk::ToJson)]
struct BulkEntry {
   channel_id:      String,
   message_id:      String,
   read_state_type: u32,
}

#[derive(velacord_sdk::ToJson)]
struct BulkBody {
   read_states: Vec<BulkEntry>,
}

#[derive(velacord_sdk::FromJson)]
struct AskedTooOften {
   retry_after: f64,
}

fn days_since_2015(message_id: &str) -> u64 {
   message_id
      .parse::<u64>()
      .map_or(0, |id| (id >> DISCORD_EPOCH_SHIFT) / ONE_DAY)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "it stays between 0.25 and 10 seconds"
)]
fn wait_ms(body: &str) -> u32 {
   let seconds = AskedTooOften::parse(body).map_or(1.0, |limit| limit.retry_after);
   let seconds = if seconds.is_finite() {
      seconds.clamp(0.25, 10.0)
   } else {
      1.0
   };
   (seconds * 1000.0).ceil() as u32
}

fn mend_ack(payload: &Heard) {
   let json = payload;
   if let Some(version) = json.id("version") {
      VERSION.set(VERSION.get().max(version));
   }
   let missing = json
      .at("last_viewed")
      .is_none_or(|viewed| viewed.sort() == Kind::Nothing);
   if !missing {
      return;
   }
   let day = json.text("message_id").map_or(0, |id| days_since_2015(&id));
   json.change("last_viewed", &day.to_string());
}

async fn fetch(path: &str) -> Result<Option<Tree>, String> {
   for _ in 0..MAX_TRIES {
      let response = rest::get(path.to_owned())
         .await
         .map_err(|err| format!("{err:?}"))?;
      match response.status {
         200 => return Ok(response.body.tree()),
         429 => app::sleep(wait_ms(&response.body.text())).await,
         401 => return Err("Discord's answer was 401".to_owned()),
         _ => return Ok(None),
      }
   }
   Err("rate limited".to_owned())
}

async fn write_to_discord(path: String, body: String) -> Result<bool, String> {
   for _ in 0..MAX_TRIES {
      let response = rest::send(Method::Post, path.clone(), Some(body.clone()))
         .await
         .map_err(|err| format!("{err:?}"))?;
      match response.status {
         200..=299 => return Ok(true),
         429 => app::sleep(wait_ms(&response.body.text())).await,
         401 => return Err("Discord's answer was 401".to_owned()),
         _ => return Ok(false),
      }
   }
   Err("rate limited".to_owned())
}

struct Known {
   read:   u64,
   newest: u64,
}

async fn known_reads() -> HashMap<u64, Known> {
   let Ok(rows) = past::ask(
      "SELECT k, CAST(v AS TEXT) FROM read_states".to_owned(),
      Vec::new(),
   )
   .await
   else {
      return HashMap::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let channel = row.any_text(0)?.trim_start_matches('0').parse().ok()?;
         let state = row.tree(1)?;
         Some((channel, Known {
            read:   state.id("ack_message_id").unwrap_or(0),
            newest: state.id("last_message_id").unwrap_or(0),
         }))
      })
      .collect()
}

async fn muted_servers() -> Vec<u64> {
   let Ok(rows) = past::ask(
      "SELECT CAST(v AS TEXT) FROM user_guild_settings".to_owned(),
      Vec::new(),
   )
   .await
   else {
      return Vec::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| row.tree(0))
      .filter(|settings| settings.truth("muted") == Some(true))
      .filter_map(|settings| settings.text("guild_id")?.parse().ok())
      .collect()
}

struct Plan {
   acks:    Vec<Ack>,
   servers: BTreeSet<u64>,
   skipped: BTreeSet<u64>,
}

async fn plan() -> Result<Plan, String> {
   let options = Options::load();
   let excluded: Vec<u64> = wording::ids(&options.blacklisted_guild_ids);
   let muted = if options.include_muted {
      Vec::new()
   } else {
      muted_servers().await
   };
   let reads = known_reads().await;
   let guilds = fetch("/users/@me/guilds")
      .await?
      .map(|list| list.items())
      .unwrap_or_default();
   let mut plan = Plan {
      acks:    Vec::new(),
      servers: BTreeSet::new(),
      skipped: BTreeSet::new(),
   };
   for guild in guilds {
      let guild_id = guild.id("id").unwrap_or(0);
      if guild_id == 0 {
         continue;
      }
      if excluded.contains(&guild_id) || muted.contains(&guild_id) {
         plan.skipped.insert(guild_id);
         continue;
      }
      let Some(channels) = fetch(&format!("/guilds/{guild_id}/channels")).await? else {
         continue;
      };
      for channel in channels.items() {
         let channel_id = channel.id("id").unwrap_or(0);
         let known = reads.get(&channel_id);
         let last = channel
            .id("last_message_id")
            .unwrap_or(0)
            .max(known.map_or(0, |known| known.newest));
         if channel_id == 0 || last == 0 {
            continue;
         }
         if known.is_some_and(|known| known.read >= last) {
            continue;
         }
         plan.servers.insert(guild_id);
         plan.acks.push(Ack {
            channel_id: channel_id.to_string(),
            message_id: last.to_string(),
         });
      }
   }
   Ok(plan)
}

async fn learn_version(ack: &Ack) -> Result<(), String> {
   if VERSION.get() > 0 {
      return Ok(());
   }
   let path = format!(
      "/channels/{}/messages/{}/ack",
      ack.channel_id, ack.message_id
   );
   write_to_discord(path, "{\"token\":null}".to_owned()).await?;
   for _ in 0..ECHO_TRIES {
      if VERSION.get() > 0 {
         break;
      }
      app::sleep(ECHO_WAIT_MS).await;
   }
   Ok(())
}

async fn mark_on_discord(acks: &[Ack]) -> Result<usize, String> {
   let mut done = 0;
   for chunk in acks.chunks(CHUNK) {
      let body = BulkBody {
         read_states: chunk
            .iter()
            .map(|ack| {
               BulkEntry {
                  channel_id:      ack.channel_id.clone(),
                  message_id:      ack.message_id.clone(),
                  read_state_type: 0,
               }
            })
            .collect(),
      }
      .to_json();
      if write_to_discord("/read-states/ack-bulk".to_owned(), body).await? {
         done += chunk.len();
      }
   }
   Ok(done)
}

fn ack_locally(channel_id: &str, message_id: &str) {
   let version = VERSION.get();
   if version == 0 {
      return;
   }
   let version = version + 1;
   VERSION.set(version);
   let json = format!(
      "{{\"version\":{version},\"message_id\":\"{message_id}\",\"last_viewed\":{},\"flags\":{GUILD_CHANNEL},\"channel_id\":\"{channel_id}\"}}",
      days_since_2015(message_id),
   );
   if let Err(err) = events::feed("MESSAGE_ACK", &json) {
      app::note(&format!("read-all: Phoenix kept a dot: {err:?}"));
   }
}

fn mark_in_phoenix(acks: &[Ack]) {
   for ack in acks {
      ack_locally(&ack.channel_id, &ack.message_id);
   }
}

fn load_hidden() {
   let saved = store::read(HIDDEN_KEY)
      .unwrap_or_default()
      .trim_matches('"')
      .to_owned();
   HIDDEN.with_borrow_mut(|hidden| {
      hidden.extend(
         saved
            .split(',')
            .filter_map(|id| id.trim().parse::<u64>().ok()),
      );
   });
}

fn save_hidden() {
   let text = HIDDEN.with_borrow_mut(|hidden| {
      while hidden.len() > MAX_HIDDEN {
         hidden.pop_first();
      }
      hidden
         .iter()
         .map(u64::to_string)
         .collect::<Vec<_>>()
         .join(",")
   });
   if let Err(err) = store::write(HIDDEN_KEY, &format!("\"{text}\"")) {
      app::note(&format!("read-all: saving hidden channels: {err:?}"));
   }
}

async fn still_unread() -> Vec<Ack> {
   let Ok(rows) = past::ask(
      "SELECT substr(c.k, 22), CAST(c.v AS TEXT), CAST(r.v AS TEXT) FROM channels c LEFT JOIN read_states r ON r.k = substr(c.k, 22) WHERE substr(c.k, 1, 20) != ?"
         .to_owned(),
      vec!["00000000000000000000".to_owned()],
   )
   .await
   else {
      return Vec::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let channel = row.any_text(0)?;
         let info = row.tree(1)?;
         let state = row.tree(2);
         let read = state
            .as_ref()
            .map_or(0, |state| state.id("ack_message_id").unwrap_or(0));
         let last = state
            .as_ref()
            .map_or(0, |state| state.id("last_message_id").unwrap_or(0))
            .max(info.id("last_message_id").unwrap_or(0));
         (last > read).then(|| {
            Ack {
               channel_id: channel.trim_start_matches('0').to_owned(),
               message_id: last.to_string(),
            }
         })
      })
      .take(HIDDEN_CHECKS)
      .collect()
}

async fn settle_hidden_channels() {
   app::sleep(CALM_DOWN).await;
   let mut found = false;
   for ack in still_unread().await {
      let Ok(response) = rest::get(format!("/channels/{}/messages?limit=1", ack.channel_id)).await
      else {
         continue;
      };
      if response.status != 403 {
         continue;
      }
      if let Ok(id) = ack.channel_id.parse::<u64>() {
         HIDDEN.with_borrow_mut(|hidden| hidden.insert(id));
         found = true;
      }
      ack_locally(&ack.channel_id, &ack.message_id);
   }
   if found {
      save_hidden();
   }
}

fn keep_hidden_read(payload: &Heard) {
   let Some(channel) = payload.channel() else {
      return;
   };
   if !HIDDEN.with_borrow(|hidden| hidden.contains(&channel)) {
      return;
   }
   if let Some(message) = payload.id("id") {
      ack_locally(&channel.to_string(), &message.to_string());
   }
}

const HIDDEN_NAME: &str = "___hidden___";
const CATCH_UP_ROUNDS: u32 = 2;
const CATCH_UP_GAP_MS: u32 = 1500;

fn trimmed_id(text: &str) -> Option<u64> {
   text.trim_start_matches('0').parse().ok()
}

struct Local {
   open:   Vec<Ack>,
   hidden: Vec<Ack>,
}

async fn local_unread(skipped: &BTreeSet<u64>, servers: &mut BTreeSet<u64>) -> Local {
   let mut local = Local {
      open:   Vec::new(),
      hidden: Vec::new(),
   };
   let Ok(rows) = past::ask(
      "SELECT substr(c.k, 1, 20), substr(c.k, 22), CAST(c.v AS TEXT), CAST(r.v AS TEXT) FROM channels c LEFT JOIN read_states r ON r.k = substr(c.k, 22) WHERE substr(c.k, 1, 20) != ?"
         .to_owned(),
      vec!["00000000000000000000".to_owned()],
   )
   .await
   else {
      return local;
   };
   for row in &rows.rows {
      let Some(guild) = row.any_text(0).and_then(|text| trimmed_id(&text)) else {
         continue;
      };
      if skipped.contains(&guild) {
         continue;
      }
      let Some(channel) = row.any_text(1).and_then(|text| trimmed_id(&text)) else {
         continue;
      };
      let Some(info) = row.tree(2) else {
         continue;
      };
      let state = row.tree(3);
      let read = state
         .as_ref()
         .map_or(0, |state| state.id("ack_message_id").unwrap_or(0));
      let last = state
         .as_ref()
         .map_or(0, |state| state.id("last_message_id").unwrap_or(0))
         .max(info.id("last_message_id").unwrap_or(0));
      if last == 0 || last <= read {
         continue;
      }
      let ack = Ack {
         channel_id: channel.to_string(),
         message_id: last.to_string(),
      };
      if info.text("name").as_deref() == Some(HIDDEN_NAME) {
         HIDDEN.with_borrow_mut(|known| known.insert(channel));
         local.hidden.push(ack);
      } else {
         servers.insert(guild);
         local.open.push(ack);
      }
   }
   local
}

async fn catch_up(skipped: &BTreeSet<u64>, servers: &mut BTreeSet<u64>) -> Result<(), String> {
   let Local { open, hidden } = local_unread(skipped, servers).await;
   if !open.is_empty() {
      mark_on_discord(&open).await?;
      mark_in_phoenix(&open);
   }
   if !hidden.is_empty() {
      mark_in_phoenix(&hidden);
      save_hidden();
   }
   Ok(())
}

async fn read_all() -> Result<(), String> {
   screen::toast("Marking your servers as read");
   let options = Options::load();
   let mut skipped = options
      .blacklisted_guild_ids
      .split(',')
      .filter_map(|id| id.trim().parse::<u64>().ok())
      .collect::<BTreeSet<_>>();
   if !options.include_muted {
      skipped.extend(muted_servers().await);
   }
   let mut servers = BTreeSet::new();
   let Local { open, hidden } = local_unread(&skipped, &mut servers).await;
   let acks = if open.is_empty() && hidden.is_empty() {
      let Plan {
         acks,
         servers: planned,
         skipped: _,
      } = plan().await?;
      servers = planned;
      acks
   } else {
      if !hidden.is_empty() {
         mark_in_phoenix(&hidden);
         save_hidden();
      }
      open
   };
   if acks.is_empty() {
      if skipped.is_empty() {
         screen::toast("Everything is already read");
      } else {
         screen::toast(&format!(
            "Nothing to mark as read ({} skipped)",
            servers_text(skipped.len())
         ));
      }
      return Ok(());
   }
   learn_version(&acks[0]).await?;
   mark_in_phoenix(&acks);
   let done = mark_on_discord(&acks).await?;
   app::note(&format!(
      "read-all: {done} of {} channels marked",
      acks.len()
   ));
   for _ in 0..CATCH_UP_ROUNDS {
      app::sleep(CATCH_UP_GAP_MS).await;
      catch_up(&skipped, &mut servers).await?;
   }
   settle_hidden_channels().await;
   let suffix = if skipped.is_empty() {
      String::new()
   } else {
      format!(", {} skipped", servers_text(skipped.len()))
   };
   screen::toast(&format!(
      "Done, {} read{suffix}",
      servers_text(servers.len())
   ));
   Ok(())
}

struct ReadAll;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Marks every server as read with one click under Home and keeps unread dots in sync with your other devices",
   warning: "Marks all your servers as read on your Discord account when you press the button, so your other devices show them as read too. Saves the IDs of channels you can't open on this PC",
   version: "2.2.3",
   author: "Velacord",
)]
impl Plugin for ReadAll {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      load_hidden();
      let anywhere = || Only::ALL;
      events::listen_first(0u32, "MESSAGE_ACK", everywhere)
         .offer("read states from other devices stay as they are");
      events::listen_first(1u32, "MESSAGE_CREATE", anywhere())
         .offer("hidden channels may show dots");
      let node = Node::new(0, &look())?;
      let mounted = screen::place(Slot::ServerList, &node)
         .inspect_err(|err| {
            app::note(&format!(
               "read-all: the server list took no button: {}",
               err.name()
            ))
         })
         .ok();
      BUTTON.set(mounted);
      Ok(())
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      if tag == 0 {
         mend_ack(payload);
      } else {
         keep_hidden_read(payload);
      }
      true
   }

   async fn touched(_tag: u32, event: Touch, _place: Spot) {
      if matches!(event, Touch::Pressed) && !BUSY.replace(true) {
         let done = read_all().await;
         BUSY.set(false);
         if let Err(err) = done {
            app::warn(&format!("read-all: {err}"));
            screen::toast(
               "Couldn't mark your servers as read. Check your connection and try again.",
            );
         }
      }
   }
}
