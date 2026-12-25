use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashMap,
};

use crate::{
   ADMINISTRATOR,
   EVERYONE,
   GREEN,
   GROUPS,
   RED,
   Role,
   big,
   colored,
   exports::velacord::plugin::ui_handler::Event,
   node,
   pad,
   roles_of,
   row_value,
   stack,
   unpad,
   velacord::plugin::{
      discord::get,
      host::sleep,
      json::{
         Kind,
         Value,
      },
      log::{
         Level,
         write,
      },
      stores::{
         Cell as Field,
         sql,
      },
      types::Icon,
      ui::{
         Align,
         Button,
         ButtonStyle,
         Choice,
         Component,
         Dialog,
         DialogSize,
         Lead,
         ListItem,
         Mounted,
         Node,
         Scroll,
         Select,
         SelectEntry,
         Space,
         Split,
         TextStyle,
         TintedIcon,
         copy,
         Person as Profile,
         open_dialog,
         open_url,
         toast,
      },
   },
};

pub const ROOT: u32 = 100;
const TABS: u32 = 101;
const COPY_ID: u32 = 102;
const COPY_COLOR: u32 = 103;
const ROLES: u32 = 1_000;
const MEMBERS: u32 = 100_000;

const SIDE: u32 = 210;
const HEIGHT: u32 = 460;
const PANE_HEIGHT: u32 = 380;
const MOST_IDS: usize = 100;
const SETTLE_MS: u32 = 200;
const PROFILE_GAP_MS: u32 = 600;
const NO_COLOR: u32 = 0x99_AAB5;
const MUTED: u32 = 0x94_9BA4;

const PERMISSIONS: &str = "permissions";
const PEOPLE: &str = "members";

#[derive(Clone)]
enum Name {
   Known(String),
   Missing,
   Loading,
}

#[derive(Clone)]
struct Person {
   id:     u64,
   name:   Name,
   avatar: String,
}

impl Person {
   fn missing(id: u64) -> Self {
      Self {
         id,
         name: Name::Missing,
         avatar: avatar_of(0, id, None, None),
      }
   }

   fn item(&self) -> ListItem {
      let (label, color) = match &self.name {
         Name::Known(name) => (name.as_str(), None),
         Name::Missing => ("Not loaded yet", Some(MUTED)),
         Name::Loading => ("Loading", Some(MUTED)),
      };
      ListItem {
         label: label.to_owned(),
         color,
         lead: Some(Lead::Picture(self.avatar.clone())),
         active: false,
         pressable: true,
         menu: vec![choice("Copy user ID", "Id")],
      }
   }
}

#[derive(Default)]
struct Holders {
   people:  Vec<Person>,
   total:   usize,
   partial: bool,
   offline: bool,
}

struct View {
   guild:    u64,
   roles:    Vec<Role>,
   rows:     Vec<Node>,
   persons:  Vec<Node>,
   picked:   usize,
   people:   bool,
   holders:  HashMap<u64, Holders>,
   counts:   Option<HashMap<u64, usize>>,
   pane:     Node,
   shown:    Option<Node>,
   mounted:  Option<Mounted>,
}

thread_local! {
   static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
   static OPENING: Cell<bool> = const { Cell::new(false) };
   static CARDS: Cell<bool> = const { Cell::new(false) };
}

pub const fn owns(tag: u32) -> bool {
   tag >= ROOT
}

fn hex(color: u32) -> String {
   format!("#{color:06x}")
}

fn choice(label: &str, icon: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   Some(Icon::Mana(icon.to_owned())),
      danger: false,
   }
}

#[derive(Clone, Copy)]
enum RoleAction {
   Members,
   Color,
   Id,
}

fn role_actions(role: &Role) -> Vec<(RoleAction, Choice)> {
   let mut actions = vec![(RoleAction::Members, choice("View members", "Group"))];
   if role.color != 0 {
      actions.push((RoleAction::Color, choice("Copy role color", "PaintPalette")));
   }
   actions.push((RoleAction::Id, choice("Copy role ID", "Id")));
   actions
}

fn role_item(role: &Role, active: bool) -> ListItem {
   ListItem {
      label: role.name.clone(),
      color: None,
      lead: Some(Lead::Dot(if role.color == 0 { NO_COLOR } else { role.color })),
      active,
      pressable: true,
      menu: role_actions(role).into_iter().map(|(_, row)| row).collect(),
   }
}

