use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const SEARCH: u32 = 1;
const PICTURE_ENDINGS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp"];

struct Engine {
   name:    &'static str,
   address: &'static str,
}

const ENGINES: [Engine; 6] = [
   Engine {
      name:    "Google Lens",
      address: "https://lens.google.com/uploadbyurl?url=",
   },
   Engine {
      name:    "Yandex",
      address: "https://yandex.com/images/search?rpt=imageview&url=",
   },
   Engine {
      name:    "Bing",
      address: "https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:",
   },
   Engine {
      name:    "TinEye",
      address: "https://www.tineye.com/search?url=",
   },
   Engine {
      name:    "SauceNAO",
      address: "https://saucenao.com/search.php?url=",
   },
   Engine {
      name:    "IQDB",
      address: "https://iqdb.org/?url=",
   },
];

struct Picture {
   name: String,
   link: String,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn choice(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

fn is_picture(file: &Tree) -> bool {
   if let Some(kind) = file.text("content_type") {
      return kind.starts_with("image/");
   }
   file
      .text("filename")
      .and_then(|name| {
         name
            .rsplit_once('.')
            .map(|(_, ending)| ending.to_ascii_lowercase())
      })
      .is_some_and(|ending| PICTURE_ENDINGS.contains(&ending.as_str()))
}

fn attached(file: &Tree) -> Option<Picture> {
   if !is_picture(file) {
      return None;
   }
   Some(Picture {
      name: file
         .text("filename")
         .unwrap_or_else(|| "Picture".to_owned()),
      link: file.text("url").or_else(|| file.text("proxy_url"))?,
   })
}

fn web_link(media: &Tree) -> Option<String> {
   [media.text("url"), media.text("proxy_url")]
      .into_iter()
      .flatten()
      .find(|link| link.starts_with("https://") || link.starts_with("http://"))
}

fn previewed(embed: &Tree) -> Vec<Picture> {
   let name = embed
      .text("title")
      .filter(|title| !title.trim().is_empty())
      .unwrap_or_else(|| "Picture from a link".to_owned());
   [embed.at("image"), embed.at("thumbnail")]
      .iter()
      .flatten()
      .filter_map(web_link)
      .map(|link| {
         Picture {
            name: name.clone(),
            link,
         }
      })
      .collect()
}

fn pictures_in(message: &Message) -> Vec<Picture> {
   let mut pictures: Vec<Picture> = Vec::new();
   let forwarded = message.list("message_snapshots/*/message");
   for part in std::iter::once(message).chain(&forwarded) {
      let files = part.list("attachments");
      let embeds = part.list("embeds");
      let found = files
         .iter()
         .filter_map(attached)
         .chain(embeds.iter().flat_map(previewed));
      for picture in found {
         if !pictures.iter().any(|known| known.link == picture.link) {
            pictures.push(picture);
         }
      }
   }
   pictures
}

fn escaped(link: &str) -> String {
   let mut out = String::with_capacity(link.len() * 2);
   for byte in link.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

async fn pick_engine(child: Option<u32>) -> Option<&'static Engine> {
   let index = match child {
      Some(index) => index,
      None => {
         let names = ENGINES.iter().map(|engine| choice(engine.name)).collect();
         screen::ask(Some("Search with".to_owned()), None, names).await?
      },
   };
   ENGINES.get(usize::try_from(index).ok()?)
}

async fn pick_picture(pictures: Vec<Picture>) -> Option<Picture> {
   let index = if pictures.len() > 1 {
      let names = pictures
         .iter()
         .map(|picture| choice(&picture.name))
         .collect();
      screen::ask(Some("Which image?".to_owned()), None, names).await?
   } else {
      0
   };
   pictures.into_iter().nth(usize::try_from(index).ok()?)
}

struct ReverseImageSearch;

#[velacord_sdk::plugin(
   web: true,
   description: "Finds out where a picture comes from: pick one of six search engines in the menu of a message",
   version: "1.0.2",
   author: "Velacord",
   warning: "Opens the search engine you pick in your browser and gives it the link of the picture: Google, Yandex, Bing, TinEye, SauceNAO or IQDB",
)]
impl Plugin for ReverseImageSearch {
   async fn start() -> Result<(), String> {
      let row = menus::add(SEARCH, Menu::Message, &Row {
         face:       Choice {
            icon: Some(Icon::Named("MagnifyingGlass".to_owned())),
            ..choice("Reverse image search")
         },
         order:      0,
         asks_first: true,
         children:   ENGINES.iter().map(|engine| choice(engine.name)).collect(),
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !pictures_in(message).is_empty()
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      let pictures = pictures_in(message);
      if pictures.is_empty() {
         screen::toast("This message has no picture");
         return;
      }
      let Some(engine) = pick_engine(child).await else {
         return;
      };
      let Some(picture) = pick_picture(pictures).await else {
         return;
      };
      if let Err(err) = screen::open_link(&format!("{}{}", engine.address, escaped(&picture.link)))
      {
         app::warn(&format!(
            "reverse-image-search: {} did not open: {}",
            engine.name,
            err.name()
         ));
         screen::toast(&format!("Couldn't open {} in your browser", engine.name));
      }
   }
}
