mod kit;

use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::{
   discord_write_handler,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   tweaks::{
      Held,
      take,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Checkbox,
      Choice,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_menu_action,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Tweak,
};

const PLUGIN: &str = "no-reply-mention";
const PEOPLE_KEY: &str = "people";
const ROLES_KEY: &str = "roles";
const TOLD_KEY: &str = "told_no_bar";
const MENU_ADD: u32 = 1;
const MENU_REMOVE: u32 = 2;
const MENU_ROLES: u32 = 3;
const COMMAND: u32 = 4;
const SEARCH: u32 = 5;
const SAVE: u32 = 6;
const CANCEL: u32 = 7;
const CLOSE: u32 = 8;
const ROLE_TAGS: u32 = 1_000;
const PERSON_REMOVE_TAGS: u32 = 3_000;
const ROLE_REMOVE_TAGS: u32 = 5_000;
const TAG_BLOCK: u32 = 2_000;
const SEARCH_FROM: usize = 10;
const LIST_HEIGHT: u32 = 320;
const DOT: &str = "\u{25cf}";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Who {
   #[choice(value = "listed", label = "Only the people and roles listed")]
   Listed,
   #[choice(value = "others", label = "Everyone except the people and roles listed")]
   Others,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "people",
      title = "People",
      description = "Replies to these people follow the choice below. You can also right-click someone",
      default = "",
      ids = "users"
   )]
   people:      String,
   #[setting(
      key = "roles",
      title = "Roles",
      description = "Role IDs. Replies to someone with one of these roles in that server follow the choice below. You can also right-click a server icon",
      default = "",
      ids = "any"
   )]
   roles:       String,
   #[setting(
      key = "who",
      title = "Who gets pinged",
      description = "Whose replies start with the ping on. Everyone else starts with it off",
      default = Who::Listed
   )]
   who:         Who,
   #[setting(
      key = "shift_pings",
      title = "Shift+Reply pings",
      description = "Hold Shift when you click Reply to flip the ping. Off: Shift always skips the ping",
      default = true
   )]
   shift_pings: bool,
}

struct RoleRow {
   id:       u64,
   label:    String,
   name:     String,
   row:      Node,
   checkbox: Node,
   shown:    bool,
}

