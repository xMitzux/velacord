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
      IdKind,
      IdList,
      Kind,
      Spec,
      SwitchSpec,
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
      PictureShape,
      Select,
      SelectEntry,
      Space,
      TextStyle,
      choose,
      copy,
      notify_picture,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const LOG_KEY: &str = "joiners";
const LOG_LIMIT: usize = 200;
const SHOWN_LIMIT: usize = 100;
const YOUNG_MS: u64 = 7 * 86_400_000;
const LIVE_MS: u64 = 120_000;
const SEEN_MS: u64 = 15 * 60_000;
const OWNER_REFRESH_MS: u64 = 600_000;
const SAVE_DELAY_MS: u32 = 3000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const RED: u32 = 0xED_4245;
const ORANGE: u32 = 0xF0_B232;
const GREY: u32 = 0x80_848E;
const BLUE: u32 = 0x5B_8DEF;

const HOOK_MESSAGE: u32 = 1;
const HOOK_MEMBER: u32 = 2;
const HOOK_SAVE: u32 = 3;
const PAGE_ROOT: u32 = 10;
const FILTER: u32 = 11;
const CLEAR: u32 = 12;
const ROWS: u32 = 1000;

const STAFF_WORDS: [&str; 10] = [
   "admin",
   "mod",
   "moderator",
   "support",
   "staff",
   "discord",
   "official",
   "nitro",
   "security",
   "helpdesk",
];

const LINK_ENDINGS: [&str; 11] = [
   "com", "gg", "net", "org", "io", "xyz", "ru", "link", "shop", "site", "app",
];

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Joiner {
   guild:    u64,
   server:   String,
   user:     u64,
   name:     String,
   username: String,
   avatar:   String,
   at:       u64,
   flags:    Vec<String>,
}

#[derive(Clone)]
struct Options {
   alert:   bool,
   servers: HashSet<u64>,
}

struct Owned {
   at:     u64,
   guilds: HashSet<u64>,
}

struct Page {
   _mounted:   Mounted,
   body:       Node,
   content:    Option<Node>,
   suspicious: bool,
   shown:      Vec<u64>,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static JOINERS: RefCell<Option<Vec<Joiner>>> = const { RefCell::new(None) };
   static SEEN: RefCell<HashMap<(u64, u64), u64>> = RefCell::default();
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
   Options {
      alert:   match get("alert") {
         SettingValue::Switch(on) => on,
         _ => true,
      },
      servers: match get("servers") {
         SettingValue::Text(text) => ids_in(&text),
         _ => HashSet::new(),
      },
   }
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|options| options.get_or_insert_with(load_options).clone())
}

