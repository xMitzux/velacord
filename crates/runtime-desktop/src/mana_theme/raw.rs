use std::{
   mem::{
      self,
      ManuallyDrop,
   },
   ptr,
   slice,
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
};

use phoenix_sigs::locate::mana_theme::ManaTheme;
use phoenix_themes::Color;

use crate::detour::function_at;

pub type FindColor = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u32;
type DropFn = unsafe extern "C" fn(*mut u8);

const COLOR: usize = size_of::<u32>();
const LINK: usize = 16;

#[derive(Clone, Default)]
pub struct Bytes {
   words: Vec<u64>,
   len:   usize,
}

impl Bytes {
   fn filled(len: usize, with: u8) -> Self {
      Self {
         words: vec![u64::from_ne_bytes([with; 8]); len.div_ceil(8)],
         len,
      }
   }

   pub unsafe fn copied(from: *const u8, len: usize) -> Self {
      let mut own = Self::filled(len, 0);
      unsafe { ptr::copy_nonoverlapping(from, own.start(), len) };
      own
   }

   pub const fn start(&mut self) -> *mut u8 {
      self.words.as_mut_ptr().cast()
   }

   const fn all(&self) -> &[u8] {
      unsafe { slice::from_raw_parts(self.words.as_ptr().cast(), self.len) }
   }

   const fn all_mut(&mut self) -> &mut [u8] {
      unsafe { slice::from_raw_parts_mut(self.start(), self.len) }
   }
}

#[derive(Clone)]
pub struct Table {
   colors: Bytes,
   find:   FindColor,
}

impl Table {
   unsafe fn read(places: &Places, from: *const u8) -> Self {
      Self {
         colors: unsafe { Bytes::copied(from, places.found.colors.table_size) },
         find:   function_at(places.found.colors.get_mut),
      }
   }

   fn place(&self, token: &str) -> Option<usize> {
      let start = self.colors.words.as_ptr();
      let found = unsafe { (self.find)(start.cast_mut().cast(), token.as_ptr(), token.len()) };
      let at = found.addr().checked_sub(start.addr())?;
      (at.is_multiple_of(COLOR) && at + COLOR <= self.colors.len).then_some(at)
   }

   pub fn color(&self, token: &str) -> Option<Color> {
      let at = self.place(token)?;
      let word = *self.colors.all()[at..].first_chunk()?;
      Some(Color::from_rgba_u32(u32::from_ne_bytes(word)))
   }

   pub fn paint(&mut self, token: &str, color: Color) -> bool {
      let Some(at) = self.place(token) else {
         return false;
      };
      let word = color.to_rgba_u32().to_ne_bytes();
      self.colors.all_mut()[at..at + COLOR].copy_from_slice(&word);
      true
   }

   pub fn slightly_off(mut self, bytes: usize) -> Self {
      for pair in self.colors.words.iter_mut().take(bytes / 8) {
         *pair ^= 0x0000_0001_0000_0001;
      }
      self
   }
}

pub fn finds_colors(find: FindColor, bytes: usize) -> bool {
   const UNTOUCHED: u8 = 0x5A;
   let table = Table {
      colors: Bytes::filled(bytes, UNTOUCHED),
      find,
   };
   table.place("background-base-low").is_some()
      && table.place("__velacord_nonexistent_token__").is_none()
      && table.colors.all().iter().all(|&byte| byte == UNTOUCHED)
}

#[derive(Default)]
pub struct Ring {
   tables: Vec<Box<[u64]>>,
   next:   usize,
}

impl Ring {
   const TABLES: usize = 8;

   pub fn publish(&mut self, table: &Table) -> usize {
      let words = &table.colors.words[..];
      let at = self.next;
      self.next = (at + 1) % Self::TABLES;
      if let Some(old) = self.tables.get_mut(at) {
         old.copy_from_slice(words);
      } else {
         self.tables.push(words.into());
      }
      self.tables[at].as_ptr().expose_provenance()
   }