struct Picker {
   guild:    u64,
   rows:     Vec<RoleRow>,
   checked:  BTreeSet<u64>,
   list:     Node,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

struct Entry {
   id:   u64,
   role: bool,
   row:  Node,
   gone: bool,
}

struct Overview {
   entries:  Vec<Entry>,
   list:     Option<Node>,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

#[derive(Default)]
struct State {
   quiet:    Option<Held>,
   rules:    Vec<Held>,
   hook:     Option<Interceptor>,
   people:   BTreeSet<u64>,
   roles:    BTreeSet<u64>,
   menus:    Vec<Action>,
   command:  Option<Command>,
   picker:   Option<Picker>,
   overview: Option<Overview>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids(list: &str) -> BTreeSet<u64> {
   list
      .split([',', ' ', '\n'])
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load(key: &str) -> BTreeSet<u64> {
   storage::get(key)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save(key: &str, picked: &BTreeSet<u64>) -> bool {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   match storage::set(key, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: saving {key}: {err:?}"));
         false
      },
   }
}

fn all_people(options: &Options) -> BTreeSet<u64> {
   let mut people = ids(&options.people);
   STATE.with_borrow(|state| people.extend(&state.people));
   people
}

fn all_roles(options: &Options) -> BTreeSet<u64> {
   let mut roles = ids(&options.roles);
   STATE.with_borrow(|state| roles.extend(&state.roles));
   roles
}

fn apply(options: &Options) {
   let mut names = Vec::new();
   if options.shift_pings {
      names.push(Tweak::ReplyPingShift.name().to_owned());
   }
   if options.who == Who::Others {
      names.push(Tweak::ReplyPingExcept.name().to_owned());
   }
   names.extend(all_people(options).into_iter().map(velacord_sdk::reply_ping_for));
   names.extend(all_roles(options).into_iter().map(velacord_sdk::reply_ping_role));
   let mut held = Vec::new();
   for name in names {
      match take(&name) {
         Ok(one) => held.push(one),
         Err(err) => write(Level::Warn, &format!("{PLUGIN}: {name}: {}", err.name())),
      }
   }
   STATE.with_borrow_mut(|state| state.rules = held);
}

fn ping_label(who: Who) -> &'static str {
   match who {
      Who::Listed => "Ping on reply",
      Who::Others => "Don't ping on reply",
   }
}

fn menu_row(label: &str, icon: Option<&str>, conditional: bool) -> MenuAction {
   MenuAction {
      row: Choice {
         label:  label.to_owned(),
         icon:   icon.map(|name| Icon::Mana(name.to_owned())),
         danger: false,
      },
      priority: 0,
      conditional,
      children: Vec::new(),
   }
}

fn add_menus(who: Who) {
   let rows = [
      (MENU_ADD, MenuTarget::User, menu_row(ping_label(who), Some("At"), true)),
      (MENU_REMOVE, MenuTarget::User, menu_row(ping_label(who), Some("CheckmarkLarge"), true)),
      (MENU_ROLES, MenuTarget::Guild, menu_row("Reply pings for roles…", Some("Bell"), false)),
   ];
   let mut menus = Vec::new();
   for (tag, target, row) in rows {
      match add_menu_action(tag, target, &row) {
         Ok(action) => menus.push(action),
         Err(err) => write(Level::Info, &format!("{PLUGIN}: no menu row: {}", err.name())),
      }
   }
   STATE.with_borrow_mut(|state| state.menus = menus);
}

fn strip_every_ping() {
   let hook = intercept_requests(0, &Route {
      method:   Some(Method::Post),
      endpoint: Api::Messages.into(),
   });
   STATE.with_borrow_mut(|state| state.hook = Some(hook));
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(_) | Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

async fn first_text(query: &str, args: Vec<String>) -> Option<String> {
   match sql(query.to_owned(), args).await {
      Ok(found) => cell_text(found.rows.first()?.first()),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: reading the cache: {err}"));
         None
      },
   }
}

async fn user_name(user: u64) -> String {
   let found = first_text(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username')) FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   found.unwrap_or_else(|| user.to_string())
}

async fn role_name(role: u64) -> String {
   let found = first_text(
      "SELECT json_extract(item.value, '$.name') FROM guilds g, \
       json_each(json_extract(CAST(g.v AS TEXT), '$.roles')) item \
       WHERE CAST(json_extract(item.value, '$.id') AS TEXT) = ? LIMIT 1",
      vec![role.to_string()],
   )
   .await;
   found.map_or_else(|| role.to_string(), |name| format!("@{name}"))
}

struct Role {
   id:       u64,
   name:     String,
   color:    Option<u32>,
   position: i64,
}

async fn guild_roles(guild: u64) -> Vec<Role> {
   let Some(text) = first_text(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await
   else {
      return Vec::new();
   };
   let Some(value) = Value::parse(&text) else {
      return Vec::new();
   };
   let items = match value.kind() {
      JsonKind::Array => value.items(),
      JsonKind::Object => value.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   let mut roles = items
      .iter()
      .filter_map(|role| {
         Some(Role {
            id:       role.get("id")?.unsigned()?,
            name:     role
               .get("name")
               .and_then(|name| name.text())
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "Unnamed role".to_owned()),
            color:    role
               .get("color")
               .and_then(|color| color.unsigned())
               .and_then(|color| u32::try_from(color).ok())
               .filter(|&color| color != 0),
            position: role.get("position").and_then(|at| at.integer()).unwrap_or(0),
         })
      })
      .filter(|role| role.id != guild)
      .collect::<Vec<_>>();
   roles.sort_by(|a, b| b.position.cmp(&a.position).then(a.id.cmp(&b.id)));
   roles
}

fn tag_of(base: u32, index: usize) -> Option<u32> {
   u32::try_from(index).ok().filter(|&at| at < TAG_BLOCK).map(|at| base + at)
}

fn index_of(base: u32, tag: u32) -> Option<usize> {
   tag
      .checked_sub(base)
      .filter(|&at| at < TAG_BLOCK)
      .and_then(|at| usize::try_from(at).ok())
}

fn role_row(tag: u32, role: &Role, checked: bool) -> Option<(Node, Node)> {
   let row = kit::row(Space::Sm)?;
   kit::add(&row, kit::text(DOT, TextStyle::Body, role.color));
   let checkbox = kit::checkbox(tag, &role.name, checked)?;
   row.insert(&checkbox, None);
   Some((row, checkbox))
}

async fn open_picker(guild: u64) {
   let roles = guild_roles(guild).await;
   if roles.is_empty() {
      toast("No roles found for this server yet. Open the server once and try again");
      return;
   }
   let options = Options::load();
   let listed = all_roles(&options);
   let hint = match options.who {
      Who::Listed => "Replies to someone with a checked role start with the ping on",
      Who::Others => "Replies to someone with a checked role start with the ping off",
   };
   STATE.with_borrow_mut(|state| state.picker = None);
   let built = (|| {
      let root = kit::column(0, Space::Md)?;
      let mut nodes = Vec::new();
      if roles.len() >= SEARCH_FROM {
         let search = kit::search(SEARCH, "Search roles")?;
         root.insert(&search, None);
         nodes.push(search);
      }
      let list = kit::scroll(LIST_HEIGHT)?;
      let column = kit::column(0, Space::Xs)?;
      list.insert(&column, None);
      root.insert(&list, None);
      let mut rows = Vec::new();
      for (index, role) in roles.iter().enumerate() {
         let Some(tag) = tag_of(ROLE_TAGS, index) else {
            break;
         };
         let (row, checkbox) = role_row(tag, role, listed.contains(&role.id))?;
         column.insert(&row, None);
         rows.push(RoleRow {
            id: role.id,
            label: role.name.clone(),
            name: role.name.to_lowercase(),
            row,
            checkbox,
            shown: true,
         });
      }
      let footer = kit::row(Space::Sm)?;
      kit::add(&footer, kit::button(CANCEL, "Cancel", ButtonStyle::Secondary));
      kit::add(&footer, kit::button(SAVE, "Save", ButtonStyle::Primary));
      nodes.push(list);
      Some((root, column, footer, rows, nodes))
   })();
   let Some((root, column, footer, rows, mut nodes)) = built else {
      toast("The role list could not be opened");
      return;
   };
   let dialog = Dialog {
      title:    "Reply pings for roles".to_owned(),
      subtitle: Some(hint.to_owned()),
      size:     DialogSize::Small,
   };
   match open_dialog(&dialog, &root, Some(&footer)) {
      Ok(mounted) => {
         let checked = rows
            .iter()
            .filter(|row| listed.contains(&row.id))
            .map(|row| row.id)
            .collect();
         nodes.push(root);
         nodes.push(footer);
         STATE.with_borrow_mut(|state| {
            state.picker = Some(Picker {
               guild,
               rows,
               checked,
               list: column,
               _nodes: nodes,
               _mounted: mounted,
            });
         });
      },
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: dialog: {}", err.name()));
         toast("The role list could not be opened");
      },
   }
}

fn filter_roles(typed: &str) {
   let wanted = typed.trim().to_lowercase();
   STATE.with_borrow_mut(|state| {
      let Some(picker) = state.picker.as_mut() else {
         return;
      };
      for row in &mut picker.rows {
         if row.shown {
            picker.list.remove(&row.row);
            row.shown = false;
         }
      }
      for row in &mut picker.rows {
         if row.name.contains(&wanted) {
            picker.list.insert(&row.row, None);
            row.shown = true;
         }
      }
   });
}

fn save_roles() {
   let options = Options::load();
   let in_settings = ids(&options.roles);
   let outcome = STATE.with_borrow_mut(|state| {
      let picker = state.picker.take()?;
      let guild_roles = picker.rows.iter().map(|row| row.id).collect::<BTreeSet<_>>();
      state.roles.retain(|role| !guild_roles.contains(role));
      state.roles.extend(picker.checked.difference(&in_settings));
      let stuck = guild_roles
         .iter()
         .any(|role| in_settings.contains(role) && !picker.checked.contains(role));
      write(Level::Info, &format!("{PLUGIN}: saved roles for {}", picker.guild));
      Some((save(ROLES_KEY, &state.roles), stuck))
   });
   let Some((saved, stuck)) = outcome else {
      return;
   };
   apply(&options);
   if !saved {
      toast("Couldn't save the roles");
   } else if stuck {
      toast("Saved. Some roles are in the plugin settings, remove them there");
   } else {
      toast("Saved");
   }
}

fn toggle_person(user: u64) {
   let options = Options::load();
   if ids(&options.people).contains(&user) {
      toast("This person is in the plugin settings. Remove them there");
      return;
   }
   let (added, saved) = STATE.with_borrow_mut(|state| {
      let added = state.people.insert(user);
      if !added {
         state.people.remove(&user);
      }
      (added, save(PEOPLE_KEY, &state.people))
   });
   apply(&options);
   if !saved {
      toast("Couldn't save the change");
   } else if added {
      toast("Added to your reply ping list");
   } else {
      toast("Removed from your reply ping list");
   }
}

fn summary(options: &Options) -> String {
   let who = match options.who {
      Who::Listed => "Only the people and roles below start with the ping on.",
      Who::Others => "Everyone except the people and roles below starts with the ping on.",
   };
   let shift = if options.shift_pings {
      "Shift+Reply flips the ping."
   } else {
      "Shift+Reply skips the ping."
   };
   format!("{who} {shift}")
}

fn entry_row(name: &str, tag: Option<u32>) -> Option<Node> {
   let row = kit::row(Space::Sm)?;
   kit::add(&row, kit::text(name, TextStyle::Body, None));
   match tag {
      Some(tag) => kit::add(&row, kit::button(tag, "Remove", ButtonStyle::Ghost)),
      None => kit::add(&row, kit::text("in settings", TextStyle::Muted, None)),
   }
   Some(row)
}

async fn open_overview() {
   let options = Options::load();
   let (picked_people, picked_roles) =
      STATE.with_borrow(|state| (state.people.clone(), state.roles.clone()));
   let mut lines = Vec::new();
   for user in all_people(&options) {
      lines.push((user, false, user_name(user).await, picked_people.contains(&user)));
   }
   for role in all_roles(&options) {
      lines.push((role, true, role_name(role).await, picked_roles.contains(&role)));
   }
   STATE.with_borrow_mut(|state| state.overview = None);
   let Some(root) = kit::column(0, Space::Md) else {
      toast("The list could not be opened");
      return;
   };
   kit::add(&root, kit::text(&summary(&options), TextStyle::Body, None));
   let mut entries = Vec::new();
   let mut nodes = Vec::new();
   let mut shown = None;
   if lines.is_empty() {
      kit::add(&root, kit::text("Nobody is listed yet.", TextStyle::Muted, None));
   } else if let (Some(list), Some(column)) = (kit::scroll(LIST_HEIGHT), kit::column(0, Space::Xs)) {
      list.insert(&column, None);
      root.insert(&list, None);
      for (id, role, name, removable) in &lines {
         let base = if *role { ROLE_REMOVE_TAGS } else { PERSON_REMOVE_TAGS };
         let tag = removable.then(|| tag_of(base, entries.len())).flatten();
         let Some(row) = entry_row(name, tag) else {
            continue;
         };
         column.insert(&row, None);
         entries.push(Entry {
            id: *id,
            role: *role,
            row,
            gone: false,
         });
      }
      nodes.push(list);
      shown = Some(column);
   }
   kit::add(
      &root,
      kit::text(
         "Right-click someone to add them, or a server icon for its roles. Who gets pinged and Shift+Reply are in the plugin settings.",
         TextStyle::Muted,
         None,
      ),
   );
   let Some(footer) = kit::row(Space::Sm) else {
      return;
   };
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Secondary));
   let dialog = Dialog {
      title:    "Reply pings".to_owned(),
      subtitle: None,
      size:     DialogSize::Small,
   };
   match open_dialog(&dialog, &root, Some(&footer)) {
      Ok(mounted) => {
         nodes.push(root);
         nodes.push(footer);
         STATE.with_borrow_mut(|state| {
            state.overview = Some(Overview {
               entries,
               list: shown,
               _nodes: nodes,
               _mounted: mounted,
            });
         });
      },
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: dialog: {}", err.name()));
         toast("The list could not be opened");
      },
   }
}

fn remove_entry(index: usize, role: bool) {
   let saved = STATE.with_borrow_mut(|state| {
      let overview = state.overview.as_mut()?;
      let entry = overview
         .entries
         .get_mut(index)
         .filter(|entry| entry.role == role && !entry.gone)?;
      if let Some(list) = &overview.list {
         list.remove(&entry.row);
      }
      entry.gone = true;
      let id = entry.id;
      if role {
         state.roles.remove(&id);
         Some(save(ROLES_KEY, &state.roles))
      } else {
         state.people.remove(&id);
         Some(save(PEOPLE_KEY, &state.people))
      }
   });
   let Some(saved) = saved else {
      return;
   };
   apply(&Options::load());
   toast(if saved { "Removed" } else { "Couldn't save the change" });
}

struct NoReplyMention;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write, gateway],
   description: "Pick who your replies ping. Everyone else starts with the ping off. Click the @ in the reply bar or hold Shift when you click Reply to ping anyway. Add people with a right-click, roles from a server icon, and see the list with /noreply. Where Velacord can't change the reply bar, replies never ping",
   warning: "Saves the IDs of the people and roles you pick on this PC",
   version: "0.4.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoReplyMention {
   async fn init() -> Result<(), String> {
      match take(Tweak::ReplyPingOff.name()) {
         Ok(held) => {
            let people = load(PEOPLE_KEY);
            let roles = load(ROLES_KEY);
            STATE.with_borrow_mut(|state| {
               state.quiet = Some(held);
               state.people = people;
               state.roles = roles;
            });
            let options = Options::load();
            apply(&options);
            add_menus(options.who);
            let command = register(COMMAND, "noreply", "Show who your replies ping", None)
               .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no command: {}", err.name())))
               .ok();
            STATE.with_borrow_mut(|state| state.command = command);
         },
         Err(err) => {
            write(Level::Info, &format!("{PLUGIN}: {}, replies never ping", err.name()));
            strip_every_ping();
            if storage::get(TOLD_KEY).is_none() {
               toast(
                  "No Reply Mention can't change the reply bar in this Discord version. Your replies won't ping, even when the bar shows @ON",
               );
               if let Err(err) = storage::set(TOLD_KEY, "true") {
                  write(Level::Warn, &format!("{PLUGIN}: saving {TOLD_KEY}: {err:?}"));
               }
            }
         },
      }
      Ok(())
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if STATE.with_borrow(|state| state.quiet.is_none()) {
         return;
      }
      apply(&options);
      if key == OptionsKey::Who {
         add_menus(options.who);
      }
   }

   fn menu_action_visible(tag: u32, _target: MenuTarget, id: u64) -> bool {
      if tag == MENU_ROLES {
         return true;
      }
      if Some(id) == current_user() {
         return false;
      }
      let listed = all_people(&Options::load()).contains(&id);
      match tag {
         MENU_ADD => !listed,
         MENU_REMOVE => listed,
         _ => false,
      }
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         MENU_ADD | MENU_REMOVE => toggle_person(id),
         MENU_ROLES => open_picker(id).await,
         _ => {},
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_overview().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (SEARCH, Event::Input(typed)) => filter_roles(&typed),
         (SAVE, Event::Press) => save_roles(),
         (CANCEL, Event::Press) => STATE.with_borrow_mut(|state| state.picker = None),
         (CLOSE, Event::Press) => STATE.with_borrow_mut(|state| state.overview = None),
         (_, Event::Dismissed) => STATE.with_borrow_mut(|state| {
            state.picker = None;
            state.overview = None;
         }),
         (tag, Event::Toggled(on)) => {
            let Some(index) = index_of(ROLE_TAGS, tag) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               let Some(picker) = state.picker.as_mut() else {
                  return;
               };
               let Some(row) = picker.rows.get(index) else {
                  return;
               };
               let kept = row.checkbox.update_checkbox(&Checkbox {
                  label:   row.label.clone(),
                  checked: on,
               });
               if let Err(err) = kept {
                  write(Level::Info, &format!("{PLUGIN}: checkbox: {}", err.name()));
               }
               if on {
                  picker.checked.insert(row.id);
               } else {
                  picker.checked.remove(&row.id);
               }
            });
         },
         (tag, Event::Press) => {
            if let Some(index) = index_of(PERSON_REMOVE_TAGS, tag) {
               remove_entry(index, false);
            } else if let Some(index) = index_of(ROLE_REMOVE_TAGS, tag) {
               remove_entry(index, true);
            }
         },
         _ => {},
      }
   }

   fn discord_request(
      _tag: u32,
      _request: Request,
      body: &Body,
   ) -> discord_write_handler::RequestVerdict {
      for message in body.messages() {
         if message.reply_to().is_none() {
            continue;
         }
         if !message.reply_ping() {
            continue;
         }
         if let Err(err) = message.set_reply_ping(false) {
            write(Level::Warn, &format!("{PLUGIN}: {err:?}"));
         }
      }
      discord_write_handler::RequestVerdict::Keep
   }
}