fn define_settings() {
   define(&[
      Spec {
         key:         "alert".to_owned(),
         title:       "Alert me about suspicious new members".to_owned(),
         description: Some(
            "Get an alert when someone joins with two or more warning signs, like a brand new \
             account and a name that pretends to be staff"
               .to_owned(),
         ),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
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
         title:       "Open new member log".to_owned(),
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
         write(Level::Warn, &format!("new-member-check: reading servers: {err}"));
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

fn text_of(user: &Value, key: &str) -> String {
   user
      .get(key)
      .and_then(|value| value.text())
      .map(|text| text.trim().to_owned())
      .unwrap_or_default()
}

fn staff_like(name: &str) -> bool {
   let lower = name.to_lowercase();
   lower
      .split(|letter: char| !letter.is_alphanumeric())
      .filter(|token| !token.is_empty())
      .any(|token| {
         STAFF_WORDS.iter().any(|word| {
            token == *word
               || (word.len() >= 5 && (token.starts_with(word) || token.ends_with(word)))
         })
      })
}

fn has_link(name: &str) -> bool {
   let lower = name.to_lowercase();
   if ["http", "www.", "discord.gg", ".gg/", "/invite", "dsc.gg"]
      .iter()
      .any(|part| lower.contains(part))
   {
      return true;
   }
   lower
      .split(|letter: char| letter.is_whitespace())
      .any(|word| {
         let mut parts = word.rsplitn(2, '.');
         let ending = parts
            .next()
            .unwrap_or("")
            .trim_end_matches(|letter: char| !letter.is_alphanumeric());
         let before = parts.next().unwrap_or("");
         !before.is_empty()
            && before.chars().last().is_some_and(char::is_alphanumeric)
            && LINK_ENDINGS.contains(&ending)
      })
}

fn flags_for(user: u64, name: &str, username: &str, avatar: &str, at: u64) -> Vec<String> {
   let mut flags = Vec::new();
   if at.saturating_sub(created_at(user)) < YOUNG_MS {
      flags.push("New account".to_owned());
   }
   if avatar.is_empty() {
      flags.push("No avatar".to_owned());
   }
   if staff_like(name) || staff_like(username) {
      flags.push("Staff-like name".to_owned());
   }
   if has_link(name) || has_link(username) {
      flags.push("Link in name".to_owned());
   }
   flags
}

fn with_joiners<R>(work: impl FnOnce(&mut Vec<Joiner>) -> R) -> R {
   JOINERS.with_borrow_mut(|joiners| {
      let list = joiners.get_or_insert_with(|| {
         storage::get(LOG_KEY)
            .and_then(|text| Vec::<Joiner>::parse(&text))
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
   let json = with_joiners(|joiners| {
      joiners.sort_by(|left, right| right.at.cmp(&left.at));
      joiners.truncate(LOG_LIMIT);
      joiners.to_json()
   });
   if let Err(err) = storage::set(LOG_KEY, &json) {
      write(Level::Warn, &format!("new-member-check: saving: {}", err.name()));
   }
}

fn picture(joiner: &Joiner) -> String {
   if joiner.avatar.is_empty() {
      format!(
         "https://cdn.discordapp.com/embed/avatars/{}.png",
         (joiner.user >> 22) % 6
      )
   } else {
      format!(
         "https://cdn.discordapp.com/avatars/{}/{}.png?size=128",
         joiner.user, joiner.avatar
      )
   }
}

async fn on_join(guild: u64, user: &Value) {
   let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if user.get("bot").and_then(|bot| bot.boolean()) == Some(true) {
      return;
   }
   let at = now();
   let fresh = SEEN.with_borrow_mut(|seen| {
      seen.retain(|_, seen_at| at.saturating_sub(*seen_at) < SEEN_MS);
      seen.insert((guild, id), at).is_none()
   });
   if !fresh || !in_scope(guild).await {
      return;
   }
   let username = text_of(user, "username");
   let display = text_of(user, "global_name");
   let name = if display.is_empty() {
      if username.is_empty() { "Someone".to_owned() } else { username.clone() }
   } else {
      display
   };
   let avatar = text_of(user, "avatar");
   let flags = flags_for(id, &name, &username, &avatar, at);
   let joiner = Joiner {
      guild,
      server: server_name(guild).await,
      user: id,
      name,
      username,
      avatar,
      at,
      flags,
   };
   if joiner.flags.len() >= 2 && options().alert {
      notify_picture(
         &format!("Suspicious new member in {}", joiner.server),
         Some(&format!(
            "{} just joined: {}",
            joiner.name,
            joiner.flags.join(", ").to_lowercase()
         )),
         false,
         &picture(&joiner),
         PictureShape::Circle,
      );
   }
   with_joiners(|joiners| {
      joiners.insert(0, joiner);
      joiners.truncate(LOG_LIMIT);
   });
   save_soon();
   refresh_page();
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
   if let Some(author) = json.get("author") {
      on_join(guild, &author).await;
   }
}

async fn on_member(json: &Value) {
   let Some(guild) = json.get("guild_id").and_then(|id| id.unsigned()) else {
      return;
   };
   if let Some(user) = json.get("user") {
      on_join(guild, &user).await;
   }
}

fn flag_color(flag: &str) -> u32 {
   match flag {
      "New account" => ORANGE,
      "No avatar" => GREY,
      "Link in name" | "Staff-like name" => RED,
      _ => BLUE,
   }
}

fn member_card(joiner: &Joiner, index: u32) -> Option<Node> {
   let suspicious = joiner.flags.len() >= 2;
   let accent = if suspicious {
      Some(RED)
   } else if joiner.flags.is_empty() {
      None
   } else {
      Some(ORANGE)
   };
   let card = kit::card(Some(&joiner.name), accent)?;
   let who = if joiner.username.is_empty() || joiner.username == joiner.name {
      format!("Joined {} {}", joiner.server, clock::ago(joiner.at))
   } else {
      format!("@{} joined {} {}", joiner.username, joiner.server, clock::ago(joiner.at))
   };
   kit::add(&card, kit::text(&who, TextStyle::Body));
   kit::add(
      &card,
      kit::text(
         &format!("Account created {}", clock::date(created_at(joiner.user))),
         TextStyle::Muted,
      ),
   );
   if !joiner.flags.is_empty() {
      let badges = kit::row(0, Space::Xs)?;
      for flag in &joiner.flags {
         kit::add(&badges, kit::badge(flag, flag_color(flag)));
      }
      card.insert(&badges, None);
   }
   let buttons = kit::row(0, Space::Sm)?;
   kit::add(&buttons, kit::button(ROWS + index, "Copy user ID", ButtonStyle::Secondary));
   card.insert(&buttons, None);
   Some(card)
}

fn filter_node(suspicious: bool) -> Option<Node> {
   let select = Select {
      entries:  [("all", "All"), ("suspicious", "Suspicious")]
         .iter()
         .map(|&(value, label)| {
            SelectEntry {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      selected: Some(if suspicious { "suspicious" } else { "all" }.to_owned()),
   };
   Node::create_segmented(FILTER, &select)
      .or_else(|_| Node::create_select(FILTER, &select))
      .ok()
}

fn content_node(page: &mut Page) -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let joiners = with_joiners(|joiners| joiners.clone());
   let today = clock::day(now());
   let of_today = joiners
      .iter()
      .filter(|joiner| clock::day(joiner.at) == today)
      .collect::<Vec<_>>();
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(
      &tiles,
      kit::stat("Joined today", &of_today.len().to_string(), Some("in watched servers"), Some(BLUE)),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Suspicious today",
         &of_today.iter().filter(|joiner| joiner.flags.len() >= 2).count().to_string(),
         Some("two or more warning signs"),
         Some(RED),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "New accounts",
         &of_today
            .iter()
            .filter(|joiner| joiner.flags.iter().any(|flag| flag == "New account"))
            .count()
            .to_string(),
         Some("younger than 7 days, today"),
         Some(ORANGE),
      ),
   );
   column.insert(&tiles, None);
   kit::add(&column, filter_node(page.suspicious));
   let shown = joiners
      .iter()
      .filter(|joiner| !page.suspicious || joiner.flags.len() >= 2)
      .take(SHOWN_LIMIT)
      .collect::<Vec<_>>();
   page.shown = shown.iter().map(|joiner| joiner.user).collect();
   if shown.is_empty() {
      let empty = if page.suspicious {
         "Nobody suspicious has joined so far."
      } else {
         "Nobody has joined a watched server yet. Servers you own are watched, and you can add \
          more in the settings. Only joins that happen while Discord is open are counted."
      };
      kit::add(&column, kit::text(empty, TextStyle::Muted));
   }
   for (index, joiner) in (0u32..).zip(&shown) {
      kit::add(&column, member_card(joiner, index));
   }
   if !joiners.is_empty() {
      let footer = kit::row(0, Space::Sm)?;
      kit::add(&footer, kit::button(CLEAR, "Clear new member log", ButtonStyle::Danger));
      column.insert(&footer, None);
   }
   Some(column)
}

fn refresh_page() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(fresh) = content_node(page) else {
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
      let mounted = open_page("New member log", &root).ok()?;
      Some(Page {
         _mounted:   mounted,
         body,
         content:    None,
         suspicious: false,
         shown:      Vec::new(),
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open the new member log"),
   }
}

async fn clear_log() {
   let picked = choose(
      Some("Clear the new member log?".to_owned()),
      Some("This deletes the list of everyone who joined.".to_owned()),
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
   with_joiners(Vec::clear);
   save_now();
   refresh_page();
   toast("New member log cleared");
}

struct NewMemberCheck;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Checks everyone who joins the servers you own or pick for warning signs like a brand new account or a name that pretends to be staff",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves the last 200 people who joined servers you own or picked on this PC, with their names and warning signs",
   enabled: false,
)]
impl Plugin for NewMemberCheck {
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
         Err(err) => {
            write(
               Level::Info,
               &format!("new-member-check: GUILD_MEMBER_ADD is not followed: {err:?}"),
            );
         },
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
         (FILTER, Event::Input(value)) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page.as_mut() {
                  page.suspicious = value == "suspicious";
               }
            });
            refresh_page();
         },
         (CLEAR, Event::Press) => clear_log().await,
         (tag, Event::Press) if tag >= ROWS => {
            let user = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .shown
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .copied()
            });
            if let Some(user) = user {
               copy(&user.to_string());
               toast("Copied user ID");
            }
         },
         _ => {},
      }
   }
}
