mod rest;
mod shared;
use std::cell::RefCell;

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
      Part,
      Picture,
      Touch,
   },
};

use crate::{
   rest::fetch,
   shared::{
      BLUE,
      GREY,
      LIST_CAP,
      RED,
      VIOLET,
      YELLOW,
      created_on,
      flag,
      more_line,
      number,
      plural,
      snowflake,
      word,
   },
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const SEARCH: u32 = 11;
const COPY_ALL: u32 = 12;
const ROWS: u32 = 1000;
const LIMITS: [usize; 4] = [50, 100, 150, 250];

#[derive(Clone)]
struct Emoji {
   id:        u64,
   name:      String,
   animated:  bool,
   managed:   bool,
   available: bool,
   added_by:  Option<String>,
}

impl Emoji {
   fn code(&self) -> String {
      if self.animated {
         format!("<a:{}:{}>", self.name, self.id)
      } else {
         format!("<:{}:{}>", self.name, self.id)
      }
   }

   fn picture(&self) -> String {
      let ending = if self.animated { "gif" } else { "png" };
      format!(
         "https://cdn.discordapp.com/emojis/{}.{ending}?size=48",
         self.id
      )
   }
}

struct Page {
   _mounted: Shown,
   holder:   Node,
   list:     Option<Node>,
   emojis:   Vec<Emoji>,
   query:    String,
   shown:    Vec<(String, String)>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn adder(emoji: &Tree) -> Option<String> {
   let user = emoji.at("user")?;
   let shown = word(&user, "global_name");
   let username = word(&user, "username");
   match (shown, username) {
      (Some(shown), Some(username)) if shown != username => Some(format!("{shown} (@{username})")),
      (_, Some(username)) => Some(format!("@{username}")),
      (Some(shown), None) => Some(shown),
      (None, None) => None,
   }
}

fn emojis_in(list: &Tree) -> Vec<Emoji> {
   list
      .items()
      .iter()
      .filter_map(|emoji| {
         Some(Emoji {
            id:        snowflake(emoji.at("id"))?,
            name:      word(emoji, "name").unwrap_or_else(|| "emoji".to_owned()),
            animated:  flag(emoji, "animated"),
            managed:   flag(emoji, "managed"),
            available: emoji.truth("available").unwrap_or(true),
            added_by:  adder(emoji),
         })
      })
      .collect()
}

fn emoji_node(emoji: &Emoji, index: u32) -> Option<Node> {
   let line = build::row(0, Gap::Small)?;
   if let Ok(picture) = Node::new(
      0,
      &Part::Picture(Picture {
         url:    emoji.picture(),
         width:  32,
         height: 32,
      }),
   ) {
      line.put(&picture, None);
   }
   let words = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Tiny)?;
   build::add(
      &head,
      build::text(&format!(":{}:", emoji.name), Lettering::Label),
   );
   if emoji.animated {
      build::add(&head, build::badge("Animated", VIOLET));
   }
   if emoji.managed {
      build::add(&head, build::badge("From an integration", YELLOW));
   }
   if !emoji.available {
      build::add(&head, build::badge("Unavailable", RED));
   }
   words.put(&head, None);
   let added = match &emoji.added_by {
      Some(person) => format!("Added {} by {person}", created_on(emoji.id)),
      None => format!("Added {}", created_on(emoji.id)),
   };
   build::add(&words, build::text(&added, Lettering::Quiet));
   line.put(&words, None);
   build::add(
      &line,
      build::button(
         ROWS + index,
         &format!("Copy :{}:", emoji.name),
         ButtonLook::Second,
      ),
   );
   Some(line)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = build::column(0, Gap::Small)?;
   let query = page.query.trim().trim_matches(':').to_lowercase();
   let found = page
      .emojis
      .iter()
      .filter(|emoji| query.is_empty() || emoji.name.to_lowercase().contains(&query))
      .collect::<Vec<_>>();
   page.shown.clear();
   if found.is_empty() {
      let empty = if page.emojis.is_empty() {
         "This server has no custom emojis."
      } else {
         "No emoji matches your search."
      };
      build::add(&list, build::text(empty, Lettering::Quiet));
   }
   for (index, emoji) in (0u32..).zip(found.iter().take(LIST_CAP)) {
      page.shown.push((emoji.code(), emoji.name.clone()));
      build::add(&list, emoji_node(emoji, index));
   }
   if found.len() > LIST_CAP {
      build::add(
         &list,
         build::text(&more_line(found.len() - LIST_CAP), Lettering::Quiet),
      );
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

fn usage(used: usize, limit: usize, extra_slots: bool) -> (String, String) {
   if extra_slots {
      (
         format!("{used} / about {limit}"),
         "This server has extra slots, so the real limit may be higher".to_owned(),
      )
   } else {
      (
         format!("{used} / {limit}"),
         format!("{} left", limit.saturating_sub(used)),
      )
   }
}

async fn open_inventory(guild: u64) {
   screen::toast("Loading emojis");
   let info = match fetch(&format!("/guilds/{guild}"), "this server's emojis").await {
      Ok(info) => info,
      Err(reason) => {
         screen::toast(&reason);
         return;
      },
   };
   let server = word(&info, "name").unwrap_or_else(|| "this server".to_owned());
   let tier = usize::try_from(number(&info, "premium_tier").unwrap_or(0)).unwrap_or(0);
   let limit = LIMITS.get(tier).copied().unwrap_or(LIMITS[0]);
   let extra_slots = info
      .list("features")
      .iter()
      .filter_map(Tree::as_text)
      .any(|feature| feature == "MORE_EMOJI");
   let mut emojis = match fetch(&format!("/guilds/{guild}/emojis"), "the emoji list").await {
      Ok(list) => emojis_in(&list),
      Err(_) => {
         info
            .at("emojis")
            .map(|list| emojis_in(&list))
            .unwrap_or_default()
      },
   };
   emojis.sort_by_key(|emoji| emoji.name.to_lowercase());
   let animated = emojis.iter().filter(|emoji| emoji.animated).count();
   let still = emojis.len() - animated;
   let managed = emojis.iter().filter(|emoji| emoji.managed).count();
   let unavailable = emojis.iter().filter(|emoji| !emoji.available).count();
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let grid = build::row(0, Gap::Small)?;
      let (value, hint) = usage(still, limit, extra_slots);
      build::add(
         &grid,
         build::stat("Static emojis", &value, Some(&hint), Some(BLUE)),
      );
      let (value, hint) = usage(animated, limit, extra_slots);
      build::add(
         &grid,
         build::stat("Animated emojis", &value, Some(&hint), Some(VIOLET)),
      );
      build::add(
         &grid,
         build::stat("From integrations", &managed.to_string(), None, None),
      );
      build::add(
         &grid,
         build::stat(
            "Unavailable",
            &unavailable.to_string(),
            Some("Usually after the server lost boosts"),
            if unavailable > 0 { Some(RED) } else { None },
         ),
      );
      root.put(&grid, None);
      build::add(
         &root,
         build::colored(&format!("Boost level {tier}"), Lettering::Quiet, GREY),
      );
      let tools = build::row(0, Gap::Small)?;
      build::add(&tools, build::search(SEARCH, "", "Search emoji names"));
      build::add(
         &tools,
         build::button(COPY_ALL, "Copy all codes", ButtonLook::Second),
      );
      root.put(&tools, None);
      let holder = build::scroll()?;
      root.put(&holder, None);
      let mounted = screen::open_page(&format!("Emojis in {server}"), &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         emojis,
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
      None => screen::toast("Couldn't open the emoji inventory"),
   }
}

fn copy_all() {
   let codes = PAGE.with_borrow(|page| {
      page
         .as_ref()
         .map(|page| page.emojis.iter().map(Emoji::code).collect::<Vec<_>>())
         .unwrap_or_default()
   });
   if codes.is_empty() {
      screen::toast("There are no emojis to copy");
      return;
   }
   screen::copy(&codes.join("\n"));
   screen::toast(&format!(
      "Copied {}",
      plural(codes.len(), "emoji code", "emoji codes")
   ));
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Emoji inventory".to_owned(),
         icon:   Some(Icon::Named("Inventory".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

struct EmojiInventory;

#[velacord_sdk::plugin(
   description: "Adds an Emoji inventory row that shows a server's emoji slots, who added each emoji and lets you copy their codes",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EmojiInventory {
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
      open_inventory(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_inventory(guild).await,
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
         (COPY_ALL, Touch::Pressed) => copy_all(),
         (tag, Touch::Pressed) if tag >= ROWS => {
            let picked = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .shown
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some((code, name)) = picked {
               screen::copy(&code);
               screen::toast(&format!("Copied :{name}:"));
            }
         },
         _ => {},
      }
   }
}
