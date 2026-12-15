mod clock;
mod history;
mod kit;
mod names;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_message,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      copy,
      open_page,
      open_url,
      toast,
   },
};

const PLUGIN: &str = "shared-songs";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_ALL: u32 = 3;
const OPEN_BASE: u32 = 10_000;
const JUMP_BASE: u32 = 20_000;
const COPY_BASE: u32 = 30_000;
const SCANNED: usize = 1000;
const MOST_ROWS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
   Song,
   Album,
   Playlist,
   Artist,
   Video,
}

impl Kind {
   const fn heading(self) -> &'static str {
      match self {
         Self::Song => "Songs",
         Self::Album => "Albums",
         Self::Playlist => "Playlists",
         Self::Artist => "Artists",
         Self::Video => "Videos",
      }
   }
}

const KINDS: [Kind; 5] = [Kind::Song, Kind::Album, Kind::Playlist, Kind::Artist, Kind::Video];

#[derive(Clone)]
struct Found {
   url:     String,
   kind:    Kind,
   service: &'static str,
   title:   Option<String>,
   author:  String,
   message: u64,
   at:      u64,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "videos",
      title = "Include YouTube videos",
      description = "List YouTube videos too, not only music links",
      default = true
   )]
   videos: bool,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
   rows:     Vec<Found>,
   channel:  u64,
   guild:    Option<u64>,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn host_and_path(link: &str) -> Option<(String, String)> {
   let rest = link.split_once("://")?.1;
   let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
   let host = host.to_ascii_lowercase();
   let host = host.trim_start_matches("www.").trim_start_matches("m.").to_owned();
   Some((host, format!("/{path}")))
}

fn classify(link: &str, videos: bool) -> Option<(Kind, &'static str)> {
   let (host, path) = host_and_path(link)?;
   let path = path.to_ascii_lowercase();
   let segment = |name: &str| path.contains(&format!("/{name}/")) || path.contains(&format!("/{name}?"));
   match host.as_str() {
      "open.spotify.com" | "play.spotify.com" => {
         let kind = if segment("track") {
            Kind::Song
         } else if segment("album") {
            Kind::Album
         } else if segment("playlist") {
            Kind::Playlist
         } else if segment("artist") {
            Kind::Artist
         } else {
            return None;
         };
         Some((kind, "Spotify"))
      },
      "music.apple.com" => {
         let kind = if path.contains("?i=") || segment("song") {
            Kind::Song
         } else if segment("album") {
            Kind::Album
         } else if segment("playlist") {
            Kind::Playlist
         } else if segment("artist") {
            Kind::Artist
         } else {
            return None;
         };
         Some((kind, "Apple Music"))
      },
      "music.youtube.com" => {
         if path.starts_with("/watch") {
            Some((Kind::Song, "YouTube Music"))
         } else if path.starts_with("/playlist") {
            Some((Kind::Playlist, "YouTube Music"))
         } else {
            None
         }
      },
      "soundcloud.com" => {
         let parts = path.split(['?', '#']).next().unwrap_or("").trim_matches('/').split('/').count();
         match parts {
            1 => Some((Kind::Artist, "SoundCloud")),
            2 => Some((Kind::Song, "SoundCloud")),
            _ if path.contains("/sets/") => Some((Kind::Playlist, "SoundCloud")),
            _ => None,
         }
      },
      "deezer.com" | "deezer.page.link" | "link.deezer.com" => {
         if segment("track") {
            Some((Kind::Song, "Deezer"))
         } else if segment("album") {
            Some((Kind::Album, "Deezer"))
         } else if segment("playlist") {
            Some((Kind::Playlist, "Deezer"))
         } else {
            Some((Kind::Song, "Deezer"))
         }
      },
      "tidal.com" | "listen.tidal.com" => {
         if segment("track") {
            Some((Kind::Song, "Tidal"))
         } else if segment("album") {
            Some((Kind::Album, "Tidal"))
         } else if segment("playlist") {
            Some((Kind::Playlist, "Tidal"))
         } else {
            None
         }
      },
      "song.link" | "album.link" | "odesli.co" => Some((Kind::Song, "Songlink")),
      host if host.ends_with(".bandcamp.com") => {
         if path.starts_with("/track/") {
            Some((Kind::Song, "Bandcamp"))
         } else if path.starts_with("/album/") {
            Some((Kind::Album, "Bandcamp"))
         } else {
            None
         }
      },
      "youtube.com" | "youtu.be" if videos => {
         if host == "youtu.be" || path.starts_with("/watch") || path.starts_with("/shorts/") {
            Some((Kind::Video, "YouTube"))
         } else if path.starts_with("/playlist") {
            Some((Kind::Playlist, "YouTube"))
         } else {
            None
         }
      },
      _ => None,
   }
}

fn links_in(text: &str) -> Vec<String> {
   let mut found = Vec::new();
   let mut rest = text;
   while let Some(start) = rest.find("https://") {
      let tail = &rest[start..];
      let end = tail
         .find(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '"' | ')' | ']' | '|'))
         .unwrap_or(tail.len());
      let link = tail[..end].trim_end_matches(['.', ',', '!', '*', '_', '~']);
      if !found.iter().any(|known: &String| known == link) {
         found.push(link.to_owned());
      }
      rest = &tail[end.max(1)..];
   }
   found
}

fn embed_title(message: &Value, link: &str) -> Option<String> {
   message.get("embeds")?.items().into_iter().find_map(|embed| {
      let url = embed.get("url")?.text()?;
      if url != link && !link.starts_with(&url) && !url.starts_with(link) {
         return None;
      }
      let title = embed.get("title")?.text().filter(|title| !title.is_empty())?;
      let by = embed
         .get("author")
         .and_then(|author| author.get("name"))
         .and_then(|name| name.text())
         .or_else(|| embed.get("description").and_then(|text| text.text()))
         .filter(|by| !by.is_empty() && by.chars().count() <= 60);
      Some(match by {
         Some(by) => format!("{title} · {by}"),
         None => title,
      })
   })
}

