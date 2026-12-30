mod kit;
use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Icon,
   Spot,
   Tree,
   Verdict,
   app,
   build,
   commands,
   commands::{
      Call,
      Slash,
   },
   data,
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   names,
   past,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   screen::{
      Dialog,
      DialogSize,
      Shown,
   },
   stay,
   store,
   tweaks,
   tweaks::{
      Dial,
      Kept,
      Tweak,
   },
   view::{
      ButtonLook,
      Check,
      Gap,
      Lettering,
      Node,
      Part,
      Touch,
   },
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

velacord_sdk::options! {
   people = people,
      "People",
      "Replies to these people follow the choice below. You can also right-click someone";

   roles = anything,
      "Roles",
      "Role IDs. Replies to someone with one of these roles in that server follow the choice below. You can also right-click a server icon";

   who = one_of Who {
      *Listed "Only the people and roles listed",
      Others "Everyone except the people and roles listed",
   },
      "Who gets pinged",
      "Whose replies start with the ping on. Everyone else starts with it off";

   shift_pings as "shift_pings" = switch(on),
      "Shift+Reply pings",
      "Hold Shift when you click Reply to flip the ping. Off: Shift always skips the ping";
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
   _mounted: Shown,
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
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   quiet:    Option<Kept>,
   rules:    Vec<Kept>,
   people:   BTreeSet<u64>,
   roles:    BTreeSet<u64>,
   menus:    Vec<menus::Entry>,
   picker:   Option<Picker>,
   overview: Option<Overview>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn ids(list: &str) -> BTreeSet<u64> {
   list
      .split([',', ' ', '\n'])
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load(key: &str) -> BTreeSet<u64> {
   store::load::<Tree>(key)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save(key: &str, picked: &BTreeSet<u64>) -> bool {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   match store::write(key, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("{PLUGIN}: saving {key}: {err:?}"));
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
   names.extend(
      all_people(options)
         .into_iter()
         .map(|person| Dial::ReplyPingFor(person).to_string()),
   );
   names.extend(
      all_roles(options)
         .into_iter()
         .map(|role| Dial::ReplyPingRole(role).to_string()),
   );
   let rules = names
      .iter()
      .filter_map(|name| tweaks::take(name).noted(name))
      .collect();
   STATE.with_borrow_mut(|state| state.rules = rules);
}

fn ping_label(who: Who) -> &'static str {
   match who {
      Who::Listed => "Ping on reply",
      Who::Others => "Don't ping on reply",
   }
}

fn row_for_menu(label: &str, icon: Option<&str>, conditional: bool) -> Row {
   Row::of(Choice {
      label:  label.to_owned(),
      icon:   icon.map(|name| Icon::Named(name.to_owned())),
      danger: false,
   })
   .asking_if(conditional)
}

fn add_menus(who: Who) {
   let rows = [
      (
         MENU_ADD,
         On::Person,
         row_for_menu(ping_label(who), Some("At"), true),
      ),
      (
         MENU_REMOVE,
         On::Person,
         row_for_menu(ping_label(who), Some("CheckmarkLarge"), true),
      ),
      (
         MENU_ROLES,
         On::Guild,
         row_for_menu("Reply pings for roles…", Some("Bell"), false),
      ),
   ];
   let menus = rows
      .into_iter()
      .filter_map(|(tag, target, row)| {
         menus::add(tag, target, &row).noted("the menu stays without its row")
      })
      .collect();
   STATE.with_borrow_mut(|state| state.menus = menus);
}

fn strip_every_ping() {
   stay(rest::hold_requests(
      0u32,
      &Route::to(Endpoint::Messages).only(Method::Post),
   ));
}

async fn text_that_comes_first(query: &str, args: Vec<String>) -> Option<String> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows.first()?.text(0),
      Err(err) => {
         app::warn(&format!(
            "{PLUGIN}: what Discord keeps can't be read: {err}"
         ));
         None
      },
   }
}

async fn name_of_user(user: u64) -> String {
   let name = names::find_person(user).await;
   name.unwrap_or_else(|| user.to_string())
}

