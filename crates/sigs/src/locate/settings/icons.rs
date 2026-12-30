use phoenix_hook::image::Image;

use crate::{
   Found,
   index::CodeMap,
};

const ANCHOR: &[u8] = b"DoorExit";
const WORD: usize = size_of::<usize>();

struct KnownNames<'img> {
   image:  &'img Image<'img>,
   texts:  usize,
   lens:   usize,
   stride: usize,
   count:  usize,
}

impl<'img> KnownNames<'img> {
   fn arrays(image: &'img Image<'img>, slot: usize) -> Option<Self> {
      let (texts, count) = run(slot, WORD, |slot| is_pointer(image, slot));
      Some(Self {
         image,
         texts,
         lens: texts.checked_sub(count * WORD)?,
         stride: WORD,
         count,
      })
   }

   fn records(image: &'img Image<'img>, slot: usize) -> impl Iterator<Item = Self> {
      const LARGEST: usize = 0x100;
      const LONGEST: usize = 64;
      let is_record = move |slot: usize| {
         let len = image.one_word_from(slot + WORD);
         is_pointer(image, slot) && len.is_some_and(|len| (1..=LONGEST).contains(&len))
      };
      let strides = (2 * WORD..=LARGEST).step_by(WORD);
      let repeats = strides.filter(move |&stride| {
         is_record(slot + stride) && slot.checked_sub(stride).is_some_and(is_record)
      });
      repeats.map(move |stride| {
         let (texts, count) = run(slot, stride, is_record);
         Self {
            image,
            texts,
            lens: texts + WORD,
            stride,
            count,
         }
      })
   }

   fn name(&self, index: usize) -> Option<&'img [u8]> {
      let at = index * self.stride;
      let text = self.image.one_word_from(self.texts + at)?;
      self
         .image
         .read(text, self.image.one_word_from(self.lens + at)?)
   }

   fn index_of(&self, slot: usize, name: &str) -> Option<usize> {
      const LEAST: usize = 100;
      let anchor = (slot - self.texts) / self.stride;
      if self.count < LEAST || self.name(anchor) != Some(ANCHOR) {
         return None;
      }
      (0..self.count).find(|&index| self.name(index) == Some(name.as_bytes()))
   }
}

fn is_pointer(image: &Image<'_>, slot: usize) -> bool {
   let target = image.one_word_from(slot);
   target.is_some_and(|target| image.read(target, 1).is_some())
}

fn run(slot: usize, stride: usize, holds: impl Fn(usize) -> bool) -> (usize, usize) {
   let before = std::iter::successors(slot.checked_sub(stride), |at| at.checked_sub(stride));
   let before = before.take_while(|&at| holds(at)).count();
   let from = (slot..).step_by(stride).take_while(|&at| holds(at)).count();
   (slot - before * stride, before + from)
}

pub fn icon_of_mana(ix: &CodeMap<'_>, name: &str) -> Found<u16> {
   let strs = ix.strs().iter();
   let named = strs.filter(|text| ix.image.read(text.ptr, text.len) == Some(ANCHOR));
   let pointed = std::iter::once(ANCHOR)
      .flat_map(|anchor| ix.text(anchor))
      .flat_map(|text| ix.image.words_leading_to(text));
   let mut slots = named.map(|text| text.slot).chain(pointed);
   let index = slots.find_map(|slot| {
      let arrays = KnownNames::arrays(ix.image, slot).into_iter();
      let mut tables = arrays.chain(KnownNames::records(ix.image, slot));
      tables.find_map(|names| names.index_of(slot, name))
   });
   let index = index.ok_or_else(|| format!("Mana has no icon called {name}"))?;
   u16::try_from(index).map_err(|_| format!("the Mana icon {name} has the number {index}"))
}
