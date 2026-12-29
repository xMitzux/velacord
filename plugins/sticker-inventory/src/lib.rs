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
         PNG | APNG => {
            Some(format!(
               "https://media.discordapp.net/stickers/{}.png?size=96",
               self.id
            ))
         },
         GIF => {
            Some(format!(
               "https://media.discordapp.net/stickers/{}.gif?size=96",
               self.id
            ))
         },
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
   _mounted: Shown,
   _root:    Node,
   links:    Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn adder(sticker: &Tree) -> Option<String> {
   let user = sticker.at("user")?;
   word(&user, "global_name").or_else(|| word(&user, "username").map(|name| format!("@{name}")))
}

fn stickers_in(list: &Tree) -> Vec<Sticker> {
   list
      .items()
      .iter()
      .filter_map(|sticker| {
         Some(Sticker {
            id:          snowflake(sticker.at("id"))?,
            name:        word(sticker, "name").unwrap_or_else(|| "Sticker".to_owned()),
            description: word(sticker, "description"),
            emoji:       word(sticker, "tags"),
            format:      number(sticker, "format_type").unwrap_or(PNG),
            available:   sticker.truth("available").unwrap_or(true),
            added_by:    adder(sticker),
         })
      })
      .collect()
}

fn sticker_node(sticker: &Sticker, index: u32) -> Option<Node> {
   let line = build::row(0, Gap::Medium)?;
   match sticker.preview() {
      Some(url) => {
         if let Ok(picture) = Node::new(
            0,
            &Part::Picture(Picture {
               url,
               width: 72,
               height: 72,
            }),
         ) {
            line.put(&picture, None);
         }
      },
      None => build::add(&line, build::text("No preview", Lettering::Quiet)),
   }
   let words = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Tiny)?;
   build::add(&head, build::text(&sticker.name, Lettering::Label));
   build::add(&head, build::badge(sticker.format_label(), BLUE));
   if !sticker.available {
      build::add(&head, build::badge("Unavailable", RED));
   }
   build::add(
      &head,
      build::button(ROWS + index, "Copy link", ButtonLook::Bare),
   );
   words.put(&head, None);
   if let Some(description) = &sticker.description {
      build::add(
         &words,
         build::text(&shorten(description, 140), Lettering::Normal),
      );
   }
   let mut facts = Vec::new();
   if let Some(emoji) = &sticker.emoji {
      facts.push(format!("Related emoji: {}", shorten(emoji, 40)));
   }
   facts.push(match &sticker.added_by {
      Some(person) => format!("Added {} by {person}", created_on(sticker.id)),
      None => format!("Added {}", created_on(sticker.id)),
   });
   build::add(&words, build::text(&facts.join(" · "), Lettering::Quiet));
   line.put(&words, None);
   Some(line)
}

async fn open_inventory(guild: u64) {
   screen::toast("Loading stickers");
   let info = match fetch(&format!("/guilds/{guild}"), "this server's stickers").await {
      Ok(info) => info,
      Err(reason) => {
         screen::toast(&reason);
         return;
      },
   };
   let server = word(&info, "name").unwrap_or_else(|| "this server".to_owned());
   let tier = usize::try_from(number(&info, "premium_tier").unwrap_or(0)).unwrap_or(0);
   let limit = LIMITS.get(tier).copied().unwrap_or(LIMITS[0]);
   let mut stickers = match fetch(&format!("/guilds/{guild}/stickers"), "the sticker list").await {
      Ok(list) => stickers_in(&list),
      Err(_) => {
         info
            .at("stickers")
            .map(|list| stickers_in(&list))
            .unwrap_or_default()
      },
   };
   stickers.sort_by_key(|sticker| sticker.id);
   let unavailable = stickers.iter().filter(|sticker| !sticker.available).count();
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let grid = build::row(0, Gap::Small)?;
      build::add(
         &grid,
         build::stat(
            "Stickers",
            &format!("{} / {limit}", stickers.len()),
            Some(&format!("{} left", limit.saturating_sub(stickers.len()))),
            Some(VIOLET),
         ),
      );
      build::add(
         &grid,
         build::stat("Boost level", &tier.to_string(), None, None),
      );
      if unavailable > 0 {
         build::add(
            &grid,
            build::stat(
               "Unavailable",
               &unavailable.to_string(),
               Some("Usually after the server lost boosts"),
               Some(RED),
            ),
         );
      }
      root.put(&grid, None);
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Medium)?;
      let mut links = Vec::new();
      if stickers.is_empty() {
         build::add(
            &list,
            build::colored("This server has no stickers.", Lettering::Quiet, GREY),
         );
      }
      for (index, sticker) in (0u32..).zip(stickers.iter().take(LIST_CAP)) {
         links.push(sticker.link());
         build::add(&list, sticker_node(sticker, index));
         build::add(&list, build::line());
      }
      if stickers.len() > LIST_CAP {
         build::add(
            &list,
            build::text(&more_line(stickers.len() - LIST_CAP), Lettering::Quiet),
         );
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_page(&format!("Stickers in {server}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root: root,
         links,
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the sticker inventory"),
   }
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Sticker inventory".to_owned(),
         icon:   Some(Icon::Named("Sticker".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

struct StickerInventory;

#[velacord_sdk::plugin(
   description: "Adds a Sticker inventory row that shows a server's sticker slots and every sticker with a preview",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StickerInventory {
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
         (tag, Touch::Pressed) if tag >= ROWS => {
            let link = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(link) = link {
               screen::copy(&link);
               screen::toast("Sticker link copied");
            }
         },
         _ => {},
      }
   }
}