async fn role_name(role: u64) -> String {
   let found = text_that_comes_first(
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

async fn roles_of_server(guild: u64) -> Vec<Role> {
   let Some(text) = text_that_comes_first(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await
   else {
      return Vec::new();
   };
   let Some(value) = Tree::parse(&text) else {
      return Vec::new();
   };
   let items = match value.sort() {
      data::Kind::List => value.items(),
      data::Kind::Object => value.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   let mut roles = items
      .iter()
      .filter_map(|role| {
         Some(Role {
            id:       role.id("id")?,
            name:     role
               .text("name")
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "Unnamed role".to_owned()),
            color:    role
               .id("color")
               .and_then(|color| u32::try_from(color).ok())
               .filter(|&color| color != 0),
            position: role.whole("position").unwrap_or(0),
         })
      })
      .filter(|role| role.id != guild)
      .collect::<Vec<_>>();
   roles.sort_by(|a, b| b.position.cmp(&a.position).then(a.id.cmp(&b.id)));
   roles
}

fn tag_of(base: u32, index: usize) -> Option<u32> {
   u32::try_from(index)
      .ok()
      .filter(|&at| at < TAG_BLOCK)
      .map(|at| base + at)
}

fn index_of(base: u32, tag: u32) -> Option<usize> {
   tag.checked_sub(base)
      .filter(|&at| at < TAG_BLOCK)
      .and_then(|at| usize::try_from(at).ok())
}

fn role_row(tag: u32, role: &Role, checked: bool) -> Option<(Node, Node)> {
   let row = kit::row(Gap::Small)?;
   build::add(&row, kit::text(DOT, Lettering::Normal, role.color));
   let checkbox = build::checkbox(tag, &role.name, checked)?;
   row.put(&checkbox, None);
   Some((row, checkbox))
}

async fn open_picker(guild: u64) {
   let roles = roles_of_server(guild).await;
   if roles.is_empty() {
      screen::toast("No roles found for this server yet. Open the server once and try again");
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
      let root = build::column(0, Gap::Medium)?;
      let mut nodes = Vec::new();
      if roles.len() >= SEARCH_FROM {
         let search = kit::search(SEARCH, "Search roles")?;
         root.put(&search, None);
         nodes.push(search);
      }
      let list = kit::scroll(LIST_HEIGHT)?;
      let column = build::column(0, Gap::Tiny)?;
      list.put(&column, None);
      root.put(&list, None);
      let mut rows = Vec::new();
      for (index, role) in roles.iter().enumerate() {
         let Some(tag) = tag_of(ROLE_TAGS, index) else {
            break;
         };
         let (row, checkbox) = role_row(tag, role, listed.contains(&role.id))?;
         column.put(&row, None);
         rows.push(RoleRow {
            id: role.id,
            label: role.name.clone(),
            name: role.name.to_lowercase(),
            row,
            checkbox,
            shown: true,
         });
      }
      let footer = kit::row(Gap::Small)?;
      build::add(&footer, build::button(CANCEL, "Cancel", ButtonLook::Second));
      build::add(&footer, build::button(SAVE, "Save", ButtonLook::Main));
      nodes.push(list);
      Some((root, column, footer, rows, nodes))
   })();
   let Some((root, column, footer, rows, mut nodes)) = built else {
      screen::toast("The role list could not be opened");
      return;
   };
   let dialog = Dialog {
      title:    "Reply pings for roles".to_owned(),
      subtitle: Some(hint.to_owned()),
      size:     DialogSize::Small,
   };
   match screen::open_dialog(&dialog, &root, Some(&footer)) {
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
         app::warn(&format!("{PLUGIN}: dialog: {}", err.name()));
         screen::toast("The role list could not be opened");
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
            picker.list.take(&row.row);
            row.shown = false;
         }
      }
      for row in &mut picker.rows {
         if row.name.contains(&wanted) {
            picker.list.put(&row.row, None);
            row.shown = true;
         }
      }
   });
}

