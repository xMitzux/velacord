mod clock;
mod kit;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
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
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Choice as SettingChoice,
      IdKind,
      IdList,
      Kind,
      Select as SettingSelect,
      Spec,
      Value as SettingValue,
      define,
      define_id_lists,
      get,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      ButtonStyle,
      Choice,
      Mounted,
      Node,
      Space,
      TextStyle,
      choose,
      notify,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const WAVES_KEY: &str = "waves";
const WAVE_LIMIT: usize = 20;
const NAME_LIMIT: usize = 12;
const COOLDOWN_MS: u64 = 15 * 60_000;
const YOUNG_MS: u64 = 7 * 86_400_000;
const LIVE_MS: u64 = 120_000;
const OWNER_REFRESH_MS: u64 = 600_000;
const SAVE_DELAY_MS: u32 = 3000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const RED: u32 = 0xED_4245;
const ORANGE: u32 = 0xF0_B232;

const HOOK_MESSAGE: u32 = 1;
const HOOK_MEMBER: u32 = 2;
const HOOK_SAVE: u32 = 3;
const PAGE_ROOT: u32 = 10;
const CLEAR: u32 = 11;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Wave {
   guild:      u64,
   server:     String,
   at:         u64,
   last_at:    u64,
   window_min: u64,
   joins:      u64,
   young:      u64,
   names:      Vec<String>,
}

#[derive(Clone)]
struct Options {
   threshold: usize,
   window_ms: u64,
   servers:   HashSet<u64>,
}

struct Join {
   at:    u64,
   name:  String,
   young: bool,
}

#[derive(Default)]
struct Watch {
   recent:   HashMap<u64, Vec<Join>>,
   seen:     HashMap<(u64, u64), u64>,
   cooldown: HashMap<u64, u64>,
}

struct Owned {
   at:     u64,
   guilds: HashSet<u64>,
}

struct Page {
   _mounted: Mounted,
   body:     Node,
   content:  Option<Node>,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static WAVES: RefCell<Option<Vec<Wave>>> = const { RefCell::new(None) };
   static WATCH: RefCell<Watch> = RefCell::default();
   static OWNED: RefCell<Option<Owned>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn ids_in(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn load_options() -> Options {
   let threshold = match get("threshold") {
      SettingValue::Number(value) if value.is_finite() => value.round().clamp(3.0, 500.0) as usize,
      _ => 10,
   };
   let minutes = match get("window") {
      SettingValue::Text(text) => text.parse::<u64>().unwrap_or(2),
      _ => 2,
   };
   let servers = match get("servers") {
      SettingValue::Text(text) => ids_in(&text),
      _ => HashSet::new(),
   };
   Options {
      threshold,
      window_ms: minutes.clamp(1, 5) * 60_000,
      servers,
   }
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|options| options.get_or_insert_with(load_options).clone())
}

fn define_settings() {
   define(&[
      Spec {
         key:         "threshold".to_owned(),
         title:       "Joins that count as a raid".to_owned(),
         description: Some("How many people have to join within the time below before you get an alert".to_owned()),
         kind:        Kind::Number(10.0),
      },
      Spec {
         key:         "window".to_owned(),
         title:       "Within".to_owned(),
         description: Some("The time those joins have to happen in".to_owned()),
         kind:        Kind::Select(SettingSelect {
            options: [("1", "1 minute"), ("2", "2 minutes"), ("5", "5 minutes")]
               .iter()
               .map(|&(value, label)| {
                  SettingChoice {
                     value: value.to_owned(),
                     label: label.to_owned(),
                  }
               })
               .collect(),
            default: "2".to_owned(),
         }),
      },
      Spec {
         key:         "servers".to_owned(),
         title:       "Also watch these servers".to_owned(),
         description: Some(
            "Servers you own are always watched. Add servers you moderate here".to_owned(),
         ),
         kind:        Kind::Text(String::new()),
      },
      Spec {
         key:         "openLog".to_owned(),
         title:       "Open raid log".to_owned(),
         description: None,
         kind:        Kind::Button(None),
      },
   ]);
   define_id_lists(&[IdList {
      key:  "servers".to_owned(),
      kind: IdKind::Servers,
   }]);
}

fn created_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   cell_text(cell)?.trim().parse().ok()
}

