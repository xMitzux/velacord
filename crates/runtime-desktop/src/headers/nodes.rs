use std::ffi::c_void;

use phoenix_sigs::locate::header;

use super::short_text::ShortText;
use crate::{
   accessories::argb_to_rgba,
   detour::function_at,
   gpui::{
      self,
      Icon,
   },
   host::Parts,
   located::{
      self,
      LazyMap,
   },
};

pub type AddChild = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type AddLeaf = unsafe extern "C" fn(*mut c_void, *mut u8) -> *mut c_void;
type NewSvg = unsafe extern "C" fn(*mut u8, *const u8, usize, f32) -> *mut u8;
type NewPicture = unsafe extern "C" fn(*mut u8, *const u8, usize, f32, f32) -> *mut u8;
type NewNode = unsafe extern "C" fn() -> *mut c_void;
type SetNumber = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
type SetHeight = unsafe extern "C" fn(*mut c_void, f32) -> *mut c_void;
type Scale = unsafe extern "C" fn(f32) -> f32;
type AddText = unsafe extern "C" fn(*mut c_void, *const ShortText) -> *mut c_void;
type SetName = unsafe extern "C" fn(*mut c_void, *mut Parts) -> *mut c_void;
type SetTip = unsafe extern "C" fn(*mut c_void, *mut ShortText) -> *mut c_void;

const WORDS_PER_LEAF: usize = 40;
pub const SVG_BYTES: usize = 32 * size_of::<u64>();
const FULL_SIZE: f32 = 24.0;

#[repr(C, align(16))]
struct Leaf([u64; WORDS_PER_LEAF]);

impl Leaf {
   const EMPTY: Self = Self([0; WORDS_PER_LEAF]);

   const fn start(&mut self) -> *mut u8 {
      (&raw mut self.0).cast()
   }
}

pub struct Nodes {
   pub add_child: AddChild,
   svg:           Svg,
   text:          Option<Text>,
   picture:       Option<Picture>,
   tip:           Option<Tip>,
}

struct Svg {
   new:   NewSvg,
   add:   AddLeaf,
   color: usize,
}

struct Text {
   new:   NewNode,
   color: SetNumber,
   add:   AddText,
   style: Option<Style>,
}

struct Style {
   font:       SetNumber,
   number:     u32,
   set_height: SetHeight,
   scale:      Scale,
   height:     f32,
}

struct Picture {
   new: NewPicture,
   add: AddLeaf,
}

struct Tip {
   name: SetName,
   text: SetTip,
}

fn alive(node: *mut c_void) -> Option<*mut c_void> {
   (!node.is_null()).then_some(node)
}

impl Nodes {
   pub fn new(add_child: AddChild, svg: header::SvgInNode) -> Self {
      Self {
         add_child,
         svg: Svg {
            new:   function_at(svg.leaf.new),
            add:   function_at(svg.leaf.push),
            color: svg.color,
         },
         text: None,
         picture: None,
         tip: None,
      }
   }

   #[cfg(any(not(arm64_desktop), target_os = "macos"))]
   pub fn with_text(self, ix: &LazyMap<'_>) -> Self {
      let text = located::HEADER_TEXT.get(ix);
      let text = text.inspect_err(|err| {
         log::warn!("names in messages: {err}, so only icons are drawn");
      });
      #[cfg(x86_desktop)]
      let style = || {
         let style = located::STYLE_FOR_NAME.get(ix);
         let style = style.inspect_err(|err| {
            log::warn!("names in messages: {err}, the font stays Discord's");
         });
         style.ok()
      };
      #[cfg(not(x86_desktop))]
      let style = || None::<header::StyleForName>;
      let text = text.ok().map(|text| {
         Text {
            new:   function_at(text.make),
            color: function_at(text.tint),
            add:   function_at(text.write),
            style: style().map(|style| {
               Style {
                  font:       function_at(style.font.set),
                  number:     style.font.style,
                  set_height: function_at(style.height.set),
                  scale:      function_at(style.height.scale),
                  height:     style.height.value,
               }
            }),
         }
      });
      Self { text, ..self }
   }