   fn holds(&self, address: usize) -> bool {
      self
         .tables
         .iter()
         .any(|table| table.as_ptr().addr() == address)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Link {
   kind:    u64,
   address: usize,
}

impl Link {
   const NONE: Self = Self {
      kind:    u64::MAX,
      address: 0,
   };

   const fn fixed(address: usize) -> Self {
      Self { kind: 0, address }
   }

   fn read(theme: &[u8], at: usize) -> Self {
      let word = |at: usize| {
         let bytes = theme[at..at + 8].try_into().unwrap_or_default();
         u64::from_ne_bytes(bytes)
      };
      #[expect(clippy::cast_possible_truncation, reason = "Discord is 64-bit only")]
      Self {
         kind:    word(at),
         address: word(at + 8) as usize,
      }
   }

   fn write(self, theme: &mut [u8], at: usize) {
      theme[at..at + 8].copy_from_slice(&self.kind.to_ne_bytes());
      theme[at + 8..at + LINK].copy_from_slice(&(self.address as u64).to_ne_bytes());
   }

   unsafe fn hold(self, counted: &[u64]) {
      if counted.contains(&self.kind) && self.address != 0 {
         let count = ptr::with_exposed_provenance_mut(self.address);
         unsafe { AtomicUsize::from_ptr(count) }.fetch_add(1, Ordering::Relaxed);
      }
   }
}

pub struct Places {
   pub found: ManaTheme,
   nothing:   Box<[u64]>,
}

impl Places {
   pub fn checked(found: ManaTheme) -> Result<Self, String> {
      let (size, layout) = (found.theme.size, found.layout);
      let (colors_size, table_size) = (found.colors.size, found.colors.table_size);
      let links = [layout.link.base, layout.link.colors, layout.link.filter];
      let fits = size >= 0x30
         && links.iter().all(|at| at + LINK <= size)
         && layout.base_theme.max(layout.gradient.at) < size
         && colors_size >= 0x400
         && colors_size.is_multiple_of(8)
         && table_size >= colors_size;
      if !fits {
         return Err(format!(
            "a theme of {size:#x} bytes and {colors_size:#x} bytes of colors can't hold {layout:?}"
         ));
      }
      Ok(Self {
         found,
         nothing: vec![0; table_size.div_ceil(8)].into(),
      })
   }

   fn fallback(&self) -> usize {
      self.nothing.as_ptr().expose_provenance()
   }

   pub unsafe fn incoming<'a>(&self, theme: *const u8) -> Incoming<'a> {
      let bytes = unsafe { slice::from_raw_parts(theme, self.found.theme.size) };
      Incoming {
         bytes,
         base: Link::read(bytes, self.found.layout.link.base),
         colors: Link::read(bytes, self.found.layout.link.colors),
         gradient: bytes[self.found.layout.gradient.at],
      }
   }

   pub unsafe fn drop_theme(&self, theme: *mut u8) {
      unsafe { function_at::<DropFn>(self.found.theme.drop)(theme) }
   }
}

#[derive(Clone, Copy)]
pub struct Incoming<'a> {
   bytes:        &'a [u8],
   base:         Link,
   colors:       Link,
   pub gradient: u8,
}

impl Incoming<'_> {
   pub unsafe fn table(self, places: &Places) -> Option<Table> {
      let known_base = match self.base.kind {
         0 => true,
         1 => self.base.address != 0,
         _ => false,
      };
      if !known_base || self.colors.address == 0 {
         return None;
      }
      let inside = match self.colors.kind {
         0 => 0,
         1 => places.found.layout.arc.theme,
         2 => places.found.layout.arc.data,
         _ => return None,
      };
      let start = self.colors.address.checked_add(inside)?;
      Some(unsafe { Table::read(places, ptr::with_exposed_provenance(start)) })
   }

   pub fn fixed_colors(self) -> Option<usize> {
      (self.colors.kind == 0 && self.colors.address != 0).then_some(self.colors.address)
   }