async fn owned_guilds() -> HashSet<u64> {
   let fresh = OWNED.with_borrow(|owned| {
      owned
         .as_ref()
         .filter(|owned| now().saturating_sub(owned.at) < OWNER_REFRESH_MS)
         .map(|owned| owned.guilds.clone())
   });
   if let Some(guilds) = fresh {
      return guilds;
   }
   let Some(me) = current_user() else {
      return HashSet::new();
   };
   let rows = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.owner_id') FROM guilds"
         .to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows.rows,
      Err(err) => {
         write(Level::Warn, &format!("raid-alert: reading servers: {err}"));
         Vec::new()
      },
   };
   let guilds = rows
      .iter()
      .filter(|row| cell_id(row.get(1)).or_else(|| cell_id(row.get(2))) == Some(me))
      .filter_map(|row| cell_id(row.first()))
      .collect::<HashSet<_>>();
   OWNED.set(Some(Owned {
      at:     now(),
      guilds: guilds.clone(),
   }));
   guilds
}

async fn in_scope(guild: u64) -> bool {
   options().servers.contains(&guild) || owned_guilds().await.contains(&guild)
}

async fn server_name(guild: u64) -> String {
   let row = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{guild:020}")],
   )
   .await
   .ok()
   .and_then(|rows| rows.rows.into_iter().next())
   .unwrap_or_default();
   cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "your server".to_owned())
}

fn shown_name(user: &Value) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         user
            .get(key)
            .and_then(|name| name.text())
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn with_waves<R>(work: impl FnOnce(&mut Vec<Wave>) -> R) -> R {
   WAVES.with_borrow_mut(|waves| {
      let list = waves.get_or_insert_with(|| {
         storage::get(WAVES_KEY)
            .and_then(|text| Vec::<Wave>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_waves(|waves| {
      waves.sort_by(|left, right| right.at.cmp(&left.at));
      waves.truncate(WAVE_LIMIT);
      waves.to_json()
   });
   if let Err(err) = storage::set(WAVES_KEY, &json) {
      write(Level::Warn, &format!("raid-alert: saving: {}", err.name()));
   }
}

fn people(count: u64) -> String {
   if count == 1 {
      "1 person".to_owned()
   } else {
      format!("{count} people")
   }
}

fn minutes(count: u64) -> String {
   if count == 1 {
      "1 minute".to_owned()
   } else {
      format!("{count} minutes")
   }
}

enum Outcome {
   Nothing,
   Grew,
   Raid(Wave),
}

async fn on_join(guild: u64, user: u64, name: String) {
   if !in_scope(guild).await {
      return;
   }
   let options = options();
   let at = now();
   let young = at.saturating_sub(created_at(user)) < YOUNG_MS;
   let outcome = WATCH.with_borrow_mut(|watch| {
      watch
         .seen
         .retain(|_, seen_at| at.saturating_sub(*seen_at) < COOLDOWN_MS);
      if watch.seen.insert((guild, user), at).is_some() {
         return None;
      }
      let cooling = watch.cooldown.get(&guild).is_some_and(|until| at < *until);
      let recent = watch.recent.entry(guild).or_default();
      recent.retain(|join| at.saturating_sub(join.at) < options.window_ms);
      recent.push(Join {
         at,
         name: name.clone(),
         young,
      });
      if cooling {
         return Some(Outcome::Grew);
      }
      if recent.len() < options.threshold {
         return Some(Outcome::Nothing);
      }
      watch.cooldown.insert(guild, at + COOLDOWN_MS);
      let joins = recent.len() as u64;
      let young = recent.iter().filter(|join| join.young).count() as u64;
      let names = recent
         .iter()
         .rev()
         .take(NAME_LIMIT)
         .map(|join| join.name.clone())
         .collect();
      Some(Outcome::Raid(Wave {
         guild,
         server: String::new(),
         at,
         last_at: at,
         window_min: options.window_ms / 60_000,
         joins,
         young,
         names,
      }))
   });
   match outcome {
      Some(Outcome::Grew) => {
         with_waves(|waves| {
            if let Some(wave) = waves.iter_mut().find(|wave| wave.guild == guild && at.saturating_sub(wave.at) < COOLDOWN_MS) {
               wave.joins += 1;
               wave.last_at = at;
               if young {
                  wave.young += 1;
               }
               if wave.names.len() < NAME_LIMIT {
                  wave.names.push(name);
               }
            }
         });
         save_soon();
         refresh_page();
      },
      Some(Outcome::Raid(mut wave)) => {
         wave.server = server_name(guild).await;
         let body = format!(
            "{} joined in the last {}. {} of them {} accounts younger than 7 days.",
            people(wave.joins),
            if wave.window_min == 1 { "minute".to_owned() } else { minutes(wave.window_min) },
            wave.young,
            if wave.young == 1 { "has" } else { "have" }
         );
         notify(&format!("Possible raid on {}", wave.server), Some(&body), true);
         with_waves(|waves| waves.insert(0, wave));
         save_soon();
         refresh_page();
      },
      _ => {},
   }
}

async fn on_message(json: &Value) {
   if json.get("type").and_then(|kind| kind.integer()) != Some(7) {
      return;
   }
   let Some(guild) = json.get("guild_id").and_then(|id| id.unsigned()) else {
      return;
   };
   let Some(id) = json.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if now().saturating_sub(created_at(id)) > LIVE_MS {
      return;
   }
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(user) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   on_join(guild, user, shown_name(&author)).await;
}

async fn on_member(json: &Value) {
   let Some(guild) = json.get("guild_id").and_then(|id| id.unsigned()) else {
      return;
   };
   let Some(user) = json.get("user") else {
      return;
   };
   let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   on_join(guild, id, shown_name(&user)).await;
}

fn wave_card(wave: &Wave) -> Option<Node> {
   let accent = if wave.young * 2 >= wave.joins { RED } else { ORANGE };
   let card = kit::card(Some(&wave.server), Some(accent))?;
   kit::add(&card, kit::text(&clock::stamp(wave.at), TextStyle::Label));
   kit::add(
      &card,
      kit::text(
         &format!(
            "{} joined within {} \u{b7} {} younger than 7 days \u{b7} last join {}",
            people(wave.joins),
            minutes(wave.window_min),
            if wave.young == 1 { "1 account".to_owned() } else { format!("{} accounts", wave.young) },
            clock::time(wave.last_at)
         ),
         TextStyle::Body,
      ),
   );
   if !wave.names.is_empty() {
      let more = wave.joins.saturating_sub(wave.names.len() as u64);
      let mut list = wave.names.join(", ");
      if more > 0 {
         list.push_str(&format!(" and {more} more"));
      }
      kit::add(&card, kit::text(&format!("Who joined: {list}"), TextStyle::Muted));
   }
   Some(card)
}

fn content_node() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   kit::add(
      &column,
      kit::text(
         "Waves of joins in servers you own and servers you picked in the settings. Only joins \
          that happen while Discord is open are counted.",
         TextStyle::Muted,
      ),
   );
   let waves = with_waves(|waves| waves.clone());
   if waves.is_empty() {
      kit::add(&column, kit::text("No raids so far.", TextStyle::Body));
      return Some(column);
   }
   for wave in &waves {
      kit::add(&column, wave_card(wave));
   }
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLEAR, "Clear raid log", ButtonStyle::Danger));
   column.insert(&footer, None);
   Some(column)
}

fn refresh_page() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(fresh) = content_node() else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.remove(&old);
      }
      page.body.insert(&fresh, None);
      page.content = Some(fresh);
   });
}

