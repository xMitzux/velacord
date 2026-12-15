use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      BTreeSet,
      HashMap,
   },
};

use exports::velacord::plugin::{
   rewrite_handler,
   ui_handler,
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
   },
   host::sleep,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
      set_raw_json,
   },
   storage,
   stores::{
      Cell as SqlCell,
      sql,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      mount,
      toast,
   },
};
use velacord_sdk::Slot;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "includeMuted",
      title = "Include muted servers",
      description = "When off, muted servers are skipped",
      default = true
   )]
   include_muted:         bool,
   #[setting(
      key = "blacklistedGuildIds",
      title = "Servers to skip",
      description = "Server IDs that Read All leaves alone, separated by commas",
      default = ""
   )]
   blacklisted_guild_ids: String,
}

thread_local! {
   static BUTTON: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static BUSY: Cell<bool> = const { Cell::new(false) };
   static ACK_FIX: RefCell<Option<Subscription>> = const { RefCell::new(None) };
   static VERSION: Cell<u64> = const { Cell::new(0) };
   static HIDDEN: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
   static NEW_MESSAGES: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

const MAX_TRIES: u32 = 6;
const CHUNK: usize = 100;
const GUILD_CHANNEL: u32 = 1;
const ECHO_WAIT_MS: u32 = 250;
const ECHO_TRIES: u32 = 12;
const DISCORD_EPOCH_SHIFT: u32 = 22;
const DAY_MS: u64 = 86_400_000;
const HIDDEN_KEY: &str = "hidden";
const MAX_HIDDEN: usize = 2000;
const HIDDEN_CHECKS: usize = 25;
const SETTLE_MS: u32 = 2500;

fn look() -> Component {
   Component::Button(Button {
      label:    "Read all".to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: false,
   })
}

fn plural(count: usize, word: &str) -> String {
   let ending = if count == 1 { "" } else { "s" };
   format!("{count} {word}{ending}")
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
struct RateLimit {
   retry_after: f64,
}

fn cell_text(cell: Option<&SqlCell>) -> Option<String> {
   match cell? {
      SqlCell::Text(text) => Some(text.clone()),
      SqlCell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      SqlCell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn id_of(value: Option<Value>) -> u64 {
   value
      .and_then(|value| value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned()))
      .unwrap_or(0)
}

fn days_since_2015(message_id: &str) -> u64 {
   message_id.parse::<u64>().map_or(0, |id| (id >> DISCORD_EPOCH_SHIFT) / DAY_MS)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0.25 to 10 seconds"
)]
fn wait_ms(body: &str) -> u32 {
   let seconds = RateLimit::parse(body).map_or(1.0, |limit| limit.retry_after);
   let seconds = if seconds.is_finite() { seconds.clamp(0.25, 10.0) } else { 1.0 };
   (seconds * 1000.0).ceil() as u32
}

fn mend_ack(payload: &Payload) {
   let json = payload.json();
   if let Some(version) = json.get("version").and_then(|version| version.unsigned()) {
      VERSION.set(VERSION.get().max(version));
   }
   let missing = json.get("last_viewed").is_none_or(|viewed| viewed.kind() == Kind::Null);
   if !missing {
      return;
   }
   let day = json
      .get("message_id")
      .and_then(|id| id.text())
      .map_or(0, |id| days_since_2015(&id));
   if json.set("last_viewed", &day.to_string()) {
      let _ = set_raw_json(payload, &json.to_text());
   }
}

async fn fetch(path: &str) -> Result<Option<Value>, String> {
   for _ in 0..MAX_TRIES {
      let response = get(path.to_owned()).await.map_err(|err| format!("{err:?}"))?;
      match response.status {
         200 => return Ok(Value::parse(&response.body)),
         429 => sleep(wait_ms(&response.body)).await,
         401 => return Err("Discord answered 401".to_owned()),
         _ => return Ok(None),
      }
   }
   Err("rate limited".to_owned())
}

async fn write_to_discord(path: String, body: String) -> Result<bool, String> {
   for _ in 0..MAX_TRIES {
      let response = send(Write {
         method: WriteMethod::Post,
         path:   path.clone(),
         body:   Some(body.clone()),
      })
      .await
      .map_err(|err| format!("{err:?}"))?;
      match response.status {
         200..=299 => return Ok(true),
         429 => sleep(wait_ms(&response.body)).await,
         401 => return Err("Discord answered 401".to_owned()),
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
   let Ok(rows) = sql("SELECT k, CAST(v AS TEXT) FROM read_states".to_owned(), Vec::new()).await else {
      return HashMap::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let channel = cell_text(row.first())?.trim_start_matches('0').parse().ok()?;
         let state = Value::parse(&cell_text(row.get(1))?)?;
         Some((channel, Known {
            read:   id_of(state.get("ack_message_id")),
            newest: id_of(state.get("last_message_id")),
         }))
      })
      .collect()
}

async fn muted_servers() -> Vec<u64> {
   let Ok(rows) = sql("SELECT CAST(v AS TEXT) FROM user_guild_settings".to_owned(), Vec::new()).await else {
      return Vec::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| Value::parse(&cell_text(row.first())?))
      .filter(|settings| settings.get("muted").and_then(|muted| muted.boolean()) == Some(true))
      .filter_map(|settings| settings.get("guild_id")?.text()?.parse().ok())
      .collect()
}

struct Plan {
   acks:    Vec<Ack>,
   servers: BTreeSet<u64>,
   skipped: BTreeSet<u64>,
}

async fn plan() -> Result<Plan, String> {
   let options = Options::load();
   let excluded = options
      .blacklisted_guild_ids
      .split(',')
      .filter_map(|id| id.trim().parse::<u64>().ok())
      .collect::<Vec<_>>();
   let muted = if options.include_muted { Vec::new() } else { muted_servers().await };
   let reads = known_reads().await;
   let guilds = fetch("/users/@me/guilds").await?.map(|list| list.items()).unwrap_or_default();
   let mut plan = Plan {
      acks:    Vec::new(),
      servers: BTreeSet::new(),
      skipped: BTreeSet::new(),
   };
   for guild in guilds {
      let guild_id = id_of(guild.get("id"));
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
         let channel_id = id_of(channel.get("id"));
         let known = reads.get(&channel_id);
         let last = id_of(channel.get("last_message_id")).max(known.map_or(0, |known| known.newest));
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
   let path = format!("/channels/{}/messages/{}/ack", ack.channel_id, ack.message_id);
   write_to_discord(path, "{\"token\":null}".to_owned()).await?;
   for _ in 0..ECHO_TRIES {
      if VERSION.get() > 0 {
         break;
      }
      sleep(ECHO_WAIT_MS).await;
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
   if let Err(err) = enqueue("MESSAGE_ACK", &json) {
      write(Level::Info, &format!("read-all: Phoenix kept a dot: {err:?}"));
   }
}

fn mark_in_phoenix(acks: &[Ack]) {
   for ack in acks {
      ack_locally(&ack.channel_id, &ack.message_id);
   }
}

fn load_hidden() {
   let saved = storage::get(HIDDEN_KEY).unwrap_or_default().trim_matches('"').to_owned();
   HIDDEN.with_borrow_mut(|hidden| {
      hidden.extend(saved.split(',').filter_map(|id| id.trim().parse::<u64>().ok()));
   });
}

fn save_hidden() {
   let text = HIDDEN.with_borrow_mut(|hidden| {
      while hidden.len() > MAX_HIDDEN {
         hidden.pop_first();
      }
      hidden.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
   });
   if let Err(err) = storage::set(HIDDEN_KEY, &format!("\"{text}\"")) {
      write(Level::Info, &format!("read-all: saving hidden channels: {err:?}"));
   }
}

async fn still_unread() -> Vec<Ack> {
   let Ok(rows) = sql(
      "SELECT substr(c.k, 22), CAST(c.v AS TEXT), CAST(r.v AS TEXT) FROM channels c \
       LEFT JOIN read_states r ON r.k = substr(c.k, 22) WHERE substr(c.k, 1, 20) != ?"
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
         let channel = cell_text(row.first())?;
         let info = Value::parse(&cell_text(row.get(1))?)?;
         let state = cell_text(row.get(2)).and_then(|text| Value::parse(&text));
         let read = state.as_ref().map_or(0, |state| id_of(state.get("ack_message_id")));
         let last = state
            .as_ref()
            .map_or(0, |state| id_of(state.get("last_message_id")))
            .max(id_of(info.get("last_message_id")));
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
   sleep(SETTLE_MS).await;
   let mut found = false;
   for ack in still_unread().await {
      let Ok(response) = get(format!("/channels/{}/messages?limit=1", ack.channel_id)).await else {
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

fn keep_hidden_read(payload: &Payload) {
   let Some(channel) = payload.channel() else {
      return;
   };
   if !HIDDEN.with_borrow(|hidden| hidden.contains(&channel)) {
      return;
   }
   if let Some(message) = payload.id() {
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
   let Ok(rows) = sql(
      "SELECT substr(c.k, 1, 20), substr(c.k, 22), CAST(c.v AS TEXT), CAST(r.v AS TEXT) FROM channels c \
       LEFT JOIN read_states r ON r.k = substr(c.k, 22) WHERE substr(c.k, 1, 20) != ?"
         .to_owned(),
      vec!["00000000000000000000".to_owned()],
   )
   .await
   else {
      return local;
   };
   for row in &rows.rows {
      let Some(guild) = cell_text(row.first()).and_then(|text| trimmed_id(&text)) else {
         continue;
      };
      if skipped.contains(&guild) {
         continue;
      }
      let Some(channel) = cell_text(row.get(1)).and_then(|text| trimmed_id(&text)) else {
         continue;
      };
      let Some(info) = cell_text(row.get(2)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let state = cell_text(row.get(3)).and_then(|text| Value::parse(&text));
      let read = state.as_ref().map_or(0, |state| id_of(state.get("ack_message_id")));
      let last = state
         .as_ref()
         .map_or(0, |state| id_of(state.get("last_message_id")))
         .max(id_of(info.get("last_message_id")));
      if last == 0 || last <= read {
         continue;
      }
      let ack = Ack {
         channel_id: channel.to_string(),
         message_id: last.to_string(),
      };
      if info.get("name").and_then(|name| name.text()).as_deref() == Some(HIDDEN_NAME) {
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
   toast("Marking your servers as read");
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
         toast("Everything is already read");
      } else {
         toast(&format!("Nothing to mark as read ({} skipped)", plural(skipped.len(), "server")));
      }
      return Ok(());
   }
   learn_version(&acks[0]).await?;
   mark_in_phoenix(&acks);
   let done = mark_on_discord(&acks).await?;
   write(Level::Info, &format!("read-all: {done} of {} channels marked", acks.len()));
   for _ in 0..CATCH_UP_ROUNDS {
      sleep(CATCH_UP_GAP_MS).await;
      catch_up(&skipped, &mut servers).await?;
   }
   settle_hidden_channels().await;
   let suffix = if skipped.is_empty() {
      String::new()
   } else {
      format!(", {} skipped", plural(skipped.len(), "server"))
   };
   toast(&format!("Marked {} as read{suffix}", plural(servers.len(), "server")));
   Ok(())
}

struct ReadAll;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway, rewrite, discord_read, discord_write],
   settings: Options,
   description: "Marks every server as read with one click under Home and keeps unread dots in sync with your other devices",
   warning: "Marks all your servers as read on your Discord account when you press the button, so your other devices show them as read too. Saves the IDs of channels you can't open on this PC",
   version: "2.2.2",
   author: "Velacord",
)]
impl Plugin for ReadAll {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      load_hidden();
      let anywhere = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      match intercept(0, "MESSAGE_ACK", everywhere) {
         Ok(subscription) => ACK_FIX.set(Some(subscription)),
         Err(err) => write(Level::Info, &format!("read-all: read states from other devices stay as they are: {err:?}")),
      }
      match intercept(1, "MESSAGE_CREATE", anywhere()) {
         Ok(subscription) => NEW_MESSAGES.set(Some(subscription)),
         Err(err) => write(Level::Info, &format!("read-all: hidden channels may show dots: {err:?}")),
      }
      let node = Node::create(0, &look())?;
      match mount(Slot::ServerList.name(), &node) {
         Ok(mounted) => BUTTON.set(Some(mounted)),
         Err(err) => {
            write(
               Level::Info,
               &format!("read-all: no server list button: {}", err.name()),
            )
         },
      }
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> rewrite_handler::Verdict {
      if tag == 0 {
         mend_ack(payload);
      } else {
         keep_hidden_read(payload);
      }
      rewrite_handler::Verdict::Keep
   }

   async fn ui_event(_tag: u32, event: ui_handler::Event, _place: velacord::plugin::types::Place) {
      if !matches!(event, ui_handler::Event::Press) || BUSY.replace(true) {
         return;
      }
      if let Err(err) = read_all().await {
         write(Level::Warn, &format!("read-all: {err}"));
         toast("Couldn't mark your servers as read. Check your connection and try again.");
      }
      BUSY.set(false);
   }
}