   pub fn is_ours(self, places: &Places, ring: &Ring) -> bool {
      self.colors.kind == 0
         && (self.colors.address == places.fallback() || ring.holds(self.colors.address))
   }
}

pub struct Theme {
   places: &'static Places,
   bytes:  Bytes,
}

impl Theme {
   const SHARED_BASE: [u64; 1] = [1];
   const SHARED_FILTER: [u64; 2] = [1, 2];

   pub unsafe fn kept(places: &'static Places, incoming: Incoming<'_>) -> Self {
      let bytes = unsafe { Bytes::copied(incoming.bytes.as_ptr(), incoming.bytes.len()) };
      let mut own = Self { places, bytes };
      let layout = places.found.layout;
      unsafe {
         incoming.base.hold(&Self::SHARED_BASE);
         own.link(layout.link.filter).hold(&Self::SHARED_FILTER);
      }
      own.dress(places.fallback(), None);
      own
   }

   pub const fn places(&self) -> &'static Places {
      self.places
   }

   fn link(&self, at: usize) -> Link {
      Link::read(self.bytes.all(), at)
   }

   fn dress(&mut self, colors: usize, gradient: Option<u8>) {
      let layout = self.places.found.layout;
      let bytes = self.bytes.all_mut();
      Link::fixed(colors).write(bytes, layout.link.colors);
      bytes[layout.gradient.at] = gradient.unwrap_or(layout.gradient.none);
   }

   fn copy(&self, colors: usize, gradient: Option<u8>) -> Self {
      let mut copy = Self {
         places: self.places,
         bytes:  self.bytes.clone(),
      };
      let base = self.link(self.places.found.layout.link.base);
      unsafe { base.hold(&Self::SHARED_BASE) };
      copy.dress(colors, gradient);
      copy
   }

   pub fn painted(&self, colors: usize, gradient: Option<u8>) -> Self {
      let mut painted = self.copy(colors, gradient);
      Link::NONE.write(
         painted.bytes.all_mut(),
         self.places.found.layout.link.filter,
      );
      painted
   }

   pub fn as_it_was(&self, colors: usize, gradient: u8) -> Self {
      let filter = self.link(self.places.found.layout.link.filter);
      unsafe { filter.hold(&Self::SHARED_FILTER) };
      self.copy(colors, Some(gradient))
   }

   pub fn take_filter_of(&mut self, older: &mut Self) {
      let at = self.places.found.layout.link.filter;
      if self.link(at).kind == Link::NONE.kind {
         older.link(at).write(self.bytes.all_mut(), at);
         Link::NONE.write(older.bytes.all_mut(), at);
      }
   }

   pub fn given_away(self) -> Bytes {
      mem::take(&mut ManuallyDrop::new(self).bytes)
   }

   pub unsafe fn replace(self, theme: *mut u8) {
      let size = self.places.found.theme.size;
      unsafe {
         self.places.drop_theme(theme);
         ptr::copy_nonoverlapping(self.given_away().start(), theme, size);
      }
   }
}

impl Drop for Theme {
   fn drop(&mut self) {
      let theme = self.bytes.start();
      unsafe { self.places.drop_theme(theme) };
   }
}

#[cfg(test)]
pub mod tests {
   use phoenix_sigs::locate::mana_theme::{
      ArcOffsets,
      ColorTable,
      GradientTag,
      Links,
      ManaThemeLayout,
      Setters,
      Syncs,
      ThemeValue,
   };

   use super::*;
   use crate::detour::address_of;

   pub const LAYOUT: ManaThemeLayout = ManaThemeLayout {
      link:       Links {
         base:   0x00,
         colors: 0x10,
         filter: 0x20,
      },
      arc:        ArcOffsets {
         theme: 0x18,
         data:  0x10,
      },
      base_theme: 0x30,
      gradient:   GradientTag {
         at:   0x31,
         none: 9,
      },
   };
   pub const TOKENS: [&str; 5] = [
      "background-base-low",
      "text-default",
      "background-base-lowest",
      "background-brand",
      "background-surface-high",
   ];
   const SIZE: usize = 0x38;
   const COLORS: usize = 0x400;

