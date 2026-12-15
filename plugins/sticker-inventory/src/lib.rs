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
      created_on,
      more_line,
      number,
      shorten,
      snowflake,
      word,
   },
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const ROWS: u32 = 1000;
const LIMITS: [usize; 4] = [5, 15, 30, 60];

const PNG: u64 = 1;
const APNG: u64 = 2;
const LOTTIE: u64 = 3;
const GIF: u64 = 4;

struct Sticker {
   id:          u64,
   name:        String,
   description: Option<String>,
   emoji:       Option<String>,
   format:      u64,
   available:   bool,
   added_by:    Option<String>,
}

impl Sticker {
   fn link(&self) -> String {
      match self.format {
         GIF => format!("https://media.discordapp.net/stickers/{}.gif", self.id),
         LOTTIE => format!("https://discord.com/stickers/{}.json", self.id),
         _ => format!("https://media.discordapp.net/stickers/{}.png", self.id),
      }
   }

   fn preview(&self) -> Option<String> {
      match self.format {
         PNG | APNG => Some(format!("https://media.discordapp.net/stickers/{}.png?size=96", self.id)),
         GIF => Some(format!("https://media.discordapp.net/stickers/{}.gif?size=96", self.id)),
         _ => None,
      }
   }

   fn format_label(&self) -> &'static str {
      match self.format {
         PNG => "PNG",
         APNG => "Animated PNG",
         LOTTIE => "Lottie animation",
         GIF => "GIF",
         _ => "Unknown format",
      }
   }
}

struct Page {
   _mounted: Mounted,
   _root:    Node,
   links:    Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn adder(sticker: &Value) -> Option<String> {
   let user = sticker.get("user")?;
   word(&user, "global_name").or_else(|| word(&user, "username").map(|name| format!("@{name}")))
}

fn stickers_in(list: &Value) -> Vec<Sticker> {
   list
      .items()
      .iter()
      .filter_map(|sticker| {
         Some(Sticker {
            id:          snowflake(sticker.get("id"))?,
            name:        word(sticker, "name").unwrap_or_else(|| "Sticker".to_owned()),
            description: word(sticker, "description"),
            emoji:       word(sticker, "tags"),
            format:      number(sticker, "format_type").unwrap_or(PNG),
            available:   sticker.get("available").and_then(|value| value.boolean()).unwrap_or(true),
            added_by:    adder(sticker),
         })
      })
      .collect()
}

fn sticker_node(sticker: &Sticker, index: u32) -> Option<Node> {
   let line = kit::row(0, Space::Md)?;
   match sticker.preview() {
      Some(url) => {
         if let Ok(picture) = Node::create(0, &Component::Image(Image {
            url,
            width: 72,
            height: 72,
         })) {
            line.insert(&picture, None);
         }
      },
      None => kit::add(&line, kit::text("No preview", TextStyle::Muted)),
   }
   let words = kit::column(0, Space::Xs)?;
   let head = kit::row(0, Space::Xs)?;
   kit::add(&head, kit::text(&sticker.name, TextStyle::Label));
   kit::add(&head, kit::badge(sticker.format_label(), BLUE));
   if !sticker.available {
      kit::add(&head, kit::badge("Unavailable", RED));
   }
   kit::add(&head, kit::button(ROWS + index, "Copy link", ButtonStyle::Ghost));
   words.insert(&head, None);
   if let Some(description) = &sticker.description {
      kit::add(&words, kit::text(&shorten(description, 140), TextStyle::Body));
   }
   let mut facts = Vec::new();
   if let Some(emoji) = &sticker.emoji {
      facts.push(format!("Related emoji: {}", shorten(emoji, 40)));
   }
   facts.push(match &sticker.added_by {
      Some(person) => format!("Added {} by {person}", created_on(sticker.id)),
      None => format!("Added {}", created_on(sticker.id)),
   });
   kit::add(&words, kit::text(&facts.join(" · "), TextStyle::Muted));
   line.insert(&words, None);
   Some(line)
}

async fn open_inventory(guild: u64) {
   toast("Loading stickers");
   let info = match fetch(&format!("/guilds/{guild}"), "this server's stickers").await {
      Ok(info) => info,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   let server = word(&info, "name").unwrap_or_else(|| "this server".to_owned());
   let tier = usize::try_from(number(&info, "premium_tier").unwrap_or(0)).unwrap_or(0);
   let limit = LIMITS.get(tier).copied().unwrap_or(LIMITS[0]);
   let mut stickers = match fetch(&format!("/guilds/{guild}/stickers"), "the sticker list").await {
      Ok(list) => stickers_in(&list),
      Err(_) => info.get("stickers").map(|list| stickers_in(&list)).unwrap_or_default(),
   };
   stickers.sort_by_key(|sticker| sticker.id);
   let unavailable = stickers.iter().filter(|sticker| !sticker.available).count();
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let grid = kit::row(0, Space::Sm)?;
      kit::add(
         &grid,
         kit::stat(
            "Stickers",
            &format!("{} / {limit}", stickers.len()),
            Some(&format!("{} left", limit.saturating_sub(stickers.len()))),
            Some(VIOLET),
         ),
      );
      kit::add(&grid, kit::stat("Boost level", &tier.to_string(), None, None));
      if unavailable > 0 {
         kit::add(
            &grid,
            kit::stat(
               "Unavailable",
               &unavailable.to_string(),
               Some("Usually after the server lost boosts"),
               Some(RED),
            ),
         );
      }
      root.insert(&grid, None);
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Md)?;
      let mut links = Vec::new();
      if stickers.is_empty() {
         kit::add(
            &list,
            kit::tinted("This server has no stickers.", TextStyle::Muted, GREY),
         );
      }
      for (index, sticker) in (0u32..).zip(stickers.iter().take(LIST_CAP)) {
         links.push(sticker.link());
         kit::add(&list, sticker_node(sticker, index));
         kit::add(&list, kit::divider());
      }
      if stickers.len() > LIST_CAP {
         kit::add(&list, kit::text(&more_line(stickers.len() - LIST_CAP), TextStyle::Muted));
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_page(&format!("Stickers in {server}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root: root,
         links,
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the sticker inventory"),
   }
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Sticker inventory".to_owned(),
         icon:   Some(Icon::Mana("Sticker".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

struct StickerInventory;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a Sticker inventory row that shows a server's sticker slots and every sticker with a preview",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StickerInventory {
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
         (tag, Event::Press) if tag >= ROWS => {
            let link = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(link) = link {
               copy(&link);
               toast("Sticker link copied");
            }
         },
         _ => {},
      }
   }
}
