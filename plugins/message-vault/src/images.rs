use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   ToJson as _,
   app::{
      self,
      Level,
   },
   store,
   web,
};

use crate::{
   File,
   Kept,
   options,
   save,
   with_vault,
};

const PENDING_KEY: &str = "pendingImages";
const KEEP_MS: u64 = 3 * 24 * 60 * 60 * 1000;
const KEEP_MAX: usize = 300;
const PARALLEL: u32 = 2;
const QUEUE_MAX: usize = 200;
const PRUNE_EVERY_MS: u64 = 60 * 60 * 1000;
const MAX_DIM: u32 = 1600;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const URI_CACHE: usize = 48;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   name:  String,
   at:    u64,
   bytes: u64,
}

struct Job {
   name:    String,
   message: u64,
   index:   usize,
   sources: Vec<String>,
}

thread_local! {
   static PENDING: RefCell<Option<Vec<Saved>>> = const { RefCell::new(None) };
   static QUEUE: RefCell<VecDeque<Job>> = RefCell::default();
   static ACTIVE: RefCell<HashSet<String>> = RefCell::default();
   static TRIED: RefCell<HashSet<String>> = RefCell::default();
   static RUNNING: Cell<u32> = const { Cell::new(0) };
   static PRUNED: Cell<u64> = const { Cell::new(0) };
   static URIS: RefCell<VecDeque<(String, String)>> = RefCell::default();
}

fn with_pending<R>(work: impl FnOnce(&mut Vec<Saved>) -> R) -> R {
   PENDING.with_borrow_mut(|pending| {
      let list =
         pending.get_or_insert_with(|| store::load::<Vec<Saved>>(PENDING_KEY).unwrap_or_default());
      work(list)
   })
}

fn save_pending() {
   let json = with_pending(|pending| pending.to_json());
   if let Err(err) = store::write(PENDING_KEY, &json) {
      app::warn(&format!("saving image list: {}", err.name()));
   }
}

pub fn file_name(message: u64, index: usize) -> String {
   format!("{message}-{index}")
}

const IMAGE_KINDS: [(&str, &str); 6] = [
   ("png", "image/png"),
   ("jpg", "image/jpeg"),
   ("jpeg", "image/jpeg"),
   ("gif", "image/gif"),
   ("webp", "image/webp"),
   ("bmp", "image/bmp"),
];

fn extension(text: &str) -> Option<String> {
   let path = text.split(['?', '#']).next()?;
   let (_, ext) = path.rsplit_once('.')?;
   let ext = ext.to_ascii_lowercase();
   IMAGE_KINDS
      .iter()
      .any(|(known, _)| *known == ext)
      .then_some(ext)
}

pub fn guess_kind(url: &str) -> Option<&'static str> {
   let ext = extension(url)?;
   IMAGE_KINDS
      .iter()
      .find(|(known, _)| *known == ext)
      .map(|(_, kind)| *kind)
}

pub fn is_image(file: &File) -> bool {
   if file
      .kind
      .as_deref()
      .is_some_and(|kind| kind.starts_with("image/"))
   {
      return true;
   }
   extension(&file.name).is_some() || extension(&file.url).is_some()
}

pub fn shows_as_image(file: &File) -> bool {
   if file
      .kind
      .as_deref()
      .is_some_and(|kind| kind.starts_with("image/"))
   {
      return true;
   }
   let lower = file.name.to_ascii_lowercase();
   IMAGE_KINDS
      .iter()
      .any(|(ext, _)| lower.ends_with(&format!(".{ext}")))
}

fn host(url: &str) -> Option<String> {
   let rest = url.strip_prefix("https://")?;
   let host = rest.split(['/', '?', '#']).next()?;
   Some(host.to_ascii_lowercase())
}

fn discord_hosted(url: &str) -> bool {
   host(url).is_some_and(|host| {
      host == "cdn.discordapp.com"
         || host == "media.discordapp.net"
         || host
            .strip_prefix("images-ext-")
            .and_then(|rest| rest.strip_suffix(".discordapp.net"))
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
   })
}

