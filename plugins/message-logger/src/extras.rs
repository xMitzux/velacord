use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      VecDeque,
   },
};

use crate::exports::velacord::plugin::ui_handler::Event;
use crate::velacord::plugin::{
   commands::{
      Command,
      register,
   },
   host::{
      current_user,
      defer,
      local_offset,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   types::Icon,
   ui::{
      Action,
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Choice,
      Component,
      Input,
      InputStyle,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Scroll,
      Select,
      SelectEntry,
      Space,
      Stack,
      Text,
      TextStyle,
      add_menu_action,
      copy,
      notify,
      open_page,
      toast,
   },
};

use super::{
   Entry,
   Hook,
   Options,
   STATE,
   cache::{
      cell_text,
      rows,
   },
   clear_channel_logs,
   confirm,
   confirm_clear,
   events::fill,
   logged_channel_ids,
   markup::Clock,
   memory::last_at,
   read_account,
   read_saved,
   redraw_all,
};

const GHOSTS_LIMIT: usize = 200;
const SHOWN_LIMIT: usize = 100;
const SNIPPET_CHARS: usize = 160;
const IGNORED_PREFIX: &str = "menuIgnored:";
const REGISTERED_CHILDREN: u32 = 1;
const CLEAR_CHILD: u32 = REGISTERED_CHILDREN + 1;
const DM_KEYS: &str = "00000000000000000000:%";
const RED: u32 = 0xED_4245;
const GOLD: u32 = 0xF6_C453;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Clone)]
struct Ghost {
   account: u64,
   id:      u64,
   at:      u64,
   author:  Option<u64>,
   channel: Option<u64>,
   guild:   Option<u64>,
   content: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
   Deleted,
   Edited,
   Ghosts,
}

impl Filter {
   fn parse(value: &str) -> Self {
      match value {
         "edited" => Self::Edited,
         "ghosts" => Self::Ghosts,
         _ => Self::Deleted,
      }
   }

   const fn value(self) -> &'static str {
      match self {
         Self::Deleted => "deleted",
         Self::Edited => "edited",
         Self::Ghosts => "ghosts",
      }
   }
}

struct LogsPage {
   _mounted: Mounted,
   scroll:   Node,
   list:     Node,
   filter:   Filter,
   search:   String,
   shown:    String,
}

#[derive(Default)]
struct Ignored {
   users:    BTreeSet<u64>,
   channels: BTreeSet<u64>,
   guilds:   BTreeSet<u64>,
}

#[derive(Default)]
struct Extras {
   ghosts:  VecDeque<Ghost>,
   ignored: Ignored,
   dms:     HashMap<u64, u64>,
   menus:   Vec<Action>,
   command: Option<Command>,
   page:    Option<LogsPage>,
}

thread_local! {
   static EXTRAS: RefCell<Extras> = RefCell::default();
}

const fn target_name(target: MenuTarget) -> &'static str {
   match target {
      MenuTarget::User => "users",
      MenuTarget::Channel => "channels",
      MenuTarget::Guild => "guilds",
   }
}

fn load_ignored(target: MenuTarget) -> BTreeSet<u64> {
   storage::get(&format!("{IGNORED_PREFIX}{}", target_name(target)))
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_ignored(target: MenuTarget, ids: &BTreeSet<u64>) {
   let list = ids.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   let key = format!("{IGNORED_PREFIX}{}", target_name(target));
   if let Err(err) = storage::set(&key, &format!("[{list}]")) {
      write(Level::Warn, &format!("saving the skip list: {err:?}"));
   }
}

fn list_mut(ignored: &mut Ignored, target: MenuTarget) -> &mut BTreeSet<u64> {
   match target {
      MenuTarget::User => &mut ignored.users,
      MenuTarget::Channel => &mut ignored.channels,
      MenuTarget::Guild => &mut ignored.guilds,
   }
}

pub fn menu_ignored(author: Option<u64>, channel: Option<u64>, guild: Option<u64>) -> bool {
   EXTRAS.with_borrow(|extras| {
      let ignored = &extras.ignored;
      author.is_some_and(|id| ignored.users.contains(&id))
         || channel.is_some_and(|id| ignored.channels.contains(&id))
         || guild.is_some_and(|id| ignored.guilds.contains(&id))
   })
}

pub fn ignores_servers() -> bool {
   EXTRAS.with_borrow(|extras| !extras.ignored.guilds.is_empty())
}

fn is_ignored(target: MenuTarget, id: u64) -> bool {
   match target {
      MenuTarget::User => menu_ignored(Some(id), None, None),
      MenuTarget::Channel => menu_ignored(None, Some(id), None),
      MenuTarget::Guild => menu_ignored(None, None, Some(id)),
   }
}

const fn child_label(target: MenuTarget, ignored: bool) -> &'static str {
   match (target, ignored) {
      (MenuTarget::User, false) => "Don't log this person",
      (MenuTarget::User, true) => "Log this person again",
      (MenuTarget::Channel, false) => "Don't log this channel",
      (MenuTarget::Channel, true) => "Log this channel again",
      (MenuTarget::Guild, false) => "Don't log this server",
      (MenuTarget::Guild, true) => "Log this server again",
   }
}

