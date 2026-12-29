use velacord_sdk::{
   ToJson as _,
   build,
};
mod cache;
mod clock;
mod opts;
mod page;
mod voice;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashSet,
};

use velacord_sdk::{
   Icon,
   Spot,
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   options,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Progress,
      Touch,
   },
};

const HOOK_VOICE: u32 = 1;
const HOOK_SAMPLE: u32 = 2;
const MENU_SERVER: u32 = 3;
const PAGE_ROOT: u32 = 10;
const FORGET: u32 = 11;
const KEY: &str = "hours";
const SAMPLE_MS: u32 = 10 * 60_000;
const SERVER_LIMIT: usize = 60;
const SLOTS: usize = 168;
const WEEKDAYS: [&str; 7] = [
   "Monday",
   "Tuesday",
   "Wednesday",
   "Thursday",
   "Friday",
   "Saturday",
   "Sunday",
];
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Server {
   guild:   u64,
   since:   u64,
   last:    u64,
   people:  Vec<u32>,
   samples: Vec<u32>,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   menus:   Vec<Entry>,
   known:   HashSet<u64>,
   showing: Option<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SERVERS: RefCell<Option<Vec<Server>>> = const { RefCell::new(None) };
   static STARTED: Flag<bool> = const { Flag::new(false) };
}

fn with_servers<R>(work: impl FnOnce(&mut Vec<Server>) -> R) -> R {
   SERVERS.with_borrow_mut(|servers| {
      let list = servers.get_or_insert_with(|| store::load::<Vec<Server>>(KEY).unwrap_or_default());
      work(list)
   })
}

fn save() {
   let json = with_servers(|servers| {
      servers.sort_by_key(|server| std::cmp::Reverse(server.last));
      servers.truncate(SERVER_LIMIT);
      servers.to_json()
   });
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving voice rush hours: {}", err.name()));
   }
}

fn slot(at: u64) -> usize {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0) + offset;
   let day = local.div_euclid(86_400_000);
   let weekday = (day + 3).rem_euclid(7);
   let hour = local.rem_euclid(86_400_000) / 3_600_000;
   usize::try_from(weekday * 24 + hour).unwrap_or(0)
}

fn sample() {
   let at = app::clock();
   let index = slot(at);
   let known = STATE.with_borrow(|state| state.known.iter().copied().collect::<Vec<_>>());
   if known.is_empty() {
      return;
   }
   with_servers(|servers| {
      for guild in known {
         let count = u32::try_from(voice::count_in_guild(guild)).unwrap_or(u32::MAX);
         let found = match servers.iter().position(|server| server.guild == guild) {
            Some(found) => found,
            None => {
               servers.push(Server {
                  guild,
                  since: at,
                  last: at,
                  people: vec![0; SLOTS],
                  samples: vec![0; SLOTS],
               });
               servers.len() - 1
            },
         };
         let server = &mut servers[found];
         if server.people.len() != SLOTS || server.samples.len() != SLOTS {
            server.people = vec![0; SLOTS];
            server.samples = vec![0; SLOTS];
         }
         server.people[index] = server.people[index].saturating_add(count);
         server.samples[index] = server.samples[index].saturating_add(1);
         if count > 0 {
            server.last = at;
         }
      }
   });
   save();
}

fn average(people: u32, samples: u32) -> f32 {
   if samples == 0 {
      0.0
   } else {
      people as f32 / samples as f32
   }
}

fn add_bar(card: &Node, label: &str, value: f32, top: f32) {
   build::add(card, build::text(label, Lettering::Normal));
   let progress = Progress {
      done:  if top > 0.0 {
         (value / top).clamp(0.0, 1.0)
      } else {
         0.0
      },
      label: label.to_owned(),
   };
   build::add(card, Node::new(0, &Part::Progress(progress)).ok());
}

fn people_words(value: f32) -> String {
   format!("{value:.1} people")
}

