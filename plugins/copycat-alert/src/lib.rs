use velacord_sdk::{
   ToJson as _,
   clock,
   commands::Slash,
   names,
   past,
};
mod fold;

use velacord_sdk::{
   Tree,
   app,
   commands,
   commands::Call,
   data,
   events,
   events::{
      Event,
      Heard,
   },
   screen,
   screen::Note,
   store,
};

const FOUND: &str = "found";
const RESCAN_MS: u32 = 1_800_000;
const SHORTEST: usize = 4;
const ONE_DAY: u64 = 86_400_000;
const MOST_KEPT: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Members,
   Me,
   Scan,
   List,
}

velacord_sdk::options! {
   strictness = one_of Strictness {
      *Strict "Name and user name both look like mine",
      Loose "Display name alone looks like mine",
   },
      "When to warn",
      "Strict only warns when their user name also copies yours, which almost never happens by chance";

   notify = switch(on),
      "Notify me",
      "Send a notification when a new copycat shows up. They are always listed with /copycats";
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
   mine:  Mine,
   found: Vec<Copycat>,
}

velacord_sdk::memory! {
   STATE: State;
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
   let me = names::profile(me).await.unwrap_or_default();
   let folded = |name: Option<String>| name.map(|name| fold::fold(&name));
   let username = folded(me.username).unwrap_or_default();
   let display = folded(me.global_name).unwrap_or_else(|| username.clone());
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
   app::clock().saturating_sub(clock::made(user)) / ONE_DAY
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

async fn scan_cache() {
   load_me().await;
   let strict = Options::load().strictness == Strictness::Strict;
   let users = past::rows("SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM users", Vec::new())
   .await;
   for row in &users {
      let Some(user) = row.number::<u64>(0) else {
         continue;
      };
      let display = row.text(1);
      let username = row.text(2);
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
         match names::server(guild).await {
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
      events::watch([
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, Event::GuildMemberUpdate.name()),
         (Hook::Me, Event::UserUpdate.name()),
      ]);
      Slash::new("copycats", "List people who use a name like yours").offer(Hook::List);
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
         Hook::Messages => (json.at("author"), json.word("member/nick")),
         _ => (json.at("user"), json.word("nick")),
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
      let display = user.word("global_name");
      let username = user.word("username");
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