pub fn start() {
   let mut menus = Vec::new();
   for (hook, target) in [
      (Hook::UserMenu, MenuTarget::User),
      (Hook::ChannelMenu, MenuTarget::Channel),
      (Hook::GuildMenu, MenuTarget::Guild),
   ] {
      let row = MenuAction {
         row:         Choice {
            label:  "Message logger".to_owned(),
            icon:   Some(Icon::Mana("Transcript".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    vec![Choice {
            label:  child_label(target, false).to_owned(),
            icon:   None,
            danger: false,
         }],
      };
      match add_menu_action(hook.into(), target, &row) {
         Ok(action) => menus.push(action),
         Err(err) => write(Level::Info, &format!("no message logger menu row: {}", err.name())),
      }
   }
   let command = register(
      Hook::LogsCommand.into(),
      "messagelogs",
      "Opens the deleted and edited messages Message Logger kept",
      None,
   )
   .inspect_err(|err| write(Level::Info, &format!("no /messagelogs: {err:?}")))
   .ok();
   let ignored = Ignored {
      users:    load_ignored(MenuTarget::User),
      channels: load_ignored(MenuTarget::Channel),
      guilds:   load_ignored(MenuTarget::Guild),
   };
   EXTRAS.with_borrow_mut(|extras| {
      extras.menus = menus;
      extras.command = command;
      extras.ignored = ignored;
   });
}

pub async fn load_dms(wait: u64) {
   sleep(u32::try_from(wait).unwrap_or(0)).await;
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
                channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1";
   let found = rows(query.to_owned(), vec![DM_KEYS.to_owned()]).await;
   let dms = found
      .iter()
      .filter_map(|row| {
         let channel = cell_text(row.first())?.parse().ok()?;
         let user = cell_text(row.get(1))?.parse().ok()?;
         Some((channel, user))
      })
      .collect::<Vec<(u64, u64)>>();
   EXTRAS.with_borrow_mut(|extras| extras.dms.extend(dms));
}

fn logged_channels(target: MenuTarget, id: u64) -> BTreeSet<u64> {
   read_account();
   let account = STATE.with_borrow(|state| state.account);
   let mut channels = logged_channel_ids();
   EXTRAS.with_borrow(|extras| {
      let ghosts = extras.ghosts.iter().filter(|ghost| Some(ghost.account) == account);
      channels.extend(ghosts.filter_map(|ghost| ghost.channel));
      channels.retain(|channel| {
         match target {
            MenuTarget::User => extras.dms.get(channel) == Some(&id),
            MenuTarget::Channel => *channel == id,
            MenuTarget::Guild => false,
         }
      });
   });
   channels
}

const fn place_name(target: MenuTarget) -> &'static str {
   match target {
      MenuTarget::User => "in your DM",
      MenuTarget::Channel | MenuTarget::Guild => "in this channel",
   }
}

pub fn menu_children(target: MenuTarget, id: u64) -> Vec<Choice> {
   let mut children = vec![Choice {
      label:  child_label(target, is_ignored(target, id)).to_owned(),
      icon:   None,
      danger: false,
   }];
   if !logged_channels(target, id).is_empty() {
      children.push(Choice {
         label:  format!("Clear logs {}", place_name(target)),
         icon:   None,
         danger: true,
      });
   }
   children
}

pub async fn menu_action(child: Option<u32>, target: MenuTarget, id: u64) {
   if child == Some(CLEAR_CHILD) {
      clear_place(target, id).await;
   } else {
      menu_toggle(target, id);
   }
}

async fn clear_place(target: MenuTarget, id: u64) {
   let place = place_name(target);
   let body = "Message Logger forgets every deleted message, edit history and ghost ping it kept there, saved ones \
               included. Other chats keep their logs, and so do other plugins like Message Vault.";
   if !confirm(&format!("Clear the logs {place}?"), body).await {
      return;
   }
   read_saved();
   let channels = logged_channels(target, id);
   clear_channel_logs(&channels);
   EXTRAS.with_borrow_mut(|extras| {
      extras
         .ghosts
         .retain(|ghost| !ghost.channel.is_some_and(|channel| channels.contains(&channel)));
   });
   refresh_page().await;
   toast(&format!("Logs {place} cleared. Deleted messages can take a few seconds to disappear"));
}

fn menu_toggle(target: MenuTarget, id: u64) {
   let now_ignored = EXTRAS.with_borrow_mut(|extras| {
      let list = list_mut(&mut extras.ignored, target);
      let ignored = if list.remove(&id) {
         false
      } else {
         list.insert(id);
         true
      };
      save_ignored(target, list);
      ignored
   });
   redraw_all();
   toast(if now_ignored {
      "Message Logger will skip this from now on"
   } else {
      "Message Logger will keep logging this"
   });
}

fn mentions_me(entry: &Entry, me: u64) -> bool {
   let plain = [format!("<@{me}>"), format!("<@!{me}>")];
   if plain.iter().any(|mention| entry.content.contains(mention.as_str())) {
      return true;
   }
   entry
      .message
      .as_deref()
      .and_then(Value::parse)
      .and_then(|snapshot| snapshot.get("mentions"))
      .is_some_and(|list| {
         list
            .items()
            .iter()
            .any(|user| user.get("id").and_then(|id| id.unsigned()) == Some(me))
      })
}

pub fn watch_delete(id: u64) {
   if !Options::load().ghost_pings {
      return;
   }
   let Some(me) = current_user() else {
      return;
   };
   let known = STATE.with_borrow(|state| {
      state
         .seen
         .get(&id)
         .map(|entry| entry.author != Some(me) && entry.message.is_some() && mentions_me(entry, me))
   });
   if known != Some(false) {
      defer(Hook::GhostPing.into(), id);
   }
}

fn snippet(text: &str) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= SNIPPET_CHARS {
      return flat;
   }
   format!("{}…", flat.chars().take(SNIPPET_CHARS).collect::<String>().trim_end())
}

pub async fn user_names(ids: &[u64]) -> HashMap<u64, String> {
   if ids.is_empty() {
      return HashMap::new();
   }
   let marks = vec!["?"; ids.len()].join(",");
   let query = format!(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
       '$.username') FROM users WHERE k IN ({marks})"
   );
   rows(query, ids.iter().map(|id| format!("{id:020}")).collect())
      .await
      .into_iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?.parse::<u64>().ok()?;
         Some((id, cell_text(row.get(1)).or_else(|| cell_text(row.get(2)))?))
      })
      .collect()
}

