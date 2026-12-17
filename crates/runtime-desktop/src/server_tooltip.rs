use std::{
   collections::HashMap,
   ffi::c_void,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         AtomicIsize,
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
   time::Instant,
};

use phoenix_hook::image::Image;

use crate::{
   accessories::RenderedAccessory,
   cache::{
      BoundedCache,
      batch,
   },
   gpui::{
      self,
      Piece,
      RawAnyElement,
   },
   members::MIN_SNOWFLAKE,
};

type RenderFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *const u8,
   *mut c_void,
   *mut c_void,
) -> *mut RawAnyElement;

const FONT_PX: f32 = 16.0;
const FONT_WEIGHT: f32 = 600.0;
const MAX_CACHE_ENTRIES: usize = 4096;
const LINE_CHARS: usize = 24;
const BETWEEN: &str = " · ";

type Rows = Vec<Vec<Piece>>;

enum Entry {
   Pending,
   Ready(Rows),
}

static ORIGINAL: OnceLock<RenderFn> = OnceLock::new();
static GUILD_FIELD: AtomicIsize = AtomicIsize::new(0);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static SHOWN: AtomicU64 = AtomicU64::new(0);
static DRAWN: LazyLock<Mutex<HashMap<u64, Drawn>>> = LazyLock::new(Mutex::default);
const BURST_GAP_MS: u64 = 100;
const FADE_MS: u64 = 300;
const MAX_DRAWN: usize = 64;

#[derive(Clone, Copy)]
struct Drawn {
   last:  u64,
   burst: u64,
}
static CACHE: LazyLock<RwLock<BoundedCache<Entry>>> =
   LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_CACHE_ENTRIES)));
static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();
static STARTING: Mutex<()> = Mutex::new(());
static WARNED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !gpui::supports_accessories() {
      log::warn!("server tooltip: GPUI text/push primitives unavailable, skipping");
      return;
   }
   gpui::locate_svg(ix);
   let found = match crate::located::SERVER_TOOLTIP.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("server tooltip: {err}");
         return;
      },
   };
   GUILD_FIELD.store(found.guild, Ordering::Release);
   if let Some(original) = unsafe {
      crate::hook_sret::<RenderFn>(
         image,
         found.render,
         render as *const () as usize,
         "server tooltip",
      )
   } {
      let _ = ORIGINAL.set(original);
      log::info!(
         "server tooltip: hooked @ {:#x}, server id at self+{:#x}",
         found.render,
         found.guild
      );
   }
}

fn active() -> bool {
   ACTIVE.load(Ordering::Acquire) > 0
      || phoenix_runtime::wasm_decorates(phoenix_runtime::Decoration::ServerTooltip)
}

pub fn redecorate(guild: Option<u64>) {
   if active() {
      let _ = worker();
   }
   match guild {
      Some(guild) => {
         if let Ok(mut cache) = CACHE.write() {
            cache.remove(guild);
         }
         if shown() == Some(guild) {
            invalidate(guild);
         }
      },
      None => clear_cache(),
   }
}

pub fn set_active_count(count: usize) {
   ACTIVE.store(count, Ordering::Release);
   if count > 0 {
      let _ = worker();
   }
}

pub fn generation() -> u64 {
   GENERATION.load(Ordering::Acquire)
}

pub fn is_latest(guild: u64) -> bool {
   let drawn = DRAWN.lock().unwrap_or_else(PoisonError::into_inner);
   let latest = drawn.get(&guild).is_some_and(|mine| {
      let since = mine.burst + FADE_MS;
      !drawn
         .iter()
         .any(|(&other, at)| other != guild && at.burst > since)
   });
   drop(drawn);
   latest
}

fn drawn(guild: u64) {
   let now = now_ms();
   let mut drawn = DRAWN.lock().unwrap_or_else(PoisonError::into_inner);
   if drawn.len() >= MAX_DRAWN && !drawn.contains_key(&guild) {
      drawn.retain(|_, at| now.saturating_sub(at.last) <= 60_000);
      if drawn.len() >= MAX_DRAWN
         && let Some(oldest) = drawn
            .iter()
            .min_by_key(|(_, at)| at.last)
            .map(|(&id, _)| id)
      {
         drawn.remove(&oldest);
      }
   }
   let entry = drawn.entry(guild).or_insert(Drawn {
      last:  0,
      burst: now,
   });
   if now.saturating_sub(entry.last) > BURST_GAP_MS {
      entry.burst = now;
   }
   entry.last = now;
   drop(drawn);
}

