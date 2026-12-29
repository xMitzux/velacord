mod clock;
mod names;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen::{
      self,
      Shown,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
};

const PLUGIN: &str = "my-server-profiles";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const VIOLET: u32 = 0xFFB1_8CFF;
const BLUE: u32 = 0xFF5D_ADEC;

struct Profile {
   server:  String,
   nick:    Option<String>,
   avatar:  Option<String>,
   joined:  Option<u64>,
   roles:   usize,
   booster: bool,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<(Shown, Node)>> = const { RefCell::new(None) };
}

async fn me_names() -> (String, Option<String>) {
   let rows = names::rows(
      PLUGIN,
      "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me' LIMIT 1",
      Vec::new(),
   )
   .await;
   let me = rows
      .first()
      .and_then(|row| names::cell_text(row.first()))
      .and_then(|text| Tree::parse(&text));
   let text = |key: &str| {
      me.as_ref()
         .and_then(|me| me.field(key))
         .and_then(|value| value.as_text())
         .filter(|value| !value.is_empty())
   };
   (text("username").unwrap_or_default(), text("global_name"))
}

async fn profiles(me: u64) -> Vec<Profile> {
   let rows = names::rows(
      PLUGIN,
      "SELECT substr(m.k, 1, 20), CAST(m.v AS TEXT), json_extract(CAST(g.v AS TEXT), '$.properties.name'), \
       json_extract(CAST(g.v AS TEXT), '$.name') FROM members m JOIN guilds g ON g.k = substr(m.k, 1, 20) \
       WHERE m.k LIKE ?",
      vec![format!("%:{me:020}")],
   )
   .await;
   let mut found = rows
      .iter()
      .filter_map(|row| {
         let guild: u64 = names::cell_text(row.first())?.parse().ok()?;
         let member = Tree::parse(&names::cell_text(row.get(1))?)?;
         let server = names::cell_text(row.get(2)).or_else(|| names::cell_text(row.get(3)))?;
         let text = |key: &str| {
            member
               .field(key)
               .and_then(|value| value.as_text())
               .filter(|value| !value.is_empty())
         };
         let avatar = text("avatar").map(|hash| {
            let ext = if hash.starts_with("a_") { "gif" } else { "png" };
            format!(
               "https://cdn.discordapp.com/guilds/{guild}/users/{me}/avatars/{hash}.{ext}?size=64"
            )
         });
         Some(Profile {
            server,
            nick: text("nick"),
            avatar,
            joined: text("joined_at").and_then(|at| clock::iso_ms(&at)),
            roles: member
               .at("roles")
               .map(|roles| roles.items().len())
               .unwrap_or(0),
            booster: text("premium_since").is_some(),
         })
      })
      .collect::<Vec<_>>();
   found.sort_by(|left, right| {
      right
         .nick
         .is_some()
         .cmp(&left.nick.is_some())
         .then_with(|| left.server.to_lowercase().cmp(&right.server.to_lowercase()))
   });
   found
}

fn build(profiles: &[Profile], username: &str, global: Option<&str>) -> Option<Node> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let shown_name = global.unwrap_or(username);
   let nicknames = profiles
      .iter()
      .filter(|profile| profile.nick.is_some())
      .count();
   let avatars = profiles
      .iter()
      .filter(|profile| profile.avatar.is_some())
      .count();
   let mut distinct = profiles
      .iter()
      .filter_map(|profile| profile.nick.as_deref())
      .collect::<Vec<_>>();
   distinct.sort_unstable();
   distinct.dedup();
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Servers", &profiles.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("With a nickname", &nicknames.to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat(
         "Different names",
         &(distinct.len() + 1).to_string(),
         Some("Including your display name"),
         None,
      ),
   );
   build::add(
      &stats,
      build::stat("Own server avatar", &avatars.to_string(), None, None),
   );
   column.put(&stats, None);
   build::add(
      &column,
      build::text(
         &format!(
            "Everywhere else you show up as {shown_name} (@{username}). Check that no nickname gives away more than you want."
         ),
         Lettering::Quiet,
      ),
   );
   let card = build::card(Some("How you appear in each server"), None)?;
   for profile in profiles {
      let row = build::row(0, Gap::Small)?;
      if let Some(avatar) = &profile.avatar {
         build::add(&row, build::picture(avatar, 32, 32));
      }
      let words = build::column(0, Gap::Tiny)?;
      build::add(&words, build::text(&profile.server, Lettering::Label));
      let name = match &profile.nick {
         Some(nick) => format!("Shown as {nick}"),
         None => format!("Shown as {shown_name}"),
      };
      build::add(&words, build::text(&name, Lettering::Normal));
      let mut details = Vec::new();
      if let Some(joined) = profile.joined {
         details.push(format!("joined {}", clock::date(joined)));
      }
      details.push(wording::count(profile.roles, "role", "roles"));
      build::add(&words, build::text(&details.join(" · "), Lettering::Quiet));
      row.put(&words, None);
      if profile.nick.is_some() {
         build::add(&row, build::badge("Nickname", VIOLET));
      }
      if profile.avatar.is_some() {
         build::add(&row, build::badge("Own avatar", BLUE));
      }
      if profile.booster {
         build::add(&row, build::badge("Booster", VIOLET));
      }
      card.put(&row, None);
   }
   column.put(&card, None);
   body.put(&column, None);
   root.put(&body, None);
   Some(root)
}

async fn show() {
   let Some(me) = app::me() else {
      screen::toast("Discord is still starting. Try again in a moment");
      return;
   };
   let found = profiles(me).await;
   if found.is_empty() {
      screen::toast("Your server profiles aren't loaded yet. Open a server and try again");
      return;
   }
   let (username, global) = me_names().await;
   PAGE.set(None);
   let Some(root) = build(&found, &username, global.as_deref()) else {
      screen::toast("Your server profiles could not be shown");
      return;
   };
   match screen::open_page("Your server profiles", &root) {
      Ok(mounted) => PAGE.set(Some((mounted, root))),
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("Your server profiles could not be shown");
      },
   }
}

struct MyServerProfiles;

#[velacord_sdk::plugin(
   description: "Adds a /myprofiles command that shows the nickname, avatar and roles you have in each server, so you see how you appear everywhere",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for MyServerProfiles {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "myprofiles",
         "See how you appear in each of your servers",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /myprofiles command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      show().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         PAGE.set(None);
      }
   }
}
