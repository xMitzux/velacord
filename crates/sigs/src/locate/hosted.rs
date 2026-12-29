pub mod checkbox;
pub mod radio;
pub mod segmented;

pub mod badge;
pub mod progress;
pub mod slider;

use std::fmt::Debug;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      flow::Val,
   },
   locate::{
      gpui::Landmark,
      parts::{
         Choice,
         Element,
      },
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Chooser {
   pub element: Element,
   pub option:  Choice,
   pub options: usize,
   pub choose:  usize,
   pub changed: usize,
}

#[must_use]
pub fn shown(found: Option<&impl Debug>) -> String {
   let text = found.map(|found| format!("{found:x?}"));
   text.unwrap_or_else(|| "none on this build, which inlines its builders".to_owned())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Call {
   pub at:     usize,
   pub callee: usize,
   pub slot:   Val,
   pub args:   [Val; 4],
}

impl Call {
   pub(crate) fn all_in(body: &Body, from: usize) -> Vec<Self> {
      let calls = body.lines().skip(from).filter_map(|line| {
         Some(Self {
            at:     line.at,
            callee: line.op().callee()?,
            slot:   line.slot(),
            args:   std::array::from_fn(|index| line.after_slot(index)),
         })
      });
      calls.collect()
   }

   fn is_located(&self, ix: &CodeMap<'_>) -> bool {
      let located = |arg: &Val| matches!(*arg, Val::Addr(at) if ix.location_at(at).is_some());
      self.args.iter().any(located)
   }

   pub(crate) fn first_located(ix: &CodeMap<'_>, calls: &[Self]) -> Found<usize> {
      let located = calls.iter().position(|call| call.is_located(ix));
      located.ok_or_else(|| "no into_any_element call".to_owned())
   }
}

pub(crate) struct Page<'ix> {
   pub func:  Func<'ix>,
   pub body:  Body,
   pub calls: Vec<Call>,
   text:      usize,
   len:       usize,
}

impl<'ix> Page<'ix> {
   pub(crate) fn anchored(ix: &'ix CodeMap<'ix>, anchor: &[u8]) -> Found<Option<Self>> {
      let Landmark { func, text, .. } = Landmark::of(ix, anchor)?;
      Self::loading(func, text, anchor.len())
   }

   pub(crate) fn loading(func: Func<'ix>, text: usize, len: usize) -> Found<Option<Self>> {
      let body = func.flat_body();
      if inlines(&body, text) {
         return Ok(None);
      }
      let from = body.loading(text);
      let from = from.ok_or_else(|| format!("{func:?} doesn't load {text:#x}"))?;
      Ok(Some(Self {
         calls: Call::all_in(&body, from),
         func,
         body,
         text,
         len,
      }))
   }

   pub(crate) fn builder(&self, what: &str) -> Found<usize> {
      let text = [Val::Addr(self.text), Val::Imm(self.len as u64)];
      let built = self.calls.iter().position(|call| call.args[..2] == text);
      built.ok_or_else(|| format!("{:?} doesn't make {what}", self.func))
   }
}

pub(crate) fn inlines(body: &Body, text: usize) -> bool {
   let mut stores = body
      .lines()
      .filter_map(|line| Some((line, line.op().store()?)));
   stores.any(|(line, (value, place))| place.size == 8 && line.value(value) == Val::Addr(text))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Stored {
   pub at:    usize,
   pub size:  usize,
   pub value: Option<u64>,
}

pub(crate) struct Built {
   builder: usize,
   stores:  Vec<Stored>,
}

impl Built {
   pub(crate) fn by(ix: &CodeMap<'_>, builder: usize) -> Found<Self> {
      let slot = ix.isa.returns_through()?;
      let body = Body::given(ix, ix.func(builder)?.flat_steps(), &[(slot, 0)]);
      let stores = body.lines().flat_map(|line| {
         let cleared = ix.cleared(line.step).map(|place| (Some(0), place));
         let words = line.op().stores();
         let words = words.map(move |(value, place)| (line.number(value), place));
         words.chain(cleared).filter_map(move |(value, place)| {
            Some(Stored {
               at: usize::try_from(line.in_given(place)?).ok()?,
               size: usize::from(place.size),
               value,
            })
         })
      });
      Ok(Self {
         builder,
         stores: stores.collect(),
      })
   }

   pub(crate) fn of_size(&self, size: usize) -> impl Iterator<Item = &Stored> + Clone {
      self.stores.iter().filter(move |store| store.size == size)
   }

   pub(crate) fn with(&self, size: usize, value: u64) -> impl Iterator<Item = usize> + Clone {
      let stores = self.of_size(size);
      stores
         .filter(move |store| store.value == Some(value))
         .map(|store| store.at)
   }

   pub(crate) fn sets(&self, at: usize, size: usize) -> bool {
      self.of_size(size).any(|store| store.at == at)
   }

   pub(crate) fn byte(&self, at: usize) -> Option<u8> {
      let over = |store: &&Stored| (store.at..store.at + store.size).contains(&at);
      let store = self.stores.iter().rev().find(over)?;
      let shift = u32::try_from((at - store.at) * 8).ok()?;
      let byte = store.value?.checked_shr(shift).unwrap_or(0) & 0xFF;
      u8::try_from(byte).ok()
   }

   pub(crate) fn dangling_vec(&self, align: u64) -> impl Iterator<Item = usize> {
      let zeroed = |at| self.with(8, 0).any(|zero| zero == at);
      let starts = self.with(8, align).filter_map(|ptr| ptr.checked_sub(8));
      starts.filter(move |&start| zeroed(start))
   }

   pub(crate) fn empty_vec(&self, align: u64) -> Found<usize> {
      let zeroed = |at| self.with(8, 0).any(|zero| zero == at);
      let vecs = self.dangling_vec(align);
      vecs
         .filter(|&start| zeroed(start + 16))
         .single(&format!("empty Vec in {:#x}", self.builder))
   }

   pub(crate) fn extent(&self, align: usize) -> Found<usize> {
      let end = self.stores.iter().map(|store| store.at + store.size).max();
      let end =
         end.ok_or_else(|| format!("{:#x} stores nothing into its return slot", self.builder))?;
      Ok(end.next_multiple_of(align))
   }
}

pub(crate) fn fits(what: &str, size: usize, ends: &[usize]) -> Found<()> {
   if let Some(end) = ends.iter().find(|&&end| end > size) {
      return Err(format!(
         "a field ends at {end:#x}, past a {size:#x}-byte {what}"
      ));
   }
   Ok(())
}
