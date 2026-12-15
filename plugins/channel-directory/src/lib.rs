mod access;
mod kit;
mod rest;
mod shared;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_channel,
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
      open_page,
      toast,
   },
};

use crate::{
   access::{
      Server,
      VIEW_CHANNEL,
      overwrites_of,
      roles_of,
   },
   rest::fetch,
   shared::{
      BLUE,
      GREY,
      LIST_CAP,
      RED,
      cell_text,
      created_on,
      first_row,
      id_list,
      more_line,
      number,
      plural,
      server_name,
      shorten,
      snowflake,
      word,
   },
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const SEARCH: u32 = 11;
const ROWS: u32 = 1000;

const TEXT: u64 = 0;
const VOICE: u64 = 2;
const CATEGORY: u64 = 4;
const ANNOUNCEMENT: u64 = 5;
const STAGE: u64 = 13;
const FORUM: u64 = 15;
const MEDIA: u64 = 16;

#[derive(Clone)]
struct Entry {
   id:       u64,
   name:     String,
   kind:     u64,
   topic:    Option<String>,
   slow:     u64,
   nsfw:     bool,
   hidden:   bool,
   parent:   Option<u64>,
   position: i64,
}

impl Entry {
   fn spoken(&self) -> bool {
      matches!(self.kind, VOICE | STAGE)
   }

   fn openable(&self) -> bool {
      !self.hidden && matches!(self.kind, TEXT | ANNOUNCEMENT | FORUM | MEDIA)
   }

   fn shown_name(&self) -> String {
      if self.spoken() {
         self.name.clone()
      } else {
         format!("#{}", self.name)
      }
   }

   fn kind_label(&self) -> &'static str {
      match self.kind {
         TEXT => "Text",
         VOICE => "Voice",
         ANNOUNCEMENT => "Announcement",
         STAGE => "Stage",
         FORUM => "Forum",
         MEDIA => "Media",
         _ => "Other",
      }
   }

   fn fits(&self, query: &str) -> bool {
      query.is_empty()
         || self.name.to_lowercase().contains(query)
         || self
            .topic
            .as_ref()
            .is_some_and(|topic| topic.to_lowercase().contains(query))
   }
}

struct Group {
   title:    String,
   category: bool,
   hidden:   bool,
   items:    Vec<Entry>,
}

