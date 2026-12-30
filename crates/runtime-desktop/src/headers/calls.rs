use std::{
   cell::Cell,
   ffi::c_void,
   mem,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::{
   image::Image,
   x86::Abi,
};
use phoenix_runtime::{
   Decoration,
   wasm_decorates,
};
use phoenix_sigs::locate::{
   Frame,
   header::{
      self,
      Badges,
      SpotInHeader,
   },
};

use super::{
   ICON_SIZE,
   line::DOT,
   nodes::{
      Nodes,
      Row,
      SVG_BYTES,
   },
   people::{
      self,
      ColorForName,
   },
};
use crate::{
   accessories::{
      DrawnExtra,
      Side,
   },
   detour::{
      Original,
      address_of,
      guarded,
   },
   host::{
      WORD,
      nth_word,
      put_word,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
};

const SITES: usize = header::BUILDER_LIMIT;

pub struct Located {
   nodes:  Nodes,
   sites:  Vec<SpotInHeader>,
   frame:  Frame,
   badges: Option<Badges>,
   names:  Vec<usize>,
}

struct Header {
   nodes: Nodes,
   slots: Vec<usize>,
}

static HEADER: OnceLock<Header> = OnceLock::new();

pub fn nodes() -> Option<&'static Nodes> {
   HEADER.get().map(|header| &header.nodes)
}

pub fn locate(image: &Image<'_>, ix: &LazyMap<'_>) -> Result<Located, String> {
   let found = located::HEADER.get(ix)?;
   if found.sites.len() > SITES {
      return Err(format!("{} calls draw a header name", found.sites.len()));
   }
   if found.svg.leaf.size > SVG_BYTES {
      return Err(format!(
         "an SVG node takes {:#x} bytes",
         found.svg.leaf.size
      ));
   }
   let nodes = Nodes::new(crate::detour::function_at(found.add_child), found.svg).with_text(ix);
   #[cfg(x86_desktop)]
   let nodes = nodes.with_pictures(ix).with_tips(ix);
   let names = located::get("header::color_for_name", || {
      header::color_for_name(ix, &found)
   });
   let names = names.inspect_err(|err| {
      log::warn!("names in messages: {err}, colors stay");
   });
   Ok(Located {
      nodes,
      sites: found.sites,
      frame: Frame::of(Abi::of(image)),
      badges: found.badges,
      names: names.unwrap_or_default(),
   })
}

pub fn install(image: &Image<'static>, found: Result<Located, String>) {
   let Some(found) = found.or_warn("desktop headers", "skipping") else {
      return;
   };
   let Located {
      nodes,
      sites,
      frame,
      badges,
      names,
   } = found;
   let add_child = address_of(nodes.add_child);
   let slots = sites.iter().map(|site| site.id_slot).collect();
   if HEADER.set(Header { nodes, slots }).is_err() {
      return;
   }
   watch_names(image, &sites, frame, add_child);
   hook_extras(image, &sites);
   hook_badges(image, badges, sites.len());
   hook_colors(image, &names);
}

type AddName = unsafe extern "C" fn(*mut c_void, *mut c_void, *const u8) -> *mut c_void;

fn watch_names(image: &Image<'static>, sites: &[SpotInHeader], frame: Frame, add_child: usize) {
   let detours: [AddName; SITES] = [add_name::<0>, add_name::<1>, add_name::<2>];
   let frame = frame.island(Abi::of(image).arg(2));
   for (site, detour) in sites.iter().zip(detours) {
      let call = site.add_name;
      match unsafe { image.redirect_call(call, &frame, address_of(detour)) } {
         Ok(called) if called == add_child => {
            log::info!("names in messages: following the name at {call:#x}");
         },
         Ok(called) => log::warn!("names in messages: {call:#x} went to {called:#x}"),
         Err(err) => log::warn!("names in messages: can't follow the name: {err}"),
      }
   }
}

unsafe extern "C" fn add_name<const SITE: usize>(
   node: *mut c_void,
   name: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let Header { nodes, slots } = HEADER.wait();
   let node = unsafe { (nodes.add_child)(node, name) };
   let Some(&slot) = slots.get(SITE) else {
      return node;
   };
   if node.is_null() || frame.is_null() || !people::active() {
      return node;
   }
   let message = unsafe { nth_word(frame, slot) } as u64;
   let mut items = guarded(|| people::items(message)).unwrap_or_default();
   if EXTRAS[SITE].is_hooked() {
      let roles = items.extract_if(.., |item| item.side == Side::End);
      let roles = roles.collect::<Vec<_>>();
      ROLES.set((!roles.is_empty()).then_some((message, roles)));
   }
   let mut row = Row::new(nodes, node, ICON_SIZE, message);
   row.items(&items, DOT);
   row.done()
}

#[repr(C)]
struct Extras {
   is_some: u64,
   next:    usize,
   count:   usize,
   badges:  *mut c_void,
}

impl Extras {
   const fn take_tag(&mut self) -> *mut c_void {
      if self.is_some == 1 && self.next == 0 && self.count > 0 {
         mem::replace(&mut self.badges, ptr::null_mut())
      } else {
         ptr::null_mut()
      }
   }
}

type AddExtras = unsafe extern "C" fn(*mut c_void, *mut Extras) -> *mut c_void;

static EXTRAS: [Original<AddExtras>; SITES] = [const { Original::new() }; SITES];

thread_local! {
   static ROLES: Cell<Option<(u64, Vec<DrawnExtra>)>> = const { Cell::new(None) };
   static ICON_OF_ROLE: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

fn hook_extras(image: &Image<'static>, sites: &[SpotInHeader]) {
   const WHAT: &str = "names in messages: can't follow badges";

   let detours: [AddExtras; SITES] = [add_extras::<0>, add_extras::<1>, add_extras::<2>];
   for ((site, detour), original) in sites.iter().zip(detours).zip(&EXTRAS) {
      let Some(call) = site.add_extras else {
         log::warn!("desktop headers: no badge list after a header name, roles stay at the name");
         continue;
      };
      if unsafe { original.at_call(image, call, detour, WHAT) } {
         log::info!("names in messages: following badges at {call:#x}");
      }
   }
}

unsafe extern "C" fn add_extras<const SITE: usize>(
   node: *mut c_void,
   extras: *mut Extras,
) -> *mut c_void {
   let original = EXTRAS[SITE].function();
   let icon = ICON_OF_ROLE.replace(ptr::null_mut());
   let roles = ROLES.take();
   let is_ours = roles.is_some() || !icon.is_null();
   let node = match (HEADER.get(), unsafe { extras.as_mut() }) {
      (Some(header), Some(found)) if is_ours && !node.is_null() => {
         let tag = found.take_tag();
         in_order(&header.nodes, node, roles, icon, tag)
      },
      _ => node,
   };
   unsafe { original(node, extras) }
}

fn in_order(
   nodes: &Nodes,
   node: *mut c_void,
   roles: Option<(u64, Vec<DrawnExtra>)>,
   icon: *mut c_void,
   tag: *mut c_void,
) -> *mut c_void {
   let Some((message, roles)) = roles else {
      let mut row = Row::new(nodes, node, ICON_SIZE, 0);
      row.child(tag);
      row.child(icon);
      return row.done();
   };
   let mut row = Row::new(nodes, node, ICON_SIZE, message);
   row.items(&roles, DOT.trim_start());
   row.child(icon);
   if !tag.is_null() {
      row.text(DOT, None);
   }
   row.child(tag);
   row.done()
}

type BuildBadges = unsafe extern "C" fn(*const u8, usize) -> *mut c_void;

const BADGES_BYTES: usize = 0x100;

static BUILD_BADGES: Original<BuildBadges> = Original::new();
static BADGES: OnceLock<Badges> = OnceLock::new();

fn hook_badges(image: &Image<'static>, found: Option<Badges>, sites: usize) {
   let Some(found) = found.filter(|found| found.size <= BADGES_BYTES) else {
      log::warn!("desktop headers: server tag and role icon stay together");
      return;
   };
   let hooked = EXTRAS.iter().filter(|original| original.is_hooked());
   if hooked.count() != sites {
      return;
   }
   let found = BADGES.get_or_init(|| found);
   let what = "desktop headers: header badges";
   if unsafe { BUILD_BADGES.at_entry(image, found.func, build_badges, what) } {
      log::info!(
         "desktop headers: hooked the tag and role icon @ {:#x}",
         found.func
      );
   }
}

unsafe extern "C" fn build_badges(item: *const u8, flag: usize) -> *mut c_void {
   let original = BUILD_BADGES.function();
   let found = BADGES.wait();
   if item.is_null() || !wasm_decorates(Decoration::AuthorRole) {
      return unsafe { original(item, flag) };
   }
   if unsafe { nth_word(item, found.icon) } == 0 {
      ICON_OF_ROLE.set(ptr::null_mut());
      return unsafe { original(item, flag) };
   }
   let without = |field| {
      let item = unsafe { copy_without(item, found.size, field) };
      unsafe { original(item.as_ptr().cast(), flag) }
   };
   ICON_OF_ROLE.set(without(found.tag));
   without(found.icon)
}

const unsafe fn copy_without(
   item: *const u8,
   len: usize,
   field: usize,
) -> [usize; BADGES_BYTES / WORD] {
   let mut copy = [0; BADGES_BYTES / WORD];
   let start = copy.as_mut_ptr().cast::<u8>();
   unsafe {
      start.copy_from_nonoverlapping(item, len);
      put_word(start, field, 0);
   }
   copy
}

type BuildName = unsafe extern "C" fn(
   usize,
   usize,
   usize,
   *const ColorForName,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut c_void;

static BUILD_NAME: [Original<BuildName>; SITES] = [const { Original::new() }; SITES];

fn hook_colors(image: &Image<'static>, names: &[usize]) {
   const WHAT: &str = "names in messages: can't follow colors";

   let detours: [BuildName; SITES] = [build_name::<0>, build_name::<1>, build_name::<2>];
   for ((&name, detour), original) in names.iter().zip(detours).zip(&BUILD_NAME) {
      if unsafe { original.at_entry(image, name, detour, WHAT) } {
         log::info!("names in messages: following colors at {name:#x}");
      }
   }
}

unsafe extern "C" fn build_name<const NAME: usize>(
   a0: usize,
   a1: usize,
   a2: usize,
   color: *const ColorForName,
   a4: usize,
   a5: usize,
   s0: usize,
   s1: usize,
   s2: usize,
   s3: usize,
   s4: usize,
   s5: usize,
   s6: usize,
   s7: usize,
) -> *mut c_void {
   let ours = guarded(people::color_for_name).flatten();
   let color = ours.as_ref().map_or(color, ptr::from_ref);
   unsafe { BUILD_NAME[NAME].function()(a0, a1, a2, color, a4, a5, s0, s1, s2, s3, s4, s5, s6, s7) }
}

#[cfg(test)]
mod tests {
   use super::{
      super::nodes::tests::{
         calls,
         node,
         nodes,
      },
      *,
   };

   const NONE: *mut c_void = ptr::null_mut();

   fn extras(is_some: u64, next: usize, count: usize) -> Extras {
      Extras {
         is_some,
         next,
         count,
         badges: node(9),
      }
   }

   #[test]
   fn only_a_fresh_list_gives_its_tag_away() {
      let mut list = extras(1, 0, 2);
      assert_eq!(list.take_tag(), node(9));
      assert!(list.badges.is_null());
      for mut list in [extras(0, 0, 1), extras(1, 1, 1), extras(1, 0, 0)] {
         assert!(list.take_tag().is_null());
         assert_eq!(list.badges, node(9));
      }
   }

   #[test]
   fn a_role_stands_between_the_name_and_the_tag() {
      let nodes = nodes();
      let role = DrawnExtra {
         text: "Mod".into(),
         ..DrawnExtra::default()
      };
      in_order(&nodes, node(1), Some((5, vec![role])), node(2), node(3));
      assert_eq!(calls(), [
         "text \"\u{b7} \"",
         "50 into 1",
         "text \"Mod\"",
         "50 into 1",
         "text \" \"",
         "50 into 1",
         "2 into 1",
         "text \" \u{b7} \"",
         "50 into 1",
         "3 into 1",
      ]);
      in_order(&nodes, node(1), Some((5, Vec::new())), node(2), NONE);
      assert_eq!(calls(), ["2 into 1"]);
      in_order(&nodes, node(1), None, node(2), node(3));
      assert_eq!(calls(), ["3 into 1", "2 into 1"]);
   }

   #[test]
   fn a_copy_misses_one_field_only() {
      let item = [1_usize, 2, 3, 4];
      let copy = unsafe { copy_without(item.as_ptr().cast(), 3 * WORD, WORD) };
      assert_eq!(copy[..4], [1, 0, 3, 0]);
   }
}
