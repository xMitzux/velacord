mod access;
mod rest;
mod shared;
use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

use crate::{
   access::{
      ADMINISTRATOR,
      Overwrite,
      Role,
      SEND_MESSAGES,
      Server,
      VIEW_CHANNEL,
      overwrites_of,
      roles_of,
   },
   rest::fetch,
   shared::{
      GREEN,
      GREY,
      LIST_CAP,
      RED,
      VIOLET,
      YELLOW,
      cell_text,
      id_list,
      more_line,
      number,
      plural,
      rows,
      server_name,
      snowflake,
      user_name,
      word,
   },
};

const MENU: u32 = 1;
const DIALOG_ROOT: u32 = 10;
const THREADS: [u64; 3] = [10, 11, 12];
const POSTABLE: [u64; 4] = [0, 5, 15, 16];
const NAMES_SHOWN: usize = 10;

struct Shown {
   _mounted: screen::Shown,
   _root:    Node,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

struct Audience {
   title:       String,
   server:      String,
   verdict:     String,
   everyone:    bool,
   postable:    bool,
   readers:     Vec<(Role, bool)>,
   shut_out:    Vec<Role>,
   total_roles: usize,
   allowed:     (Vec<String>, usize),
   blocked:     (Vec<String>, usize),
   loaded:      usize,
   loaded_read: usize,
}

async fn channel_with_rules(id: u64) -> Result<(Tree, Option<String>), String> {
   let channel = fetch(&format!("/channels/{id}"), "this channel").await?;
   if number(&channel, "type").is_some_and(|kind| THREADS.contains(&kind)) {
      let thread = word(&channel, "name");
      if let Some(parent) = snowflake(channel.at("parent_id")) {
         let parent = fetch(&format!("/channels/{parent}"), "this thread's channel").await?;
         return Ok((parent, thread));
      }
   }
   Ok((channel, None))
}

async fn names_of(people: &[u64]) -> (Vec<String>, usize) {
   let mut names = Vec::new();
   for &person in people.iter().take(NAMES_SHOWN) {
      names.push(
         user_name(person)
            .await
            .unwrap_or_else(|| format!("User {person}")),
      );
   }
   if people.len() > NAMES_SHOWN {
      names.push(more_line(people.len() - NAMES_SHOWN));
   }
   (names, people.len())
}

async fn loaded_readers(guild: u64, server: &Server, overwrites: &[Overwrite]) -> (usize, usize) {
   let found = rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?",
      vec![format!("{guild:020}:%")],
   )
   .await;
   let readers = found
      .iter()
      .filter(|row| {
         let user = cell_text(row.first()).and_then(|key| {
            key.split_once(':')
               .and_then(|(_, user)| user.parse::<u64>().ok())
         });
         let roles = cell_text(row.get(1))
            .map(|text| id_list(&text))
            .unwrap_or_default();
         server.allowed(user, &roles, overwrites) & VIEW_CHANNEL != 0
      })
      .count();
   (found.len(), readers)
}

async fn audience(id: u64) -> Result<Audience, String> {
   let (channel, thread) = channel_with_rules(id).await?;
   let Some(guild) = snowflake(channel.at("guild_id")) else {
      return Err("This chat isn't in a server, so only its members can see it".to_owned());
   };
   let info = fetch(&format!("/guilds/{guild}"), "this server's roles").await?;
   let mut roles = roles_of(&info);
   roles.sort_by_key(|role| (std::cmp::Reverse(role.position), role.id));
   let server = Server::new(guild, snowflake(info.at("owner_id")), &roles);
   let overwrites = overwrites_of(&channel);
   let postable = number(&channel, "type").is_some_and(|kind| POSTABLE.contains(&kind));
   let everyone = server.allowed(None, &[], &overwrites) & VIEW_CHANNEL != 0;
   let mut readers = Vec::new();
   let mut shut_out = Vec::new();
   for role in roles.iter().filter(|role| role.id != guild) {
      let granted = server.allowed(None, &[role.id], &overwrites);
      if granted & VIEW_CHANNEL != 0 {
         readers.push((role.clone(), granted & SEND_MESSAGES != 0));
      } else {
         shut_out.push(role.clone());
      }
   }
   let personal = |wanted: fn(&Overwrite) -> bool| {
      overwrites
         .iter()
         .filter(|entry| entry.member && wanted(entry))
         .map(|entry| entry.id)
         .collect::<Vec<_>>()
   };
   let allowed_people = personal(|entry| entry.allow & VIEW_CHANNEL != 0);
   let blocked_people = personal(|entry| entry.deny & VIEW_CHANNEL != 0);
   let (loaded, loaded_read) = loaded_readers(guild, &server, &overwrites).await;
   let name = word(&channel, "name").unwrap_or_else(|| "this channel".to_owned());
   let title = match thread {
      Some(thread) => format!("{thread} in #{name}"),
      None => format!("#{name}"),
   };
   let verdict = if everyone {
      "Everyone in the server can read this channel".to_owned()
   } else if readers.is_empty() {
      "Only admins, the owner and people added by name can read this channel".to_owned()
   } else {
      format!(
         "Only {} can read this channel",
         plural(readers.len(), "role", "roles")
      )
   };
   let server = match word(&info, "name") {
      Some(name) => name,
      None => server_name(guild).await.unwrap_or_default(),
   };
   Ok(Audience {
      title,
      server,
      verdict,
      everyone,
      postable,
      readers,
      shut_out,
      total_roles: roles.len().saturating_sub(1),
      allowed: names_of(&allowed_people).await,
      blocked: names_of(&blocked_people).await,
      loaded,
      loaded_read,
   })
}

