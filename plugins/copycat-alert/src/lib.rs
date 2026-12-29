use velacord_sdk::ToJson as _;
mod cache;
mod fold;

use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Note,
   },
   store,
};

const FOUND: &str = "found";
const RESCAN_MS: u32 = 1_800_000;
const SHORTEST: usize = 4;
const DAY_MS: u64 = 86_400_000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const MOST_KEPT: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Members,
   Me,
   Scan,
   List,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Strictness {
   #[offer(value = "strict", label = "Name and user name both look like mine")]
   Strict,
   #[offer(value = "loose", label = "Display name alone looks like mine")]
   Loose,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "strictness",
      title = "When to warn",
      about = "Strict only warns when their user name also copies yours, which almost never happens by chance",
      usual = Strictness::Strict
   )]
   strictness: Strictness,
   #[option(
      key = "notify",
      title = "Notify me",
      about = "Send a notification when a new copycat shows up. They are always listed with /copycats",
      usual = true
   )]
   notify:     bool,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Copycat {
   user:     u64,
   name:     String,
   username: String,
   seen:     String,
   at:       u64,
}

#[derive(Default)]
struct Mine {
   display:  String,
   username: String,
}

#[derive(Default)]
struct State {
   mine:    Mine,
   found:   Vec<Copycat>,
   hooks:   Vec<Listener>,
   command: Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_found() -> Vec<Copycat> {
   store::load::<Vec<Copycat>>(FOUND).unwrap_or_default()
}

fn save_found() {
   let text = STATE.with_borrow(|state| state.found.to_json());
   if let Err(err) = store::write(FOUND, &text) {
      app::warn(&format!("copycat-alert: saving: {}", err.name()));
   }
}

async fn load_me() {
   let Some(me) = app::me() else {
      return;
   };
   let row = cache::first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{me:020}")],
   )
   .await;
   let username = cache::cell_text(row.get(1))
      .map(|name| fold::fold(&name))
      .unwrap_or_default();
   let display = cache::cell_text(row.first())
      .map(|name| fold::fold(&name))
      .unwrap_or_else(|| username.clone());
   STATE.with_borrow_mut(|state| state.mine = Mine { display, username });
}

fn copies(display: Option<&str>, nick: Option<&str>, username: Option<&str>, strict: bool) -> bool {
   STATE.with_borrow(|state| {
      let mine = &state.mine;
      if mine.username.chars().count() < SHORTEST {
         return false;
      }
      let theirs = username.map(fold::fold).unwrap_or_default();
      if theirs == mine.username {
         return true;
      }
      let shown = [display, nick]
         .into_iter()
         .flatten()
         .map(fold::fold)
         .any(|name| {
            name.chars().count() >= SHORTEST && (name == mine.display || name == mine.username)
         });
      if !shown {
         return false;
      }
      if !strict {
         return true;
      }
      !theirs.is_empty()
         && (theirs.contains(&mine.username) || fold::distance(&theirs, &mine.username) <= 2)
   })
}

fn age_days(user: u64) -> u64 {
   app::clock().saturating_sub((user >> 22) + DISCORD_EPOCH) / DAY_MS
}

fn record(user: u64, name: &str, username: &str, seen: &str) {
   if Some(user) == app::me() {
      return;
   }
   let fresh = STATE.with_borrow_mut(|state| {
      if state.found.iter().any(|known| known.user == user) {
         return false;
      }
      if state.found.len() >= MOST_KEPT {
         state.found.remove(0);
      }
      state.found.push(Copycat {
         user,
         name: name.to_owned(),
         username: username.to_owned(),
         seen: seen.to_owned(),
         at: app::clock(),
      });
      true
   });
   if !fresh {
      return;
   }
   save_found();
   if Options::load().notify {
      screen::notify(&Note::new(
         "Someone copies your name",
         &format!(
            "{name} (@{username}) uses a name like yours {seen}. Their account is {} days old. Let your friends know it isn't you",
            age_days(user)
         ),
      ));
   }
}

