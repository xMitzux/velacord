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
      Menu,
      On,
      Row,
   },
   screen::{
      self,
      Shown,
   },
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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
   _mounted: Shown,
   holder:   Node,
   list:     Option<Node>,
   guild:    u64,
   groups:   Vec<Group>,
   query:    String,
   shown:    Vec<(u64, String)>,
}

thread_local! {
   static ACTION: RefCell<Option<menus::Entry>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn entry_of(channel: &Tree, sight: Option<&(Server, Option<u64>, Vec<u64>)>) -> Option<Entry> {
   let id = snowflake(channel.at("id"))?;
   let hidden = sight.is_some_and(|(server, me, roles)| {
      server.allowed(*me, roles, &overwrites_of(channel)) & VIEW_CHANNEL == 0
   });
   Some(Entry {
      id,
      name: word(channel, "name").unwrap_or_else(|| "unnamed".to_owned()),
      kind: number(channel, "type").unwrap_or(TEXT),
      topic: word(channel, "topic"),
      slow: number(channel, "rate_limit_per_user").unwrap_or(0),
      nsfw: channel.truth("nsfw").unwrap_or(false),
      hidden,
      parent: snowflake(channel.at("parent_id")),
      position: channel.whole("position").unwrap_or(0),
   })
}

fn grouped(entries: Vec<Entry>) -> Vec<Group> {
   let (mut categories, channels): (Vec<Entry>, Vec<Entry>) = entries
      .into_iter()
      .partition(|entry| entry.kind == CATEGORY);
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
      format!(
         "Slow mode: {}",
         plural(usize::try_from(seconds).unwrap_or(0), "second", "seconds")
      )
   } else if seconds < 3600 {
      format!(
         "Slow mode: {}",
         plural(
            usize::try_from(seconds / 60).unwrap_or(0),
            "minute",
            "minutes"
         )
      )
   } else {
      format!(
         "Slow mode: {}",
         plural(
            usize::try_from(seconds / 3600).unwrap_or(0),
            "hour",
            "hours"
         )
      )
   }
}

fn entry_node(entry: &Entry, index: u32) -> Option<Node> {
   let card = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&entry.shown_name(), Lettering::Label));
   build::add(&head, build::badge(entry.kind_label(), BLUE));
   if entry.nsfw {
      build::add(&head, build::badge("Age-restricted", RED));
   }
   if entry.hidden {
      build::add(&head, build::badge("You can't see this one", GREY));
   }
   card.put(&head, None);
   if let Some(topic) = &entry.topic {
      build::add(&card, build::text(&shorten(topic, 140), Lettering::Normal));
   }
   let mut facts = Vec::new();
   if entry.slow > 0 {
      facts.push(slow_words(entry.slow));
   }
   facts.push(format!("Created {}", created_on(entry.id)));
   build::add(&card, build::text(&facts.join(" · "), Lettering::Quiet));
   if entry.openable() {
      build::add(
         &card,
         build::button(
            ROWS + index,
            &format!("Open {}", entry.shown_name()),
            ButtonLook::Second,
         ),
      );
   }
   Some(card)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = build::column(0, Gap::Medium)?;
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
      build::add(&list, build::text(&heading, Lettering::Title));
      if matching.is_empty() {
         build::add(&list, build::text("No channels in here", Lettering::Quiet));
      }
      for entry in matching {
         if placed >= LIST_CAP {
            skipped += 1;
            continue;
         }
         let index = u32::try_from(page.shown.len()).unwrap_or(u32::MAX - ROWS);
         page.shown.push((entry.id, entry.shown_name()));
         build::add(&list, entry_node(entry, index));
         placed += 1;
      }
      build::add(&list, build::line());
   }
   if placed == 0 {
      let empty = if query.is_empty() {
         "This server has no channels you can list."
      } else {
         "No channel matches your search."
      };
      build::add(&list, build::text(empty, Lettering::Quiet));
   }
   if skipped > 0 {
      build::add(&list, build::text(&more_line(skipped), Lettering::Quiet));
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
         page.holder.take(&old);
      }
      page.holder.put(&list, None);
      page.list = Some(list);
   });
}

fn stats_node(groups: &[Group]) -> Option<Node> {
   let all = groups
      .iter()
      .flat_map(|group| group.items.iter())
      .collect::<Vec<_>>();
   let count = |kinds: &[u64]| {
      all.iter()
         .filter(|entry| kinds.contains(&entry.kind))
         .count()
   };
   let categories = groups.iter().filter(|group| group.category).count();
   let hidden = all.iter().filter(|entry| entry.hidden).count();
   let grid = build::row(0, Gap::Small)?;
   build::add(
      &grid,
      build::stat(
         "Text",
         &count(&[TEXT, ANNOUNCEMENT]).to_string(),
         None,
         None,
      ),
   );
   build::add(
      &grid,
      build::stat("Voice", &count(&[VOICE, STAGE]).to_string(), None, None),
   );
   build::add(
      &grid,
      build::stat("Forum", &count(&[FORUM, MEDIA]).to_string(), None, None),
   );
   build::add(
      &grid,
      build::stat("Categories", &categories.to_string(), None, None),
   );
   if hidden > 0 {
      build::add(
         &grid,
         build::stat("Hidden from you", &hidden.to_string(), None, Some(GREY)),
      );
   }
   Some(grid)
}

async fn sight_for(guild: u64) -> Option<(Server, Option<u64>, Vec<u64>)> {
   let info = match fetch(&format!("/guilds/{guild}"), "this server").await {
      Ok(info) => info,
      Err(_) => return None,
   };
   let me = app::me();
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
      Server::new(guild, snowflake(info.at("owner_id")), &roles),
      me,
      id_list(&my_roles),
   ))
}

async fn open_directory(guild: u64) {
   screen::toast("Loading channels");
   let channels = match fetch(
      &format!("/guilds/{guild}/channels"),
      "this server's channels",
   )
   .await
   {
      Ok(channels) => channels,
      Err(reason) => {
         screen::toast(&reason);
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
   let name = server_name(guild)
      .await
      .unwrap_or_else(|| "this server".to_owned());
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      build::add(&root, stats_node(&groups));
      if sight.is_none() {
         build::add(
            &root,
            build::text(
               "Couldn't check which channels you can see, so none are marked as hidden.",
               Lettering::Quiet,
            ),
         );
      }
      build::add(
         &root,
         build::search(SEARCH, "", "Search channel names and topics"),
      );
      let holder = build::scroll()?;
      root.put(&holder, None);
      let mounted = screen::open_page(&format!("Channels in {name}"), &root).ok()?;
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
      page.holder.put(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the channel directory"),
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
   match travel::to_channel(Some(guild), id) {
      Ok(()) => screen::toast(&format!("Opening {name}")),
      Err(err) => {
         app::warn(&format!("channel-directory: open {id}: {err:?}"));
         screen::toast("Couldn't open that channel");
      },
   }
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Channel directory".to_owned(),
         icon:   Some(Icon::Named("ChannelList".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

struct ChannelDirectory;

#[velacord_sdk::plugin(
   description: "Adds a Channel directory row that lists every channel of a server with its type, topic and age",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ChannelDirectory {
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
      open_directory(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_directory(guild).await,
         None => screen::toast("This message is not in a server"),
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (SEARCH, Touch::Typed(text) | Touch::Entered(text)) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page.as_mut() {
                  page.query = text;
               }
            });
            redraw();
         },
         (tag, Touch::Pressed) if tag >= ROWS => open_row(tag),
         _ => {},
      }
   }
}
