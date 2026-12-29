mod access;
mod rest;
mod shared;
use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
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
      Shown,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

use crate::{
   access::role_color,
   rest::fetch,
   shared::{
      BLUE,
      GREY,
      LIST_CAP,
      VIOLET,
      YELLOW,
      cell_text,
      created_on,
      flag,
      id_list,
      more_line,
      plural,
      rows,
      snowflake,
      word,
   },
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const ROWS: u32 = 1000;

struct Role {
   id:       u64,
   name:     String,
   color:    u32,
   position: i64,
   flags:    Vec<&'static str>,
   members:  usize,
}

struct Page {
   _mounted: Shown,
   _root:    Node,
   colors:   Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn hex(color: u32) -> String {
   format!("#{color:06x}")
}

fn flags_of(role: &Tree) -> Vec<&'static str> {
   let mut flags = Vec::new();
   if flag(role, "hoist") {
      flags.push("Shown separately");
   }
   if flag(role, "mentionable") {
      flags.push("Mentionable");
   }
   let tags = role.at("tags");
   let has_tag = |key: &str| tags.as_ref().is_some_and(|tags| tags.field(key).is_some());
   if has_tag("bot_id") {
      flags.push("Managed by a bot");
   } else if has_tag("premium_subscriber") {
      flags.push("Given to boosters");
   } else if has_tag("integration_id") || flag(role, "managed") {
      flags.push("Managed by an integration");
   }
   flags
}

async fn member_counts(guild: u64) -> (usize, HashMap<u64, usize>) {
   let found = rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?",
      vec![format!("{guild:020}:%")],
   )
   .await;
   let mut counts = HashMap::new();
   for row in &found {
      let Some(list) = cell_text(row.first()) else {
         continue;
      };
      for role in id_list(&list) {
         *counts.entry(role).or_insert(0) += 1;
      }
   }
   (found.len(), counts)
}

fn role_node(role: &Role, everyone: bool, index: Option<u32>) -> Option<Node> {
   let card = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Small)?;
   let title = if everyone {
      "@everyone".to_owned()
   } else {
      role.name.clone()
   };
   if role.color == 0 {
      build::add(&head, build::text(&title, Lettering::Label));
      build::add(&head, build::text("No color", Lettering::Quiet));
   } else {
      build::add(&head, build::colored(&title, Lettering::Label, role.color));
      build::add(&head, build::text(&hex(role.color), Lettering::Code));
   }
   card.put(&head, None);
   build::add(
      &card,
      build::text(
         &format!(
            "Created {} · {} with it",
            created_on(role.id),
            plural(role.members, "loaded member", "loaded members")
         ),
         Lettering::Quiet,
      ),
   );
   if !role.flags.is_empty() {
      let badges = build::row(0, Gap::Tiny)?;
      for flag in &role.flags {
         let color = if flag.starts_with("Managed") || flag.starts_with("Given") {
            YELLOW
         } else {
            BLUE
         };
         build::add(&badges, build::badge(flag, color));
      }
      card.put(&badges, None);
   }
   if let Some(index) = index {
      build::add(
         &card,
         build::button(
            ROWS + index,
            &format!("Copy {}", hex(role.color)),
            ButtonLook::Second,
         ),
      );
   }
   build::add(&card, build::line());
   Some(card)
}

async fn open_palette(guild: u64) {
   screen::toast("Loading roles");
   let info = match fetch(&format!("/guilds/{guild}"), "this server's roles").await {
      Ok(info) => info,
      Err(reason) => {
         screen::toast(&reason);
         return;
      },
   };
   let server = word(&info, "name").unwrap_or_else(|| "this server".to_owned());
   let (loaded, counts) = member_counts(guild).await;
   let mut roles = info
      .list("roles")
      .iter()
      .filter_map(|role| {
         let id = snowflake(role.at("id"))?;
         Some(Role {
            id,
            name: word(role, "name").unwrap_or_else(|| "Unnamed role".to_owned()),
            color: role_color(role),
            position: role.whole("position").unwrap_or(0),
            flags: flags_of(role),
            members: if id == guild {
               loaded
            } else {
               counts.get(&id).copied().unwrap_or(0)
            },
         })
      })
      .collect::<Vec<_>>();
   roles.sort_by_key(|role| (std::cmp::Reverse(role.position), role.id));
   let colored = roles.iter().filter(|role| role.color != 0).count();
   let distinct = roles
      .iter()
      .filter(|role| role.color != 0)
      .map(|role| role.color)
      .collect::<HashSet<_>>()
      .len();
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let grid = build::row(0, Gap::Small)?;
      build::add(
         &grid,
         build::stat("Roles", &roles.len().to_string(), None, Some(VIOLET)),
      );
      build::add(
         &grid,
         build::stat("Colored roles", &colored.to_string(), None, None),
      );
      build::add(
         &grid,
         build::stat("Distinct colors", &distinct.to_string(), None, None),
      );
      root.put(&grid, None);
      build::add(
         &root,
         build::colored(
            &format!(
               "Member counts are of the members Discord has loaded on this device ({loaded} right now), not the whole server."
            ),
            Lettering::Quiet,
            GREY,
         ),
      );
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Small)?;
      let mut colors = Vec::new();
      for role in roles.iter().take(LIST_CAP) {
         let index = if role.color == 0 {
            None
         } else {
            colors.push(hex(role.color));
            u32::try_from(colors.len() - 1).ok()
         };
         build::add(&list, role_node(role, role.id == guild, index));
      }
      if roles.len() > LIST_CAP {
         build::add(
            &list,
            build::text(&more_line(roles.len() - LIST_CAP), Lettering::Quiet),
         );
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_page(&format!("Role colors in {server}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root: root,
         colors,
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the role colors"),
   }
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Role colors".to_owned(),
         icon:   Some(Icon::Named("PaintPalette".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

struct RolePalette;

#[velacord_sdk::plugin(
   description: "Adds a Role colors row that shows every role of a server in its color with the hex code, ready to copy",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RolePalette {
   async fn start() -> Result<(), String> {
      let entry = menu_row();
      let action = match menus::add(MENU, On::Guild, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(MENU, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open_palette(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_palette(guild).await,
         None => screen::toast("This message is not in a server"),
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (tag, Touch::Pressed) if tag >= ROWS => {
            let color = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .colors
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(color) = color {
               screen::copy(&color);
               screen::toast(&format!("Copied {color}"));
            }
         },
         _ => {},
      }
   }
}
