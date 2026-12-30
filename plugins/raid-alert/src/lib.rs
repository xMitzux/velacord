use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Hold,
   Spot,
   ToJson as _,
   Tree,
   app,
   build,
   clock,
   events,
   events::{
      Heard,
      Only,
   },
   names,
   options,
   options::{
      Control,
      IdKind,
      IdRow,
      OptionRow,
   },
   past,
   screen,
   screen::{
      Note,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const WAVES_KEY: &str = "waves";
const WAVE_LIMIT: usize = 20;
const NAME_LIMIT: usize = 12;
const REST_BETWEEN: u64 = 15 * 60_000;
const YOUNG_MS: u64 = 7 * 86_400_000;
const LIVE_MS: u64 = 120_000;
const OWNER_REFRESH_MS: u64 = 600_000;
const SAVE_DELAY_MS: u32 = 3000;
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
   _mounted: Shown,
   body:     Node,
   content:  Option<Node>,
}

velacord_sdk::memory! {
   OPTIONS: Option<Options>;
   WAVES: Option<Vec<Wave>>;
   WATCH: Watch;
   OWNED: Option<Owned>;
   SAVING: Cell<bool>;
   PAGE: Option<Page>;
}

fn ids_in(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn load_options() -> Options {
   let threshold = match options::read("threshold") {
      options::Value::Number(value) if value.is_finite() => {
         value.round().clamp(3.0, 500.0) as usize
      },
      _ => 10,
   };
   let minutes = match options::read("window") {
      options::Value::Text(text) => text.parse::<u64>().unwrap_or(2),
      _ => 2,
   };
   let servers = match options::read("servers") {
      options::Value::Text(text) => ids_in(&text),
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

fn set_up_settings() {
   options::show(&[
      OptionRow::of(
         [
            "threshold",
            "Joins that count as a raid",
            "How many people have to join within the time below before you get an alert",
         ],
         Control::Number(10.0),
      ),
      OptionRow::one_of(
         ["window", "Within", "The time those joins have to happen in"],
         "2",
         &[["1", "1 minute"], ["2", "2 minutes"], ["5", "5 minutes"]],
      ),
      OptionRow::line(
         [
            "servers",
            "Also watch these servers",
            "Servers you own are always watched. Add servers you moderate here",
         ],
         "",
      ),
      OptionRow::button(["openLog", "Open raid log", ""]),
   ]);
   options::show_ids(&[IdRow {
      key:  "servers".to_owned(),
      kind: IdKind::Servers,
   }]);
}

async fn owned_guilds() -> HashSet<u64> {
   let fresh = OWNED.with_borrow(|owned| {
      owned
         .as_ref()
         .filter(|owned| app::clock().saturating_sub(owned.at) < OWNER_REFRESH_MS)
         .map(|owned| owned.guilds.clone())
   });
   if let Some(guilds) = fresh {
      return guilds;
   }
   let Some(me) = app::me() else {
      return HashSet::new();
   };
   let rows = match past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.owner_id') FROM guilds"
         .to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows.rows,
      Err(err) => {
         app::warn(&format!("raid-alert: reading servers: {err}"));
         Vec::new()
      },
   };
   let guilds = rows
      .iter()
      .filter(|row| row.id(1).or_else(|| row.id(2)) == Some(me))
      .filter_map(|row| row.id(0))
      .collect::<HashSet<_>>();
   OWNED.set(Some(Owned {
      at:     app::clock(),
      guilds: guilds.clone(),
   }));
   guilds
}

async fn in_scope(guild: u64) -> bool {
   options().servers.contains(&guild) || owned_guilds().await.contains(&guild)
}

fn shown_name(user: &Tree) -> String {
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

fn with_waves<R>(work: impl FnOnce(&mut Vec<Wave>) -> R) -> R {
   WAVES.with_borrow_mut(|waves| {
      let list =
         waves.get_or_insert_with(|| store::load::<Vec<Wave>>(WAVES_KEY).unwrap_or_default());
      work(list)
   })
}

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_waves(|waves| {
      waves.sort_by(|left, right| right.at.cmp(&left.at));
      waves.truncate(WAVE_LIMIT);
      waves.to_json()
   });
   if let Err(err) = store::write(WAVES_KEY, &json) {
      app::warn(&format!("raid-alert: saving: {}", err.name()));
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
   let at = app::clock();
   let young = at.saturating_sub(clock::made(user)) < YOUNG_MS;
   let outcome = WATCH.with_borrow_mut(|watch| {
      watch
         .seen
         .retain(|_, seen_at| at.saturating_sub(*seen_at) < REST_BETWEEN);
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
      watch.cooldown.insert(guild, at + REST_BETWEEN);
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
            if let Some(wave) = waves
               .iter_mut()
               .find(|wave| wave.guild == guild && at.saturating_sub(wave.at) < REST_BETWEEN)
            {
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
         write_shortly();
         refresh_page();
      },
      Some(Outcome::Raid(mut wave)) => {
         wave.server = names::server(guild)
            .await
            .unwrap_or_else(|| "your server".to_owned());
         let body = format!(
            "{} joined in the last {}. {} of them {} accounts younger than 7 days.",
            people(wave.joins),
            if wave.window_min == 1 {
               "minute".to_owned()
            } else {
               minutes(wave.window_min)
            },
            wave.young,
            if wave.young == 1 { "has" } else { "have" }
         );
         screen::notify(&Note::new(&format!("Possible raid on {}", wave.server), &body).stay());
         with_waves(|waves| waves.insert(0, wave));
         write_shortly();
         refresh_page();
      },
      _ => {},
   }
}

async fn on_message(json: &Tree) {
   if json.whole("type") != Some(7) {
      return;
   }
   let Some(guild) = json.guild() else {
      return;
   };
   let Some(id) = json.id("id") else {
      return;
   };
   if app::clock().saturating_sub(clock::made(id)) > LIVE_MS {
      return;
   }
   let Some(author) = json.at("author") else {
      return;
   };
   let Some(user) = author.id("id") else {
      return;
   };
   on_join(guild, user, shown_name(&author)).await;
}

async fn on_member(json: &Tree) {
   if let (Some(guild), Some(user), Some(id)) = (json.guild(), json.at("user"), json.id("user/id"))
   {
      on_join(guild, id, shown_name(&user)).await;
   }
}

fn wave_card(wave: &Wave) -> Option<Node> {
   let accent = if wave.young * 2 >= wave.joins {
      RED
   } else {
      ORANGE
   };
   let card = build::card(Some(&wave.server), Some(accent))?;
   build::add(
      &card,
      build::text(&clock::short_recent(wave.at), Lettering::Label),
   );
   build::add(
      &card,
      build::text(
         &format!(
            "{} joined within {} \u{b7} {} younger than 7 days \u{b7} last join {}",
            people(wave.joins),
            minutes(wave.window_min),
            if wave.young == 1 {
               "1 account".to_owned()
            } else {
               format!("{} accounts", wave.young)
            },
            clock::time(wave.last_at)
         ),
         Lettering::Normal,
      ),
   );
   if !wave.names.is_empty() {
      let more = wave.joins.saturating_sub(wave.names.len() as u64);
      let mut list = wave.names.join(", ");
      if more > 0 {
         list.push_str(&format!(" and {more} more"));
      }
      build::add(
         &card,
         build::text(&format!("Who joined: {list}"), Lettering::Quiet),
      );
   }
   Some(card)
}

fn content_node() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   build::add(
      &column,
      build::text(
         "Waves of joins in servers you own and servers you picked in the settings. Only joins \
          that happen while Discord is open are counted.",
         Lettering::Quiet,
      ),
   );
   let waves = with_waves(|waves| waves.clone());
   if waves.is_empty() {
      build::add(&column, build::text("No raids so far.", Lettering::Normal));
      return Some(column);
   }
   for wave in &waves {
      build::add(&column, wave_card(wave));
   }
   let footer = build::row(0, Gap::Small)?;
   build::add(
      &footer,
      build::button(CLEAR, "Clear raid log", ButtonLook::Danger),
   );
   column.put(&footer, None);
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
         page.body.take(&old);
      }
      page.body.put(&fresh, None);
      page.content = Some(fresh);
   });
}