fn with_query(url: &str, extra: &str) -> String {
   if url.contains('?') {
      if url.ends_with('&') || url.ends_with('?') {
         format!("{url}{extra}")
      } else {
         format!("{url}&{extra}")
      }
   } else {
      format!("{url}?{extra}")
   }
}

fn scaled(width: Option<u32>, height: Option<u32>, limit: u32) -> Option<(u32, u32)> {
   let (width, height) = (width?, height?);
   let largest = width.max(height);
   if largest <= limit {
      return Some((width, height));
   }
   let shrink = |side: u32| {
      u32::try_from(u64::from(side) * u64::from(limit) / u64::from(largest))
         .unwrap_or(limit)
         .max(1)
   };
   Some((shrink(width), shrink(height)))
}

fn sources(file: &File) -> Vec<String> {
   let gif = file.kind.as_deref() == Some("image/gif")
      || extension(&file.url).as_deref() == Some("gif")
      || extension(&file.name).as_deref() == Some("gif");
   let mut found = Vec::new();
   if let Some(proxy) = file.proxy.as_deref().filter(|proxy| discord_hosted(proxy))
      && !gif
   {
      let size = scaled(file.width, file.height, MAX_DIM)
         .map_or_else(String::new, |(w, h)| format!("&width={w}&height={h}"));
      found.push(with_query(proxy, &format!("format=webp{size}")));
   }
   for url in [Some(file.url.as_str()), file.proxy.as_deref()]
      .into_iter()
      .flatten()
   {
      if discord_hosted(url) && !found.iter().any(|known| known == url) {
         found.push(url.to_owned());
      }
   }
   found
}

pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
   if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
      Some("image/webp")
   } else if bytes.starts_with(b"\x89PNG") {
      Some("image/png")
   } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
      Some("image/jpeg")
   } else if bytes.starts_with(b"GIF8") {
      Some("image/gif")
   } else if bytes.starts_with(b"BM") {
      Some("image/bmp")
   } else {
      None
   }
}

fn known(name: &str) -> bool {
   ACTIVE.with_borrow(|active| active.contains(name))
      || QUEUE.with_borrow(|queue| queue.iter().any(|job| job.name == name))
}

fn queue(job: Job) {
   if job.sources.is_empty() || known(&job.name) {
      return;
   }
   let added = QUEUE.with_borrow_mut(|queue| {
      if queue.len() >= QUEUE_MAX {
         return false;
      }
      queue.push_back(job);
      true
   });
   if added {
      app::later(crate::HOOK_IMAGES, 0);
   }
}

pub fn prefetch(kept: &Kept) {
   if !options().cache_images {
      return;
   }
   for (index, file) in kept.files.iter().enumerate() {
      if !is_image(file) {
         continue;
      }
      let name = file_name(kept.id, index);
      let first = TRIED.with_borrow_mut(|tried| {
         if tried.len() > 3000 {
            tried.clear();
         }
         tried.insert(name.clone())
      });
      if !first || with_pending(|pending| pending.iter().any(|saved| saved.name == name)) {
         continue;
      }
      queue(Job {
         name,
         message: kept.id,
         index,
         sources: sources(file),
      });
   }
}

pub fn claim(id: u64) {
   let wanted = with_vault(|vault| {
      vault
         .iter()
         .find(|entry| entry.id == id)
         .map(|entry| {
            entry
               .files
               .iter()
               .enumerate()
               .filter(|(_, file)| file.cache.is_none() && is_image(file))
               .map(|(index, file)| (index, file.clone()))
               .collect::<Vec<_>>()
         })
         .unwrap_or_default()
   });
   if wanted.is_empty() {
      return;
   }
   let mut linked = false;
   for (index, file) in wanted {
      let name = file_name(id, index);
      let saved = with_pending(|pending| {
         let at = pending.iter().position(|saved| saved.name == name)?;
         Some(pending.remove(at))
      });
      if let Some(saved) = saved {
         linked |= link(id, index, &saved.name, saved.bytes);
         save_pending();
      } else if !known(&name) {
         queue(Job {
            name,
            message: id,
            index,
            sources: sources(&file),
         });
      }
   }
   if linked {
      save();
   }
}