   #[cfg(x86_desktop)]
   pub fn with_pictures(self, ix: &LazyMap<'_>) -> Self {
      let found = located::HEADER_IMAGE.get(ix).and_then(|found| {
         let fits = found.size <= size_of::<Leaf>();
         fits
            .then_some(found)
            .ok_or_else(|| format!("an image node takes {:#x} bytes", found.size))
      });
      let picture = match found {
         Ok(found) => {
            log::info!("desktop headers: node images {found:x?}");
            Some(Picture {
               new: function_at(found.new),
               add: function_at(found.push),
            })
         },
         Err(err) => {
            log::warn!("desktop headers: {err}, badges stay single color");
            None
         },
      };
      Self { picture, ..self }
   }

   #[cfg(x86_desktop)]
   pub fn with_tips(self, ix: &LazyMap<'_>) -> Self {
      let tip = match located::HEADER_TOOLTIP.get(ix) {
         Ok(found) => {
            log::info!("desktop headers: node tooltips {found:x?}");
            Some(Tip {
               name: function_at(found.id),
               text: function_at(found.tooltip),
            })
         },
         Err(err) => {
            log::warn!("desktop headers: {err}, badges get no tooltip");
            None
         },
      };
      Self { tip, ..self }
   }

   fn text(&self, text: &str, color: Option<u32>) -> Option<*mut c_void> {
      let make = self.text.as_ref()?;
      let text = ShortText::new(text);
      unsafe {
         let mut node = alive((make.new)())?;
         if let Some(style) = &make.style {
            node = alive((style.font)(node, style.number))?;
            node = alive((style.set_height)(node, (style.scale)(style.height)))?;
         }
         if let Some(argb) = color {
            node = alive((make.color)(node, argb_to_rgba(argb)))?;
         }
         alive((make.add)(node, &raw const text))
      }
   }

   fn with_tip(&self, key: u64, at: usize, tip: &str) -> Option<*mut c_void> {
      const LONGEST_TIP: usize = 300;

      let make = self.tip.as_ref()?;
      let empty = self.text.as_ref()?.new;
      let name = gpui::intern_str(&format!("vcb{key:x}-{at}"));
      let mut name = Parts {
         cap: 0,
         ptr: name.as_ptr().expose_provenance(),
         len: name.len(),
      };
      let mut tip = ShortText::cut_at(tip, LONGEST_TIP);
      unsafe {
         let node = alive(empty())?;
         let node = alive((make.name)(node, &raw mut name))?;
         alive((make.text)(node, &raw mut tip))
      }
   }

   fn icon(&self, node: *mut c_void, icon: &Icon, size: f32) -> *mut c_void {
      let uri = icon.uri.as_deref().filter(|uri| !uri.is_empty());
      match (&self.picture, uri) {
         (Some(make), Some(uri)) => make.add_to(node, uri, scaled(size, 0.75)),
         _ => self.svg.add_to(node, icon, scaled(size, 0.84)),
      }
   }
}

fn scaled(size: f32, scale: f32) -> f32 {
   if size < FULL_SIZE { size } else { size * scale }
}

impl Svg {
   fn add_to(&self, node: *mut c_void, icon: &Icon, size: f32) -> *mut c_void {
      let path = icon.path();
      let mut leaf = Leaf::EMPTY;
      let leaf = leaf.start();
      unsafe {
         (self.new)(leaf, path.as_ptr(), path.len(), size);
         if let Some(argb) = icon.color {
            let color = [1, argb_to_rgba(argb)];
            leaf
               .add(self.color)
               .cast::<[u32; 2]>()
               .write_unaligned(color);
         }
         (self.add)(node, leaf)
      }
   }
}