fn role_line(role: &Role, can_post: Option<bool>) -> Option<Node> {
   let line = build::row(0, Gap::Tiny)?;
   if role.color == 0 {
      build::add(&line, build::text(&role.name, Lettering::Label));
   } else {
      build::add(
         &line,
         build::colored(&role.name, Lettering::Label, role.color),
      );
   }
   if role.permissions & ADMINISTRATOR != 0 {
      build::add(&line, build::badge("Admin", YELLOW));
   }
   if role.managed {
      build::add(&line, build::badge("Bot or integration", GREY));
   }
   if can_post == Some(false) {
      build::add(&line, build::badge("Read only", GREY));
   }
   Some(line)
}

fn people_line(label: &str, (names, total): &(Vec<String>, usize), color: u32) -> Option<Node> {
   build::colored(
      &format!(
         "{label}: {}: {}",
         plural(*total, "person", "people"),
         names.join(", ")
      ),
      Lettering::Normal,
      color,
   )
}

fn show(found: &Audience) -> Option<Shown> {
   let root = build::column(DIALOG_ROOT, Gap::Medium)?;
   let grid = build::row(0, Gap::Small)?;
   let reading = if found.everyone {
      found.total_roles - found.shut_out.len()
   } else {
      found.readers.len()
   };
   build::add(
      &grid,
      build::stat(
         "Roles that can read",
         &format!("{reading} of {}", found.total_roles),
         None,
         Some(VIOLET),
      ),
   );
   if found.postable {
      let posting = found.readers.iter().filter(|(_, post)| *post).count();
      build::add(
         &grid,
         build::stat("Roles that can post", &posting.to_string(), None, None),
      );
   }
   build::add(
      &grid,
      build::stat(
         "Loaded members who can read",
         &format!("{} of {}", found.loaded_read, found.loaded),
         Some("Only members Discord has loaded on this device"),
         None,
      ),
   );
   root.put(&grid, None);
   let accent = if found.everyone { GREEN } else { YELLOW };
   build::add(
      &root,
      build::colored(&found.verdict, Lettering::Title, accent),
   );
   if found.allowed.1 > 0 {
      build::add(
         &root,
         people_line("Also allowed by name", &found.allowed, GREEN),
      );
   }
   if found.blocked.1 > 0 {
      build::add(&root, people_line("Blocked by name", &found.blocked, RED));
   }
   let holder = build::scroll()?;
   let list = build::column(0, Gap::Tiny)?;
   if found.everyone {
      if found.shut_out.is_empty() {
         build::add(&list, build::text("No role is shut out.", Lettering::Quiet));
      } else {
         build::add(
            &list,
            build::text("Roles that can't read it", Lettering::Title),
         );
         for role in found.shut_out.iter().take(LIST_CAP) {
            build::add(&list, role_line(role, None));
         }
         if found.shut_out.len() > LIST_CAP {
            build::add(
               &list,
               build::text(
                  &more_line(found.shut_out.len() - LIST_CAP),
                  Lettering::Quiet,
               ),
            );
         }
      }
   } else {
      build::add(
         &list,
         build::text("Roles that can read it", Lettering::Title),
      );
      for (role, post) in found.readers.iter().take(LIST_CAP) {
         build::add(&list, role_line(role, found.postable.then_some(*post)));
      }
      if found.readers.len() > LIST_CAP {
         build::add(
            &list,
            build::text(&more_line(found.readers.len() - LIST_CAP), Lettering::Quiet),
         );
      }
   }
   build::add(
      &list,
      build::text(
         "The server owner and admins can always read every channel.",
         Lettering::Quiet,
      ),
   );
   holder.put(&list, None);
   root.put(&holder, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Who can see this".to_owned(),
         subtitle: Some(if found.server.is_empty() {
            found.title.clone()
         } else {
            format!("{} \u{b7} {}", found.title, found.server)
         }),
         size:     DialogSize::Medium,
      },
      &root,
      None,
   )
   .inspect_err(|err| app::warn(&format!("channel-audience: dialog: {}", err.name())))
   .ok()?;
   Some(Shown {
      _mounted: mounted,
      _root:    root,
   })
}

async fn check(id: u64) {
   screen::toast("Checking who can see this");
   match audience(id).await {
      Ok(found) => {
         SHOWN.set(None);
         match show(&found) {
            Some(shown) => SHOWN.set(Some(shown)),
            None => screen::toast("Couldn't show who can see this channel"),
         }
      },
      Err(reason) => screen::toast(&reason),
   }
}

struct ChannelAudience;

#[velacord_sdk::plugin(
   description: "Adds a Who can see this row to channels that shows which roles and people can read it before you post",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ChannelAudience {
   async fn start() -> Result<(), String> {
      let entry = Row {
         face:       Choice {
            label:  "Who can see this".to_owned(),
            icon:   Some(Icon::Named("Eye".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      let placed = match menus::add(MENU, On::Channel, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(MENU, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      };
      match placed {
         Ok(action) => ACTION.set(Some(action)),
         Err(err) => {
            app::note(&format!(
               "channel-audience: no channel menu row: {}",
               err.name()
            ));
         },
      }
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.channel().filter(|_| message.guild().is_some()) {
         Some(channel) => check(channel).await,
         None => screen::toast("This message is not in a server channel"),
      }
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      check(id).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == DIALOG_ROOT && matches!(event, Touch::Closed) {
         SHOWN.set(None);
      }
   }
}
