use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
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
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   rest,
   screen::{
      self,
      Shown,
   },
   view::{
      Node,
      Part,
      Picture,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Guild,
   RoleChanged,
   RoleGone,
   Color,
   Icon,
   Page,
}

#[derive(Clone)]
struct Role {
   color: u32,
   icon:  Option<String>,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   actions: Vec<Entry>,
   roles:   HashMap<u64, Role>,
   page:    Option<Shown>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

const ICON_SIZE: u32 = 128;

fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn role_of(json: &Tree) -> Option<(u64, Role)> {
   let role = id(json, "id")?;
   let color = json
      .id("colors/primary_color")
      .or_else(|| json.id("color"))
      .unwrap_or(0);
   let icon = json.text("icon").filter(|icon| !icon.is_empty());
   Some((role, Role {
      color: u32::try_from(color).unwrap_or(0),
      icon,
   }))
}

impl State {
   fn read_guild(&mut self, guild: &Tree) {
      let roles = guild
         .at("roles")
         .or_else(|| guild.at("properties").and_then(|props| props.at("roles")));
      self.read_roles(roles.as_ref());
   }

   fn read_roles(&mut self, roles: Option<&Tree>) {
      let Some(roles) = roles.filter(|roles| roles.sort() == Kind::List) else {
         return;
      };
      for role in roles.items() {
         if let Some((id, role)) = role_of(&role) {
            self.roles.insert(id, role);
         }
      }
   }
}

async fn role(id: u64) -> Option<Role> {
   if let Some(role) = STATE.with_borrow(|state| state.roles.get(&id).cloned()) {
      return Some(role);
   }
   let guild = screen::here().guild?;
   let response = rest::get(format!("/guilds/{guild}/roles")).await.ok()?;
   if response.status != 200 {
      app::warn(&format!("roles: status {}", response.status));
      return None;
   }
   let roles = response.body.tree()?;
   STATE.with_borrow_mut(|state| {
      state.read_roles(Some(&roles));
      state.roles.get(&id).cloned()
   })
}

fn icon_url(id: u64, icon: &str) -> String {
   format!("https://cdn.discordapp.com/role-icons/{id}/{icon}.png?size={ICON_SIZE}")
}

async fn copy_color(id: u64) {
   match role(id).await {
      Some(role) if role.color != 0 => {
         let hex = format!("#{:06x}", role.color);
         screen::copy(&hex);
         screen::toast(&format!("Copied {hex}"));
      },
      Some(_) => screen::toast("This role has no color"),
      None => screen::toast("Couldn't load this role. Open it from its server and try again"),
   }
}

async fn show_icon(id: u64) {
   let icon = match role(id).await {
      Some(Role {
         icon: Some(icon), ..
      }) => icon,
      Some(_) => {
         screen::toast("This role has no icon");
         return;
      },
      None => {
         screen::toast("Couldn't load this role. Open it from its server and try again");
         return;
      },
   };
   let image = Part::Picture(Picture {
      url:    icon_url(id, &icon),
      width:  ICON_SIZE,
      height: ICON_SIZE,
   });
   let page = Node::new(Hook::Page.into(), &image)
      .ok()
      .and_then(|root| screen::open_page("Role Icon", &root).ok());
   match page {
      Some(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      None => app::warn("the role icon page did not open"),
   }
}

fn row(label: &str, icon: &str, priority: i32) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      priority,
      asks_first: true,
      children:   Vec::new(),
   }
}

struct BetterRoleContext;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Adds Copy Role Color and View Role Icon to the menu on roles",
   version: "1.0.0",
   author: "Velacord",
   tags: Hook,
)]
impl Plugin for BetterRoleContext {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Ready, Event::Ready.name()),
         (Hook::Guild, Event::GuildCreate.name()),
         (Hook::RoleChanged, "GUILD_ROLE_CREATE"),
         (Hook::RoleChanged, "GUILD_ROLE_UPDATE"),
         (Hook::RoleGone, "GUILD_ROLE_DELETE"),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::warn(&format!("{event} is not tracked: {err:?}")),
         }
      }
      let mut actions = Vec::new();
      for (hook, row) in [
         (Hook::Color, row("Copy Role Color", "PaintPalette", 0)),
         (Hook::Icon, row("View Role Icon", "Images", 1)),
      ] {
         actions.push(
            menus::add(hook, Menu::Role, &row)
               .map_err(|err| format!("no menu rows on roles: {}", err.name()))?,
         );
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.actions = actions;
      });
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      STATE.with_borrow_mut(|state| {
         match tag {
            Hook::Ready => {
               for guild in json.list("guilds") {
                  state.read_guild(&guild);
               }
            },
            Hook::Guild => state.read_guild(&json),
            Hook::RoleChanged => {
               if let Some((id, role)) = json.at("role").and_then(|role| role_of(&role)) {
                  state.roles.insert(id, role);
               }
            },
            Hook::RoleGone => {
               if let Some(role) = id(&json, "role_id") {
                  state.roles.remove(&role);
               }
            },
            _ => {},
         }
      });
   }

   fn row_fits(tag: Hook, _target: On, id: u64) -> bool {
      STATE.with_borrow(|state| {
         let Some(role) = state.roles.get(&id) else {
            return true;
         };
         match tag {
            Hook::Color => role.color != 0,
            Hook::Icon => role.icon.is_some(),
            _ => false,
         }
      })
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         Hook::Color => copy_color(id).await,
         Hook::Icon => show_icon(id).await,
         _ => {},
      }
   }
}
