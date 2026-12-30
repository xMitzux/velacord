use crate::switches::Chosen;

pub mod buttons;
pub mod input;
mod tooltip;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
   Nitro,
   Shop,
   Quests,
}

static HIDDEN: Chosen = Chosen::none();

impl Row {
   pub fn named(name: &str) -> Option<Self> {
      Some(match name {
         "dm.nitro" => Self::Nitro,
         "dm.shop" => Self::Shop,
         "dm.quests" => Self::Quests,
         _ => return None,
      })
   }

   const fn drawn_as(id: &[u8]) -> Option<Self> {
      Some(match id {
         b"dm-nitro-row" => Self::Nitro,
         b"dm-shop-row" | b"dm-shop-row-item" => Self::Shop,
         b"dm-quests" => Self::Quests,
         _ => return None,
      })
   }

   const fn bit(self) -> u8 {
      1 << self as u8
   }
}

pub fn drop_rows(rows: impl Iterator<Item = Row>) {
   if HIDDEN.choose(rows.map(Row::bit)) {
      crate::accessories::redraw_all_windows();
   }
}

fn is_row_gone(id: &[u8]) -> bool {
   !HIDDEN.is_empty() && Row::drawn_as(id).is_some_and(|row| HIDDEN.has(row.bit()))
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub use view::active as active_view;

#[cfg(any(x86_desktop, target_os = "macos"))]
mod view {
   use std::{
      cell::Cell,
      ffi::c_void,
      ptr,
   };

   use crate::redraw::{
      self,
      EntityNumber,
      Target,
   };

   thread_local! {
      static ACTIVE: Cell<Option<EntityNumber>> = const { Cell::new(None) };
   }

   pub fn active() -> Option<EntityNumber> {
      ACTIVE.get()
   }

   pub unsafe fn drawing<T>(args: [usize; 5], draw: impl FnOnce() -> T) -> T {
      let view = unsafe { who_draws(args) };
      let outer = ACTIVE.replace(view);
      if let Some(view) = view {
         let [_, channel, ..] = args;
         let target = Target::Composer {
            client:  0,
            channel: channel as u64,
         };
         redraw::register(target, view);
      }
      let drawn = draw();
      ACTIVE.set(outer);
      drawn
   }

   unsafe fn who_draws(args: [usize; 5]) -> Option<EntityNumber> {
      let at = redraw::window_of_composer()?;
      let &[window, cx] = args.get(at..)?.first_chunk()?;
      if cx == 0 {
         return None;
      }
      unsafe {
         redraw::watch_app(ptr::with_exposed_provenance::<*mut c_void>(cx).read());
         redraw::view_on_screen(ptr::with_exposed_provenance_mut(window))
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn each_row_is_known_by_its_name_and_its_place() {
      let rows = [
         ("dm.nitro", Row::Nitro, &[b"dm-nitro-row".as_slice()][..]),
         ("dm.shop", Row::Shop, &[b"dm-shop-row", b"dm-shop-row-item"]),
         ("dm.quests", Row::Quests, &[b"dm-quests"]),
      ];
      for (name, row, ids) in rows {
         assert_eq!(Row::named(name), Some(row));
         for &id in ids {
            assert_eq!(Row::drawn_as(id), Some(row));
         }
      }
      assert_eq!(Row::named("dm.friends"), None);
      assert_eq!(Row::drawn_as(b"dm-friends-row"), None);
      let bits = rows.map(|(_, row, _)| row.bit());
      assert_eq!(bits.iter().fold(0, |all, bit| all | bit).count_ones(), 3);
   }
}
