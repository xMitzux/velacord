use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashSet,
};

use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      observe,
   },
   entities::Body,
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
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::notify,
};
use velacord_sdk::Event;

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
   hooks:    Vec<Subscription>,
   watchers: Vec<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static LAST_JOIN: Flag<u64> = const { Flag::new(0) };
}

fn snowflake(value: &Value) -> Option<u64> {
   match value.kind() {
      Kind::Text => value.text()?.trim().parse().ok(),
      _ => value.unsigned(),
   }
   .filter(|id| *id != 0)
}

fn key_id(cell: &Cell) -> Option<u64> {
   let text = match cell {
      Cell::Text(text) => text.clone(),
      Cell::Integer(number) => number.to_string(),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok()?,
      Cell::Real(_) | Cell::Null => return None,
   };
   text.rsplit(':').next()?.trim().parse().ok().filter(|id| *id != 0)
}

fn field(guild: &Value, key: &str) -> Option<Value> {
   guild
      .get("properties")
      .and_then(|properties| properties.get(key))
      .or_else(|| guild.get(key))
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
   if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[13] != b':' || bytes[16] != b':' {
      return None;
   }
   let days = days_from_civil(digits(&bytes[0..4])?, digits(&bytes[5..7])?, digits(&bytes[8..10])?)?;
   let seconds = digits(&bytes[11..13])? * 3_600 + digits(&bytes[14..16])? * 60 + digits(&bytes[17..19])?;
   Some((days * 86_400 + seconds) * 1_000)
}

async fn learn_known() {
   match sql("SELECT k FROM guilds".to_owned(), Vec::new()).await {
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
      Err(err) => write(Level::Warn, &format!("could not read servers: {err}")),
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
   sleep(SETTLE_MS).await;
   let found = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
   if found.is_empty() || joined_here_recently(now()) {
      return;
   }
   for name in found {
      notify(
         &format!("You were added to {name}"),
         Some(
            "You joined this server, but not from this device in the last two minutes. If you did \
             not join it on another device, an app with access to your account may have added you. \
             Check Authorized Apps in Settings.",
         ),
         true,
      );
   }
}

fn route(method: Method, prefix: &str, suffix: Option<&str>) -> Route {
   Route {
      method:   Some(method),
      endpoint: Endpoint::Path(Pattern {
         prefix: prefix.to_owned(),
         suffix: suffix.map(str::to_owned),
      }),
   }
}

struct SilentJoinAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_read],
   description: "Warns you when you show up in a new server that you did not join from this device",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentJoinAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::GuildCreate, Event::GuildCreate), (Hook::GuildDelete, Event::GuildDelete)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      let watchers = vec![
         observe(Hook::Invite.into(), &route(Method::Post, "/invites/", None)),
         observe(Hook::Member.into(), &route(Method::Put, "/guilds/", Some("/members/@me"))),
         observe(Hook::Create.into(), &route(Method::Post, "/guilds", None)),
      ];
      STATE.with_borrow_mut(|state| {
         state.me = current_user();
         state.hooks = hooks;
         state.watchers = watchers;
      });
      defer(Hook::Load.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => learn_known().await,
         Hook::Check => check().await,
         _ => {},
      }
   }

   async fn discord_response(tag: Hook, request: Request, _status: u16, _body: &Body) {
      if is_join(tag, &request.path) {
         LAST_JOIN.set(now());
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      let Some(guild) = json.get("id").as_ref().and_then(snowflake).or_else(|| payload.guild()) else {
         return;
      };
      match tag {
         Hook::GuildCreate => {
            let flag = |key: &str| json.get(key).and_then(|value| value.boolean()) == Some(true);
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
            let at = now();
            let recent = json
               .get("joined_at")
               .and_then(|joined| joined.text())
               .and_then(|joined| iso_ms(&joined))
               .is_some_and(|joined| at.abs_diff(joined) <= RECENT_JOIN_MS);
            if !recent {
               return;
            }
            let name = field(&json, "name")
               .and_then(|name| name.text())
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "a new server".to_owned());
            STATE.with_borrow_mut(|state| state.pending.push(name));
            defer(Hook::Check.into(), guild);
         },
         Hook::GuildDelete => {
            if json.get("unavailable").and_then(|value| value.boolean()) == Some(true) {
               return;
            }
            STATE.with_borrow_mut(|state| state.known.remove(&guild));
         },
         _ => {},
      }
   }
}
