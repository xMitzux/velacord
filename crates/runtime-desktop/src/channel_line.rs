use std::{
   cell::Cell,
   ffi::c_void,
   panic::catch_unwind,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   self,
   SideList,
};
use phoenix_sigs::locate::{
   body_layout::BodyLayout,
   channel_line::{
      self,
      ChannelLine,
   },
};

#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self,
   Target,
};
use crate::{
   arrange,
   channels::{
      self,
      Marks,
   },
   gpui,
   headers,
   members::MIN_SNOWFLAKE,
};

type LineFn = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize, usize, usize) -> *mut u8;
type NameFn = unsafe extern "C" fn(u64, *mut c_void, usize, usize, f32, usize) -> *mut u8;

const DEEPEST: usize = 6;
const ICON: f32 = gpui::icon_px(gpui::NAME_PIECE_PX);

static FOUND: OnceLock<(ChannelLine, BodyLayout)> = OnceLock::new();
static LINE: OnceLock<LineFn> = OnceLock::new();
static NAME: OnceLock<NameFn> = OnceLock::new();

thread_local! {
   static DRAWING: Cell<u64> = const { Cell::new(0) };
   static NAMED: Cell<*mut u8> = const { Cell::new(ptr::null_mut()) };
}

pub fn hooked() -> bool {
   NAME.get().is_some()
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = crate::located::get("channel_line::channel_line", || {
      channel_line::channel_line(ix)
   })
   .and_then(|line| crate::located::BODY_LAYOUT.get(ix).map(|body| (line, body)));
   let (line, _) = match found {
      Ok(found) => FOUND.get_or_init(|| found),
      Err(err) => {
         log::warn!("desktop channels: {err}, the newer rows stay plain");
         return;
      },
   };
   let outer = match unsafe { image.hook_entry(line.func, line_detour as *const () as usize) } {
      Ok(orig) => orig,
      Err(err) => {
         log::warn!("desktop channels: channel line hook failed: {err}");
         return;
      },
   };
   let _ = LINE.set(unsafe { std::mem::transmute::<usize, LineFn>(outer) });
   match unsafe { image.hook_entry(line.name, name_detour as *const () as usize) } {
      Ok(orig) => {
         let _ = NAME.set(unsafe { std::mem::transmute::<usize, NameFn>(orig) });
         #[cfg(any(x86_desktop, target_os = "macos"))]
         redraw::watch(Target::Channels);
         log::info!(
            "desktop channels: hooked the channel line @ {:#x}",
            line.func
         );
      },
      Err(err) => log::warn!("desktop channels: channel line name hook failed: {err}"),
   }
}

unsafe extern "C" fn line_detour(
   data: *mut u8,
   a: usize,
   b: usize,
   c: usize,
   d: usize,
   e: usize,
   f: usize,
) -> *mut u8 {
   let orig = LINE.wait();
   let Some((line, body)) = FOUND.get().filter(|_| !data.is_null()) else {
      return unsafe { orig(data, a, b, c, d, e, f) };
   };
   let id = unsafe { data.add(line.channel).cast::<u64>().read_unaligned() };
   if id < MIN_SNOWFLAKE {
      return unsafe { orig(data, a, b, c, d, e, f) };
   }
   channels::note_drawn(id);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   redraw::capture_listed(Target::Channels);
   unsafe {
      if lists::faded(SideList::Channels, id) {
         data.add(line.muted).write(1);
      }
      if lists::plain(SideList::Channels, id) && headers::can_append() {
         for button in line.buttons {
            data.add(button).write(0);
         }
      }
   }
   let before = (DRAWING.replace(id), NAMED.replace(ptr::null_mut()));
   let mut root = unsafe { orig(data, a, b, c, d, e, f) };
   let named = NAMED.replace(before.1);
   DRAWING.set(before.0);
   if root.is_null() || named.is_null() {
      return root;
   }
   let Some(marks) = catch_unwind(|| channels::marks_of(id)).ok().flatten() else {
      return root;
   };
   unsafe {
      beside(&raw mut root, named, body, DEEPEST, &mut |holder, at| {
         place(holder, at, body, &marks, id);
      });
   }
   if marks.moving() {
      channels::draw_next_frame();
   }
   root
}

unsafe extern "C" fn name_detour(
   id: u64,
   text: *mut c_void,
   size: usize,
   set: usize,
   opacity: f32,
   plain: usize,
) -> *mut u8 {
   let node = unsafe { NAME.wait()(id, text, size, set, opacity, plain) };
   if node.is_null() || DRAWING.get() != id {
      return node;
   }
   NAMED.set(node);
   node
}

unsafe fn beside(
   holder: *mut *mut u8,
   named: *mut u8,
   body: &BodyLayout,
   deeper: usize,
   change: &mut dyn FnMut(*mut *mut u8, usize),
) -> bool {
   let node = unsafe { holder.read() };
   if unsafe { !arrange::is_only_owner(node) } {
      return false;
   }
   let held = unsafe { arrange::child_nodes(node, body) };
   if let Some(&(at, _)) = held
      .iter()
      .find(|&&(_, child)| unsafe { child.read() } == named)
   {
      change(holder, at);
      return true;
   }
   deeper > 0
      && held
         .into_iter()
         .any(|(_, child)| unsafe { beside(child, named, body, deeper - 1, change) })
}

unsafe fn place(holder: *mut *mut u8, at: usize, body: &BodyLayout, marks: &Marks, id: u64) {
   for (pieces, at, part) in [(&marks.start, Some(at), 1), (&marks.end, None, 0)] {
      if pieces.is_empty() {
         continue;
      }
      unsafe {
         let Some((_, before)) = arrange::slots(holder.read(), body) else {
            return;
         };
         let grown = headers::append_pieces(holder.read().cast(), pieces, ICON, [id, part]);
         holder.write(grown.cast());
         for (_, child) in arrange::child_nodes(holder.read(), body)
            .into_iter()
            .filter(|&(at, _)| at >= before)
         {
            arrange::own_style(child.read(), body, |style| {
               style.length(style.at.text.size, gpui::zoomed(gpui::NAME_PIECE_PX));
            });
         }
         if let Some(at) = at {
            arrange::bring_forward(holder.read(), body, at, before);
         }
      }
   }
}
