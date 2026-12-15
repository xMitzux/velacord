use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   http::{
      Method,
      Request,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Card,
      Choice,
      Component,
      Dialog,
      DialogSize,
      MessageAction,
      Mounted,
      Node,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_message_action,
      copy,
      open_dialog,
      open_url,
      toast,
   },
};

const VIOLET: u32 = 0x7C5CF6;
const ROW: u32 = 0;
const PART: u32 = 1;
const COPY_PAGE: u32 = 2;
const CLOSE: u32 = 3;
const FIRST_SERVICE: u32 = 100;
const API: &str = "https://api.song.link/v1-alpha.1/links?url=";

const MUSIC_HOSTS: [&str; 12] = [
   "open.spotify.com",
   "spotify.link",
   "music.apple.com",
   "itunes.apple.com",
   "music.youtube.com",
   "deezer.com",
   "deezer.page.link",
   "tidal.com",
   "soundcloud.com",
   "music.amazon.",
   "pandora.com",
   "song.link",
];

const SERVICES: [(&str, &str); 11] = [
   ("spotify", "Spotify"),
   ("appleMusic", "Apple Music"),
   ("youtubeMusic", "YouTube Music"),
   ("youtube", "YouTube"),
   ("deezer", "Deezer"),
   ("tidal", "Tidal"),
   ("soundcloud", "SoundCloud"),
   ("amazonMusic", "Amazon Music"),
   ("pandora", "Pandora"),
   ("napster", "Napster"),
   ("audiomack", "Audiomack"),
];

struct Shown {
   page:     Option<String>,
   links:    Vec<(String, String)>,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn music_link(word: &str) -> Option<String> {
   let start = word.find("https://")?;
   let link = word[start..].trim_end_matches(['>', ')', ']', '|', '*', '_', ',', '.']);
   let rest = &link["https://".len()..];
   let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
   let host = host.strip_prefix("www.").unwrap_or(host);
   MUSIC_HOSTS
      .iter()
      .any(|known| host == *known || host.ends_with(&format!(".{known}")) || (known.ends_with('.') && host.starts_with(known)))
      .then(|| link.to_owned())
}

fn first_song(message: &Message) -> Option<String> {
   let content = message.content().unwrap_or_default();
   content
      .split_whitespace()
      .find_map(music_link)
      .or_else(|| message.embeds().iter().filter_map(|embed| embed.url()).find_map(|url| music_link(&url)))
}

fn encoded(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 3);
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

struct Song {
   title: Option<String>,
   page:  Option<String>,
   links: Vec<(String, String)>,
}

async fn look_up(link: &str) -> Result<Song, &'static str> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     format!("{API}{}", encoded(link)),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .map_err(|err| {
      write(Level::Info, &format!("song-link: {err:?}"));
      "Couldn't reach song.link. Please try again."
   })?;
   match response.status {
      200 => {},
      429 => return Err("song.link is busy. Please try again in a minute."),
      400 | 404 => return Err("song.link doesn't know this song"),
      _ => return Err("Couldn't look up this song. Please try again."),
   }
   let found = std::str::from_utf8(&response.body)
      .ok()
      .and_then(Value::parse)
      .ok_or("Couldn't read the answer from song.link")?;
   let platforms = found.get("linksByPlatform").ok_or("song.link doesn't know this song")?;
   let links = SERVICES
      .iter()
      .filter_map(|(key, name)| {
         let url = platforms.get(key)?.get("url")?.text()?;
         Some(((*name).to_owned(), url))
      })
      .collect::<Vec<_>>();
   let title = found
      .get("entityUniqueId")
      .and_then(|id| id.text())
      .and_then(|id| found.get("entitiesByUniqueId")?.get(&id))
      .and_then(|entity| {
         let title = entity.get("title")?.text()?;
         Some(match entity.get("artistName").and_then(|artist| artist.text()) {
            Some(artist) if !artist.is_empty() => format!("{title} by {artist}"),
            _ => title,
         })
      });
   Ok(Song {
      title,
      page: found.get("pageUrl").and_then(|page| page.text()),
      links,
   })
}

fn node(tag: u32, component: &Component) -> Result<Node, UiError> {
   Node::create(tag, component)
}

fn button(tag: u32, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   node(tag, &Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   }))
}

