use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::{
   Image,
   calls_by_place,
};
use phoenix_sigs::locate::header::{
   self,
   NodeLeaf,
   SvgInNode,
};

use super::{
   ICON_SIZE,
   nodes::{
      AddChild,
      Nodes,
      Row,
      SVG_BYTES,
   },
   people,
};
use crate::{
   accessories,
   detour::{
      Original,
      guarded,
   },
   located::{
      self,
      LazyMap,
   },
};

type BuildName = unsafe extern "C" fn(
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   f64,
   f64,
   f64,
   f64,
   f64,
   f64,
   f64,
   f64,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut c_void;

static BUILD_NAME: Original<BuildName> = Original::new();
static ADD_CHILD: Original<AddChild> = Original::new();
static NODES: OnceLock<Nodes> = OnceLock::new();
static HAS_COLORS: OnceLock<bool> = OnceLock::new();

thread_local! {
   static LAST_NAME: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

pub fn nodes() -> Option<&'static Nodes> {
   NODES.get()
}

pub fn forget_name_node() {
   LAST_NAME.set(ptr::null_mut());
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if let Err(err) = try_install(image, ix) {
      log::warn!("names in messages: {err}, left alone");
   }
}

fn try_install(image: &Image<'static>, ix: &LazyMap<'_>) -> Result<(), String> {
   const NAME: &str = "names in messages: can't follow where they come from";
   const CHILD: &str = "names in messages: can't follow child_node";

   let found = located::HEADER.get(ix)?;
   let name = found.common_source().ok_or("nothing draws a header name")?;
   if found.svg.leaf.size > SVG_BYTES {
      return Err(format!(
         "an SVG node takes {:#x} bytes",
         found.svg.leaf.size
      ));
   }
   let colors = located::get("header::color_for_name", || {
      header::color_for_name(ix, &found)
   });
   let colors = colors.inspect_err(|err| {
      log::warn!("names in messages: {err}, colors stay");
   });
   HAS_COLORS.get_or_init(|| colors.is_ok_and(|colors| colors.contains(&name)));
   let svg = SvgInNode {
      leaf: NodeLeaf {
         new: calls_by_place(found.svg.leaf.new).ok_or("the svg_new bridge got no memory")?,
         ..found.svg.leaf
      },
      ..found.svg
   };
   let is_hooked = unsafe {
      BUILD_NAME.at_entry(image, name, build_name, NAME)
         && ADD_CHILD.at_entry(image, found.add_child, add_child, CHILD)
   };
   if is_hooked {
      let nodes = Nodes::new(ADD_CHILD.function(), svg);
      #[cfg(target_os = "macos")]
      let nodes = nodes.with_text(ix);
      NODES.get_or_init(|| nodes);
      log::info!(
         "names in messages: following them at {name:#x} and child_node at {:#x}",
         found.add_child
      );
   }
   Ok(())
}

unsafe extern "C" fn build_name(
   a0: usize,
   a1: usize,
   a2: usize,
   color: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   f0: f64,
   f1: f64,
   f2: f64,
   f3: f64,
   f4: f64,
   f5: f64,
   f6: f64,
   f7: f64,
   s0: usize,
   s1: usize,
   s2: usize,
   s3: usize,
   s4: usize,
   s5: usize,
   s6: usize,
   s7: usize,
) -> *mut c_void {
   let has_colors = HAS_COLORS.get() == Some(&true);
   let ours = has_colors
      .then(|| guarded(people::color_for_name))
      .flatten();
   let ours = ours.flatten();
   let color = ours
      .as_ref()
      .map_or(color, |ours| ptr::from_ref(ours).expose_provenance());
   let name = unsafe {
      BUILD_NAME.function()(
         a0, a1, a2, color, a4, a5, a6, a7, f0, f1, f2, f3, f4, f5, f6, f7, s0, s1, s2, s3, s4, s5,
         s6, s7,
      )
   };
   if !name.is_null() && people::active() {
      LAST_NAME.set(name);
   }
   name
}

unsafe extern "C" fn add_child(node: *mut c_void, child: *mut c_void) -> *mut c_void {
   let node = unsafe { ADD_CHILD.function()(node, child) };
   if child.is_null() || LAST_NAME.get() != child {
      return node;
   }
   forget_name_node();
   let Some(nodes) = NODES.get().filter(|_| !node.is_null() && people::active()) else {
      return node;
   };
   let message = accessories::message_being_drawn();
   let mut row = Row::new(nodes, node, ICON_SIZE, 0);
   for item in guarded(|| people::items(message)).unwrap_or_default() {
      row.icons(&item.icons);
   }
   row.done()
}