fn failed(err: crate::velacord::plugin::ui::UiError) -> String {
   err.name().to_owned()
}

fn scroll(height: u32) -> Result<Node, String> {
   node(&Component::Scroll(Scroll {
      max_height: Some(height),
      columns:    1,
   }))
}

fn button(tag: u32, label: &str) -> Result<Node, String> {
   Node::create(
      tag,
      &Component::Button(Button {
         label:    label.to_owned(),
         icon:     Some(Icon::Mana("Copy".to_owned())),
         style:    ButtonStyle::Ghost,
         active:   false,
         disabled: false,
      }),
   )
   .map_err(failed)
}

fn tabs(people: bool) -> Result<Node, String> {
   let entry = |value: &str, label: &str| {
      SelectEntry {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   };
   let select = Select {
      entries:  vec![entry(PERMISSIONS, "Permissions"), entry(PEOPLE, "Members")],
      selected: Some(if people { PEOPLE } else { PERMISSIONS }.to_owned()),
   };
   Node::create_segmented(TABS, &select)
      .or_else(|_| Node::create_select(TABS, &select))
      .map_err(failed)
}

fn permission_row(name: &str, own: bool, inherited: bool) -> Result<Node, String> {
   let (icon, color) = match (own, inherited) {
      (true, _) => ("CheckmarkLargeBold", GREEN),
      (false, true) => ("CheckmarkLargeBold", MUTED),
      (false, false) => ("XLargeBold", RED),
   };
   let label = if inherited && !own {
      format!("{name} (from {EVERYONE})")
   } else {
      name.to_owned()
   };
   Node::create_list_item(0, &ListItem {
      label,
      color: None,
      lead: Some(Lead::Glyph(TintedIcon {
         icon:  Icon::Mana(icon.to_owned()),
         color: Some(color),
      })),
      active: false,
      pressable: false,
      menu: Vec::new(),
   })
   .map_err(failed)
}

fn permission_list(role: &Role, everyone: u64) -> Result<Node, String> {
   let list = scroll(PANE_HEIGHT)?;
   let admin = role.permissions & (1 << ADMINISTRATOR) != 0;
   if admin {
      list.insert(
         &colored(
            "This role is an administrator. It has every permission in every channel.",
            TextStyle::Muted,
            None,
         )?,
         None,
      );
   }
   for (group, permissions) in GROUPS {
      let block = node(&Component::Column(stack(Space::None, Align::Stretch)))?;
      block.insert(&colored(group, TextStyle::Label, None)?, None);
      for (bit, name) in permissions {
         let own = admin || role.permissions & (1 << bit) != 0;
         block.insert(&permission_row(name, own, everyone & (1 << bit) != 0)?, None);
      }
      list.insert(&block, None);
   }
   Ok(list)
}

fn count_line(holders: &Holders) -> String {
   let shown = holders.people.len();
   let line = match holders.total.max(shown) {
      _ if holders.offline => {
         format!("Discord didn't answer. These are the {shown} it has already loaded on this device.")
      },
      0 => return "Nobody has this role.".to_owned(),
      1 => "1 member".to_owned(),
      total if holders.partial && total > shown => {
         format!("{total} members, showing {shown}. Discord gives at most {MOST_IDS} per role.")
      },
      total => format!("{total} members"),
   };
   if shown == 0 {
      return line;
   }
   format!("{line}\nClick someone to open their profile.")
}

fn member_list(
   role: &Role,
   guild: u64,
   holders: Option<&Holders>,
) -> Result<(Node, Vec<Node>), String> {
   let list = scroll(PANE_HEIGHT)?;
   let note = match holders {
      _ if role.id == guild => "Everyone on this server has this role.".to_owned(),
      None => "Loading members".to_owned(),
      Some(holders) => count_line(holders),
   };
   list.insert(&colored(&note, TextStyle::Muted, None)?, None);
   let block = node(&Component::Column(stack(Space::None, Align::Stretch)))?;
   let mut rows = Vec::new();
   for (tag, person) in (MEMBERS..).zip(holders.map_or(&[][..], |holders| &holders.people)) {
      let row = Node::create_list_item(tag, &person.item()).map_err(failed)?;
      let card = Profile {
         user:    person.id,
         guild:   Some(guild),
         channel: None,
      };
      CARDS.set(row.set_profile(Some(card)).is_ok());
      block.insert(&row, None);
      rows.push(row);
   }
   list.insert(&block, None);
   Ok((list, rows))
}

fn draw(view: &mut View) -> Result<(), String> {
   let Some(role) = view.roles.get(view.picked) else {
      return Ok(());
   };
   let everyone = view
      .roles
      .iter()
      .find(|other| other.id == view.guild)
      .map_or(0, |other| other.permissions);
   let column = node(&Component::Column(stack(Space::Sm, Align::Stretch)))?;
   let color = (role.color != 0).then_some(role.color);
   column.insert(&colored(&role.name, TextStyle::Heading, color)?, None);
   let bar = node(&Component::Row(stack(Space::Sm, Align::Center)))?;
   bar.insert(&tabs(view.people)?, None);
   bar.insert(&button(COPY_ID, "Copy ID")?, None);
   if color.is_some() {
      bar.insert(&button(COPY_COLOR, "Copy color")?, None);
   }
   column.insert(&bar, None);
   let body = if view.people {
      let (list, rows) = member_list(role, view.guild, view.holders.get(&role.id))?;
      view.persons = rows;
      list
   } else {
      view.persons.clear();
      let inherited = if role.id == view.guild { 0 } else { everyone };
      permission_list(role, inherited)?
   };
   column.insert(&body, None);
   if let Some(old) = view.shown.take() {
      view.pane.remove(&old);
   }
   view.pane.insert(&column, None);
   view.shown = Some(column);
   Ok(())
}

fn redraw() {
   let drawn = VIEW.with_borrow_mut(|view| view.as_mut().map_or(Ok(()), draw));
   if let Err(err) = drawn {
      write(Level::Warn, &format!("permissions-viewer: server window: {err}"));
   }
}

fn pick(index: usize) {
   VIEW.with_borrow_mut(|view| {
      let Some(view) = view.as_mut().filter(|view| view.picked != index) else {
         return;
      };
      let old = std::mem::replace(&mut view.picked, index);
      for (at, active) in [(old, false), (index, true)] {
         if let (Some(row), Some(role)) = (view.rows.get(at), view.roles.get(at))
            && let Err(err) = row.update_list_item(&role_item(role, active))
         {
            write(Level::Warn, &format!("permissions-viewer: role row: {}", err.name()));
         }
      }
   });
}

fn show_people(people: bool) {
   VIEW.with_borrow_mut(|view| {
      if let Some(view) = view.as_mut() {
         view.people = people;
      }
   });
}

fn picked() -> Option<(u64, Role)> {
   VIEW.with_borrow(|view| {
      let view = view.as_ref()?;
      Some((view.guild, view.roles.get(view.picked)?.clone()))
   })
}

fn role_at(index: usize) -> Option<Role> {
   VIEW.with_borrow(|view| view.as_ref()?.roles.get(index).cloned())
}

fn cell_text(cell: Option<&Field>) -> Option<String> {
   match cell? {
      Field::Text(text) => Some(text.clone()),
      Field::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Field::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

fn avatar_of(guild: u64, user: u64, server: Option<String>, own: Option<String>) -> String {
   match (server, own) {
      (Some(hash), _) => {
         format!(
            "https://cdn.discordapp.com/guilds/{guild}/users/{user}/avatars/{hash}.png?size=64"
         )
      },
      (None, Some(hash)) => {
         format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=64")
      },
      (None, None) => {
         format!("https://cdn.discordapp.com/embed/avatars/{}.png", (user >> 22) % 6)
      },
   }
}

const PERSON: &str = "json_extract(CAST(m.v AS TEXT), '$.nick'), json_extract(CAST(u.v AS TEXT), \
                      '$.global_name'), json_extract(CAST(u.v AS TEXT), '$.username'), \
                      json_extract(CAST(m.v AS TEXT), '$.avatar'), json_extract(CAST(u.v AS \
                      TEXT), '$.avatar'), json_extract(CAST(m.v AS TEXT), '$.roles')";

fn listed(roles: Option<String>, role: u64) -> bool {
   roles.is_some_and(|roles| {
      roles
         .split(|letter: char| !letter.is_ascii_digit())
         .any(|id| id.parse() == Ok(role))
   })
}

async fn people(
   guild: u64,
   role: Option<u64>,
   query: String,
   keys: Vec<String>,
) -> Result<Vec<Person>, String> {
   let rows = sql(query, keys).await?;
   let mut people = rows
      .rows
      .iter()
      .filter(|row| role.is_none_or(|role| listed(cell_text(row.get(6)), role)))
      .filter_map(|row| {
         let id = unpad(&cell_text(row.first())?);
         let name = (1..=3).find_map(|column| cell_text(row.get(column)))?;
         Some(Person {
            id,
            name: Name::Known(name),
            avatar: avatar_of(guild, id, cell_text(row.get(4)), cell_text(row.get(5))),
         })
      })
      .collect::<Vec<_>>();
   people.sort_by_cached_key(|person| {
      match &person.name {
         Name::Known(name) => name.to_lowercase(),
         Name::Missing | Name::Loading => String::new(),
      }
   });
   Ok(people)
}

async fn known_people(guild: u64, ids: &[u64]) -> Result<Vec<Person>, String> {
   if ids.is_empty() {
      return Ok(Vec::new());
   }
   let marks = vec!["?"; ids.len()].join(",");
   let query = format!(
      "SELECT u.k, {PERSON} FROM users u LEFT JOIN members m ON m.k = '{guild:020}:' || u.k WHERE \
       u.k IN ({marks})"
   );
   let mut people = people(guild, None, query, ids.iter().map(|id| pad(*id)).collect()).await?;
   let missing = ids
      .iter()
      .filter(|id| !people.iter().any(|person| person.id == **id))
      .map(|id| Person::missing(*id))
      .collect::<Vec<_>>();
   people.extend(missing);
   Ok(people)
}

async fn loaded_people(guild: u64, role: u64) -> Result<Vec<Person>, String> {
   let query = format!(
      "SELECT substr(m.k, 22), {PERSON} FROM members m LEFT JOIN users u ON u.k = substr(m.k, 22) \
       WHERE m.k LIKE ? AND instr(json_extract(CAST(m.v AS TEXT), '$.roles'), ?) > 0 LIMIT 500"
   );
   people(guild, Some(role), query, vec![format!("{guild:020}:%"), role.to_string()]).await
}

async fn ask(path: String) -> Option<Value> {
   match get(path.clone()).await {
      Ok(answer) if answer.status == 200 => Value::parse(&answer.body),
      Ok(answer) => {
         write(Level::Warn, &format!("permissions-viewer: {path} answered {}", answer.status));
         None
      },
      Err(err) => {
         write(Level::Warn, &format!("permissions-viewer: {path}: {err:?}"));
         None
      },
   }
}

async fn holders(guild: u64, role: u64, count: Option<usize>) -> Result<Holders, String> {
   let ids = ask(format!("/guilds/{guild}/roles/{role}/member-ids"))
      .await
      .filter(|ids| ids.kind() == Kind::Array)
      .map(|ids| {
         ids.items()
            .iter()
            .map(big)
            .filter(|id| *id != 0)
            .collect::<Vec<_>>()
      });
   let Some(ids) = ids else {
      let people = loaded_people(guild, role).await?;
      return Ok(Holders {
         total: people.len(),
         people,
         partial: false,
         offline: true,
      });
   };
   let partial = ids.len() >= MOST_IDS;
   Ok(Holders {
      people: known_people(guild, &ids).await?,
      total: count.unwrap_or(0).max(ids.len()),
      partial,
      offline: false,
   })
}

async fn counts(guild: u64) -> HashMap<u64, usize> {
   ask(format!("/guilds/{guild}/roles/member-counts"))
      .await
      .filter(|counts| counts.kind() == Kind::Object)
      .map(|counts| {
         counts
            .entries()
            .into_iter()
            .filter_map(|(role, count)| {
               Some((role.parse().ok()?, usize::try_from(count.unsigned()?).ok()?))
            })
            .collect()
      })
      .unwrap_or_default()
}

fn waiting(guild: u64, role: u64) -> bool {
   VIEW.with_borrow(|view| {
      view.as_ref().is_some_and(|view| {
         view.guild == guild
            && view.people
            && role != guild
            && !view.holders.contains_key(&role)
            && view.roles.get(view.picked).is_some_and(|picked| picked.id == role)
      })
   })
}

async fn load_people() {
   let Some((guild, role)) = picked().map(|(guild, role)| (guild, role.id)) else {
      return;
   };
   if !waiting(guild, role) {
      return;
   }
   sleep(SETTLE_MS).await;
   if !waiting(guild, role) {
      return;
   }
   if VIEW.with_borrow(|view| view.as_ref().is_some_and(|view| view.counts.is_none())) {
      let found = counts(guild).await;
      VIEW.with_borrow_mut(|view| {
         if let Some(view) = view.as_mut().filter(|view| view.guild == guild) {
            view.counts = Some(found);
         }
      });
   }
   if !waiting(guild, role) {
      return;
   }
   let count = VIEW.with_borrow(|view| view.as_ref()?.counts.as_ref()?.get(&role).copied());
   let found = holders(guild, role, count).await.unwrap_or_else(|err| {
      write(Level::Warn, &format!("permissions-viewer: members: {err}"));
      Holders {
         offline: true,
         ..Holders::default()
      }
   });
   VIEW.with_borrow_mut(|view| {
      if let Some(view) = view.as_mut().filter(|view| view.guild == guild) {
         view.holders.insert(role, found);
      }
   });
   if picked().is_some_and(|(open, now)| open == guild && now.id == role) {
      redraw();
   }
}

fn rename(role: u64, id: u64, change: impl FnOnce(&mut Person)) {
   VIEW.with_borrow_mut(|view| {
      let Some(view) = view.as_mut() else {
         return;
      };
      let open = view.people && view.roles.get(view.picked).is_some_and(|open| open.id == role);
      let Some((index, person)) = view
         .holders
         .get_mut(&role)
         .and_then(|holders| holders.people.iter_mut().enumerate().find(|(_, one)| one.id == id))
      else {
         return;
      };
      change(person);
      if open
         && let Some(row) = view.persons.get(index)
         && let Err(err) = row.update_list_item(&person.item())
      {
         write(Level::Warn, &format!("permissions-viewer: member row: {}", err.name()));
      }
   });
}

fn member_at(tag: u32) -> Option<(u64, u64, Person)> {
   let index = index_of(tag, MEMBERS)?;
   VIEW.with_borrow(|view| {
      let view = view.as_ref()?;
      let role = view.roles.get(view.picked)?.id;
      let person = view.holders.get(&role)?.people.get(index)?.clone();
      Some((view.guild, role, person))
   })
}

async fn show_name(guild: u64, role: u64, id: u64) {
   rename(role, id, |person| person.name = Name::Loading);
   let profile = ask(format!(
      "/users/{id}/profile?with_mutual_guilds=false&with_mutual_friends=false&guild_id={guild}"
   ))
   .await;
   let text = |part: &str, field: &str| {
      profile
         .as_ref()?
         .get(part)?
         .get(field)?
         .text()
         .filter(|text| !text.is_empty())
   };
   let name = text("guild_member", "nick")
      .or_else(|| text("user", "global_name"))
      .or_else(|| text("user", "username"));
   let Some(name) = name else {
      rename(role, id, |person| person.name = Name::Missing);
      toast("Couldn't load this member. Try again in a moment.");
      return;
   };
   let avatar = avatar_of(guild, id, text("guild_member", "avatar"), text("user", "avatar"));
   rename(role, id, |person| {
      person.name = Name::Known(name);
      person.avatar = avatar;
   });
}

async fn open_page(person: &Person) {
   if OPENING.replace(true) {
      return;
   }
   if let Err(err) = open_url(&format!("discord://-/users/{}", person.id)) {
      write(Level::Warn, &format!("permissions-viewer: profile: {}", err.name()));
      toast("Couldn't open this profile. Try again in a moment.");
   }
   sleep(PROFILE_GAP_MS).await;
   OPENING.set(false);
}

async fn open_person(guild: u64, role: u64, person: &Person) {
   if !CARDS.get() {
      open_page(person).await;
   }
   if matches!(person.name, Name::Missing) {
      show_name(guild, role, person.id).await;
   }
}

fn copy_color(role: &Role) {
   copy(&hex(role.color));
   toast("Copied role color");
}

fn copy_id(role: &Role) {
   copy(&role.id.to_string());
   toast("Copied role ID");
}

fn index_of(tag: u32, first: u32) -> Option<usize> {
   usize::try_from(tag.checked_sub(first)?).ok()
}

pub async fn event(tag: u32, event: Event) {
   match (tag, event) {
      (ROOT, Event::Dismissed) => VIEW.set(None),
      (TABS, Event::Input(value)) => {
         show_people(value == PEOPLE);
         redraw();
         load_people().await;
      },
      (COPY_ID, Event::Press) => {
         if let Some((_, role)) = picked() {
            copy_id(&role);
         }
      },
      (COPY_COLOR, Event::Press) => {
         if let Some((_, role)) = picked() {
            copy_color(&role);
         }
      },
      (MEMBERS.., Event::Input(_)) => {
         if let Some((_, _, person)) = member_at(tag) {
            copy(&person.id.to_string());
            toast("Copied user ID");
         }
      },
      (MEMBERS.., Event::Press) => {
         if let Some((guild, role, person)) = member_at(tag) {
            open_person(guild, role, &person).await;
         }
      },
      (ROLES..MEMBERS, Event::Press) => {
         if let Some(index) = index_of(tag, ROLES) {
            pick(index);
            redraw();
            load_people().await;
         }
      },
      (ROLES..MEMBERS, Event::Input(row)) => {
         let Some((index, role)) =
            index_of(tag, ROLES).and_then(|index| Some((index, role_at(index)?)))
         else {
            return;
         };
         let action = row
            .parse::<usize>()
            .ok()
            .and_then(|row| role_actions(&role).get(row).map(|(action, _)| *action));
         match action {
            Some(RoleAction::Members) => {
               pick(index);
               show_people(true);
               redraw();
               load_people().await;
            },
            Some(RoleAction::Color) => copy_color(&role),
            Some(RoleAction::Id) => copy_id(&role),
            None => {},
         }
      },
      _ => {},
   }
}

fn server_name(guild: &Value) -> Option<String> {
   guild
      .get("properties")
      .and_then(|properties| properties.get("name"))
      .or_else(|| guild.get("name"))
      .and_then(|name| name.text())
      .filter(|name| !name.is_empty())
}

pub async fn show(guild: u64) -> Result<(), String> {
   let info = row_value("guilds", &pad(guild))
      .await?
      .ok_or("Discord hasn't loaded this server yet. Open it once and try again.")?;
   let mut roles = roles_of(&info);
   if roles.is_empty() {
      return Err("Discord hasn't loaded the roles of this server yet. Open it once and try again.".to_owned());
   }
   roles.sort_by_key(|role| (role.id == guild, std::cmp::Reverse(role.position), role.id));

   let root = Node::create_split(ROOT, Split {
      side:   SIDE,
      height: Some(HEIGHT),
   }).map_err(failed)?;
   let side = scroll(HEIGHT)?;
   let list = node(&Component::Column(stack(Space::None, Align::Stretch)))?;
   let mut rows = Vec::with_capacity(roles.len());
   for (index, (tag, role)) in (ROLES..MEMBERS).zip(&roles).enumerate() {
      let row = Node::create_list_item(tag, &role_item(role, index == 0)).map_err(failed)?;
      list.insert(&row, None);
      rows.push(row);
   }
   side.insert(&list, None);
   root.insert(&side, None);
   let pane = node(&Component::Column(stack(Space::None, Align::Stretch)))?;
   root.insert(&pane, None);

   let title = server_name(&info).map_or_else(
      || "Permissions".to_owned(),
      |name| format!("Permissions · {name}"),
   );
   let mut view = View {
      guild,
      roles,
      rows,
      persons: Vec::new(),
      picked: 0,
      people: false,
      holders: HashMap::new(),
      counts: None,
      pane,
      shown: None,
      mounted: None,
   };
   draw(&mut view)?;
   let mounted = open_dialog(
      &Dialog {
         title,
         subtitle: None,
         size: DialogSize::Large,
      },
      &root,
      None,
   )
   .map_err(failed)?;
   view.mounted = Some(mounted);
   VIEW.set(Some(view));
   Ok(())
}