fn card(title: &str) -> Result<Node, UiError> {
   Node::create_card(PART, &Card {
      title:  Some(title.to_owned()),
      accent: Some(VIOLET),
   })
   .or_else(|_| {
      let fallback = node(PART, &Component::Column(Stack {
         gap:   Space::Sm,
         align: Align::Stretch,
         wrap:  false,
      }))?;
      let heading = node(PART, &Component::Text(Text {
         value: title.to_owned(),
         style: TextStyle::Heading,
         color: None,
      }))?;
      fallback.insert(&heading, None);
      Ok(fallback)
   })
}

fn show(song: Song) -> Result<(), UiError> {
   let stack = |align, wrap| Stack {
      gap: Space::Sm,
      align,
      wrap,
   };
   let root = node(PART, &Component::Column(stack(Align::Stretch, false)))?;
   let grid = node(PART, &Component::Row(stack(Align::Start, true)))?;
   let mut nodes = Vec::new();
   let title = match song.links.len() {
      0 => "No other services".to_owned(),
      1 => "Also on 1 service".to_owned(),
      count => format!("Also on {count} services"),
   };
   let section = card(&title)?;
   if song.links.is_empty() {
      let empty = node(PART, &Component::Text(Text {
         value: "song.link couldn't find this song anywhere else yet.".to_owned(),
         style: TextStyle::Muted,
         color: None,
      }))?;
      section.insert(&empty, None);
      nodes.push(empty);
   }
   for (index, (name, _)) in song.links.iter().enumerate() {
      let tag = FIRST_SERVICE + u32::try_from(index).unwrap_or(0);
      let open = button(tag, &format!("Open on {name}"), ButtonStyle::Secondary)?;
      grid.insert(&open, None);
      nodes.push(open);
   }
   section.insert(&grid, None);
   root.insert(&section, None);
   let footer = node(PART, &Component::Row(stack(Align::End, false)))?;
   let close = button(CLOSE, "Close", ButtonStyle::Secondary)?;
   footer.insert(&close, None);
   if song.page.is_some() {
      let page = button(COPY_PAGE, "Copy song.link page", ButtonStyle::Primary)?;
      footer.insert(&page, None);
      nodes.push(page);
   }
   let mounted = open_dialog(
      &Dialog {
         title:    "Open this song elsewhere".to_owned(),
         subtitle: song.title,
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   nodes.extend([root, section, grid, footer, close]);
   SHOWN.set(Some(Shown {
      page:     song.page,
      links:    song.links,
      _nodes:   nodes,
      _mounted: mounted,
   }));
   Ok(())
}

struct SongLink;

#[velacord_sdk::plugin(
   grants: [http],
   description: "Opens a song link from Spotify, Apple Music, YouTube Music and more on the music service you use",
   warning: "Sends the song link to song.link when you click the menu row, and opens the music service you pick in your browser",
   version: "1.1.1",
   author: "Velacord",
)]
impl Plugin for SongLink {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ROW, &MessageAction {
         row:         Choice {
            label:  "Open this song elsewhere".to_owned(),
            icon:   Some(Icon::Mana("Headphones".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      first_song(message).is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(link) = first_song(message) else {
         toast("No song link found in this message");
         return;
      };
      toast("Looking up the song");
      match look_up(&link).await {
         Ok(song) => {
            if let Err(err) = show(song) {
               write(Level::Warn, &format!("song-link: {}", err.name()));
               toast("Couldn't show the song links");
            }
         },
         Err(problem) => toast(problem),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (COPY_PAGE, Event::Press) => {
            let page = SHOWN.with_borrow(|shown| shown.as_ref().and_then(|shown| shown.page.clone()));
            if let Some(page) = page {
               copy(&page);
               toast("song.link page copied");
            }
         },
         (CLOSE, Event::Press) | (_, Event::Dismissed) => {
            SHOWN.take();
         },
         (tag, Event::Press) if tag >= FIRST_SERVICE => {
            let index = usize::try_from(tag - FIRST_SERVICE).unwrap_or(usize::MAX);
            let picked = SHOWN.with_borrow(|shown| shown.as_ref().and_then(|shown| shown.links.get(index).cloned()));
            let Some((name, url)) = picked else {
               return;
            };
            match open_url(&url) {
               Ok(()) => toast(&format!("Opening on {name}")),
               Err(_) => toast("Couldn't open the link"),
            }
         },
         _ => {},
      }
   }
}