fn text_of(json: &Tree, key: &str) -> Option<String> {
   json
      .field(key)?
      .as_text()
      .filter(|text| !text.trim().is_empty())
}

async fn scan_cache() {
   load_me().await;
   let strict = Options::load().strictness == Strictness::Strict;
   let users = cache::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM users",
      Vec::new(),
   )
   .await;
   for row in &users {
      let Some(user) = cache::cell_text(row.first()).and_then(|id| id.parse::<u64>().ok()) else {
         continue;
      };
      let display = cache::cell_text(row.get(1));
      let username = cache::cell_text(row.get(2));
      if copies(display.as_deref(), None, username.as_deref(), strict) {
         let name = display
            .clone()
            .or_else(|| username.clone())
            .unwrap_or_default();
         record(
            user,
            &name,
            &username.unwrap_or_default(),
            "in a server you share",
         );
      }
   }
}

async fn where_seen(json: &Tree) -> String {
   let guild = json
      .at("guild_id")
      .filter(|guild| guild.sort() != data::Kind::Nothing)
      .and_then(|guild| guild.as_id());
   match guild {
      Some(guild) => {
         match cache::server_name(guild).await {
            Some(server) => format!("in {server}"),
            None => "in a server you share".to_owned(),
         }
      },
      None => "in your DMs".to_owned(),
   }
}

fn listing() -> String {
   let found = STATE.with_borrow(|state| state.found.clone());
   if found.is_empty() {
      return "No copycats found yet. Velacord keeps looking while Discord is open.".to_owned();
   }
   let mut lines = vec![format!("**People who copy your name** ({})", found.len())];
   for copycat in found.iter().rev().take(25) {
      lines.push(format!(
         "<@{}> {} (@{}), seen {}, account {} days old",
         copycat.user,
         copycat.name,
         copycat.username,
         copycat.seen,
         age_days(copycat.user)
      ));
   }
   lines.join("\n")
}

struct CopycatAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Warns you when someone in a server you share uses your name, a sign they want to pass as you, and lists them with /copycats",
   warning: "Saves the names of the people it finds on this PC, up to 200",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CopycatAlert {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.found = load_found());
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, Event::GuildMemberUpdate.name()),
         (Hook::Me, Event::UserUpdate.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => app::note(&format!("copycat-alert: no {event} events: {}", err.name())),
         }
      }
      let command = match commands::add(
         Hook::List,
         "copycats",
         "List people who use a name like yours",
         None,
         &Form::Words,
      ) {
         Ok(command) => Some(command),
         Err(err) => {
            app::note(&format!("copycat-alert: no /copycats: {}", err.name()));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      app::later(Hook::Scan, 0);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      if tag == Hook::Me {
         load_me().await;
         return;
      }
      let (user, nick) = match tag {
         Hook::Messages => {
            (
               json.at("author"),
               json
                  .at("member")
                  .and_then(|member| text_of(&member, "nick")),
            )
         },
         _ => (json.at("user"), text_of(&json, "nick")),
      };
      let Some(user) = user else {
         return;
      };
      let Some(id) = user.id("id") else {
         return;
      };
      if Some(id) == app::me()
         || STATE.with_borrow(|state| state.found.iter().any(|known| known.user == id))
      {
         return;
      }
      let display = text_of(&user, "global_name");
      let username = text_of(&user, "username");
      let strict = Options::load().strictness == Strictness::Strict;
      if copies(
         display.as_deref(),
         nick.as_deref(),
         username.as_deref(),
         strict,
      ) {
         let name = nick
            .or(display)
            .or_else(|| username.clone())
            .unwrap_or_default();
         let seen = where_seen(&json).await;
         record(id, &name, &username.unwrap_or_default(), &seen);
      }
   }

   async fn later(tag: Hook, _id: u64) {
      if tag != Hook::Scan {
         return;
      }
      loop {
         scan_cache().await;
         app::sleep(RESCAN_MS).await;
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      commands::Answer::Reply(listing())
   }
}