   unsafe extern "C" fn find(table: *mut u8, token: *const u8, len: usize) -> *mut u32 {
      let token = unsafe { slice::from_raw_parts(token, len) };
      TOKENS
         .iter()
         .position(|known| known.as_bytes() == token)
         .map_or(ptr::null_mut(), |at| table.cast::<u32>().wrapping_add(at))
   }

   unsafe extern "C" fn find_anything(table: *mut u8, _: *const u8, _: usize) -> *mut u32 {
      table.cast()
   }

   unsafe extern "C" fn find_before(table: *mut u8, _: *const u8, _: usize) -> *mut u32 {
      table.cast::<u32>().wrapping_sub(1)
   }

   unsafe extern "C" fn find_behind(table: *mut u8, _: *const u8, _: usize) -> *mut u32 {
      table.wrapping_add(COLORS).cast()
   }

   unsafe extern "C" fn find_and_write(table: *mut u8, token: *const u8, len: usize) -> *mut u32 {
      unsafe {
         table.add(COLORS - 1).write(1);
         find(table, token, len)
      }
   }

   unsafe extern "C" fn release(theme: *mut u8) {
      let bytes = unsafe { slice::from_raw_parts(theme, SIZE) };
      for (at, counted) in [
         (LAYOUT.link.base, &[1][..]),
         (LAYOUT.link.filter, &[1, 2]),
         (LAYOUT.link.colors, &[1, 2]),
      ] {
         let link = Link::read(bytes, at);
         if counted.contains(&link.kind) {
            let count = ptr::with_exposed_provenance_mut(link.address);
            unsafe { AtomicUsize::from_ptr(count) }.fetch_sub(1, Ordering::Relaxed);
         }
      }
   }

   pub fn found() -> ManaTheme {
      ManaTheme {
         set:    Setters {
            global: 0,
            window: None,
         },
         sync:   Syncs { theme: 0, pool: 0 },
         theme:  ThemeValue {
            size: SIZE,
            drop: address_of::<DropFn>(release),
         },
         colors: ColorTable {
            get_mut:    address_of::<FindColor>(find),
            size:       COLORS,
            table_size: COLORS,
         },
         layout: LAYOUT,
      }
   }