struct Page {
   _mounted: Mounted,
   holder:   Node,
   list:     Option<Node>,
   guild:    u64,
   groups:   Vec<Group>,
   query:    String,
   shown:    Vec<(u64, String)>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn entry_of(channel: &Value, sight: Option<&(Server, Option<u64>, Vec<u64>)>) -> Option<Entry> {
   let id = snowflake(channel.get("id"))?;
   let hidden = sight.is_some_and(|(server, me, roles)| {
      server.allowed(*me, roles, &overwrites_of(channel)) & VIEW_CHANNEL == 0
   });
   Some(Entry {
      id,
      name: word(channel, "name").unwrap_or_else(|| "unnamed".to_owned()),
      kind: number(channel, "type").unwrap_or(TEXT),
      topic: word(channel, "topic"),
      slow: number(channel, "rate_limit_per_user").unwrap_or(0),
      nsfw: channel.get("nsfw").and_then(|nsfw| nsfw.boolean()).unwrap_or(false),
      hidden,
      parent: snowflake(channel.get("parent_id")),
      position: channel.get("position").and_then(|position| position.integer()).unwrap_or(0),
   })
}

fn grouped(entries: Vec<Entry>) -> Vec<Group> {
   let (mut categories, channels): (Vec<Entry>, Vec<Entry>) =
      entries.into_iter().partition(|entry| entry.kind == CATEGORY);
   categories.sort_by_key(|category| (category.position, category.id));
   let mut loose = Vec::new();
   let mut groups = categories
      .iter()
      .map(|category| {
         Group {
            title:    category.name.clone(),
            category: true,
            hidden:   category.hidden,
            items:    Vec::new(),
         }
      })
      .collect::<Vec<_>>();
   for channel in channels {
      match channel
         .parent
         .and_then(|parent| categories.iter().position(|category| category.id == parent))
      {
         Some(index) => groups[index].items.push(channel),
         None => loose.push(channel),
      }
   }
   let order = |entry: &Entry| (entry.spoken(), entry.position, entry.id);
   loose.sort_by_key(order);
   for group in &mut groups {
      group.items.sort_by_key(order);
   }
   if !loose.is_empty() {
      groups.insert(0, Group {
         title:    "Without a category".to_owned(),
         category: false,
         hidden:   false,
         items:    loose,
      });
   }
   groups
}

fn slow_words(seconds: u64) -> String {
   if seconds < 60 {
      format!("Slow mode: {}", plural(usize::try_from(seconds).unwrap_or(0), "second", "seconds"))
   } else if seconds < 3600 {
      format!("Slow mode: {}", plural(usize::try_from(seconds / 60).unwrap_or(0), "minute", "minutes"))
   } else {
      format!("Slow mode: {}", plural(usize::try_from(seconds / 3600).unwrap_or(0), "hour", "hours"))
   }
}

fn entry_node(entry: &Entry, index: u32) -> Option<Node> {
   let card = kit::column(0, Space::Xs)?;
   let head = kit::row(0, Space::Sm)?;
   kit::add(&head, kit::text(&entry.shown_name(), TextStyle::Label));
   kit::add(&head, kit::badge(entry.kind_label(), BLUE));
   if entry.nsfw {
      kit::add(&head, kit::badge("Age-restricted", RED));
   }
   if entry.hidden {
      kit::add(&head, kit::badge("You can't see this one", GREY));
   }
   card.insert(&head, None);
   if let Some(topic) = &entry.topic {
      kit::add(&card, kit::text(&shorten(topic, 140), TextStyle::Body));
   }
   let mut facts = Vec::new();
   if entry.slow > 0 {
      facts.push(slow_words(entry.slow));
   }
   facts.push(format!("Created {}", created_on(entry.id)));
   kit::add(&card, kit::text(&facts.join(" · "), TextStyle::Muted));
   if entry.openable() {
      kit::add(
         &card,
         kit::button(ROWS + index, &format!("Open {}", entry.shown_name()), ButtonStyle::Secondary),
      );
   }
   Some(card)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = kit::column(0, Space::Md)?;
   let query = page.query.trim().to_lowercase();
   page.shown.clear();
   let mut placed = 0;
   let mut skipped = 0;
   for group in &page.groups {
      let matching = group
         .items
         .iter()
         .filter(|entry| entry.fits(&query))
         .collect::<Vec<_>>();
      let title_fits = !query.is_empty() && group.title.to_lowercase().contains(&query);
      if matching.is_empty() && !(title_fits || query.is_empty()) {
         continue;
      }
      if placed >= LIST_CAP {
         skipped += matching.len();
         continue;
      }
      let heading = if group.hidden {
         format!("{} (you can't see this category)", group.title)
      } else {
         group.title.clone()
      };
      kit::add(&list, kit::text(&heading, TextStyle::Heading));
      if matching.is_empty() {
         kit::add(&list, kit::text("No channels in here", TextStyle::Muted));
      }
      for entry in matching {
         if placed >= LIST_CAP {
            skipped += 1;
            continue;
         }
         let index = u32::try_from(page.shown.len()).unwrap_or(u32::MAX - ROWS);
         page.shown.push((entry.id, entry.shown_name()));
         kit::add(&list, entry_node(entry, index));
         placed += 1;
      }
      kit::add(&list, kit::divider());
   }
   if placed == 0 {
      let empty = if query.is_empty() {
         "This server has no channels you can list."
      } else {
         "No channel matches your search."
      };
      kit::add(&list, kit::text(empty, TextStyle::Muted));
   }
   if skipped > 0 {
      kit::add(&list, kit::text(&more_line(skipped), TextStyle::Muted));
   }
   Some(list)
}

fn redraw() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(list) = build_list(page) else {
         return;
      };
      if let Some(old) = page.list.take() {
         page.holder.remove(&old);
      }
      page.holder.insert(&list, None);
      page.list = Some(list);
   });
}

