use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   history,
   links,
   names,
   screen,
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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

const KINDS: [(Kind, &str); 5] = [
   (Kind::Song, "Songs"),
   (Kind::Album, "Albums"),
   (Kind::Playlist, "Playlists"),
   (Kind::Artist, "Artists"),
   (Kind::Video, "Videos"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
   Song,
   Album,
   Playlist,
   Artist,
   Video,
}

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

velacord_sdk::options! {
   videos = switch(on),
      "Include YouTube videos",
      "List YouTube videos too, not only music links";
}

struct Shown {
   _mounted: screen::Shown,
   _root:    Node,
   rows:     Vec<Found>,
   channel:  u64,
   guild:    Option<u64>,
}

velacord_sdk::memory! {
   SHOWN: Option<Shown>;
   BUSY: bool;
}

fn host_and_path(link: &str) -> Option<(String, String)> {
   let rest = link.split_once("://")?.1;
   let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
   let host = host.to_ascii_lowercase();
   let host = host
      .trim_start_matches("www.")
      .trim_start_matches("m.")
      .to_owned();
   Some((host, format!("/{path}")))
}

fn classify(link: &str, videos: bool) -> Option<(Kind, &'static str)> {
   let (host, path) = host_and_path(link)?;
   let path = path.to_ascii_lowercase();
   let segment =
      |name: &str| path.contains(&format!("/{name}/")) || path.contains(&format!("/{name}?"));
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
         let parts = path
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim_matches('/')
            .split('/')
            .count();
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

fn embed_title(message: &Tree, link: &str) -> Option<String> {
   message.at("embeds")?.items().into_iter().find_map(|embed| {
      let url = embed.text("url")?;
      if url != link && !link.starts_with(&url) && !url.starts_with(link) {
         return None;
      }
      let title = embed.text("title").filter(|title| !title.is_empty())?;
      let by = embed
         .text("author/name")
         .or_else(|| embed.text("description"))
         .filter(|by| !by.is_empty() && by.chars().count() <= 60);
      Some(match by {
         Some(by) => format!("{title} · {by}"),
         None => title,
      })
   })
}

fn gather(messages: &[Tree], videos: bool) -> Vec<Found> {
   let mut found: Vec<Found> = Vec::new();
   for message in messages {
      let Some(id) = message.id("id") else {
         continue;
      };
      let content = message.text("content").unwrap_or_default();
      for link in links::addresses(&content) {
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
            author: names::author(message),
            message: id,
            at: clock::made(id),
         });
      }
   }
   found
}

fn row(index: usize, found: &Found) -> Option<Node> {
   let line = build::row(0, Gap::Small)?;
   let words = build::column(0, Gap::Tiny)?;
   let headline = found
      .title
      .clone()
      .unwrap_or_else(|| wording::clip(&found.url, 90));
   build::add(
      &words,
      build::text(&wording::clip(&headline, 110), Lettering::Normal),
   );
   build::add(
      &words,
      build::text(
         &format!(
            "{} · {} · {}",
            found.service,
            found.author,
            clock::long_recent(found.at)
         ),
         Lettering::Quiet,
      ),
   );
   line.put(&words, None);
   let offset = u32::try_from(index).ok()?;
   build::add(
      &line,
      build::button(OPEN_BASE + offset, "Open", ButtonLook::Bare),
   );
   build::add(
      &line,
      build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
   );
   build::add(
      &line,
      build::symbol(COPY_BASE + offset, "Copy link", "Link"),
   );
   Some(line)
}

fn build(title: &str, rows: &[Found], scanned: usize) -> Option<(Node, screen::Shown)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let stats = build::row(0, Gap::Small)?;
   for (kind, heading) in KINDS {
      let count = rows.iter().filter(|found| found.kind == kind).count();
      if count > 0 {
         build::add(&stats, build::stat(heading, &count.to_string(), None, None));
      }
   }
   build::add(
      &stats,
      build::stat("Messages checked", &scanned.to_string(), None, None),
   );
   build::add(&column, Some(stats));
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(COPY_ALL, "Copy all links", ButtonLook::Second),
   );
   build::add(&column, Some(actions));
   for (kind, heading) in KINDS {
      if !rows.iter().any(|found| found.kind == kind) {
         continue;
      }
      let card = build::card(Some(heading), None)?;
      for (index, found) in rows
         .iter()
         .enumerate()
         .filter(|(_, found)| found.kind == kind)
      {
         build::add(&card, row(index, found));
      }
      column.put(&card, None);
   }
   body.put(&column, None);
   root.put(&body, None);
   let mounted = screen::open_page(title, &root)
      .inspect_err(|err| app::warn(&format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

async fn show(place: Spot) {
   let Some(channel) = place.channel else {
      screen::toast("Go to a channel or chat before you do this");
      return;
   };
   if BUSY.replace(true) {
      screen::toast("Still looking, one moment");
      return;
   }
   screen::toast("Looking for music…");
   let result = history::recent(channel, SCANNED).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         screen::toast(failure.sentence());
         return;
      },
   };
   let mut rows = gather(&messages, Options::load().videos);
   if rows.is_empty() {
      screen::toast("No music links found in the recent messages here");
      return;
   }
   rows.truncate(MOST_ROWS);
   let title = names::titled(channel, "Music").await;
   SHOWN.set(None);
   match build(&title, &rows, messages.len()) {
      Some((root, mounted)) => {
         screen::toast(&wording::count(rows.len(), "music link", "music links"));
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            rows,
            channel,
            guild: place.guild,
         }));
      },
      None => screen::toast("The music page could not be opened"),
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
   options: Options,
   description: "Adds a /songs command that lists the songs, albums and playlists shared in the chat you have open, from Spotify, Apple Music, YouTube and more",
   warning: "Opens the link you click in your browser",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for SharedSongs {
   async fn start() -> Result<(), String> {
      Slash::new("songs", "List the music shared in this chat").needed(COMMAND)?;
      Ok(())
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      show(place).await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
            SHOWN.set(None);
         }
         return;
      }
      match tag {
         COPY_ALL => {
            let links = SHOWN.with_borrow(|shown| {
               shown.as_ref().map(|shown| {
                  shown
                     .rows
                     .iter()
                     .map(|found| found.url.clone())
                     .collect::<Vec<_>>()
               })
            });
            match links {
               Some(links) => {
                  screen::copy(&links.join("\n"));
                  screen::toast(&format!(
                     "Copied {}",
                     wording::count(links.len(), "link", "links")
                  ));
               },
               None => screen::toast("The music page is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => {
            match picked(tag, COPY_BASE) {
               Some((found, ..)) => {
                  screen::copy(&found.url);
                  screen::toast("Link copied");
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         tag if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some((found, channel, guild)) => {
                  if travel::to_message(guild, channel, found.message).is_err() {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         tag if tag >= OPEN_BASE => {
            match picked(tag, OPEN_BASE) {
               Some((found, ..)) => {
                  if screen::open_link(&found.url).is_err() {
                     screen::toast("Couldn't open that link");
                  }
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
