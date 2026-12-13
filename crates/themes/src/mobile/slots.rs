use std::collections::BTreeSet;

use super::{
   Base,
   Rgba,
   aliases::ALIASES,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Confidence {
   Anchor,
   ValueAndOrder,
   OrderOnly,
   Unknown,
}

impl Confidence {
   #[must_use]
   pub const fn paints(self) -> bool {
      matches!(self, Self::Anchor | Self::ValueAndOrder)
   }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawRef {
   pub name:    &'static str,
   pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
   pub name:       &'static str,
   pub confidence: Confidence,
   pub ties:       &'static [&'static str],
   pub stock:      [u32; 4],
   pub raw:        [Option<RawRef>; 4],
}

impl Slot {
   #[must_use]
   pub fn answers_to(&self, name: &str) -> bool {
      self.name == name || self.ties.contains(&name)
   }
}

const fn raw(name: &'static str, opacity: f32) -> RawRef {
   RawRef { name, opacity }
}

pub static SLOTS: &[Slot] = &include!("slots.in");

pub static RAW_ALIASES: &[(&str, &str)] = &include!("raw_aliases.in");

const FINGERPRINT_TENTHS: usize = 9;

#[derive(Debug, flub::Error)]
pub enum Mismatch {
   #[error("the binary has {found} color slots, the shipped list {expected}")]
   SlotCount { found: usize, expected: usize },
   #[error("the {base:?} color table has {found} slots, not {expected}")]
   TableLength {
      base:     Base,
      found:    usize,
      expected: usize,
   },
   #[error(
      "{misplaced} slot names the binary gives are not where the list has them and {missing} \
       listed anchors are missing ({example})"
   )]
   Anchors {
      misplaced: usize,
      missing:   usize,
      example:   String,
   },
   #[error("{matched} of {checked} slots keep their shipped colors, {required} required")]
   Fingerprint {
      matched:  usize,
      checked:  usize,
      required: usize,
   },
}

#[derive(Clone, Debug)]
pub struct SlotMap {
   pub(super) stock:   [Vec<Rgba>; 4],
   recolored:          Vec<usize>,
   pub(super) plan:    Vec<(usize, Vec<&'static str>)>,
   pub(super) reaches: BTreeSet<&'static str>,
}

fn plan() -> Vec<(usize, Vec<&'static str>)> {
   SLOTS
      .iter()
      .enumerate()
      .filter(|(_, slot)| slot.confidence.paints())
      .map(|(at, slot)| {
         let aliased = ALIASES
            .iter()
            .filter(|alias| alias.to.contains(&slot.name))
            .map(|alias| alias.from);
         let mut names: Vec<&'static str> = Vec::new();
         for name in std::iter::once(slot.name)
            .chain(slot.ties.iter().copied())
            .chain(aliased)
         {
            if !names.contains(&name) {
               names.push(name);
            }
         }
         (at, names)
      })
      .collect()
}

fn near(value: f32, byte: u8) -> bool {
   value.mul_add(255.0, -f32::from(byte)).abs() <= 1.0 + 1.0e-3
}

fn keeps_stock(slot: &Slot, stock: &[&[Rgba]; 4], at: usize) -> bool {
   Base::ALL.iter().all(|base| {
      let shipped = slot.stock[base.index()].to_be_bytes();
      stock[base.index()]
         .get(at)
         .is_some_and(|rgba| rgba.iter().zip(shipped).all(|(&v, b)| near(v, b)))
   })
}

fn check_anchors<S: AsRef<str>>(binary_names: &[(S, usize)]) -> Result<(), Mismatch> {
   let mut misplaced = 0;
   let mut example = String::new();
   for (name, offset) in binary_names {
      let name = name.as_ref();
      let at = (offset % size_of::<Rgba>() == 0).then_some(offset / size_of::<Rgba>());
      if at
         .and_then(|at| SLOTS.get(at))
         .is_some_and(|slot| slot.name == name)
      {
         continue;
      }
      misplaced += 1;
      if example.is_empty() {
         let listed = SLOTS.iter().position(|slot| slot.name == name);
         example = format!("{name} at offset {offset:#x}, listed at {listed:?}");
      }
   }
   let mut missing = 0;
   for slot in SLOTS
      .iter()
      .filter(|slot| slot.confidence == Confidence::Anchor)
   {
      if !binary_names
         .iter()
         .any(|(name, _)| name.as_ref() == slot.name)
      {
         missing += 1;
         if example.is_empty() {
            example = format!("{} not named by the binary", slot.name);
         }
      }
   }
   if misplaced + missing == 0 {
      Ok(())
   } else {
      Err(Mismatch::Anchors {
         misplaced,
         missing,
         example,
      })
   }
}

impl SlotMap {
   pub fn validate<S: AsRef<str>>(
      slot_count: usize,
      binary_names: &[(S, usize)],
      stock: [&[Rgba]; 4],
   ) -> Result<Self, Mismatch> {
      if slot_count != SLOTS.len() {
         return Err(Mismatch::SlotCount {
            found:    slot_count,
            expected: SLOTS.len(),
         });
      }
      for base in Base::ALL {
         let found = stock[base.index()].len();
         if found != slot_count {
            return Err(Mismatch::TableLength {
               base,
               found,
               expected: slot_count,
            });
         }
      }
      check_anchors(binary_names)?;

      let mut checked = 0;
      let mut recolored = Vec::new();
      for (at, slot) in SLOTS.iter().enumerate() {
         if !slot.confidence.paints() {
            continue;
         }
         checked += 1;
         if !keeps_stock(slot, &stock, at) {
            recolored.push(at);
         }
      }
      let matched = checked - recolored.len();
      let required = (checked * FINGERPRINT_TENTHS).div_ceil(10);
      if matched < required {
         return Err(Mismatch::Fingerprint {
            matched,
            checked,
            required,
         });
      }
      let plan = plan();
      let reaches = plan
         .iter()
         .flat_map(|(_, names)| names.iter().copied())
         .collect();
      Ok(Self {
         stock: stock.map(<[Rgba]>::to_vec),
         recolored,
         plan,
         reaches,
      })
   }

   #[must_use]
   pub const fn len(&self) -> usize {
      self.stock[0].len()
   }

   #[must_use]
   pub const fn is_empty(&self) -> bool {
      self.stock[0].is_empty()
   }

   #[must_use]
   pub const fn stock(&self) -> &[Vec<Rgba>; 4] {
      &self.stock
   }

   #[must_use]
   pub fn slot_of(&self, name: &str) -> Option<usize> {
      self
         .plan
         .iter()
         .find(|(at, _)| SLOTS[*at].name == name)
         .map(|(at, _)| *at)
   }

   #[must_use]
   pub fn recolored(&self) -> &[usize] {
      &self.recolored
   }
}