fn gather(messages: &[Value], videos: bool) -> Vec<Found> {
   let mut found: Vec<Found> = Vec::new();
   for message in messages {
      let Some(id) = history::message_id(message) else {
         continue;
      };
      let content = message.get("content").and_then(|content| content.text()).unwrap_or_default();
      for link in links_in(&content) {
         let Some((kind, service)) = classify(&link, videos) else {
            continue;
         };
         if found.iter().any(|known| known.url == link) {
            continue;
         }
         found.push(Found {
            title: embed_title(message, &link),
            url: link,
            kind,
            service,
            author: history::author_name(message),
            message: id,
            at: clock::snowflake_ms(id),
         });
      }
   }
   found
}

fn row(index: usize, found: &Found) -> Option<Node> {
   let line = kit::row(0, Space::Sm)?;
   let words = kit::column(0, Space::Xs)?;
   let headline = found.title.clone().unwrap_or_else(|| kit::clip(&found.url, 90));
   kit::add(&words, kit::text(&kit::clip(&headline, 110), TextStyle::Body));
   kit::add(
      &words,
      kit::text(&format!("{} · {} · {}", found.service, found.author, clock::short(found.at)), TextStyle::Muted),
   );
   line.insert(&words, None);
   let offset = u32::try_from(index).ok()?;
   kit::add(&line, kit::button(OPEN_BASE + offset, "Open", ButtonStyle::Ghost));
   kit::add(&line, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
   kit::add(&line, kit::icon_button(COPY_BASE + offset, "Copy link", "Link"));
   Some(line)
}

fn build(title: &str, rows: &[Found], scanned: usize) -> Option<(Node, Mounted)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let stats = kit::row(0, Space::Sm)?;
   for kind in KINDS {
      let count = rows.iter().filter(|found| found.kind == kind).count();
      if count > 0 {
         kit::add(&stats, kit::stat(kind.heading(), &count.to_string(), None, None));
      }
   }
   kit::add(&stats, kit::stat("Messages checked", &scanned.to_string(), None, None));
   kit::add(&column, Some(stats));
   let actions = kit::row(0, Space::Sm)?;
   kit::add(&actions, kit::button(COPY_ALL, "Copy all links", ButtonStyle::Secondary));
   kit::add(&column, Some(actions));
   for kind in KINDS {
      if !rows.iter().any(|found| found.kind == kind) {
         continue;
      }
      let card = kit::card(Some(kind.heading()), None)?;
      for (index, found) in rows.iter().enumerate().filter(|(_, found)| found.kind == kind) {
         kit::add(&card, row(index, found));
      }
      column.insert(&card, None);
   }
   body.insert(&column, None);
   root.insert(&body, None);
   let mounted = open_page(title, &root)
      .inspect_err(|err| write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

async fn show(place: Place) {
   let Some(channel) = place.channel else {
      toast("Open a channel or chat first");
      return;
   };
   if BUSY.replace(true) {
      toast("Still looking, one moment");
      return;
   }
   toast("Looking for music…");
   let result = history::recent(PLUGIN, channel, SCANNED).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         toast(failure.sentence());
         return;
      },
   };
   let mut rows = gather(&messages, Options::load().videos);
   if rows.is_empty() {
      toast("No music links found in the recent messages here");
      return;
   }
   rows.truncate(MOST_ROWS);
   let title = names::place_title(PLUGIN, channel, "Music").await;
   SHOWN.set(None);
   match build(&title, &rows, messages.len()) {
      Some((root, mounted)) => {
         toast(&kit::count(rows.len(), "music link", "music links"));
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            rows,
            channel,
            guild: place.guild,
         }));
      },
      None => toast("The music page could not be opened"),
   }
}

fn picked(tag: u32, base: u32) -> Option<(Found, u64, Option<u64>)> {
   SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let found = shown.rows.get(usize::try_from(tag - base).ok()?)?.clone();
      Some((found, shown.channel, shown.guild))
   })
}

struct SharedSongs;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   settings: Options,
   description: "Adds a /songs command that lists the songs, albums and playlists shared in the chat you have open, from Spotify, Apple Music, YouTube and more",
   warning: "Opens the link you click in your browser",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for SharedSongs {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "songs", "List the music shared in this chat", None)
         .map_err(|err| format!("no /songs command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, place: Place) -> Outcome {
      show(place).await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
            SHOWN.set(None);
         }
         return;
      }
      match tag {
         COPY_ALL => {
            let links = SHOWN.with_borrow(|shown| {
               shown.as_ref().map(|shown| shown.rows.iter().map(|found| found.url.clone()).collect::<Vec<_>>())
            });
            match links {
               Some(links) => {
                  copy(&links.join("\n"));
                  toast(&format!("Copied {}", kit::count(links.len(), "link", "links")));
               },
               None => toast("The music page is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => match picked(tag, COPY_BASE) {
            Some((found, ..)) => {
               copy(&found.url);
               toast("Link copied");
            },
            None => toast("That link is no longer listed"),
         },
         tag if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some((found, channel, guild)) => {
               if open_message(guild, channel, found.message).is_err() {
                  toast("Couldn't jump to that message");
               }
            },
            None => toast("That link is no longer listed"),
         },
         tag if tag >= OPEN_BASE => match picked(tag, OPEN_BASE) {
            Some((found, ..)) => {
               if open_url(&found.url).is_err() {
                  toast("Couldn't open that link");
               }
            },
            None => toast("That link is no longer listed"),
         },
         _ => {},
      }
   }
}
