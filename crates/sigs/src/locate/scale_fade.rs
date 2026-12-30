use std::ops::Range;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Line,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   layout,
   locate::parts::{
      ElementId,
      NamedId,
      Tag,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct FadeShape {
   pub bytes:     usize,
   pub child:     usize,
   pub opacity:   usize,
   pub unlabeled: usize,
   pub id_at:     usize,
   pub named:     NamedId,
   pub progress:  usize,
   pub smallest:  usize,
   pub origin:    usize,
   pub fades:     usize,
   pub whole:     Option<usize>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ScaleFade {
   pub finish: usize,
   pub caller: Option<usize>,
   pub layout: FadeShape,
}

const KEY: &[u8] = b"modal-scale";
const ELEMENT_ID: isize = 0x28;

pub fn scale_fade(ix: &CodeMap<'_>) -> Found<ScaleFade> {
   const NEAR: usize = 8;
   const LEAD: usize = 6;
   let key = ix.text(KEY).into_iter().single("modal-scale")?;
   let layer = ix.text_users(KEY).one("mana_modal_layer")?.body();
   let typed = ix.text_users(b"mana_gpui::components::motion::effects::ScaleFade");
   let callees = layer.steps.iter().filter_map(|step| step.op.callee());
   let into_any = callees
      .filter(|&callee| typed.starts_with(callee))
      .agreed("scale_fade")?;
   let into_any = ix.func(into_any)?;
   let (key_at, call_at) = keyed_call(&layer.steps, key, into_any.start)?;

   let call = layer
      .line(call_at)
      .ok_or("the call of ScaleFade can't be read")?;
   let Val::Stack(start) = call.arg(0) else {
      return Err("where the stack of ScaleFade starts (x0) is unknown".to_owned());
   };
   let mut near = layer.steps[call_at.saturating_sub(NEAR)..call_at]
      .iter()
      .rev();
   let caller_loc = near.find_map(|step| page_pair(step).filter(|&(reg, _)| reg == 1));
   if caller_loc.is_none() && reads_second(&into_any.plain_steps()) {
      return Err("the caller_loc (x1) of ScaleFade is missing".to_owned());
   }
   let built = Built {
      fields: start..start + size(&into_any)?,
      clamped: clamped(&layer.steps[..call_at]),
      ..Built::between(ix, &layer, key, key_at.saturating_sub(LEAD)..call_at)
   };
   Ok(ScaleFade {
      finish: into_any.start,
      caller: caller_loc.map(|(_, at)| at),
      layout: validated(built.layout()?)?,
   })
}

fn keyed_call(steps: &[Step], key: usize, callee: usize) -> Found<(usize, usize)> {
   const REACH: usize = 48;
   let calls = steps.iter().enumerate();
   let mut calls = calls.filter(|(_, step)| step.op.callee() == Some(callee));
   let found = calls.find_map(|(call, _)| {
      let from = call.saturating_sub(REACH);
      let mut before = steps[from..call].iter();
      let key = before.rposition(|step| page_pair(step).is_some_and(|(_, at)| at == key))?;
      Some((from + key, call))
   });
   found.ok_or_else(|| "after modal-scale, ScaleFade is never called".to_owned())
}

fn page_pair(step: &Step) -> Option<(Reg, usize)> {
   let added = matches!(step.native, Native::Arm64(Insn::AddImm { .. }));
   step.op.address().filter(|_| added)
}

fn reads_second(steps: &[Step]) -> bool {
   const SECOND: Reg = 1;
   let fresh = steps
      .iter()
      .take_while(|step| !step.sets(SECOND) && !flow::calls(step));
   fresh.map(|step| step.op).any(|op| {
      let stored = op.stores().any(|(value, _)| value == Value::Reg(SECOND));
      let based = matches!(
         op,
         Op::Offset { .. }
            | Op::Load { .. }
            | Op::LoadPair { .. }
            | Op::Store { .. }
            | Op::StorePair { .. }
      );
      stored || based && op.base() == Some(SECOND) || matches!(op, Op::Move { src: SECOND, .. })
   })
}

fn size(into_any: &Func<'_>) -> Found<isize> {
   const LEN: Reg = 2;
   let steps = into_any.steps();
   let read = steps.iter().filter_map(|step| {
      let (count, place) = match (step.op.load(), step.op.vectors()) {
         (Some((_, place)), _) => (1, place),
         (_, Some((false, count, place))) => (count, place),
         _ => return None,
      };
      let end = place.disp + isize::from(place.size) * isize::from(count);
      (place.base == 0 && place.disp >= 0).then_some(end)
   });
   let copied = || {
      steps.windows(2).find_map(|pair| {
         let len = pair[0].op.constant().filter(|&(reg, _)| reg == LEN);
         let (_, len) = len.filter(|_| pair[1].op.callee().is_some())?;
         isize::try_from(len).ok()
      })
   };
   let size = read.max().or_else(copied).filter(|&size| size > 0);
   size.ok_or_else(|| "into_any doesn't tell how big a ScaleFade is".to_owned())
}

fn bytes(line: &Line<'_>, size: u8) -> Vec<(isize, u8)> {
   let stored = line.op().store().filter(|(_, place)| place.size == size);
   let stored = stored.and_then(|(value, place)| {
      let number = line.number(value).filter(|&number| number != 0)?;
      Some((line.on_stack(place)?, number.to_le_bytes()))
   });
   let bytes = stored.into_iter().flat_map(|(to, bytes)| (to..).zip(bytes));
   bytes.take(usize::from(size)).collect()
}

fn clamped(steps: &[Step]) -> u32 {
   const FCMP_ZERO: u32 = 0x1E20_2008;
   const FCSEL: u32 = 0x1E20_0C00;
   let mut selected = [0_u32; 32];
   let mut clamped = 0;
   for step in steps {
      let Native::Arm64(Insn::Other(word)) = step.native else {
         continue;
      };
      let [to, first, second] = [0, 5, 16].map(|shift| word >> shift & 0x1F);
      if word & 0xFFFF_FC1F == FCMP_ZERO {
         clamped |= 1 << first | selected[first as usize];
      } else if word & 0xFFE0_0C00 == FCSEL {
         selected[to as usize] = 1 << first | 1 << second;
      }
   }
   clamped
}

#[derive(Default)]
struct Built {
   fields:  Range<isize>,
   clamped: u32,
   key:     Option<isize>,
   child:   Option<isize>,
   bytes:   Vec<(isize, u8)>,
   words:   Vec<(isize, Option<u64>)>,
   copies:  Vec<(isize, isize)>,
   floats:  Vec<(Reg, isize)>,
   ranges:  Vec<isize>,
   zeros:   Vec<isize>,
}

impl Built {
   fn between(ix: &CodeMap<'_>, layer: &Body, key: usize, window: Range<usize>) -> Self {
      let lines = || layer.lines().skip(window.start).take(window.len());
      let halves_first = [2, 1].into_iter();
      let bytes = halves_first.flat_map(|size| lines().flat_map(move |line| bytes(&line, size)));
      let mut built = Self {
         bytes: bytes.collect(),
         ..Self::default()
      };
      let mut sources = [None::<isize>; 32];
      let mut holds_range = [false; 32];
      for line in lines() {
         if flow::calls(line.step)
            && let Val::Stack(out) = line.slot()
         {
            built.child = Some(out);
         }
         built.store(ix, &line, key);
         match line.op() {
            Op::VecGlobal {
               reg,
               target,
               size: 8,
            } => {
               let range = [0, 4].map(|at| ix.float(target + at));
               holds_range[usize::from(reg)] = range == [Some(0.0), Some(1.0)];
            },
            Op::VecLoad { reg, size: 8, .. } => holds_range[usize::from(reg)] = false,
            Op::VecLoad { reg, size: 16, .. } => {
               let place = line.op().vectors().map(|(.., place)| place);
               sources[usize::from(reg)] = place.and_then(|place| line.on_stack(place));
            },
            Op::VecStore { value, size, .. }
            | Op::StoreWidePair {
               values: [value, _],
               size,
               ..
            } => {
               let place = line.op().vectors().map(|(.., place)| place);
               let Some(to) = place.and_then(|place| line.on_stack(place)) else {
                  continue;
               };
               match size {
                  16 => {
                     let source = sources[usize::from(value)];
                     built.copies.extend(source.map(|from| (from, to)));
                  },
                  8 if holds_range[usize::from(value)] => built.ranges.push(to),
                  4 => built.floats.push((value, to)),
                  _ => {},
               }
            },
            _ => {},
         }
      }
      built
   }

   fn store(&mut self, ix: &CodeMap<'_>, line: &Line<'_>, key: usize) {
      const ZERO_TO_ONE: u64 = (1.0_f32.to_bits() as u64) << 32;
      let Some((value, place)) = line.op().store() else {
         return;
      };
      let Some(to) = line.on_stack(place) else {
         return;
      };
      let held = line.number(value);
      match place.size {
         4 if ix.isa.is_zero(value) => self.zeros.push(to),
         8 => {
            if line.value(value) == Val::Addr(key) {
               self.key = Some(to);
            }
            if held == Some(ZERO_TO_ONE) {
               self.ranges.push(to);
            }
            self.words.push((to, held));
         },
         _ => {},
      }
   }

   fn field(&self, at: isize) -> Option<usize> {
      let inside = self.fields.contains(&at);
      usize::try_from(at - self.fields.start)
         .ok()
         .filter(|_| inside)
   }

   fn layout(&self) -> Found<FadeShape> {
      const SHARED_WORDS: u8 = 0x18;
      const VECTORS: isize = 32;
      let ptr = self.key.ok_or("modal-scale has no slot for its pointer")?;
      let string = ptr - 8;
      let is_shared = self.bytes.contains(&(string, SHARED_WORDS));
      if !is_shared || !self.words.contains(&(ptr + 8, Some(KEY.len() as u64))) {
         return Err("modal-scale isn't the usual SharedString".to_owned());
      }
      let copied = |from: &dyn Fn(isize) -> bool, what: &str| {
         let mut copies = self.copies.iter().filter(|&&(source, _)| from(source));
         let found = copies.find_map(|&(source, to)| Some((source, self.field(to)?)));
         found.ok_or_else(|| format!("nothing copies the {what} of a ScaleFade"))
      };
      let holds_string = |source: isize| (source..source + VECTORS).contains(&string);
      let (id, id_at) = copied(&holds_string, "element_id")?;
      let in_id = |at: isize| {
         let disp = usize::try_from(at - id).ok()?;
         (id..id + ELEMENT_ID).contains(&at).then_some(disp)
      };
      let mut tags = self.bytes.iter().filter(|&&(at, _)| at != string);
      let tag = tags.find_map(|&(at, tag)| Some((in_id(at)?, tag)));
      let (at, value) = tag.ok_or("the ElementId of a ScaleFade has no tag")?;
      let mut keys = self.words.iter().map(|&(at, _)| at);
      let key = keys.find_map(|at| in_id(at).filter(|_| at != ptr && at != ptr + 8));
      let child = self
         .child
         .ok_or("the child of a ScaleFade has no sret slot")?;

      let [(first, first_at), (second, second_at)] = self
         .floats
         .iter()
         .filter_map(|&(reg, at)| Some((reg, self.field(at)?)))
         .collect::<Vec<_>>()[..]
      else {
         return Err("ScaleFade does not take two floats".to_owned());
      };
      let is_clamped = |reg: Reg| self.clamped & 1 << reg != 0;
      let (progress, smallest) = match (is_clamped(first), is_clamped(second)) {
         (true, false) => (first_at, second_at),
         (false, true) => (second_at, first_at),
         _ => return Err("progress and scale_from of ScaleFade fit more than once".to_owned()),
      };
      let set_to = |wanted: u8| {
         let set = self.bytes.iter().filter(move |&&(_, byte)| byte == wanted);
         set.filter_map(|&(at, _)| self.field(at))
      };
      let last = |slots: &[isize]| slots.iter().rev().find_map(|&at| self.field(at));
      let mut flags = set_to(1).rev();
      Ok(FadeShape {
         bytes: self.fields.len(),
         child: copied(&|source| source == child, "child")?.1,
         opacity: last(&self.ranges).ok_or("a ScaleFade without opacity_range")?,
         unlabeled: set_to(0xFF)
            .next()
            .ok_or("a ScaleFade without label_none")?,
         id_at,
         named: NamedId {
            id:   ElementId {
               kind: Tag { at, value },
               key:  key.ok_or("the ElementId of a ScaleFade has no slot for its key")?,
            },
            name: in_id(string).ok_or("the ElementId of a ScaleFade has no string")?,
         },
         progress,
         smallest,
         origin: last(&self.zeros).ok_or("a ScaleFade without an origin")?,
         fades: flags
            .next()
            .ok_or("a ScaleFade without the flag for fading")?,
         whole: flags.next(),
      })
   }
}

fn apart(what: &str, size: usize, mut spans: Vec<(usize, usize)>) -> Found<()> {
   spans.sort_unstable();
   let mut free = 0;
   for (at, len) in spans {
      if at < free {
         return Err(format!(
            "a {what} field ends behind {at:#x}, where the next one starts"
         ));
      }
      free = at.saturating_add(len);
      if free > size {
         return Err(format!(
            "{what}: +{at:#x}..+{len:#x} is outside of {size:#x}"
         ));
      }
   }
   Ok(())
}

fn validated(layout: FadeShape) -> Found<FadeShape> {
   const SMALLEST: usize = 0x40;
   if !(SMALLEST..=layout::FADE_SPACE).contains(&layout.bytes) {
      return Err(format!("a ScaleFade can't be {:#x} bytes", layout.bytes));
   }
   let id_size = ELEMENT_ID.unsigned_abs();
   let NamedId { id, name } = layout.named;
   apart("ElementId", id_size, vec![
      (id.kind.at, 1),
      (id.key, 8),
      (name, 24),
   ])?;
   let flags = [Some(layout.unlabeled), Some(layout.fades), layout.whole];
   let floats = [layout.progress, layout.smallest, layout.origin];
   let mut spans = vec![
      (layout.child, layout::ELEMENT_SPACE),
      (layout.opacity, 8),
      (layout.id_at, id_size),
   ];
   spans.extend(floats.map(|at| (at, 4)));
   spans.extend(flags.into_iter().flatten().map(|at| (at, 1)));
   apart("ScaleFade", layout.bytes, spans)?;
   Ok(layout)
}
