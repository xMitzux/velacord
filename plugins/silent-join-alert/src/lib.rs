use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashSet,
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Note,
   },
};

const OWN_JOIN_MS: u64 = 120_000;
const RECENT_JOIN_MS: u64 = 15 * 60_000;
const SETTLE_MS: u32 = 5_000;
const KNOWN_LIMIT: usize = 2_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   GuildCreate,
   GuildDelete,
   Invite,
   Member,
   Create,
   Check,
}

#[derive(Default)]
struct State {
   me:       Option<u64>,
   loaded:   bool,
   known:    HashSet<u64>,
   pending:  Vec<String>,
   hooks:    Vec<Listener>,
   watchers: Vec<rest::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static LAST_JOIN: Flag<u64> = const { Flag::new(0) };
}

fn snowflake(value: &Tree) -> Option<u64> {
   match value.sort() {
      Kind::Text => value.as_text()?.trim().parse().ok(),
      _ => value.as_id(),
   }
   .filter(|id| *id != 0)
}

fn key_id(cell: &Cell) -> Option<u64> {
   let text = match cell {
      Cell::Text(text) => text.clone(),
      Cell::Whole(number) => number.to_string(),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok()?,
      Cell::Number(_) | Cell::Nothing => return None,
   };
   text
      .rsplit(':')
      .next()?
      .trim()
      .parse()
      .ok()
      .filter(|id| *id != 0)
}

fn field(guild: &Tree, key: &str) -> Option<Tree> {
   guild
      .at("properties")
      .and_then(|properties| properties.field(key))
      .or_else(|| guild.field(key))
}

fn digits(bytes: &[u8]) -> Option<u64> {
   std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: u64, month: u64, day: u64) -> Option<u64> {
   let year = i64::try_from(year).ok()?;
   let before = usize::try_from(month.checked_sub(1)?).ok()?;
   let first = new_year(year) + month_lengths(year).iter().take(before).sum::<i64>();
   u64::try_from(first).ok()?.checked_add(day.checked_sub(1)?)
}

fn iso_ms(text: &str) -> Option<u64> {
   let bytes = text.as_bytes();
   if bytes.len() < 19
      || bytes[4] != b'-'
      || bytes[7] != b'-'
      || bytes[13] != b':'
      || bytes[16] != b':'
   {
      return None;
   }
   let days = days_from_civil(
      digits(&bytes[0..4])?,
      digits(&bytes[5..7])?,
      digits(&bytes[8..10])?,
   )?;
   let seconds =
      digits(&bytes[11..13])? * 3_600 + digits(&bytes[14..16])? * 60 + digits(&bytes[17..19])?;
   Some((days * 86_400 + seconds) * 1_000)
}

async fn learn_known() {
   match past::ask("SELECT k FROM guilds".to_owned(), Vec::new()).await {
      Ok(rows) => {
         let ids = rows
            .rows
            .iter()
            .filter_map(|row| row.first().and_then(key_id))
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| {
            state.known.extend(ids);
            state.loaded = true;
         });
      },
      Err(err) => app::warn(&format!("could not read servers: {err}")),
   }
}

fn joined_here_recently(at: u64) -> bool {
   let last = LAST_JOIN.get();
   last != 0 && at.saturating_sub(last) <= OWN_JOIN_MS
}

fn is_join(tag: Hook, path: &str) -> bool {
   let path = path.split('?').next().unwrap_or(path);
   match tag {
      Hook::Invite => true,
      Hook::Member => path.ends_with("/members/@me"),
      Hook::Create => {
         path == "/guilds"
            || path.starts_with("/guilds/templates/")
            || (path.starts_with("/guilds/") && path.ends_with("/join"))
      },
      _ => false,
   }
}

async fn check() {
   app::sleep(SETTLE_MS).await;
   let found = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
   if found.is_empty() || joined_here_recently(app::clock()) {
      return;
   }
   for name in found {
      screen::notify(
         &Note::new(
            &format!("You were added to {name}"),
            "You joined this server, but not from this device in the last two minutes. If you did \
             not join it on another device, an app with access to your account may have added you. \
             Check Authorized Apps in Settings.",
         )
         .stay(),
      );
   }
}

fn route(method: Method, prefix: &str, suffix: Option<&str>) -> Route {
   Route::to(Target::under(prefix, suffix)).only(method)
}

struct SilentJoinAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Warns you when you show up in a new server that you did not join from this device",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentJoinAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::GuildDelete, Event::GuildDelete),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      let watchers = vec![
         rest::follow(Hook::Invite, &route(Method::Post, "/invites/", None)),
         rest::follow(
            Hook::Member,
            &route(Method::Put, "/guilds/", Some("/members/@me")),
         ),
         rest::follow(Hook::Create, &route(Method::Post, "/guilds", None)),
      ];
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
         state.hooks = hooks;
         state.watchers = watchers;
      });
      app::later(Hook::Load, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => learn_known().await,
         Hook::Check => check().await,
         _ => {},
      }
   }

   async fn answered(tag: Hook, request: Request, _status: u16, _body: &Tree) {
      if is_join(tag, &request.path) {
         LAST_JOIN.set(app::clock());
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let Some(guild) = json
         .at("id")
         .as_ref()
         .and_then(snowflake)
         .or_else(|| payload.guild())
      else {
         return;
      };
      match tag {
         Hook::GuildCreate => {
            let flag = |key: &str| json.field(key).and_then(|value| value.as_truth()) == Some(true);
            if flag("unavailable") || flag("lurker") {
               return;
            }
            let (loaded, fresh, me) = STATE.with_borrow_mut(|state| {
               let fresh = state.known.len() < KNOWN_LIMIT && state.known.insert(guild);
               (state.loaded, fresh, state.me)
            });
            if !loaded || !fresh {
               return;
            }
            let owner = field(&json, "owner_id").as_ref().and_then(snowflake);
            if owner.is_some() && owner == me {
               return;
            }
            let at = app::clock();
            let recent = json
               .text("joined_at")
               .and_then(|joined| iso_ms(&joined))
               .is_some_and(|joined| at.abs_diff(joined) <= RECENT_JOIN_MS);
            if !recent {
               return;
            }
            let name = field(&json, "name")
               .and_then(|name| name.as_text())
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "a new server".to_owned());
            STATE.with_borrow_mut(|state| state.pending.push(name));
            app::later(Hook::Check, guild);
         },
         Hook::GuildDelete => {
            if json.truth("unavailable") == Some(true) {
               return;
            }
            STATE.with_borrow_mut(|state| state.known.remove(&guild));
         },
         _ => {},
      }
   }
}