fn now_ms() -> u64 {
   static START: OnceLock<Instant> = OnceLock::new();
   let elapsed = START.get_or_init(Instant::now).elapsed().as_millis();
   u64::try_from(elapsed).unwrap_or(u64::MAX).max(1)
}

pub fn clear_cache() {
   if let Ok(mut cache) = CACHE.write() {
      GENERATION.fetch_add(1, Ordering::AcqRel);
      cache.clear();
   }
   if let Some(guild) = shown() {
      invalidate(guild);
   }
}

fn shown() -> Option<u64> {
   let guild = SHOWN.load(Ordering::Acquire);
   (guild != 0).then_some(guild)
}

fn invalidate(guild: u64) {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::ServerTooltip(guild)]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   {
      let _ = guild;
      crate::accessories::invalidate_discord_windows();
   }
}

pub fn set_rendered(guild: u64, rows: Rows, generation: u64) {
   store(guild, rows, generation, None);
}

fn fits(line: &str, more: &str, between: &str) -> bool {
   line.chars().count() + between.chars().count() + more.chars().count() <= LINE_CHARS
}

fn words(part: &str) -> Vec<String> {
   let mut words: Vec<String> = Vec::new();
   let mut open = false;
   for word in part.split(' ') {
      match words.last_mut().filter(|held| open && fits(held, word, " ")) {
         Some(held) => {
            held.push(' ');
            held.push_str(word);
         },
         None => {
            words.push(word.to_owned());
            open = word.starts_with('(');
         },
      }
      open &= !word.ends_with(')');
   }
   words
}

fn lines(text: &str) -> Vec<String> {
   let mut lines: Vec<String> = Vec::new();
   for part in text.split(BETWEEN) {
      if let Some(line) = lines.last_mut().filter(|line| fits(line, part, BETWEEN)) {
         line.push_str(BETWEEN);
         line.push_str(part);
         continue;
      }
      let mut line = String::new();
      for word in words(part) {
         if line.is_empty() {
            line = word;
         } else if fits(&line, &word, " ") {
            line.push(' ');
            line.push_str(&word);
         } else {
            lines.push(std::mem::replace(&mut line, word));
         }
      }
      lines.push(line);
   }
   lines
}

fn broken(rows: Rows) -> Rows {
   rows
      .into_iter()
      .flat_map(|row| {
         match row.as_slice() {
            [only] if only.icons.is_empty() && only.text.chars().count() > LINE_CHARS => {
               lines(&only.text)
                  .into_iter()
                  .map(|text| {
                     vec![Piece {
                        text,
                        ..only.clone()
                     }]
                  })
                  .collect()
            },
            _ => vec![row],
         }
      })
      .collect()
}

fn store(guild: u64, rows: Rows, generation: u64, seen: Option<u64>) {
   let rows = broken(rows);
   let changed = CACHE.write().is_ok_and(|mut cache| {
      if GENERATION.load(Ordering::Acquire) != generation
         || seen.is_some_and(|seen| cache.revision(guild) != Some(seen))
      {
         return false;
      }
      let same = matches!(cache.get(guild), Some(Entry::Ready(old)) if same_rows(old, &rows));
      cache.insert(guild, Entry::Ready(rows));
      !same
   });
   if changed && shown() == Some(guild) {
      invalidate(guild);
   }
}

fn same_rows(a: &Rows, b: &Rows) -> bool {
   a.len() == b.len()
      && a.iter().zip(b).all(|(a, b)| {
         a.len() == b.len()
            && a
               .iter()
               .zip(b)
               .all(|(a, b)| a.text == b.text && a.color == b.color && a.icons == b.icons)
      })
}