fn save_roles() {
   let options = Options::load();
   let stands_in_settings = ids(&options.roles);
   let outcome = STATE.with_borrow_mut(|state| {
      let picker = state.picker.take()?;
      let roles_of_server = picker
         .rows
         .iter()
         .map(|row| row.id)
         .collect::<BTreeSet<_>>();
      state.roles.retain(|role| !roles_of_server.contains(role));
      state
         .roles
         .extend(picker.checked.difference(&stands_in_settings));
      let stuck = roles_of_server
         .iter()
         .any(|role| stands_in_settings.contains(role) && !picker.checked.contains(role));
      app::note(&format!("{PLUGIN}: saved roles for {}", picker.guild));
      Some((save(ROLES_KEY, &state.roles), stuck))
   });
   let Some((saved, stuck)) = outcome else {
      return;
   };
   apply(&options);
   if !saved {
      screen::toast("The roles weren't saved");
   } else if stuck {
      screen::toast("Saved. Some roles are in the plugin settings, remove them there");
   } else {
      screen::toast("Saved");
   }
}

fn toggle_person(user: u64) {
   let options = Options::load();
   if ids(&options.people).contains(&user) {
      screen::toast("This person is in the plugin settings. Remove them there");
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
      screen::toast("Your change wasn't saved");
   } else if added {
      screen::toast("Added to your reply ping list");
   } else {
      screen::toast("Removed from your reply ping list");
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
   let row = kit::row(Gap::Small)?;
   build::add(&row, kit::text(name, Lettering::Normal, None));
   match tag {
      Some(tag) => build::add(&row, build::button(tag, "Remove", ButtonLook::Bare)),
      None => build::add(&row, kit::text("in settings", Lettering::Quiet, None)),
   }
   Some(row)
}

async fn open_overview() {
   let options = Options::load();
   let (picked_people, picked_roles) =
      STATE.with_borrow(|state| (state.people.clone(), state.roles.clone()));
   let mut lines = Vec::new();
   for user in all_people(&options) {
      lines.push((
         user,
         false,
         name_of_user(user).await,
         picked_people.contains(&user),
      ));
   }
   for role in all_roles(&options) {
      lines.push((
         role,
         true,
         role_name(role).await,
         picked_roles.contains(&role),
      ));
   }
   STATE.with_borrow_mut(|state| state.overview = None);
   let Some(root) = build::column(0, Gap::Medium) else {
      screen::toast("The list could not be opened");
      return;
   };
   build::add(
      &root,
      kit::text(&summary(&options), Lettering::Normal, None),
   );
   let mut entries = Vec::new();
   let mut nodes = Vec::new();
   let mut shown = None;
   if lines.is_empty() {
      build::add(
         &root,
         kit::text("Nobody is listed yet.", Lettering::Quiet, None),
      );
   } else if let (Some(list), Some(column)) =
      (kit::scroll(LIST_HEIGHT), build::column(0, Gap::Tiny))
   {
      list.put(&column, None);
      root.put(&list, None);
      for (id, role, name, removable) in &lines {
         let base = if *role {
            ROLE_REMOVE_TAGS
         } else {
            PERSON_REMOVE_TAGS
         };
         let tag = removable.then(|| tag_of(base, entries.len())).flatten();
         let Some(row) = entry_row(name, tag) else {
            continue;
         };
         column.put(&row, None);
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
   build::add(
      &root,
      kit::text(
         "Right-click someone to add them, or a server icon for its roles. Who gets pinged and Shift+Reply are in the plugin settings.",
         Lettering::Quiet,
         None,
      ),
   );
   let Some(footer) = kit::row(Gap::Small) else {
      return;
   };
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   let dialog = Dialog {
      title:    "Reply pings".to_owned(),
      subtitle: None,
      size:     DialogSize::Small,
   };
   match screen::open_dialog(&dialog, &root, Some(&footer)) {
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
         app::warn(&format!("{PLUGIN}: dialog: {}", err.name()));
         screen::toast("The list could not be opened");
      },
   }
}

fn take_entry_out(index: usize, role: bool) {
   let saved = STATE.with_borrow_mut(|state| {
      let overview = state.overview.as_mut()?;
      let entry = overview
         .entries
         .get_mut(index)
         .filter(|entry| entry.role == role && !entry.gone)?;
      if let Some(list) = &overview.list {
         list.take(&entry.row);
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
   screen::toast(if saved {
      "Removed"
   } else {
      "Your change wasn't saved"
   });
}

struct NoReplyMention;

#[velacord_sdk::plugin(
   options: Options,
   description: "Pick who your replies ping. Everyone else starts with the ping off. Click the @ in the reply bar or hold Shift when you click Reply to ping anyway. Add people with a right-click, roles from a server icon, and see the list with /noreply. Where Velacord can't change the reply bar, replies never ping",
   warning: "Saves the IDs of the people and roles you pick on this PC",
   version: "0.4.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoReplyMention {
   async fn start() -> Result<(), String> {
      match tweaks::take(Tweak::ReplyPingOff) {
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
            Slash::new("noreply", "Show who your replies ping").offer(COMMAND);
         },
         Err(err) => {
            app::note(&format!("{PLUGIN}: {}, replies never ping", err.name()));
            strip_every_ping();
            if store::read(TOLD_KEY).is_none() {
               screen::toast(
                  "No Reply Mention can't change the reply bar in this Discord version. Your replies won't ping, even when the bar shows @ON",
               );
               if let Err(err) = store::write(TOLD_KEY, "true") {
                  app::warn(&format!("{PLUGIN}: saving {TOLD_KEY}: {err:?}"));
               }
            }
         },
      }
      Ok(())
   }

   async fn changed(key: OptionsKey, options: Options) {
      if STATE.with_borrow(|state| state.quiet.is_none()) {
         return;
      }
      apply(&options);
      if key == OptionsKey::Who {
         add_menus(options.who);
      }
   }

   fn row_fits(tag: u32, _target: On, id: u64) -> bool {
      if tag == MENU_ROLES {
         return true;
      }
      if Some(id) == app::me() {
         return false;
      }
      let listed = all_people(&Options::load()).contains(&id);
      match tag {
         MENU_ADD => !listed,
         MENU_REMOVE => listed,
         _ => false,
      }
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         MENU_ADD | MENU_REMOVE => toggle_person(id),
         MENU_ROLES => open_picker(id).await,
         _ => {},
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_overview().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (SEARCH, Touch::Typed(typed)) => filter_roles(&typed),
         (SAVE, Touch::Pressed) => save_roles(),
         (CANCEL, Touch::Pressed) => STATE.with_borrow_mut(|state| state.picker = None),
         (CLOSE, Touch::Pressed) => STATE.with_borrow_mut(|state| state.overview = None),
         (_, Touch::Closed) => {
            STATE.with_borrow_mut(|state| {
               state.picker = None;
               state.overview = None;
            })
         },
         (tag, Touch::Switched(on)) => {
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
               let kept = row.checkbox.change(&Part::Checkbox(Check {
                  label: row.label.clone(),
                  on:    on,
               }));
               if let Err(err) = kept {
                  app::note(&format!("{PLUGIN}: checkbox: {}", err.name()));
               }
               if on {
                  picker.checked.insert(row.id);
               } else {
                  picker.checked.remove(&row.id);
               }
            });
         },
         (tag, Touch::Pressed) => {
            if let Some(index) = index_of(PERSON_REMOVE_TAGS, tag) {
               take_entry_out(index, false);
            } else if let Some(index) = index_of(ROLE_REMOVE_TAGS, tag) {
               take_entry_out(index, true);
            }
         },
         _ => {},
      }
   }

   fn asked(_tag: u32, _request: Request, body: &Tree) -> Verdict {
      let mut messages = body.messages();
      messages.retain(|message| message.replies_to().is_some() && message.pings_on_reply());
      for failed in messages
         .iter()
         .filter_map(|reply| reply.ping_on_reply(false).err())
      {
         app::warn(&format!("{PLUGIN}: {failed:?}"));
      }
      Verdict::Keep
   }
}
