mod clock;
use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   past::{
      self,
      Cell,
   },
   screen,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_ALL: u32 = 3;
const LINK_ROW: u32 = 1000;
const MOST_SCANNED: usize = 2000;
const MOST_ROWS: usize = 200;
const MOST_SITES: usize = 15;
const MOST_LINKS: usize = 5000;
const BATCH: usize = 200;
const LONGEST_SHOWN: usize = 120;

struct Found {
   url:    String,
   site:   String,
   author: String,
   at:     u64,
}

struct Shown {
   _mounted: screen::Shown,
   _root:    Node,
   rows:     Vec<String>,
   all:      Vec<String>,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Number(_) | Cell::Nothing => None,
   }
   .filter(|text| !text.is_empty())
}

fn trim_link(raw: &str) -> &str {
   let mut link = raw;
   loop {
      let before = link.len();
      link = link.trim_end_matches([
         '.', ',', ';', ':', '!', '?', '*', '_', '~', '|', '`', '\'', '"',
      ]);
      if link.ends_with(')') && link.matches('(').count() < link.matches(')').count() {
         link = &link[..link.len() - 1];
      }
      if link.ends_with(']') && link.matches('[').count() < link.matches(']').count() {
         link = &link[..link.len() - 1];
      }
      if link.len() == before {
         return link;
      }
   }
}

fn links_in(text: &str, into: &mut Vec<String>) {
   let mut rest = text;
   while let Some(start) = ["https://", "http://"]
      .iter()
      .filter_map(|scheme| rest.find(scheme))
      .min()
   {
      let tail = &rest[start..];
      let end = tail
         .find(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '"' | '\u{0}'))
         .unwrap_or(tail.len());
      let link = trim_link(&tail[..end]);
      if site_of(link).is_some() && !into.iter().any(|known| known == link) {
         into.push(link.to_owned());
      }
      rest = &tail[end.max(1)..];
   }
}

fn site_of(link: &str) -> Option<String> {
   let rest = link.split_once("://")?.1;
   let host = rest.split(['/', '?', '#']).next()?;
   let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
   let host = host.split(':').next()?.to_ascii_lowercase();
   let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
   (host.contains('.') && !host.starts_with('.')).then_some(host)
}

fn shortened(link: &str) -> String {
   if link.chars().count() <= LONGEST_SHOWN {
      return link.to_owned();
   }
   format!("{}…", link.chars().take(LONGEST_SHOWN).collect::<String>())
}

async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         app::warn(&format!("channel-links: reading the cache: {err}"));
         Vec::new()
      },
   }
}

const COLUMNS: &str = "SELECT k, json_extract(CAST(v AS TEXT), '$.content'), \
   json_extract(CAST(v AS TEXT), '$.author.global_name'), json_extract(CAST(v AS TEXT), '$.author.username'), \
   json_extract(CAST(v AS TEXT), '$.embeds'), json_extract(CAST(v AS TEXT), '$.id') FROM messages";

async fn cached_messages(channel: u64) -> Vec<Vec<Cell>> {
   let by_key = rows(
      &format!("{COLUMNS} WHERE k > ? AND k < ? ORDER BY k DESC LIMIT {MOST_SCANNED}"),
      vec![format!("{channel:020}:"), format!("{channel:020};")],
   )
   .await;
   if !by_key.is_empty() {
      return by_key;
   }
   rows(
      &format!(
         "{COLUMNS} WHERE CAST(json_extract(CAST(v AS TEXT), '$.channel_id') AS TEXT) = ? \
          ORDER BY k DESC LIMIT {MOST_SCANNED}"
      ),
      vec![channel.to_string()],
   )
   .await
}

fn message_id(row: &[Cell]) -> u64 {
   cell_text(row.get(5))
      .and_then(|id| id.parse().ok())
      .or_else(|| {
         let key = cell_text(row.first())?;
         key.rsplit(':').next()?.parse().ok()
      })
      .unwrap_or(0)
}

async fn gather(channel: u64) -> (Vec<Found>, usize) {
   let scanned = cached_messages(channel).await;
   let total = scanned.len();
   let mut found = Vec::new();
   for batch in scanned.chunks(BATCH) {
      for row in batch {
         let mut links = Vec::new();
         if let Some(content) = cell_text(row.get(1)) {
            links_in(&content, &mut links);
         }
         if let Some(embeds) = cell_text(row.get(4)).filter(|text| text.contains("http"))
            && let Some(list) = Tree::parse(&embeds)
         {
            for embed in list.items() {
               if let Some(url) = embed.text("url") {
                  links_in(&url, &mut links);
               }
            }
         }
         if links.is_empty() {
            continue;
         }
         let author = cell_text(row.get(2))
            .or_else(|| cell_text(row.get(3)))
            .unwrap_or_else(|| "Unknown user".to_owned());
         let at = clock::snowflake_ms(message_id(row));
         for url in links {
            if found.len() >= MOST_LINKS {
               break;
            }
            if let Some(site) = site_of(&url) {
               found.push(Found {
                  url,
                  site,
                  author: author.clone(),
                  at,
               });
            }
         }
      }
      app::sleep(0).await;
   }
   (found, total)
}