fn open_log() {
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_page("Raid log", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open the raid log"),
   }
}

async fn clear_log() {
   let picked = choose(
      Some("Clear the raid log?".to_owned()),
      Some("This deletes every logged wave of joins.".to_owned()),
      vec![
         Choice {
            label:  "Clear".to_owned(),
            icon:   None,
            danger: true,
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
      toast("Nothing was deleted");
      return;
   }
   with_waves(Vec::clear);
   save_now();
   refresh_page();
   toast("Raid log cleared");
}

struct RaidAlert;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Alerts you when a lot of people join one of your servers within a few minutes, which often means a raid",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves the last 20 waves of joins on this PC, with up to 12 names each",
   enabled: true,
)]
impl Plugin for RaidAlert {
   async fn init() -> Result<(), String> {
      define_settings();
      OPTIONS.set(Some(load_options()));
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(HOOK_MESSAGE, GatewayEvent::MessageCreate.name(), all)?];
      match subscribe(HOOK_MEMBER, "GUILD_MEMBER_ADD", all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("raid-alert: GUILD_MEMBER_ADD is not followed: {err:?}")),
      }
      HOOKS.set(hooks);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      match tag {
         HOOK_MESSAGE => on_message(&json).await,
         HOOK_MEMBER => on_member(&json).await,
         _ => {},
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      OPTIONS.set(Some(load_options()));
   }

   async fn setting_pressed(key: String) {
      if key == "openLog" {
         open_log();
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (CLEAR, Event::Press) => clear_log().await,
         _ => {},
      }
   }
}
