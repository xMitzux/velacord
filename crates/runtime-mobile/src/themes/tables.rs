use std::{
   fmt,
   mem::size_of,
   ptr::NonNull,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::mobile_theme::{
   self,
   BASES,
   ColorTables,
   SLOT,
};
use phoenix_themes::mobile::{
   Mismatch,
   Rgba,
   SlotMap,
};

#[derive(Clone, Debug)]
pub enum Off {
   NotFound(String),
   Mismatch(String),
   Swap(String),
}

impl fmt::Display for Off {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      match self {
         Self::NotFound(why) => write!(f, "this Discord build's colors were not found ({why})"),
         Self::Mismatch(why) => {
            write!(
               f,
               "Velacord's color list does not match this Discord build ({why})"
            )
         },
         Self::Swap(why) => {
            write!(
               f,
               "this Discord build's colors could not be replaced ({why})"
            )
         },
      }
   }
}

#[derive(Clone, Copy)]
struct Buffer(NonNull<Rgba>);

unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

pub struct Tables {
   pub map: SlotMap,
   found:   ColorTables,
   slots:   usize,
   buffers: [Buffer; BASES],
   getter:  usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
   pub base:   u8,
   pub tag:    usize,
   pub colors: usize,
}

impl Tables {
   pub fn find(image: &'static Image<'static>) -> Result<Self, Off> {
      let found = crate::located::get("color_tables", image, false, mobile_theme::color_tables)
         .map_err(Off::NotFound)?;
      if found.size == 0 || found.size % SLOT != 0 {
         return Err(Off::NotFound(format!("a table of {:#x} bytes", found.size)));
      }
      let slots = found.size / SLOT;
      let stock = found
         .table
         .blobs
         .map(|blob| read_table(image, blob, slots).ok_or(blob));
      let stock = match stock {
         [Ok(a), Ok(b), Ok(c), Ok(d)] => [a, b, c, d],
         _ => {
            return Err(Off::NotFound("a color table is not mapped".to_owned()));
         },
      };
      let map = SlotMap::validate(slots, &found.names, [
         &stock[0][..],
         &stock[1][..],
         &stock[2][..],
         &stock[3][..],
      ])
      .map_err(|err: Mismatch| Off::Mismatch(err.to_string()))?;
      let getter = image
         .read_usize(found.cell.key)
         .filter(|&getter| getter == found.cell.getter && getter != 0)
         .ok_or_else(|| Off::NotFound(format!("the theme cell at {:#x}", found.cell.key)))?;
      let buffers =
         stock.map(|table| Buffer(NonNull::from(Box::leak(table.into_boxed_slice())).cast()));
      Ok(Self {
         map,
         found,
         slots,
         buffers,
         getter,
      })
   }

   pub fn swap(&self, image: &'static Image<'static>) -> Result<(), Off> {
      let word = size_of::<usize>();
      let bufs = self.buffers.map(|buffer| buffer.0.as_ptr() as usize);
      let mut writes = Vec::new();
      let mut expect = Vec::new();
      for table in std::iter::once(&self.found.table).chain(&self.found.mirrors) {
         for (base, (&blob, &buffer)) in table.blobs.iter().zip(&bufs).enumerate() {
            let slot = word
               .checked_mul(base)
               .and_then(|offset| table.at.checked_add(offset))
               .ok_or_else(|| Off::Swap(format!("pointer table {:#x}", table.at)))?;
            writes.push((slot, buffer));
            expect.push((slot, blob));
         }
      }
      let template = self.found.template;
      let (Some(&blob), Some(&buffer)) = (
         self.found.table.blobs.get(template.base),
         bufs.get(template.base),
      ) else {
         return Err(Off::Swap(format!("template base {}", template.base)));
      };
      writes.push((template.slot, buffer));
      expect.push((template.slot, blob));
      for &(slot, blob) in &expect {
         let held = image.read_usize(slot);
         if held != Some(blob) || slot % word != 0 {
            return Err(Off::Swap(format!(
               "{slot:#x} holds {held:x?}, not {blob:#x}"
            )));
         }
      }
      let previous =
         unsafe { image.swap_words(&writes) }.map_err(|err| Off::Swap(err.to_string()))?;
      if previous != expect.iter().map(|&(_, blob)| blob).collect::<Vec<_>>() {
         log::warn!("themes: a color pointer changed while it was swapped");
      }
      Ok(())
   }

   pub unsafe fn write(&self, tables: &[Vec<Rgba>; BASES]) {
      for (buffer, table) in self.buffers.iter().zip(tables) {
         let len = table.len().min(self.slots);
         unsafe {
            std::ptr::copy_nonoverlapping(table.as_ptr(), buffer.0.as_ptr(), len);
         }
      }
   }

   pub fn read(&self, base: usize) -> Vec<Rgba> {
      self.buffers.get(base).map_or_else(Vec::new, |buffer| {
         unsafe { std::slice::from_raw_parts(buffer.0.as_ptr(), self.slots).to_vec() }
      })
   }

   pub unsafe fn copy_over(&self, from: usize) {
      let Some(source) = self.buffers.get(from) else {
         return;
      };
      for (base, buffer) in self.buffers.iter().enumerate() {
         if base != from {
            unsafe {
               std::ptr::copy_nonoverlapping(source.0.as_ptr(), buffer.0.as_ptr(), self.slots);
            }
         }
      }
   }

   pub unsafe fn cell(&self) -> Option<Cell> {
      let getter = unsafe {
         std::mem::transmute::<usize, unsafe extern "C" fn(*mut u8) -> *mut u8>(self.getter)
      };
      let at = unsafe { getter(std::ptr::null_mut()) };
      if at.is_null() {
         return None;
      }
      let layout = self.found.cell;
      unsafe {
         Some(Cell {
            base:   at.add(layout.base).read(),
            tag:    at.add(layout.tag).cast::<usize>().read_unaligned(),
            colors: at.add(layout.colors).cast::<usize>().read_unaligned(),
         })
      }
   }

   pub fn is_stock(&self, pointer: usize) -> bool {
      std::iter::once(&self.found.table)
         .chain(&self.found.mirrors)
         .any(|table| table.blobs.contains(&pointer))
   }

   pub const fn slots(&self) -> usize {
      self.slots
   }
}

fn read_table(image: &Image<'_>, at: usize, slots: usize) -> Option<Vec<Rgba>> {
   let bytes = image.read(at, slots.checked_mul(SLOT)?)?;
   let (slots, _) = bytes.as_chunks::<SLOT>();
   Some(
      slots
         .iter()
         .map(|slot| {
            let mut rgba = [0.0; 4];
            for (channel, bytes) in rgba.iter_mut().zip(slot.as_chunks::<4>().0) {
               *channel = f32::from_le_bytes(*bytes);
            }
            rgba
         })
         .collect(),
   )
}