impl Picture {
   fn add_to(&self, node: *mut c_void, uri: &str, size: f32) -> *mut c_void {
      let mut leaf = Leaf::EMPTY;
      let leaf = leaf.start();
      unsafe {
         (self.new)(leaf, uri.as_ptr(), uri.len(), size, size);
         (self.add)(node, leaf)
      }
   }
}

pub struct Row<'a> {
   nodes: &'a Nodes,
   node:  *mut c_void,
   size:  f32,
   key:   u64,
   drawn: usize,
}

impl<'a> Row<'a> {
   pub const fn new(nodes: &'a Nodes, node: *mut c_void, size: f32, key: u64) -> Self {
      Self {
         nodes,
         node,
         size,
         key,
         drawn: 0,
      }
   }

   pub const fn starting_at(self, drawn: usize) -> Self {
      Self { drawn, ..self }
   }

   pub const fn done(self) -> *mut c_void {
      self.node
   }

   pub fn child(&mut self, child: *mut c_void) {
      if !self.node.is_null() && !child.is_null() {
         self.node = unsafe { (self.nodes.add_child)(self.node, child) };
      }
   }

   pub fn text(&mut self, text: &str, color: Option<u32>) {
      if !self.node.is_null()
         && let Some(text) = self.nodes.text(text, color)
      {
         self.child(text);
      }
   }

   pub fn icons(&mut self, icons: &[Icon]) {
      for icon in icons {
         let tip = icon.tip.as_deref().filter(|_| self.key != 0);
         self.icon(icon, tip);
         self.drawn += 1;
      }
   }

   fn icon(&mut self, icon: &Icon, tip: Option<&str>) {
      if self.node.is_null() {
         return;
      }
      let nodes = self.nodes;
      match tip.and_then(|tip| nodes.with_tip(self.key, self.drawn, tip)) {
         Some(around) => self.child(nodes.icon(around, icon, self.size)),
         None => self.node = nodes.icon(self.node, icon, self.size),
      }
   }

   #[cfg(x86_desktop)]
   pub fn pictures(&mut self, uris: &[&str]) {
      let Some(make) = self.nodes.picture.as_ref().filter(|_| !uris.is_empty()) else {
         return;
      };
      self.text("\u{2009}", None);
      for uri in uris {
         if !self.node.is_null() {
            self.node = make.add_to(self.node, uri, self.size);
         }
      }
   }
}

#[cfg(test)]
pub mod tests {
   use std::cell::RefCell;

   use super::*;

   thread_local! {
      static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
   }

   fn note(call: String) {
      CALLS.with_borrow_mut(|calls| calls.push(call));
   }

   pub fn calls() -> Vec<String> {
      CALLS.take()
   }

   pub const fn node(at: usize) -> *mut c_void {
      std::ptr::without_provenance_mut(at)
   }

   unsafe fn text_behind(start: *const u8, len: usize) -> String {
      unsafe { crate::host::words_at(start, len) }
         .unwrap()
         .to_owned()
   }

   unsafe extern "C" fn add_child(to: *mut c_void, child: *mut c_void) -> *mut c_void {
      note(format!("{} into {}", child.addr(), to.addr()));
      to
   }

   unsafe extern "C" fn new_node() -> *mut c_void {
      node(50)
   }

   unsafe extern "C" fn new_svg(leaf: *mut u8, path: *const u8, len: usize, size: f32) -> *mut u8 {
      note(format!("svg {} {size}", unsafe { text_behind(path, len) }));
      leaf
   }

   unsafe extern "C" fn add_svg(to: *mut c_void, leaf: *mut u8) -> *mut c_void {
      let color = unsafe { leaf.add(8).cast::<[u32; 2]>().read() };
      note(format!("svg {color:x?} into {}", to.addr()));
      to
   }

   unsafe extern "C" fn new_picture(
      leaf: *mut u8,
      uri: *const u8,
      len: usize,
      wide: f32,
      tall: f32,
   ) -> *mut u8 {
      note(format!("picture {} {wide} {tall}", unsafe {
         text_behind(uri, len)
      }));
      leaf
   }