pub async fn channel_names(ids: &[u64]) -> HashMap<u64, String> {
   let mut found = HashMap::new();
   for id in ids {
      let query = "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1";
      if let Some(name) = rows(query.to_owned(), vec![format!("%:{id:020}")])
         .await
         .first()
         .and_then(|row| cell_text(row.first()))
      {
         found.insert(*id, name);
      }
   }
   found
}

fn author_name(entry: &Entry) -> Option<String> {
   let snapshot = Value::parse(entry.message.as_deref()?)?;
   let author = snapshot.get("author")?;
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.get(key).and_then(|value| value.text()).filter(|text| !text.is_empty()))
}

pub async fn ghost_ping(id: u64) {
   let Some(me) = current_user() else {
      return;
   };
   let channel = STATE.with_borrow(|state| state.seen.get(&id).and_then(|entry| entry.channel));
   fill(id, channel).await;
   let Some(entry) = STATE.with_borrow(|state| state.seen.get(&id).cloned()) else {
      return;
   };
   if entry.author == Some(me) || !mentions_me(&entry, me) {
      return;
   }
   if super::excluded(&Options::load(), entry.author, entry.channel, entry.guild, entry.bot) {
      return;
   }
   let ghost = Ghost {
      account: me,
      id,
      at: now(),
      author: entry.author,
      channel: entry.channel,
      guild: entry.guild,
      content: entry.content.clone(),
   };
   EXTRAS.with_borrow_mut(|extras| {
      if extras.ghosts.iter().any(|known| known.id == id && known.account == me) {
         return;
      }
      if extras.ghosts.len() >= GHOSTS_LIMIT {
         extras.ghosts.pop_front();
      }
      extras.ghosts.push_back(ghost);
   });
   let name = match author_name(&entry) {
      Some(name) => name,
      None => {
         let ids = entry.author.into_iter().collect::<Vec<_>>();
         user_names(&ids).await.into_values().next().unwrap_or_else(|| "Someone".to_owned())
      },
   };
   let place = match entry.channel {
      Some(channel) if entry.guild.is_some() => {
         channel_names(&[channel])
            .await
            .remove(&channel)
            .map_or_else(|| "a server".to_owned(), |name| format!("#{name}"))
      },
      _ => "your DMs".to_owned(),
   };
   let text = snippet(&entry.content);
   let body = if text.is_empty() {
      format!("In {place}")
   } else {
      format!("In {place}: {text}")
   };
   notify(&format!("Ghost ping from {name}"), Some(&body), false);
   refresh_page().await;
}