fn build(guild: u64, name: &str) -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let server =
      with_servers(|servers| servers.iter().find(|server| server.guild == guild).cloned());
   let Some(server) = server.filter(|server| server.samples.iter().sum::<u32>() >= 6) else {
      build::add(
         &column,
         build::text(
            &format!(
               "Still learning when people hang out in voice in {name}. Leave Discord open for a while and check back later."
            ),
            Lettering::Quiet,
         ),
      );
      return Some(column);
   };
   let slots = (0..SLOTS)
      .map(|index| average(server.people[index], server.samples[index]))
      .collect::<Vec<_>>();
   let hours = (0..24)
      .map(|hour| {
         let (people, samples) = (0..7).fold((0u32, 0u32), |(people, samples), day| {
            (
               people + server.people[day * 24 + hour],
               samples + server.samples[day * 24 + hour],
            )
         });
         average(people, samples)
      })
      .collect::<Vec<_>>();
   let days = (0..7)
      .map(|day| {
         let (people, samples) = (0..24).fold((0u32, 0u32), |(people, samples), hour| {
            (
               people + server.people[day * 24 + hour],
               samples + server.samples[day * 24 + hour],
            )
         });
         average(people, samples)
      })
      .collect::<Vec<_>>();
   let busiest = (0..SLOTS)
      .filter(|index| server.samples[*index] > 0)
      .max_by(|left, right| slots[*left].total_cmp(&slots[*right]));
   let tiles = build::row(0, Gap::Small)?;
   match busiest {
      Some(index) if slots[index] > 0.0 => {
         build::add(
            &tiles,
            build::stat(
               "Busiest time",
               &format!("{} {:02}:00", WEEKDAYS[index / 24], index % 24),
               Some(&people_words(slots[index])),
               Some(VIOLET),
            ),
         );
      },
      _ => {
         build::add(
            &tiles,
            build::stat(
               "Busiest time",
               "\u{2014}",
               Some("nobody seen in voice yet"),
               Some(VIOLET),
            ),
         )
      },
   }
   let best_hour = (0..24)
      .max_by(|left, right| hours[*left].total_cmp(&hours[*right]))
      .unwrap_or(0);
   build::add(
      &tiles,
      build::stat(
         "Best hour on any day",
         &format!("{best_hour:02}:00"),
         Some(&people_words(hours[best_hour])),
         Some(GREEN),
      ),
   );
   let best_day = (0..7)
      .max_by(|left, right| days[*left].total_cmp(&days[*right]))
      .unwrap_or(0);
   build::add(
      &tiles,
      build::stat(
         "Best day",
         WEEKDAYS[best_day],
         Some(&people_words(days[best_day])),
         Some(BLUE),
      ),
   );
   column.put(&tiles, None);
   let top_hour = hours.iter().copied().fold(0.0f32, f32::max);
   let card = build::card(Some("By hour, on average"), Some(GREEN))?;
   for (hour, value) in hours.iter().enumerate() {
      add_bar(
         &card,
         &format!("{hour:02}:00 \u{b7} {}", people_words(*value)),
         *value,
         top_hour,
      );
   }
   column.put(&card, None);
   let top_day = days.iter().copied().fold(0.0f32, f32::max);
   let card = build::card(Some("By weekday, on average"), Some(BLUE))?;
   for (day, value) in days.iter().enumerate() {
      add_bar(
         &card,
         &format!("{} \u{b7} {}", WEEKDAYS[day], people_words(*value)),
         *value,
         top_day,
      );
   }
   column.put(&card, None);
   build::add(
      &column,
      build::text(
         &format!(
            "Counted every 10 minutes while your Discord is open, since {}. Times are in your time zone.",
            clock::date(server.since)
         ),
         Lettering::Quiet,
      ),
   );
   build::add(
      &column,
      build::button(FORGET, "Forget this server", ButtonLook::Danger),
   );
   Some(column)
}

async fn open(guild: u64) {
   let name = cache::server_name(guild)
      .await
      .unwrap_or_else(|| "this server".to_owned());
   STATE.with_borrow_mut(|state| state.showing = Some(guild));
   if page::open(&format!("Voice rush hours \u{b7} {name}"), PAGE_ROOT) {
      page::fill(build(guild, &name));
   }
}

async fn forget() {
   let Some(guild) = STATE.with_borrow(|state| state.showing) else {
      return;
   };
   let picked = screen::ask(
      Some("Forget this server?".to_owned()),
      Some("This deletes the voice hours counted for this server.".to_owned()),
      screen::risky_or_cancel("Forget"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   with_servers(|servers| servers.retain(|server| server.guild != guild));
   save();
   screen::toast("Voice hours for this server deleted");
   let name = cache::server_name(guild)
      .await
      .unwrap_or_else(|| "this server".to_owned());
   page::fill(build(guild, &name));
}

struct VoiceRushHours;

#[velacord_sdk::plugin(
   description: "Adds a Voice rush hours row to the server menu that shows at which hours and weekdays people usually hang out in voice there",
   warning: "Saves how many people are in voice in your servers at each hour, on this PC. No names are saved",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceRushHours {
   async fn start() -> Result<(), String> {
      options::show(&[opts::button(
         "wipe",
         "Delete all voice hours",
         "Deletes what was counted for every server",
      )]);
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match events::listen(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      let menu = menus::add(MENU_SERVER, On::Guild, &Row {
         face:       Choice {
            label:  "Voice rush hours".to_owned(),
            icon:   Some(Icon::Named("Headphones".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })
      .inspect_err(|err| app::note(&format!("no server menu row: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menu.into_iter().collect();
      });
      if !STARTED.replace(true) {
         app::later(HOOK_SAMPLE, 0);
      }
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let changes = voice::handle(&payload.name.clone(), payload);
      let guilds = changes
         .iter()
         .flat_map(|change| [change.before, change.after])
         .flatten()
         .filter_map(|state| state.guild)
         .collect::<HashSet<_>>();
      if !guilds.is_empty() {
         STATE.with_borrow_mut(|state| state.known.extend(guilds));
      }
      if payload.name.clone() == "GUILD_DELETE"
         && let Some(guild) = cache::id(payload, "id")
      {
         STATE.with_borrow_mut(|state| state.known.remove(&guild));
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAMPLE {
         loop {
            app::sleep(SAMPLE_MS).await;
            sample();
         }
      }
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open(id).await;
   }

   async fn pressed(key: String) {
      if key == "wipe" {
         with_servers(Vec::clear);
         save();
         screen::toast("All voice hours deleted");
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (FORGET, Touch::Pressed) => forget().await,
         _ => {},
      }
   }
}