fn open_log() {
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_page("Raid log", &root).ok()?;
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
      None => screen::toast("Couldn't open the raid log"),
   }
}

async fn clear_log() {
   let picked = screen::ask(
      Some("Clear the raid log?".to_owned()),
      Some("This deletes every logged wave of joins.".to_owned()),
      screen::risky_or_cancel("Clear"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("All of it is still there");
      return;
   }
   with_waves(Vec::clear);
   save_now();
   refresh_page();
   screen::toast("Raid log cleared");
}

struct RaidAlert;

#[velacord_sdk::plugin(
   description: "Alerts you when a lot of people join one of your servers within a few minutes, which often means a raid",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves the last 20 waves of joins on this PC, with up to 12 names each",
   enabled: true,
)]
impl Plugin for RaidAlert {
   async fn start() -> Result<(), String> {
      set_up_settings();
      OPTIONS.set(Some(load_options()));
      let all = Only::ALL;
      events::listen(HOOK_MESSAGE, events::Event::MessageCreate, all).hold()?;
      events::listen(HOOK_MEMBER, "GUILD_MEMBER_ADD", all)
         .offer("GUILD_MEMBER_ADD is not followed");
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      match tag {
         HOOK_MESSAGE => on_message(&json).await,
         HOOK_MEMBER => on_member(&json).await,
         _ => {},
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      OPTIONS.set(Some(load_options()));
   }

   async fn pressed(key: String) {
      if key == "openLog" {
         open_log();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (CLEAR, Touch::Pressed) => clear_log().await,
         _ => {},
      }
   }
}