fn link(id: u64, index: usize, name: &str, bytes: u64) -> bool {
   with_vault(|vault| {
      let Some(file) = vault
         .iter_mut()
         .find(|entry| entry.id == id && entry.deleted)
         .and_then(|entry| entry.files.get_mut(index))
      else {
         return false;
      };
      if file.cache.is_some() {
         return false;
      }
      file.cache = Some(name.to_owned());
      file.bytes = Some(bytes);
      true
   })
}

async fn download(sources: &[String]) -> Option<Vec<u8>> {
   for url in sources {
      let response = web::fetch(web::Request {
         method:  web::Method::Get,
         url:     url.clone(),
         headers: Vec::new(),
         body:    None,
      })
      .await;
      match response {
         Ok(response) if response.status == 200 => {
            if response.body.len() > MAX_BYTES {
               app::log(Level::Debug, "image is too large to keep");
               continue;
            }
            if sniff(&response.body).is_some() {
               return Some(response.body);
            }
         },
         Ok(response) => {
            app::log(
               Level::Debug,
               &format!("image fetch answered {}", response.status),
            );
         },
         Err(err) => {
            app::log(
               Level::Debug,
               &format!("image fetch failed: {}", String::from(err)),
            )
         },
      }
   }
   None
}

async fn run(job: Job) {
   let Some(bytes) = download(&job.sources).await else {
      app::note("could not save an image");
      return;
   };
   if let Err(err) = store::save_file(&job.name, &bytes) {
      app::note(&format!("could not store an image: {}", err.name()));
      return;
   }
   let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
   forget_uri(&job.name);
   if link(job.message, job.index, &job.name, size) {
      save();
      crate::view::redraw();
      return;
   }
   with_pending(|pending| {
      pending.retain(|saved| saved.name != job.name);
      pending.push(Saved {
         name:  job.name.clone(),
         at:    app::clock(),
         bytes: size,
      });
   });
   save_pending();
   if app::clock().saturating_sub(PRUNED.get()) > PRUNE_EVERY_MS {
      prune();
   }
}

pub async fn work() {
   if RUNNING.get() >= PARALLEL {
      return;
   }
   RUNNING.set(RUNNING.get() + 1);
   while let Some(job) = QUEUE.with_borrow_mut(VecDeque::pop_front) {
      ACTIVE.with_borrow_mut(|active| active.insert(job.name.clone()));
      let name = job.name.clone();
      run(job).await;
      ACTIVE.with_borrow_mut(|active| active.remove(&name));
   }
   RUNNING.set(RUNNING.get().saturating_sub(1));
}

fn prune() {
   PRUNED.set(app::clock());
   let at = app::clock();
   let dropped = with_pending(|pending| {
      pending.sort_by(|a, b| b.at.cmp(&a.at));
      let mut dropped = Vec::new();
      let mut index = 0;
      pending.retain(|saved| {
         let keep = index < KEEP_MAX && at.saturating_sub(saved.at) <= KEEP_MS;
         index += 1;
         if !keep {
            dropped.push(saved.name.clone());
         }
         keep
      });
      dropped
   });
   if dropped.is_empty() {
      return;
   }
   for name in &dropped {
      store::delete_file(name);
      forget_uri(name);
   }
   save_pending();
}

fn sweep() {
   let used = with_vault(|vault| crate::cached_names(vault))
      .into_iter()
      .chain(with_pending(|pending| {
         pending
            .iter()
            .map(|saved| saved.name.clone())
            .collect::<Vec<_>>()
      }))
      .collect::<HashSet<_>>();
   for name in store::files() {
      if !used.contains(&name) {
         store::delete_file(&name);
      }
   }
}

pub fn start() {
   prune();
   sweep();
}

pub fn forget(names: &[String]) {
   for name in names {
      store::delete_file(name);
      forget_uri(name);
   }
}