async fn place_title(channel: u64) -> String {
   let found = rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let row = found.into_iter().next().unwrap_or_default();
   let kind = cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok());
   match (cell_text(row.first()), kind) {
      (_, Some(1 | 3)) | (None, _) => "Links in this chat".to_owned(),
      (Some(name), _) => format!("Links in #{name}"),
   }
}

fn site_counts(found: &[Found]) -> Vec<(String, usize)> {
   let mut counts: HashMap<&str, usize> = HashMap::new();
   for item in found {
      *counts.entry(item.site.as_str()).or_default() += 1;
   }
   let mut sorted = counts
      .into_iter()
      .map(|(site, count)| (site.to_owned(), count))
      .collect::<Vec<_>>();
   sorted.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
   sorted
}

fn build(title: &str, found: &[Found], scanned: usize) -> Option<(Node, screen::Shown)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let sites = site_counts(found);
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Links", &found.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Sites", &sites.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Messages checked", &scanned.to_string(), None, None),
   );
   build::add(&column, Some(stats));
   build::add(
      &column,
      build::text(
         "Only messages Discord has loaded on this device are counted.",
         Lettering::Quiet,
      ),
   );
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(COPY_ALL, "Copy all links", ButtonLook::Second),
   );
   build::add(&column, Some(actions));
   let site_card = build::card(Some("Sites"), None)?;
   for (site, count) in sites.iter().take(MOST_SITES) {
      let line = if *count == 1 {
         format!("{site}: 1 link")
      } else {
         format!("{site}: {count} links")
      };
      build::add(&site_card, build::text(&line, Lettering::Normal));
   }
   if sites.len() > MOST_SITES {
      build::add(
         &site_card,
         build::text(
            &format!("and {} more sites", sites.len() - MOST_SITES),
            Lettering::Quiet,
         ),
      );
   }
   build::add(&column, Some(site_card));
   let list = build::card(Some("Newest first"), None)?;
   for (index, item) in found.iter().take(MOST_ROWS).enumerate() {
      let line = build::row(0, Gap::Small)?;
      let words = build::column(0, Gap::Tiny)?;
      build::add(
         &words,
         build::text(&shortened(&item.url), Lettering::Normal),
      );
      build::add(
         &words,
         build::text(
            &format!(
               "{} · {} · {}",
               item.site,
               item.author,
               clock::short(item.at)
            ),
            Lettering::Quiet,
         ),
      );
      line.put(&words, None);
      let tag = LINK_ROW + u32::try_from(index).unwrap_or(0);
      build::add(&line, build::button(tag, "Copy link", ButtonLook::Bare));
      list.put(&line, None);
   }
   if found.len() > MOST_ROWS {
      build::add(
         &list,
         build::text(
            &format!("and {} more", found.len() - MOST_ROWS),
            Lettering::Quiet,
         ),
      );
   }
   build::add(&column, Some(list));
   body.put(&column, None);
   root.put(&body, None);
   let mounted = screen::open_page(title, &root)
      .inspect_err(|err| app::warn(&format!("channel-links: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

async fn show_links(channel: u64) {
   let (found, scanned) = gather(channel).await;
   if scanned == 0 {
      screen::toast("No messages of this channel are loaded yet. Scroll up a little and try again");
      return;
   }
   if found.is_empty() {
      screen::toast("No links found in the messages loaded here");
      return;
   }
   let title = place_title(channel).await;
   SHOWN.set(None);
   match build(&title, &found, scanned) {
      Some((root, mounted)) => {
         let mut seen = HashSet::new();
         let all = found
            .iter()
            .filter(|item| seen.insert(item.url.as_str()))
            .map(|item| item.url.clone())
            .collect();
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            rows: found
               .iter()
               .take(MOST_ROWS)
               .map(|item| item.url.clone())
               .collect(),
            all,
         }));
         if found.len() == 1 {
            screen::toast("Found 1 link");
         } else {
            screen::toast(&format!("Found {} links", found.len()));
         }
      },
      None => screen::toast("The links page could not be opened"),
   }
}

struct ChannelLinks;

#[velacord_sdk::plugin(
   description: "Adds a /links command that lists the links in the messages Discord has loaded for this channel, newest first, with a count per site",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for ChannelLinks {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "links",
         "List the links shared in this channel",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /links command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      match place.channel {
         Some(channel) => show_links(channel).await,
         None => screen::toast("Open a channel first"),
      }
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => SHOWN.set(None),
         (COPY_ALL, Touch::Pressed) => {
            match SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.all.clone())) {
               Some(links) => {
                  screen::copy(&links.join("\n"));
                  screen::toast(&format!("Copied {} links", links.len()));
               },
               None => screen::toast("The links page is no longer open"),
            }
         },
         (tag, Touch::Pressed) if tag >= LINK_ROW => {
            let link = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .rows
                  .get(usize::try_from(tag - LINK_ROW).ok()?)
                  .cloned()
            });
            match link {
               Some(link) => {
                  screen::copy(&link);
                  screen::toast("Link copied");
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
