use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      Component,
      Image,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      add_role_action,
      copy,
      current_place,
      open_page,
      toast,
   },
};
use velacord_sdk::Event;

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
   hooks:   Vec<Subscription>,
   actions: Vec<Action>,
   roles:   HashMap<u64, Role>,
   page:    Option<Mounted>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

const ICON_SIZE: u32 = 128;

fn id(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

fn role_of(json: &Value) -> Option<(u64, Role)> {
   let role = id(json, "id")?;
   let color = json
      .get("colors")
      .and_then(|colors| colors.get("primary_color")?.unsigned())
      .or_else(|| json.get("color")?.unsigned())
      .unwrap_or(0);
   let icon = json.get("icon").and_then(|icon| icon.text()).filter(|icon| !icon.is_empty());
   Some((role, Role {
      color: u32::try_from(color).unwrap_or(0),
      icon,
   }))
}

impl State {
   fn read_guild(&mut self, guild: &Value) {
      let roles = guild
         .get("roles")
         .or_else(|| guild.get("properties").and_then(|props| props.get("roles")));
      self.read_roles(roles.as_ref());
   }

   fn read_roles(&mut self, roles: Option<&Value>) {
      let Some(roles) = roles.filter(|roles| roles.kind() == Kind::Array) else {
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
   let guild = current_place().guild?;
   let response = get(format!("/guilds/{guild}/roles")).await.ok()?;
   if response.status != 200 {
      write(Level::Warn, &format!("roles: status {}", response.status));
      return None;
   }
   let roles = Value::parse(&response.body)?;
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
         copy(&hex);
         toast(&format!("Copied {hex}"));
      },
      Some(_) => toast("This role has no color"),
      None => toast("Couldn't load this role. Open it from its server and try again"),
   }
}

async fn show_icon(id: u64) {
   let icon = match role(id).await {
      Some(Role { icon: Some(icon), .. }) => icon,
      Some(_) => {
         toast("This role has no icon");
         return;
      },
      None => {
         toast("Couldn't load this role. Open it from its server and try again");
         return;
      },
   };
   let image = Component::Image(Image {
      url:    icon_url(id, &icon),
      width:  ICON_SIZE,
      height: ICON_SIZE,
   });
   let page = Node::create(Hook::Page.into(), &image)
      .ok()
      .and_then(|root| open_page("Role Icon", &root).ok());
   match page {
      Some(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      None => write(Level::Warn, "the role icon page did not open"),
   }
}

fn row(label: &str, icon: &str, priority: i32) -> MenuAction {
   MenuAction {
      row: Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority,
      conditional: true,
      children: Vec::new(),
   }
}

struct BetterRoleContext;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway, discord_read],
   description: "Adds Copy Role Color and View Role Icon to the menu on roles",
   version: "1.0.0",
   author: "Velacord",
   tags: Hook,
)]
impl Plugin for BetterRoleContext {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Ready, Event::Ready.name()),
         (Hook::Guild, Event::GuildCreate.name()),
         (Hook::RoleChanged, "GUILD_ROLE_CREATE"),
         (Hook::RoleChanged, "GUILD_ROLE_UPDATE"),
         (Hook::RoleGone, "GUILD_ROLE_DELETE"),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Warn, &format!("{event} is not tracked: {err:?}")),
         }
      }
      let mut actions = Vec::new();
      for (hook, row) in [
         (Hook::Color, row("Copy Role Color", "PaintPalette", 0)),
         (Hook::Icon, row("View Role Icon", "Images", 1)),
      ] {
         actions.push(
            add_role_action(hook.into(), &row)
               .map_err(|err| format!("no menu rows on roles: {}", err.name()))?,
         );
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.actions = actions;
      });
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      STATE.with_borrow_mut(|state| {
         match tag {
            Hook::Ready => {
               for guild in json.get("guilds").map(|guilds| guilds.items()).unwrap_or_default() {
                  state.read_guild(&guild);
               }
            },
            Hook::Guild => state.read_guild(&json),
            Hook::RoleChanged => {
               if let Some((id, role)) = json.get("role").and_then(|role| role_of(&role)) {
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

   fn menu_action_visible(tag: Hook, _target: MenuTarget, id: u64) -> bool {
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

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         Hook::Color => copy_color(id).await,
         Hook::Icon => show_icon(id).await,
         _ => {},
      }
   }
}