fn stats_node(groups: &[Group]) -> Option<Node> {
   let all = groups.iter().flat_map(|group| group.items.iter()).collect::<Vec<_>>();
   let count = |kinds: &[u64]| all.iter().filter(|entry| kinds.contains(&entry.kind)).count();
   let categories = groups.iter().filter(|group| group.category).count();
   let hidden = all.iter().filter(|entry| entry.hidden).count();
   let grid = kit::row(0, Space::Sm)?;
   kit::add(&grid, kit::stat("Text", &count(&[TEXT, ANNOUNCEMENT]).to_string(), None, None));
   kit::add(&grid, kit::stat("Voice", &count(&[VOICE, STAGE]).to_string(), None, None));
   kit::add(&grid, kit::stat("Forum", &count(&[FORUM, MEDIA]).to_string(), None, None));
   kit::add(&grid, kit::stat("Categories", &categories.to_string(), None, None));
   if hidden > 0 {
      kit::add(
         &grid,
         kit::stat("Hidden from you", &hidden.to_string(), None, Some(GREY)),
      );
   }
   Some(grid)
}

async fn sight_for(guild: u64) -> Option<(Server, Option<u64>, Vec<u64>)> {
   let info = match fetch(&format!("/guilds/{guild}"), "this server").await {
      Ok(info) => info,
      Err(_) => return None,
   };
   let me = current_user();
   let my_roles = match me {
      Some(me) => {
         let row = first_row(
            "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k = ? LIMIT 1",
            vec![format!("{guild:020}:{me:020}")],
         )
         .await;
         cell_text(row.first())?
      },
      None => return None,
   };
   let roles = roles_of(&info);
   Some((
      Server::new(guild, snowflake(info.get("owner_id")), &roles),
      me,
      id_list(&my_roles),
   ))
}

async fn open_directory(guild: u64) {
   toast("Loading channels");
   let channels = match fetch(&format!("/guilds/{guild}/channels"), "this server's channels").await {
      Ok(channels) => channels,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   let sight = sight_for(guild).await;
   let entries = channels
      .items()
      .iter()
      .filter_map(|channel| entry_of(channel, sight.as_ref()))
      .collect::<Vec<_>>();
   let groups = grouped(entries);
   let name = server_name(guild).await.unwrap_or_else(|| "this server".to_owned());
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      kit::add(&root, stats_node(&groups));
      if sight.is_none() {
         kit::add(
            &root,
            kit::text(
               "Couldn't check which channels you can see, so none are marked as hidden.",
               TextStyle::Muted,
            ),
         );
      }
      kit::add(&root, kit::search(SEARCH, "", "Search channel names and topics"));
      let holder = kit::scroll()?;
      root.insert(&holder, None);
      let mounted = open_page(&format!("Channels in {name}"), &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         guild,
         groups,
         query: String::new(),
         shown: Vec::new(),
      };
      let list = build_list(&mut page)?;
      page.holder.insert(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the channel directory"),
   }
}

fn open_row(tag: u32) {
   let picked = PAGE.with_borrow(|page| {
      let page = page.as_ref()?;
      let (id, name) = page.shown.get(usize::try_from(tag - ROWS).ok()?)?.clone();
      Some((page.guild, id, name))
   });
   let Some((guild, id, name)) = picked else {
      return;
   };
   match open_channel(Some(guild), id) {
      Ok(()) => toast(&format!("Opening {name}")),
      Err(err) => {
         write(Level::Warn, &format!("channel-directory: open {id}: {err:?}"));
         toast("Couldn't open that channel");
      },
   }
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Channel directory".to_owned(),
         icon:   Some(Icon::Mana("ChannelList".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

struct ChannelDirectory;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   description: "Adds a Channel directory row that lists every channel of a server with its type, topic and age",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ChannelDirectory {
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
      open_directory(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_directory(guild).await,
         None => toast("This message is not in a server"),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (SEARCH, Event::Input(text) | Event::Submit(text)) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page.as_mut() {
                  page.query = text;
               }
            });
            redraw();
         },
         (tag, Event::Press) if tag >= ROWS => open_row(tag),
         _ => {},
      }
   }
}