fn local_seconds(at: u64) -> (i64, i64) {
   let offset = local_offset(at).map_or(0, i64::from);
   (i64::try_from(at / 1000).unwrap_or(0) + offset, offset)
}

pub fn clock() -> Clock {
   Clock {
      now:    now(),
      offset: local_offset,
   }
}

pub fn time_of_day(at: u64) -> String {
   let in_day = local_seconds(at).0.rem_euclid(86_400);
   format!("{:02}:{:02}", in_day / 3600, (in_day / 60) % 60)
}

pub fn when(at: u64) -> String {
   let (seconds, offset) = local_seconds(at);
   let day = seconds.div_euclid(86_400);
   let today = (i64::try_from(now() / 1000).unwrap_or(0) + offset).div_euclid(86_400);
   let clock = time_of_day(at);
   match today - day {
      0 => clock,
      1 => format!("yesterday {clock}"),
      days => format!("{days} days ago {clock}"),
   }
}

struct Row {
   title:   String,
   body:    String,
   name:    String,
   meta:    String,
   content: String,
   earlier: Option<String>,
}

async fn collect(filter: Filter, search: &str) -> Vec<Row> {
   read_saved();
   let search = search.trim().to_lowercase();
   let options = Options::load();
   let mut picked: Vec<(u64, Option<u64>, Option<u64>, bool, String, Option<String>)> = match filter {
      Filter::Ghosts => {
         let account = STATE.with_borrow(|state| state.account);
         EXTRAS.with_borrow(|extras| {
            extras
               .ghosts
               .iter()
               .rev()
               .filter(|ghost| Some(ghost.account) == account)
               .map(|ghost| (ghost.at, ghost.author, ghost.channel, ghost.guild.is_some(), ghost.content.clone(), None))
               .collect()
         })
      },
      Filter::Deleted | Filter::Edited => {
         STATE.with_borrow(|state| {
            let mut found = state
               .seen
               .values()
               .filter(|entry| {
                  let wanted = match filter {
                     Filter::Deleted => entry.deleted_at.is_some(),
                     _ => !entry.changes.is_empty(),
                  };
                  wanted && !super::excluded_entry(&options, entry, state.account)
               })
               .map(|entry| {
                  let earlier = (!entry.changes.is_empty()).then(|| {
                     entry
                        .changes
                        .iter()
                        .map(|change| {
                           if change.removed {
                              format!("Removed {}", change.text)
                           } else {
                              format!("Before: {}", change.text)
                           }
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                  });
                  (last_at(entry), entry.author, entry.channel, entry.guild.is_some(), entry.content.clone(), earlier)
               })
               .collect::<Vec<_>>();
            found.sort_by_key(|row| std::cmp::Reverse(row.0));
            found
         })
      },
   };
   if !search.is_empty() {
      picked.retain(|row| {
         row.4.to_lowercase().contains(&search)
            || row.5.as_ref().is_some_and(|earlier| earlier.to_lowercase().contains(&search))
      });
   }
   picked.truncate(SHOWN_LIMIT);
   let mut authors = picked.iter().filter_map(|row| row.1).collect::<Vec<_>>();
   authors.sort_unstable();
   authors.dedup();
   let mut channels = picked.iter().filter(|row| row.3).filter_map(|row| row.2).collect::<Vec<_>>();
   channels.sort_unstable();
   channels.dedup();
   let names = user_names(&authors).await;
   let places = channel_names(&channels).await;
   picked
      .into_iter()
      .map(|(at, author, channel, in_guild, content, earlier)| {
         let name = author
            .and_then(|id| names.get(&id).cloned())
            .unwrap_or_else(|| "Someone".to_owned());
         let place = if in_guild {
            channel
               .and_then(|id| places.get(&id).cloned())
               .map_or_else(|| "a server".to_owned(), |name| format!("#{name}"))
         } else {
            "DMs".to_owned()
         };
         let content = if content.trim().is_empty() {
            "(no text)".to_owned()
         } else {
            content
         };
         let body = match &earlier {
            Some(earlier) => format!("{content}\n{earlier}"),
            None => content.clone(),
         };
         let meta = format!("{place} · {}", when(at));
         Row {
            title: format!("{name} · {meta}"),
            body,
            name,
            meta,
            content,
            earlier,
         }
      })
      .collect()
}

pub fn node(tag: u32, component: &Component) -> Option<Node> {
   Node::create(tag, component)
      .inspect_err(|err| write(Level::Warn, &format!("building the logs page: {}", err.name())))
      .ok()
}

pub fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

pub fn text(value: &str, style: TextStyle) -> Option<Node> {
   node(
      0,
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color: None,
      }),
   )
}

