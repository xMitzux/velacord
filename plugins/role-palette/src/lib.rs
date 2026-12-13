mod access;
mod kit;
mod rest;
mod shared;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   json::Value,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      UiError,
      add_menu_action,
      add_message_action,
      copy,
      open_page,
      toast,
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
   _mounted: Mounted,
   _root:    Node,
   colors:   Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn hex(color: u32) -> String {
   format!("#{color:06x}")
}

fn flags_of(role: &Value) -> Vec<&'static str> {
   let mut flags = Vec::new();
   if flag(role, "hoist") {
      flags.push("Shown separately");
   }
   if flag(role, "mentionable") {
      flags.push("Mentionable");
   }
   let tags = role.get("tags");
   let has_tag = |key: &str| tags.as_ref().is_some_and(|tags| tags.get(key).is_some());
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
   let card = kit::column(0, Space::Xs)?;
   let head = kit::row(0, Space::Sm)?;
   let title = if everyone { "@everyone".to_owned() } else { role.name.clone() };
   if role.color == 0 {
      kit::add(&head, kit::text(&title, TextStyle::Label));
      kit::add(&head, kit::text("No color", TextStyle::Muted));
   } else {
      kit::add(&head, kit::tinted(&title, TextStyle::Label, role.color));
      kit::add(&head, kit::text(&hex(role.color), TextStyle::Code));
   }
   card.insert(&head, None);
   kit::add(
      &card,
      kit::text(
         &format!(
            "Created {} · {} with it",
            created_on(role.id),
            plural(role.members, "loaded member", "loaded members")
         ),
         TextStyle::Muted,
      ),
   );
   if !role.flags.is_empty() {
      let badges = kit::row(0, Space::Xs)?;
      for flag in &role.flags {
         let color = if flag.starts_with("Managed") || flag.starts_with("Given") {
            YELLOW
         } else {
            BLUE
         };
         kit::add(&badges, kit::badge(flag, color));
      }
      card.insert(&badges, None);
   }
   if let Some(index) = index {
      kit::add(
         &card,
         kit::button(ROWS + index, &format!("Copy {}", hex(role.color)), ButtonStyle::Secondary),
      );
   }
   kit::add(&card, kit::divider());
   Some(card)
}

async fn open_palette(guild: u64) {
   toast("Loading roles");
   let info = match fetch(&format!("/guilds/{guild}"), "this server's roles").await {
      Ok(info) => info,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   let server = word(&info, "name").unwrap_or_else(|| "this server".to_owned());
   let (loaded, counts) = member_counts(guild).await;
   let mut roles = info
      .get("roles")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|role| {
         let id = snowflake(role.get("id"))?;
         Some(Role {
            id,
            name: word(role, "name").unwrap_or_else(|| "Unnamed role".to_owned()),
            color: role_color(role),
            position: role.get("position").and_then(|position| position.integer()).unwrap_or(0),
            flags: flags_of(role),
            members: if id == guild { loaded } else { counts.get(&id).copied().unwrap_or(0) },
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
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let grid = kit::row(0, Space::Sm)?;
      kit::add(&grid, kit::stat("Roles", &roles.len().to_string(), None, Some(VIOLET)));
      kit::add(&grid, kit::stat("Colored roles", &colored.to_string(), None, None));
      kit::add(&grid, kit::stat("Distinct colors", &distinct.to_string(), None, None));
      root.insert(&grid, None);
      kit::add(
         &root,
         kit::tinted(
            &format!(
               "Member counts are of the members Discord has loaded on this device ({loaded} right now), not the whole server."
            ),
            TextStyle::Muted,
            GREY,
         ),
      );
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Sm)?;
      let mut colors = Vec::new();
      for role in roles.iter().take(LIST_CAP) {
         let index = if role.color == 0 {
            None
         } else {
            colors.push(hex(role.color));
            u32::try_from(colors.len() - 1).ok()
         };
         kit::add(&list, role_node(role, role.id == guild, index));
      }
      if roles.len() > LIST_CAP {
         kit::add(&list, kit::text(&more_line(roles.len() - LIST_CAP), TextStyle::Muted));
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_page(&format!("Role colors in {server}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root: root,
         colors,
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the role colors"),
   }
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Role colors".to_owned(),
         icon:   Some(Icon::Mana("PaintPalette".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

struct RolePalette;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a Role colors row that shows every role of a server in its color with the hex code, ready to copy",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RolePalette {
   async fn init() -> Result<(), String> {
      let entry = menu_row();
      let action = match add_menu_action(MENU, MenuTarget::Guild, &entry) {
         Err(UiError::NotOnThisPlatform) => {
            add_message_action(MENU, &MenuAction {
               conditional: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open_palette(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_palette(guild).await,
         None => toast("This message is not in a server"),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (tag, Event::Press) if tag >= ROWS => {
            let color = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .colors
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(color) = color {
               copy(&color);
               toast(&format!("Copied {color}"));
            }
         },
         _ => {},
      }
   }
}
