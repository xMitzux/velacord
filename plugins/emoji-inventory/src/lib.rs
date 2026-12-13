mod kit;
mod rest;
mod shared;

use std::cell::RefCell;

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
      Component,
      Image,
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
      format!("https://cdn.discordapp.com/emojis/{}.{ending}?size=48", self.id)
   }
}

struct Page {
   _mounted: Mounted,
   holder:   Node,
   list:     Option<Node>,
   emojis:   Vec<Emoji>,
   query:    String,
   shown:    Vec<(String, String)>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn adder(emoji: &Value) -> Option<String> {
   let user = emoji.get("user")?;
   let shown = word(&user, "global_name");
   let username = word(&user, "username");
   match (shown, username) {
      (Some(shown), Some(username)) if shown != username => Some(format!("{shown} (@{username})")),
      (_, Some(username)) => Some(format!("@{username}")),
      (Some(shown), None) => Some(shown),
      (None, None) => None,
   }
}

fn emojis_in(list: &Value) -> Vec<Emoji> {
   list
      .items()
      .iter()
      .filter_map(|emoji| {
         Some(Emoji {
            id:        snowflake(emoji.get("id"))?,
            name:      word(emoji, "name").unwrap_or_else(|| "emoji".to_owned()),
            animated:  flag(emoji, "animated"),
            managed:   flag(emoji, "managed"),
            available: emoji.get("available").and_then(|value| value.boolean()).unwrap_or(true),
            added_by:  adder(emoji),
         })
      })
      .collect()
}

fn emoji_node(emoji: &Emoji, index: u32) -> Option<Node> {
   let line = kit::row(0, Space::Sm)?;
   if let Ok(picture) = Node::create(0, &Component::Image(Image {
      url:    emoji.picture(),
      width:  32,
      height: 32,
   })) {
      line.insert(&picture, None);
   }
   let words = kit::column(0, Space::Xs)?;
   let head = kit::row(0, Space::Xs)?;
   kit::add(&head, kit::text(&format!(":{}:", emoji.name), TextStyle::Label));
   if emoji.animated {
      kit::add(&head, kit::badge("Animated", VIOLET));
   }
   if emoji.managed {
      kit::add(&head, kit::badge("From an integration", YELLOW));
   }
   if !emoji.available {
      kit::add(&head, kit::badge("Unavailable", RED));
   }
   words.insert(&head, None);
   let added = match &emoji.added_by {
      Some(person) => format!("Added {} by {person}", created_on(emoji.id)),
      None => format!("Added {}", created_on(emoji.id)),
   };
   kit::add(&words, kit::text(&added, TextStyle::Muted));
   line.insert(&words, None);
   kit::add(
      &line,
      kit::button(ROWS + index, &format!("Copy :{}:", emoji.name), ButtonStyle::Secondary),
   );
   Some(line)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = kit::column(0, Space::Sm)?;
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
      kit::add(&list, kit::text(empty, TextStyle::Muted));
   }
   for (index, emoji) in (0u32..).zip(found.iter().take(LIST_CAP)) {
      page.shown.push((emoji.code(), emoji.name.clone()));
      kit::add(&list, emoji_node(emoji, index));
   }
   if found.len() > LIST_CAP {
      kit::add(&list, kit::text(&more_line(found.len() - LIST_CAP), TextStyle::Muted));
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

fn usage(used: usize, limit: usize, extra_slots: bool) -> (String, String) {
   if extra_slots {
      (
         format!("{used} / about {limit}"),
         "This server has extra slots, so the real limit may be higher".to_owned(),
      )
   } else {
      (format!("{used} / {limit}"), format!("{} left", limit.saturating_sub(used)))
   }
}

async fn open_inventory(guild: u64) {
   toast("Loading emojis");
   let info = match fetch(&format!("/guilds/{guild}"), "this server's emojis").await {
      Ok(info) => info,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   let server = word(&info, "name").unwrap_or_else(|| "this server".to_owned());
   let tier = usize::try_from(number(&info, "premium_tier").unwrap_or(0)).unwrap_or(0);
   let limit = LIMITS.get(tier).copied().unwrap_or(LIMITS[0]);
   let extra_slots = info
      .get("features")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(Value::text)
      .any(|feature| feature == "MORE_EMOJI");
   let mut emojis = match fetch(&format!("/guilds/{guild}/emojis"), "the emoji list").await {
      Ok(list) => emojis_in(&list),
      Err(_) => info.get("emojis").map(|list| emojis_in(&list)).unwrap_or_default(),
   };
   emojis.sort_by_key(|emoji| emoji.name.to_lowercase());
   let animated = emojis.iter().filter(|emoji| emoji.animated).count();
   let still = emojis.len() - animated;
   let managed = emojis.iter().filter(|emoji| emoji.managed).count();
   let unavailable = emojis.iter().filter(|emoji| !emoji.available).count();
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let grid = kit::row(0, Space::Sm)?;
      let (value, hint) = usage(still, limit, extra_slots);
      kit::add(&grid, kit::stat("Static emojis", &value, Some(&hint), Some(BLUE)));
      let (value, hint) = usage(animated, limit, extra_slots);
      kit::add(&grid, kit::stat("Animated emojis", &value, Some(&hint), Some(VIOLET)));
      kit::add(
         &grid,
         kit::stat("From integrations", &managed.to_string(), None, None),
      );
      kit::add(
         &grid,
         kit::stat(
            "Unavailable",
            &unavailable.to_string(),
            Some("Usually after the server lost boosts"),
            if unavailable > 0 { Some(RED) } else { None },
         ),
      );
      root.insert(&grid, None);
      kit::add(
         &root,
         kit::tinted(&format!("Boost level {tier}"), TextStyle::Muted, GREY),
      );
      let tools = kit::row(0, Space::Sm)?;
      kit::add(&tools, kit::search(SEARCH, "", "Search emoji names"));
      kit::add(&tools, kit::button(COPY_ALL, "Copy all codes", ButtonStyle::Secondary));
      root.insert(&tools, None);
      let holder = kit::scroll()?;
      root.insert(&holder, None);
      let mounted = open_page(&format!("Emojis in {server}"), &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         emojis,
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
      None => toast("Couldn't open the emoji inventory"),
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
      toast("There are no emojis to copy");
      return;
   }
   copy(&codes.join("\n"));
   toast(&format!("Copied {}", plural(codes.len(), "emoji code", "emoji codes")));
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Emoji inventory".to_owned(),
         icon:   Some(Icon::Mana("Inventory".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

struct EmojiInventory;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds an Emoji inventory row that shows a server's emoji slots, who added each emoji and lets you copy their codes",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EmojiInventory {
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
      open_inventory(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_inventory(guild).await,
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
         (COPY_ALL, Event::Press) => copy_all(),
         (tag, Event::Press) if tag >= ROWS => {
            let picked = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .shown
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some((code, name)) = picked {
               copy(&code);
               toast(&format!("Copied :{name}:"));
            }
         },
         _ => {},
      }
   }
}