fn worker() -> Option<&'static mpsc::Sender<u64>> {
   if let Some(tx) = WORKER.get() {
      return Some(tx);
   }
   let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(tx) = WORKER.get() {
      return Some(tx);
   }
   let (tx, rx) = mpsc::channel::<u64>();
   match std::thread::Builder::new()
      .name("velacord-server-tooltips".to_owned())
      .spawn(move || render_requests(&rx))
   {
      Ok(_) => Some(WORKER.get_or_init(|| tx)),
      Err(err) => {
         if !WARNED.swap(true, Ordering::Relaxed) {
            log::warn!("server tooltip: no thread to render rows on: {err}");
         }
         None
      },
   }
}

fn render_requests(rx: &mpsc::Receiver<u64>) {
   while let Ok(guild) = rx.recv() {
      for guild in batch(guild, rx) {
         if !active() {
            break;
         }
         let generation = generation();
         let Some(seen) = CACHE.read().ok().and_then(|cache| cache.revision(guild)) else {
            continue;
         };
         let mut rows = phoenix_runtime::engine()
            .map_or_default(|engine| crate::js::ui::render_server_tooltip(&engine, guild));
         rows.extend(
            phoenix_runtime::wasm_decorate(phoenix_runtime::Decoration::ServerTooltip, guild)
               .into_iter()
               .map(|rendered| rendered.pieces.iter().map(RenderedAccessory::piece_of).collect()),
         );
         store(guild, rows, generation, Some(seen));
      }
   }
}

fn lookup(guild: u64, opened: bool) -> Option<Rows> {
   if let Ok(cache) = CACHE.read()
      && let Some(entry) = cache.get(guild)
   {
      if opened && matches!(entry, Entry::Ready(_)) {
         let _ = worker().map(|tx| tx.send(guild));
      }
      return match entry {
         Entry::Ready(rows) if !rows.is_empty() => Some(rows.clone()),
         _ => None,
      };
   }
   let ask = CACHE.write().is_ok_and(|mut cache| {
      if cache.contains_key(guild) {
         return false;
      }
      cache.insert(guild, Entry::Pending);
      true
   });
   if ask && worker().is_none_or(|tx| tx.send(guild).is_err()) {
      if let Ok(mut cache) = CACHE.write()
         && matches!(cache.get(guild), Some(Entry::Pending))
      {
         cache.remove(guild);
      }
   }
   None
}

extern "C" fn render(
   out: *mut RawAnyElement,
   this: *const u8,
   window: *mut c_void,
   cx: *mut c_void,
) -> *mut RawAnyElement {
   let original = *ORIGINAL.wait();
   let returned = unsafe { original(out, this, window, cx) };
   if this.is_null() {
      return returned;
   }
   let guild = unsafe {
      this
         .offset(GUILD_FIELD.load(Ordering::Acquire))
         .cast::<u64>()
         .read_unaligned()
   };
   if guild < MIN_SNOWFLAKE {
      return returned;
   }
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe { crate::redraw::capture(crate::redraw::Target::ServerTooltip(guild), window) };
   let opened = SHOWN.swap(guild, Ordering::AcqRel) != guild;
   if !active() {
      return returned;
   }
   drawn(guild);
   if let Some(rows) = lookup(guild, opened) {
      let drawn = unsafe { out.cast::<usize>().read_unaligned() } != 0;
      gpui::with_app(cx, || {
         gpui::wrap_with_rows(out, drawn, &rows, FONT_PX, Some(FONT_WEIGHT));
      });
   }
   returned
}

#[cfg(test)]
mod tests {
   use super::lines;

   #[test]
   fn long_tooltip_lines_break_between_parts() {
      assert_eq!(
         lines("Joined 14 months ago (14 October 2025) · Boost level 2 · 7 boosts"),
         ["Joined 14 months ago", "(14 October 2025)", "Boost level 2 · 7 boosts"]
      );
      assert_eq!(lines("Joined today · 2 boosts"), ["Joined today · 2 boosts"]);
      assert_eq!(
         lines("You are SomebodyWithAVeryLongNickname here"),
         ["You are", "SomebodyWithAVeryLongNickname", "here"]
      );
   }
}