   pub fn places() -> &'static Places {
      Box::leak(Box::new(Places::checked(found()).expect("fitting layout")))
   }

   pub struct Discord {
      pub counts: Box<[AtomicUsize; 2]>,
      pub colors: Box<[u32; COLORS / COLOR]>,
      theme:      [u64; SIZE / 8],
   }

   impl Discord {
      pub fn theme() -> Self {
         let mut colors = Box::new([0x1111_11FF; COLORS / COLOR]);
         colors[1] = 0xEEEE_EEFF;
         let mut own = Self {
            counts: Box::new([const { AtomicUsize::new(1) }; 2]),
            colors,
            theme: [0; SIZE / 8],
         };
         let links = own
            .counts
            .each_ref()
            .map(|count| count.as_ptr().expose_provenance());
         let colors = own.colors.as_ptr().expose_provenance();
         let theme = own.start();
         let bytes = unsafe { slice::from_raw_parts_mut(theme, SIZE) };
         let [base, filter] = links.map(|address| Link { kind: 1, address });
         base.write(bytes, LAYOUT.link.base);
         filter.write(bytes, LAYOUT.link.filter);
         Link::fixed(colors).write(bytes, LAYOUT.link.colors);
         bytes[LAYOUT.gradient.at] = 4;
         own
      }

      pub fn start(&mut self) -> *mut u8 {
         self.theme.as_mut_ptr().cast()
      }

      pub fn held(&self) -> [usize; 2] {
         self
            .counts
            .each_ref()
            .map(|count| count.load(Ordering::Relaxed))
      }

      pub fn break_colors(&mut self) {
         let bytes = unsafe { slice::from_raw_parts_mut(self.start(), SIZE) };
         Link::NONE.write(bytes, LAYOUT.link.colors);
      }
   }

   #[test]
   fn only_a_plain_lookup_is_trusted() {
      assert!(finds_colors(find, COLORS));
      assert!(!finds_colors(find_anything, COLORS));
      assert!(!finds_colors(find_and_write, COLORS));
   }

   #[test]
   fn a_layout_has_to_fit_the_theme() {
      assert!(Places::checked(found()).is_ok());
      for at in 0..5 {
         let mut odd = found();
         match at {
            0 => odd.layout.link.filter = SIZE - 8,
            1 => odd.layout.gradient.at = SIZE,
            2 => odd.colors.table_size = COLORS - 8,
            3 => (odd.colors.size, odd.colors.table_size) = (COLORS + 4, COLORS + 8),
            _ => odd.theme.size = 0x28,
         }
         assert!(Places::checked(odd).is_err(), "{at}");
      }
   }

   #[test]
   fn a_color_is_found_painted_and_kept_apart() {
      let mut discord = Discord::theme();
      let places = places();
      let table = unsafe { places.incoming(discord.start()).table(places) }.expect("colors");
      let mut painted = table.clone();
      assert!(painted.paint("text-default", Color::rgb(1, 2, 3)));
      assert!(!painted.paint("no-token", Color::rgb(1, 2, 3)));
      assert_eq!(painted.color("text-default"), Some(Color::rgb(1, 2, 3)));
      assert_eq!(
         table.color("text-default"),
         Some(Color::rgb(0xEE, 0xEE, 0xEE))
      );
      assert_eq!(table.color("no-token"), None);
      for odd in [find_before, find_behind] {
         let mut lost = table.clone();
         lost.find = odd;
         assert_eq!(lost.color("text-default"), None);
         assert!(!lost.paint("text-default", Color::rgb(1, 2, 3)));
      }
   }

   #[test]
   fn unknown_links_are_not_followed() {
      let places = places();
      let mut discord = Discord::theme();
      discord.break_colors();
      assert!(unsafe { places.incoming(discord.start()).table(places) }.is_none());
   }

   #[test]
   fn every_copy_gives_its_shares_back() {
      let places = places();
      let mut discord = Discord::theme();
      let incoming = unsafe { places.incoming(discord.start()) };
      let mut kept = unsafe { Theme::kept(places, incoming) };
      assert_eq!(discord.held(), [2, 2]);

      let painted = kept.painted(0x40, None);
      assert_eq!(discord.held(), [3, 2]);
      assert_eq!(painted.link(LAYOUT.link.filter), Link::NONE);
      assert_eq!(painted.link(LAYOUT.link.colors), Link::fixed(0x40));
      assert_eq!(
         painted.bytes.all()[LAYOUT.gradient.at],
         LAYOUT.gradient.none
      );

      let original = kept.as_it_was(0x80, 4);
      assert_eq!(discord.held(), [4, 3]);
      assert_eq!(original.bytes.all()[LAYOUT.gradient.at], 4);

      let mut newer = kept.painted(0x40, Some(4));
      newer.take_filter_of(&mut kept);
      assert_eq!(kept.link(LAYOUT.link.filter), Link::NONE);
      assert_eq!(newer.link(LAYOUT.link.filter).kind, 1);
      assert_eq!(discord.held(), [5, 3]);

      drop((painted, original, newer, kept));
      assert_eq!(discord.held(), [1, 1]);
   }

   #[test]
   fn only_the_last_tables_stay_and_are_known() {
      let places = places();
      let mut discord = Discord::theme();
      let incoming = unsafe { places.incoming(discord.start()) };
      let table = unsafe { incoming.table(places) }.expect("colors");
      let mut ring = Ring::default();
      let first = ring.publish(&table);
      assert!(ring.holds(first));
      assert!(!incoming.is_ours(places, &ring));
      for _ in 1..Ring::TABLES {
         assert_ne!(ring.publish(&table), first);
      }
      assert_eq!(ring.publish(&table), first);
   }
}