pub fn clear_all() {
   for name in store::files() {
      store::delete_file(&name);
   }
   with_pending(Vec::clear);
   save_pending();
   QUEUE.with_borrow_mut(VecDeque::clear);
   URIS.with_borrow_mut(VecDeque::clear);
}

pub fn clear_images() {
   with_vault(|vault| {
      for file in vault.iter_mut().flat_map(|entry| entry.files.iter_mut()) {
         file.cache = None;
         file.bytes = None;
      }
   });
   clear_all();
   save();
}

pub fn info() -> (usize, u64) {
   with_vault(|vault| {
      vault
         .iter()
         .flat_map(|entry| entry.files.iter())
         .filter(|file| file.cache.is_some())
         .fold((0, 0), |(count, bytes), file| {
            (count + 1, bytes + file.bytes.unwrap_or(0))
         })
   })
}

fn forget_uri(name: &str) {
   URIS.with_borrow_mut(|uris| uris.retain(|(known, _)| known != name));
}

pub fn data_uri(name: &str) -> Option<String> {
   if let Some(found) = URIS.with_borrow(|uris| {
      uris
         .iter()
         .find(|(known, _)| known == name)
         .map(|(_, uri)| uri.clone())
   }) {
      return Some(found);
   }
   let bytes = store::open_file(name)?;
   let kind = sniff(&bytes)?;
   let uri = format!("data:{kind};base64,{}", base64(&bytes));
   URIS.with_borrow_mut(|uris| {
      uris.push_back((name.to_owned(), uri.clone()));
      while uris.len() > URI_CACHE {
         uris.pop_front();
      }
   });
   Some(uri)
}

fn base64(bytes: &[u8]) -> String {
   const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let b = [
         chunk[0],
         chunk.get(1).copied().unwrap_or(0),
         chunk.get(2).copied().unwrap_or(0),
      ];
      let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
      let pick = |shift: u32| char::from(TABLE[usize::try_from((n >> shift) & 63).unwrap_or(0)]);
      out.push(pick(18));
      out.push(pick(12));
      out.push(if chunk.len() > 1 { pick(6) } else { '=' });
      out.push(if chunk.len() > 2 { pick(0) } else { '=' });
   }
   out
}

pub fn expired(url: &str) -> bool {
   let Some(query) = url.split_once('?').map(|(_, query)| query) else {
      return false;
   };
   query
      .split('&')
      .find_map(|part| part.strip_prefix("ex="))
      .and_then(|hex| u64::from_str_radix(hex, 16).ok())
      .is_some_and(|until| until.saturating_mul(1000) < app::clock())
}

pub fn shown_source(file: &File) -> Option<String> {
   if let Some(uri) = file.cache.as_deref().and_then(data_uri) {
      return Some(uri);
   }
   if !expired(&file.url) {
      return Some(file.url.clone());
   }
   file.proxy.as_ref().filter(|proxy| !expired(proxy)).cloned()
}

pub fn thumb_source(file: &File, width: u32, height: u32) -> Option<String> {
   if file.cache.is_some() {
      return shown_source(file);
   }
   if let Some(proxy) = file.proxy.as_ref().filter(|proxy| !expired(proxy)) {
      let joint = if proxy.contains('?') { '&' } else { '?' };
      return Some(format!(
         "{proxy}{joint}width={}&height={}",
         width * 2,
         height * 2
      ));
   }
   shown_source(file)
}

pub fn fit(file: &File, max_width: u32, max_height: u32) -> (u32, u32) {
   let (Some(width), Some(height)) = (file.width, file.height) else {
      return (max_width, max_height);
   };
   let scale = f64::from(max_width) / f64::from(width);
   let scale = scale
      .min(f64::from(max_height) / f64::from(height))
      .min(1.0);
   let side = |value: u32| {
      let scaled = (f64::from(value) * scale).round();
      if scaled < 1.0 { 1 } else { scaled as u32 }
   };
   (side(width), side(height))
}
