use std::{
   cell::Cell,
   ffi::c_void,
   mem,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   self,
   SideList,
};
use phoenix_sigs::locate::channel_line::{
   self,
   ChannelButtons,
};

use super::{
   Marks,
   SetPart,
   View,
};
use crate::{
   detour::Original,
   gpui::{
      self,
      Piece,
   },
   host::{
      put_word,
      word_at,
   },
   located::{
      self,
      LazyIndex,
   },
   members::MIN_SNOWFLAKE,
};

struct Ending {
   channel: u64,
   pieces:  Vec<Piece>,
   view:    View,
}

static BUILD: Original<SetPart> = Original::new();
static BUTTONS: OnceLock<ChannelButtons> = OnceLock::new();

thread_local! {
   static ENDING: Cell<Option<Ending>> = const { Cell::new(None) };
}

fn locate(ix: &LazyIndex<'_>) -> Result<ChannelButtons, String> {
   let found = located::get("channel_line::channel_buttons", || {
      channel_line::channel_buttons(ix)
   })?;
   if gpui::layout().is_some_and(|layout| layout.div.bytes == found.size) {
      Ok(found)
   } else {
      Err(format!(
         "the badge beside the channel buttons has {} bytes",
         found.size
      ))
   }
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let buttons = match locate(ix) {
      Ok(buttons) => BUTTONS.get_or_init(|| buttons),
      Err(err) => {
         log::warn!("desktop channels: {err}, voice channels keep their buttons");
         return;
      },
   };
   let what = "desktop channels: channel buttons hook failed";
   if unsafe { BUILD.at_entry(image, buttons.func, build, what) } {
      log::info!(
         "desktop channels: hooked the channel buttons @ {:#x}",
         buttons.func
      );
   }
}

fn has_none(channel: u64) -> bool {
   lists::plain(SideList::Channels, channel)
}

pub fn forget() {
   ENDING.set(None);
}

pub fn take_end(channel: u64, mut marks: Marks, view: View) -> Marks {
   if !marks.end.is_empty() && BUILD.is_hooked() && has_none(channel) {
      ENDING.set(Some(Ending {
         channel,
         pieces: mem::take(&mut marks.end),
         view,
      }));
   }
   marks
}

unsafe extern "C" fn build(
   out: *mut c_void,
   row: *mut c_void,
   captured: *mut c_void,
) -> *mut c_void {
   let ending = ENDING.take();
   if let Some(buttons) = BUTTONS.get().filter(|_| !captured.is_null()) {
      unsafe { replace(captured.cast(), buttons, ending) };
   }
   unsafe { BUILD.function()(out, row, captured) }
}

unsafe fn replace(captured: *mut u8, buttons: &ChannelButtons, ending: Option<Ending>) {
   static HIDDEN: u8 = 0;

   let id = ptr::with_exposed_provenance::<u64>(unsafe { word_at(captured, buttons.channel) });
   if id.is_null() {
      return;
   }
   let id = unsafe { id.read_unaligned() };
   if id < MIN_SNOWFLAKE || !has_none(id) {
      return;
   }
   let hidden = (&raw const HIDDEN).expose_provenance();
   unsafe { put_word(captured, buttons.shown, hidden) };
   if let Some(ending) = ending.filter(|ending| ending.channel == id) {
      let draw = || unsafe { fill(captured, buttons, &ending.pieces) };
      ending.view.draw(draw);
   }
}

unsafe fn fill(captured: *mut u8, buttons: &ChannelButtons, pieces: &[Piece]) {
   const LEAD: f32 = 6.0;
   const FILLED: usize = 1;

   let badge = unsafe { captured.add(buttons.badge) };
   if unsafe { word_at(captured, buttons.filled) } == FILLED {
      gpui::append_pieces(badge.cast(), pieces, LEAD);
   } else if let Some(row) = gpui::pieces_row(pieces) {
      unsafe {
         badge.copy_from_nonoverlapping((&raw const row).cast(), buttons.size);
         put_word(captured, buttons.filled, FILLED);
      }
   }
}