pub fn button(hook: Hook, label: &str, style: ButtonStyle) -> Option<Node> {
   node(
      hook.into(),
      &Component::Button(Button {
         label: label.to_owned(),
         icon: None,
         style,
         active: false,
         disabled: false,
      }),
   )
}

pub fn card(title: Option<&str>, accent: Option<u32>) -> Option<Node> {
   Node::create_card(0, &Card {
      title: title.map(str::to_owned),
      accent,
   })
   .ok()
   .or_else(|| {
      let fallback = node(0, &Component::Column(stack(Space::Sm, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.insert(&text(title, TextStyle::Heading)?, None);
      }
      Some(fallback)
   })
}

fn badge(value: &str, color: u32) -> Option<Node> {
   Node::create_badge(0, &Badge {
      text:  value.to_owned(),
      color: Some(color),
   })
   .ok()
   .or_else(|| {
      node(
         0,
         &Component::Text(Text {
            value: value.to_owned(),
            style: TextStyle::Label,
            color: Some(color),
         }),
      )
   })
}

const fn look(filter: Filter) -> (&'static str, u32) {
   match filter {
      Filter::Deleted => ("Deleted", RED),
      Filter::Edited => ("Edited", GOLD),
      Filter::Ghosts => ("Ghost ping", BLUE),
   }
}

fn list_node(rows: &[Row], filter: Filter) -> Option<(Node, String)> {
   let list = node(0, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   if rows.is_empty() {
      let (title, empty) = match filter {
         Filter::Deleted => ("No deleted messages yet", "Messages that get deleted around you show up here."),
         Filter::Edited => ("No edited messages yet", "Messages that get edited around you show up here."),
         Filter::Ghosts => ("No ghost pings yet", "Deleted messages that mentioned you show up here."),
      };
      let holder = card(Some(title), None)?;
      holder.insert(&text(empty, TextStyle::Muted)?, None);
      list.insert(&holder, None);
   }
   let (word, color) = look(filter);
   let mut shown = Vec::new();
   for row in rows {
      let item = card(None, Some(color))?;
      let head = node(
         0,
         &Component::Row(Stack {
            gap:   Space::Sm,
            align: Align::Center,
            wrap:  true,
         }),
      )?;
      head.insert(&text(&row.name, TextStyle::Label)?, None);
      if let Some(tag) = badge(word, color) {
         head.insert(&tag, None);
      }
      item.insert(&head, None);
      item.insert(&text(&row.meta, TextStyle::Muted)?, None);
      item.insert(&text(&row.content, TextStyle::Body)?, None);
      if let Some(earlier) = &row.earlier {
         item.insert(&text(earlier, TextStyle::Muted)?, None);
      }
      list.insert(&item, None);
      shown.push(format!("{}\n{}", row.title, row.body));
   }
   Some((list, shown.join("\n\n")))
}

pub async fn open_logs() {
   let filter = Filter::Deleted;
   let rows = collect(filter, "").await;
   let built = (|| {
      let root = node(Hook::LogsRoot.into(), &Component::Column(stack(Space::Md, Align::Stretch)))?;
      let select = Node::create_select(Hook::LogsFilter.into(), &Select {
         entries:  vec![
            SelectEntry {
               value: Filter::Deleted.value().to_owned(),
               label: "Deleted messages".to_owned(),
            },
            SelectEntry {
               value: Filter::Edited.value().to_owned(),
               label: "Edited messages".to_owned(),
            },
            SelectEntry {
               value: Filter::Ghosts.value().to_owned(),
               label: "Ghost pings".to_owned(),
            },
         ],
         selected: Some(filter.value().to_owned()),
      })
      .ok()?;
      root.insert(&select, None);
      root.insert(
         &node(
            Hook::LogsSearch.into(),
            &Component::Input(Input {
               initial:     String::new(),
               placeholder: "Search the logs".to_owned(),
               style:       InputStyle::Search,
               multiline:   false,
            }),
         )?,
         None,
      );
      let scroll = node(
         0,
         &Component::Scroll(Scroll {
            max_height: None,
            columns:    1,
         }),
      )?;
      let (list, shown) = list_node(&rows, filter)?;
      scroll.insert(&list, None);
      root.insert(&scroll, None);
      let tools = node(0, &Component::Row(stack(Space::Sm, Align::Center)))?;
      tools.insert(&button(Hook::LogsCopy, "Copy what is shown", ButtonStyle::Secondary)?, None);
      tools.insert(&button(Hook::LogsClear, "Clear message logs", ButtonStyle::Danger)?, None);
      root.insert(&tools, None);
      let mounted = open_page("Message logs", &root).ok()?;
      Some(LogsPage {
         _mounted: mounted,
         scroll,
         list,
         filter,
         search: String::new(),
         shown,
      })
   })();
   match built {
      Some(page) => EXTRAS.with_borrow_mut(|extras| extras.page = Some(page)),
      None => toast("Couldn't open the message logs"),
   }
}

async fn refresh_page() {
   let Some((filter, search)) =
      EXTRAS.with_borrow(|extras| extras.page.as_ref().map(|page| (page.filter, page.search.clone())))
   else {
      return;
   };
   let rows = collect(filter, &search).await;
   let Some((list, shown)) = list_node(&rows, filter) else {
      return;
   };
   EXTRAS.with_borrow_mut(|extras| {
      let Some(page) = extras.page.as_mut() else {
         return;
      };
      page.scroll.remove(&page.list);
      page.scroll.insert(&list, None);
      page.list = list;
      page.shown = shown;
   });
}

pub async fn ui_event(tag: Hook, event: Event) {
   match (tag, event) {
      (Hook::LogsRoot, Event::Dismissed) => EXTRAS.with_borrow_mut(|extras| extras.page = None),
      (Hook::LogsFilter, Event::Input(value)) => {
         EXTRAS.with_borrow_mut(|extras| {
            if let Some(page) = extras.page.as_mut() {
               page.filter = Filter::parse(&value);
            }
         });
         refresh_page().await;
      },
      (Hook::LogsSearch, Event::Input(value) | Event::Submit(value)) => {
         EXTRAS.with_borrow_mut(|extras| {
            if let Some(page) = extras.page.as_mut() {
               page.search = value;
            }
         });
         refresh_page().await;
      },
      (Hook::LogsCopy, Event::Press) => {
         let shown = EXTRAS.with_borrow(|extras| extras.page.as_ref().map(|page| page.shown.clone()));
         match shown {
            Some(shown) if !shown.is_empty() => {
               copy(&shown);
               toast("Copied the logs that are shown");
            },
            _ => toast("Nothing to copy"),
         }
      },
      (Hook::LogsClear, Event::Press) => {
         if confirm_clear().await {
            EXTRAS.with_borrow_mut(|extras| extras.ghosts.clear());
            refresh_page().await;
         }
      },
      _ => {},
   }
}