   unsafe extern "C" fn add_picture(to: *mut c_void, _: *mut u8) -> *mut c_void {
      note(format!("picture into {}", to.addr()));
      to
   }

   unsafe extern "C" fn color(node: *mut c_void, rgba: u32) -> *mut c_void {
      note(format!("color {rgba:x}"));
      node
   }

   unsafe extern "C" fn add_text(node: *mut c_void, text: *const ShortText) -> *mut c_void {
      let bytes = unsafe { text.cast::<[u8; 24]>().read() };
      let text = str::from_utf8(&bytes[1..=usize::from(bytes[0])]).unwrap();
      note(format!("text {text:?}"));
      node
   }

   unsafe extern "C" fn no_name(_: *mut c_void, name: *mut Parts) -> *mut c_void {
      let name = unsafe { name.read() };
      note(format!("name {}", unsafe {
         text_behind(name.start(), name.len)
      }));
      node(60)
   }

   unsafe extern "C" fn tip(node: *mut c_void, _: *mut ShortText) -> *mut c_void {
      node
   }

   pub const fn nodes() -> Nodes {
      Nodes {
         add_child,
         svg: Svg {
            new:   new_svg,
            add:   add_svg,
            color: 8,
         },
         text: Some(Text {
            new: new_node,
            color,
            add: add_text,
            style: None,
         }),
         picture: Some(Picture {
            new: new_picture,
            add: add_picture,
         }),
         tip: Some(Tip {
            name: no_name,
            text: tip,
         }),
      }
   }

   pub fn icon(uri: Option<&str>, tip: Option<&str>) -> Icon {
      Icon {
         frames:     ["a.svg"].into(),
         frame_time: 16,
         color:      Some(0x8001_0203),
         uri:        uri.map(Into::into),
         radius:     0,
         tip:        tip.map(Into::into),
      }
   }

   #[test]
   fn an_icon_is_a_picture_when_it_has_an_address() {
      let nodes = nodes();
      let mut row = Row::new(&nodes, node(1), 24.0, 0);
      row.icons(&[icon(Some("b.png"), Some("not shown")), icon(Some(""), None)]);
      assert_eq!(row.done(), node(1));
      assert_eq!(calls(), [
         "picture b.png 18 18",
         "picture into 1",
         "svg a.svg 20.16",
         "svg [1, 1020380] into 1",
      ]);
      let mut small = Row::new(&nodes, node(1), 16.0, 0);
      small.icons(&[icon(Some("b.png"), None)]);
      assert_eq!(calls()[0], "picture b.png 16 16");
   }

   #[test]
   fn an_icon_with_a_tip_gets_a_node_of_its_own() {
      let nodes = nodes();
      let mut row = Row::new(&nodes, node(1), 16.0, 0xAB).starting_at(7);
      row.icons(&[icon(None, None), icon(Some("b.png"), Some("tip"))]);
      assert_eq!(calls()[2..], [
         "name vcbab-8",
         "picture b.png 16 16",
         "picture into 60",
         "60 into 1",
      ]);
   }

   #[test]
   fn a_text_is_colored_before_it_is_added() {
      let nodes = nodes();
      let mut row = Row::new(&nodes, node(1), 16.0, 0);
      row.text("hi", Some(0x00FF_0000));
      row.text("ho", None);
      assert_eq!(calls(), [
         "color ff0000ff",
         "text \"hi\"",
         "50 into 1",
         "text \"ho\"",
         "50 into 1",
      ]);
   }

   #[test]
   fn nothing_is_added_to_a_lost_node() {
      let nodes = nodes();
      let mut row = Row::new(&nodes, node(0), 16.0, 1);
      row.text("hi", None);
      row.icons(&[icon(None, Some("tip"))]);
      row.child(node(3));
      assert!(row.done().is_null());
      assert_eq!(calls(), Vec::<String>::new());
      let mut row = Row::new(&nodes, node(1), 16.0, 1);
      row.child(node(0));
      assert_eq!(calls(), Vec::<String>::new());
   }
}
