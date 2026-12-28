use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Decoration,
   wasm_decorate,
   wasm_decorates,
};

#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self,
   Target,
};
use crate::{
   accessories::RenderedAccessory,
   answers::Answers,
   detour::Original,
   gpui::{
      self,
      Piece,
      RawAnyElement,
   },
   located::{
      self,
      LazyIndex,
   },
   members::MIN_SNOWFLAKE,
};

type Rows = Vec<Vec<Piece>>;

type Render = unsafe extern "C" fn(
   *mut RawAnyElement,
   *const u8,
   *mut c_void,
   *mut c_void,
) -> *mut RawAnyElement;

static RENDER: Original<Render> = Original::new();
static SERVER: OnceLock<isize> = OnceLock::new();
static SHOWN: AtomicU64 = AtomicU64::new(0);
static ROWS: Answers<Rows, 4096> = Answers::new("velacord-server-tooltips", find_rows);

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   if !gpui::supports_accessories() {
      log::warn!("server tooltip: GPUI text/push primitives unavailable, skipping");
      return;
   }
   gpui::locate_svg(ix);
   let found = match located::SERVER_TOOLTIP.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("server tooltip: {err}");
         return;
      },
   };
   SERVER.get_or_init(|| found.guild);
   if unsafe { RENDER.at_builder(image, found.render, render, "server tooltip") } {
      log::info!(
         "server tooltip: hooked @ {:#x}, server id at self+{:#x}",
         found.render,
         found.guild
      );
   }
}

fn is_drawn_on() -> bool {
   wasm_decorates(Decoration::ServerTooltip)
}

pub fn redecorate(server: Option<u64>) {
   ROWS.forget(server);
   let shown = SHOWN.load(Ordering::Acquire);
   if shown != 0 && server.is_none_or(|server| server == shown) {
      redraw_for(shown);
   }
}

fn redraw_for(server: u64) {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   redraw::invalidate_or_fallback(&[Target::ServerTooltip(server)]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   {
      let _ = server;
      crate::accessories::invalidate_discord_windows();
   }
}

fn find_rows(servers: Vec<u64>) {
   for server in servers {
      if !is_drawn_on() {
         return;
      }
      let Some(turn) = ROWS.turn(server) else {
         continue;
      };
      let rendered = wasm_decorate(Decoration::ServerTooltip, server);
      let rows = rendered.iter().map(|rendered| {
         let pieces = rendered.pieces.iter();
         pieces.map(RenderedAccessory::piece_of).collect::<Vec<_>>()
      });
      let rows = rows.flat_map(short_rows).collect();
      if ROWS.settle(server, turn, rows) && SHOWN.load(Ordering::Acquire) == server {
         redraw_for(server);
      }
   }
}

const LONGEST: usize = 24;
const DOT: &str = " \u{b7} ";

fn length(text: &str) -> usize {
   text.chars().count()
}

fn extended(line: Option<&mut String>, between: &str, more: &str) -> bool {
   let line = line.filter(|line| length(line) + length(between) + length(more) <= LONGEST);
   line.map(|line| line.extend([between, more])).is_some()
}

fn words(part: &str) -> Vec<String> {
   let mut words = Vec::new();
   let mut in_brackets = false;
   for word in part.split(' ') {
      if !in_brackets || !extended(words.last_mut(), " ", word) {
         words.push(word.to_owned());
         in_brackets = word.starts_with('(');
      }
      in_brackets &= !word.ends_with(')');
   }
   words
}

fn lines(text: &str) -> Vec<String> {
   let mut lines = Vec::new();
   for part in text.split(DOT) {
      if extended(lines.last_mut(), DOT, part) {
         continue;
      }
      let mut words = words(part).into_iter();
      lines.extend(words.next());
      for word in words {
         if !extended(lines.last_mut(), " ", &word) {
            lines.push(word);
         }
      }
   }
   lines
}

fn short_rows(row: Vec<Piece>) -> Rows {
   let [only] = row.as_slice() else {
      return vec![row];
   };
   if !only.icons.is_empty() || length(&only.text) <= LONGEST {
      return vec![row];
   }
   let lines = lines(&only.text).into_iter();
   let rows = lines.map(|text| {
      vec![Piece {
         text,
         ..only.clone()
      }]
   });
   rows.collect()
}

unsafe extern "C" fn render(
   out: *mut RawAnyElement,
   tooltip: *const u8,
   window: *mut c_void,
   app: *mut c_void,
) -> *mut RawAnyElement {
   const FONT_PX: f32 = 16.0;
   const FONT_WEIGHT: f32 = 600.0;

   let drawn = unsafe { RENDER.function()(out, tooltip, window, app) };
   let Some(&server) = SERVER.get().filter(|_| !tooltip.is_null()) else {
      return drawn;
   };
   let server = unsafe { tooltip.offset(server).cast::<u64>().read_unaligned() };
   if server < MIN_SNOWFLAKE {
      return drawn;
   }
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      redraw::capture(Target::ServerTooltip(server), window);
   }
   let has_opened = SHOWN.swap(server, Ordering::AcqRel) != server;
   if !is_drawn_on() {
      return drawn;
   }
   if has_opened {
      ROWS.ask_again(server);
   }
   let rows = ROWS.get(server, Vec::clone);
   if let Some(rows) = rows.filter(|rows| !rows.is_empty()) {
      let has_text = unsafe { out.cast::<usize>().read_unaligned() } != 0;
      gpui::with_app(app, || {
         gpui::wrap_with_rows(out, has_text, &rows, FONT_PX, Some(FONT_WEIGHT));
      });
   }
   drawn
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_long_line_breaks_between_its_parts() {
      assert_eq!(
         lines("Joined 14 months ago (14 October 2025) · Boost level 2 · 7 boosts"),
         [
            "Joined 14 months ago",
            "(14 October 2025)",
            "Boost level 2 · 7 boosts"
         ]
      );
      assert_eq!(lines("Joined today · 2 boosts"), [
         "Joined today · 2 boosts"
      ]);
      assert_eq!(lines("You are SomebodyWithAVeryLongNickname here"), [
         "You are",
         "SomebodyWithAVeryLongNickname",
         "here"
      ]);
      assert_eq!(lines("(a bracket that is far too long)"), [
         "(a bracket that is far",
         "too long)"
      ]);
      assert_eq!(lines("twelve chars · twelve chars"), [
         "twelve chars",
         "twelve chars"
      ]);
      assert_eq!(lines("Since May (2025) with many people there"), [
         "Since May (2025) with",
         "many people there"
      ]);
   }

   #[test]
   fn only_a_single_long_text_is_broken() {
      let piece = |text: &str| {
         Piece {
            text:  text.into(),
            color: Some(5),
            icons: Vec::new(),
         }
      };
      let long = "one two three four five six seven";
      let rows = short_rows(vec![piece(long)]);
      assert_eq!(rows, [[piece("one two three four five")], [piece(
         "six seven"
      )]]);
      let mixed = vec![piece(long), piece("more")];
      assert_eq!(short_rows(mixed.clone()), [mixed]);
      let short = vec![piece("one two")];
      assert_eq!(short_rows(short.clone()), [short]);
   }
}
