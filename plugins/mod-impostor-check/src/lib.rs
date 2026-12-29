mod cache;
mod fold;
mod marks;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app,
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   lists::Which,
   marks::{
      Drawing,
      Place,
   },
   screen::{
      self,
      Note,
   },
   store,
};

const RED: u32 = 0xFFF2_3F43;
const STAFF_BITS: u64 = 2 | 4 | 8 | 32 | 8192 | (1 << 28) | (1 << 40);
const REBUILD_MS: u32 = 1_800_000;
const FLAGGED: &str = "flagged";
const SHORTEST: usize = 4;
const BATCH: usize = 400;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const YOUNG_MS: u64 = 90 * 86_400_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Name,
   Messages,
   Requests,
   Relations,
   Rebuild,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "notify",
      title = "Notify me",
      about = "Send a notification the first time a fake moderator writes to you or sends a friend request",
      usual = true
   )]
   notify: bool,
   #[option(
      key = "lists",
      title = "Mark in your DM list",
      about = "Show the mark in your DM list too, not only next to their messages",
      usual = true
   )]
   lists:  bool,
}

#[derive(Clone)]
struct Staff {
   user:   u64,
   name:   String,
   login:  String,
   server: String,
}

#[derive(Default)]
struct State {
   staff:   HashMap<String, Vec<Staff>>,
   staffed: HashSet<u64>,
   friends: HashSet<u64>,
   hooks:   Vec<Listener>,
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Flag {
   user: u64,
   text: String,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn role_permissions(roles: &str) -> HashMap<u64, u64> {
   let Some(list) = Tree::parse(roles) else {
      return HashMap::new();
   };
   let items = match list.sort() {
      data::Kind::List => list.items(),
      data::Kind::Object => list.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   items
      .iter()
      .filter_map(|role| Some((role.id("id")?, role.id("permissions")?)))
      .collect()
}

fn ids(text: Option<String>) -> Vec<u64> {
   text
      .and_then(|text| Tree::parse(&text))
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

async fn build_index() {
   let guilds = cache::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.owner_id'), json_extract(CAST(v AS TEXT), '$.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.roles'), coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name')) FROM guilds",
      Vec::new(),
   )
   .await;
   let mut people: HashMap<u64, (String, Option<String>)> = HashMap::new();
   for row in &guilds {
      let Some(guild) = cache::cell_text(row.first()).and_then(|key| key.parse::<u64>().ok())
      else {
         continue;
      };
      let server = cache::cell_text(row.get(4)).unwrap_or_else(|| "a server".to_owned());
      if let Some(owner) = cache::cell_text(row.get(1))
         .or_else(|| cache::cell_text(row.get(2)))
         .and_then(|id| id.parse::<u64>().ok())
      {
         people
            .entry(owner)
            .or_insert_with(|| (server.clone(), None));
      }
      let strong = cache::cell_text(row.get(3))
         .map(|text| role_permissions(&text))
         .unwrap_or_default()
         .into_iter()
         .filter(|(role, bits)| *role != guild && bits & STAFF_BITS != 0)
         .map(|(role, _)| role)
         .collect::<HashSet<_>>();
      if strong.is_empty() {
         continue;
      }
      let members = cache::rows(
         "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.roles'), json_extract(CAST(v AS TEXT), '$.nick') \
          FROM members WHERE k LIKE ?",
         vec![format!("{guild:020}:%")],
      )
      .await;
      for member in &members {
         let Some(user) = cache::cell_text(member.first()).and_then(|id| id.parse::<u64>().ok())
         else {
            continue;
         };
         if ids(cache::cell_text(member.get(1)))
            .iter()
            .any(|role| strong.contains(role))
         {
            people
               .entry(user)
               .or_insert_with(|| (server.clone(), cache::cell_text(member.get(2))));
         }
      }
   }
   let me = app::me();
   let wanted = people
      .keys()
      .copied()
      .filter(|user| Some(*user) != me)
      .collect::<Vec<_>>();
   let mut staff: HashMap<String, Vec<Staff>> = HashMap::new();
   for chunk in wanted.chunks(BATCH) {
      let marks = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
      let rows = cache::rows(
         &format!(
            "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') \
             FROM users WHERE k IN ({marks})"
         ),
         chunk.iter().map(|user| format!("{user:020}")).collect(),
      )
      .await;
      for row in &rows {
         let Some(user) = cache::cell_text(row.first()).and_then(|id| id.parse::<u64>().ok())
         else {
            continue;
         };
         let Some((server, nick)) = people.get(&user) else {
            continue;
         };
         let display = cache::cell_text(row.get(1));
         let username = cache::cell_text(row.get(2));
         let shown = nick
            .clone()
            .or_else(|| display.clone())
            .or_else(|| username.clone())
            .unwrap_or_default();
         let login = username.as_deref().map(fold::fold).unwrap_or_default();
         for name in [nick.clone(), display, username].into_iter().flatten() {
            let key = fold::fold(&name);
            if key.chars().count() < SHORTEST {
               continue;
            }
            let entry = staff.entry(key).or_default();
            if !entry.iter().any(|known| known.user == user) {
               entry.push(Staff {
                  user,
                  name: shown.clone(),
                  login: login.clone(),
                  server: server.clone(),
               });
            }
         }
      }
   }
   let staffed = staff
      .values()
      .flatten()
      .map(|known| known.user)
      .collect::<HashSet<_>>();
   let friends = cache::friends().await.unwrap_or_default();
   STATE.with_borrow_mut(|state| {
      state.staff = staff;
      state.staffed = staffed;
      state.friends = friends;
   });
}

fn young(user: u64) -> bool {
   let created = (user >> 22) + DISCORD_EPOCH;
   app::clock().saturating_sub(created) < YOUNG_MS
}

fn close_login(theirs: &str, staff: &str) -> bool {
   !theirs.is_empty()
      && staff.chars().count() >= SHORTEST
      && theirs.chars().count() >= SHORTEST
      && (theirs == staff
         || theirs.contains(staff)
         || staff.contains(theirs)
         || fold::distance(theirs, staff) <= 2)
}

fn impersonated(user: u64, names: &[Option<String>], username: Option<&str>) -> Option<Staff> {
   let theirs = username.map(fold::fold).unwrap_or_default();
   let fresh = young(user);
   STATE.with_borrow(|state| {
      if state.friends.contains(&user) || state.staffed.contains(&user) {
         return None;
      }
      names.iter().flatten().find_map(|name| {
         let key = fold::fold(name);
         state
            .staff
            .get(&key)?
            .iter()
            .find(|known| known.user != user && (fresh || close_login(&theirs, &known.login)))
            .cloned()
      })
   })
}

fn load_flags() -> Vec<Flag> {
   store::load::<Vec<Flag>>(FLAGGED).unwrap_or_default()
}

fn save_flag(user: u64, text: &str) {
   let mut flags = load_flags();
   if flags.iter().any(|flag| flag.user == user) {
      return;
   }
   flags.push(Flag {
      user,
      text: text.to_owned(),
   });
   if let Err(err) = store::save(FLAGGED, &flags) {
      app::warn(&format!("mod-impostor-check: saving: {}", err.name()));
   }
}

fn text_of(json: &Tree, key: &str) -> Option<String> {
   json
      .field(key)?
      .as_text()
      .filter(|text| !text.trim().is_empty())
}

fn check(user: &Tree, how: &str) {
   let Some(id) = user.id("id") else {
      return;
   };
   if Some(id) == app::me() || marks::has(id) {
      return;
   }
   let display = text_of(user, "global_name");
   let username = text_of(user, "username");
   let Some(found) = impersonated(
      id,
      &[display.clone(), username.clone()],
      username.as_deref(),
   ) else {
      return;
   };
   let label = format!("not the real {}", found.name);
   marks::set(id, &label, RED);
   save_flag(id, &label);
   if Options::load().notify {
      let who = display.or(username).unwrap_or_else(|| "Someone".to_owned());
      screen::notify(&Note::new(
         "Fake moderator?",
         &format!(
            "{who} {how} with the name of {} from {}, but it is a different account. Real moderators rarely start a DM",
            found.name, found.server
         ),
      ));
   }
}

fn start_marks(options: &Options) {
   let lists = if options.lists {
      vec![Which::Chats]
   } else {
      Vec::new()
   };
   marks::start(Hook::Name.into(), Some(Place::AuthorName.name()), &lists);
   marks::set_many(
      load_flags()
         .into_iter()
         .map(|flag| (flag.user, flag.text, RED))
         .collect(),
   );
}

struct ModImpostorCheck;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Warns you when someone writes to you or sends a friend request using the name of an owner or moderator of a server you share, from a different account",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves on this PC which accounts it marked as fake moderators",
   enabled: false,
)]
impl Plugin for ModImpostorCheck {
   async fn start() -> Result<(), String> {
      start_marks(&Options::load());
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Requests, Event::RelationshipAdd.name()),
         (Hook::Relations, Event::RelationshipRemove.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "mod-impostor-check: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      app::later(Hook::Rebuild, 0);
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      marks::render(id)
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Messages => {
            if json
               .at("guild_id")
               .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
            {
               return;
            }
            if let Some(author) = json.at("author") {
               check(&author, "writes to you");
            }
         },
         Hook::Requests => {
            let id = json.id("id");
            match json.whole("type") {
               Some(1) => {
                  if let Some(id) = id {
                     STATE.with_borrow_mut(|state| state.friends.insert(id));
                     marks::remove(id);
                  }
               },
               Some(3) => {
                  if let Some(user) = json.at("user") {
                     check(&user, "sent you a friend request");
                  }
               },
               _ => {},
            }
         },
         Hook::Relations => {
            if let Some(id) = json.id("id") {
               STATE.with_borrow_mut(|state| state.friends.remove(&id));
            }
         },
         Hook::Name | Hook::Rebuild => {},
      }
   }

   async fn later(tag: Hook, _id: u64) {
      if tag != Hook::Rebuild {
         return;
      }
      loop {
         build_index().await;
         app::sleep(REBUILD_MS).await;
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      if matches!(key, OptionsKey::Lists) {
         marks::stop_lists();
         marks::stop_chat();
         start_marks(&options);
      }
   }
}
